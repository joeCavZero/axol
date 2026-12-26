//! Folders with projects to build, away from the user's own files.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use super::*;

/// A folder with projects, and an empty one to be the system's temporary one.
pub struct World {
    pub dir: PathBuf,
}

impl World {
    pub fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = axol::project::canonicalize(temp_dir(name)).unwrap();

        fs::create_dir(dir.join("temp")).unwrap();
        fs::create_dir(dir.join("away")).unwrap();

        let world = Self { dir };

        for (path, text) in files {
            world.write(path, text);
        }

        world
    }

    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        write_file(&self.dir, path, text)
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.dir.join(path)
    }

    pub fn command(&self, program: &str, args: &[&str], cwd: &str) -> Command {
        let mut command = Command::new(program);

        command
            .args(args)
            .current_dir(self.path(cwd))
            .env("NO_COLOR", "1")
            // The names it has in each system.
            .env("TMPDIR", self.path("temp"))
            .env("TMP", self.path("temp"))
            .env("TEMP", self.path("temp"))
            // `https://github.com/` is a folder here.
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("no-config"))
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.file://{}/remote/.insteadOf", self.dir.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .stdin(Stdio::null());

        command
    }

    pub fn axol(&self, args: &[&str], cwd: &str) -> Output {
        self.command(axol_bin(), args, cwd)
            .output()
            .expect("failed to run axol")
    }

    pub fn ok(&self, args: &[&str], cwd: &str) -> String {
        let output = self.axol(args, cwd);

        assert_clean_success(&output);

        stdout(&output)
    }

    pub fn err(&self, args: &[&str], cwd: &str) -> String {
        let output = self.axol(args, cwd);

        assert_failure(&output);
        assert!(!stderr(&output).contains("panicked"), "{output:?}");

        stderr(&output)
    }

    /// Builds the project `app`, called `app`, and moves the `.axol` to
    /// `away/`. It may give warnings. Returns what the command said.
    pub fn build(&self) -> String {
        let output = self.axol(&["build"], "app");
        assert!(output.status.success(), "{}", stderr(&output));

        fs::rename(self.path("app/app.axol"), self.path("away/app.axol")).unwrap();

        stdout(&output)
    }

    /// Changes the name of every folder, but for the `.axol`: nothing in it
    /// can find them.
    pub fn hide_source(&self) {
        for name in ["app", "lib", "other", "remote"] {
            if self.path(name).exists() {
                fs::remove_dir_all(self.path(name)).unwrap();
            }
        }
    }

    /// The folders of `axol-run-*`.
    pub fn extracted(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path("temp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();

        names.sort();
        names
    }
}

pub fn manifest(name: &str, dependencies: &str) -> String {
    format!("name = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}\n")
}

pub fn contains(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}
