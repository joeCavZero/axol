//! Libraries from git repositories: `axol install`, `add` and `remove`.
//!
//! Nothing uses the network: the repositories are in temporary folders, and
//! `GIT_CONFIG_*` variables make `git` look for `https://github.com/` there.

#![cfg(unix)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::*;

/// A project, `app/`, and the repositories it can reach, `remote/<owner>/<repo>`.
struct World {
    dir: PathBuf,
}

const MAIN: &str =
    "import(\"io\") as io;\nimport(\"@lib\") as lib;\nfunc main() { io:println(lib:get()); }\n";

impl World {
    /// `dependencies` are the lines of the project's `[dependencies]`.
    fn new(name: &str, dependencies: &str) -> Self {
        let world = Self {
            dir: fs::canonicalize(temp_dir(name)).unwrap(),
        };

        world.write("app/axol.toml", &manifest("app", dependencies));
        world.write("app/src/main.fire", MAIN);
        world
    }

    fn write(&self, path: &str, text: &str) {
        write_file(&self.dir, path, text);
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.dir.join(path)).unwrap()
    }

    fn app(&self) -> PathBuf {
        self.dir.join("app")
    }

    fn command(&self, program: &str, dir: &Path) -> Command {
        let mut command = Command::new(program);

        command
            .current_dir(dir)
            .env("NO_COLOR", "1")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.file://{}/remote/.insteadOf", self.dir.display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .stdin(Stdio::null());

        command
    }

    fn git(&self, repo: &str, args: &[&str]) -> String {
        let output = self
            .command("git", &self.dir.join("remote").join(repo))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("failed to run git");

        assert!(output.status.success(), "{args:?}: {}", stderr(&output));

        stdout(&output).trim().to_string()
    }

    /// Commits `files` to a repository, created if needed. Returns the
    /// commit.
    fn commit(&self, repo: &str, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            self.write(&format!("remote/{repo}/{path}"), text);
        }

        if !self.dir.join("remote").join(repo).join(".git").exists() {
            self.git(repo, &["init", "--quiet", "--initial-branch=main"]);
        }

        self.git(repo, &["add", "--all"]);
        self.git(repo, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        self.git(repo, &["rev-parse", "HEAD"])
    }

    /// Commits a library whose `get()` returns `value`.
    fn library(&self, repo: &str, value: &str) -> String {
        self.commit(
            repo,
            &[
                ("axol.toml", &manifest("lib", "")),
                (
                    "src/mod.fire",
                    &format!("func get() {{ return \"{value}\"; }}\n"),
                ),
            ],
        )
    }

    fn axol(&self, args: &[&str]) -> Output {
        self.command(axol_bin(), &self.app())
            .args(args)
            .output()
            .expect("failed to run axol")
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.axol(args);

        assert_clean_success(&output);

        stdout(&output)
    }

    fn err(&self, args: &[&str]) -> String {
        let output = self.axol(args);

        assert_failure(&output);

        stderr(&output)
    }

    /// The libraries in `.axol/libs`, as `host/path/commit`, sorted.
    fn installed(&self) -> Vec<String> {
        fn visit(root: &Path, dir: &Path, found: &mut Vec<String>) {
            if dir.join("axol.toml").is_file() {
                let path = dir.strip_prefix(root).unwrap();
                found.push(path.to_string_lossy().into_owned());
                return;
            }

            for entry in fs::read_dir(dir).into_iter().flatten() {
                visit(root, &entry.unwrap().path(), found);
            }
        }

        let libs = self.app().join(".axol/libs");
        let mut found = Vec::new();
        visit(&libs, &libs, &mut found);
        found.sort();
        found
    }

    /// Everything a failed command must leave as it was.
    fn state(&self) -> (String, Option<String>, Vec<String>) {
        (
            self.read("app/axol.toml"),
            fs::read_to_string(self.app().join("axol.lock")).ok(),
            self.installed(),
        )
    }

    fn assert_nothing_in_tmp(&self) {
        let tmp = self.app().join(".axol/tmp");
        let left = fs::read_dir(tmp).into_iter().flatten().count();

        assert_eq!(left, 0, "files left in .axol/tmp");
    }

    fn delete_remote(&self) {
        fs::remove_dir_all(self.dir.join("remote")).unwrap();
    }
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!("name = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}\n")
}

fn folder(repo: &str, commit: &str) -> String {
    format!("github.com/{repo}/{}", &commit[..12])
}

#[test]
fn installs_versions_branches_and_commits() {
    let world = World::new("git-refs", "");

    let first = world.library("Ana/Lib", "first");
    world.git("Ana/Lib", &["tag", "simple"]);
    world.git("Ana/Lib", &["tag", "-a", "annotated", "-m", "x"]);
    world.library("Ana/Lib", "second");
    let last = world.library("Ana/Lib", "last");

    let cases = [
        ("version = \"simple\"".to_string(), "first", &first),
        ("version = \"annotated\"".to_string(), "first", &first),
        ("branch = \"main\"".to_string(), "last", &last),
        (format!("commit = \"{first}\""), "first", &first),
    ];

    for (field, value, commit) in cases {
        let _ = fs::remove_dir_all(world.app().join(".axol"));
        let dependency = format!("lib = {{ git = \"github:Ana/Lib\", {field} }}");
        world.write("app/axol.toml", &manifest("app", &dependency));

        let error = world.err(&["run"]);
        assert!(
            error.contains(
                "import(\"@lib\") failed: library 'lib' is not installed: run 'axol install'"
            ),
            "{error}"
        );
        assert!(!world.app().join(".axol").exists(), "run wrote in .axol");

        world.ok(&["install"]);
        assert_eq!(world.ok(&["run"]), format!("{value}\n"), "{field}");

        let key = format!("github:ana/lib {}", field.replace([' ', '"'], ""));
        assert_eq!(
            world.read("app/axol.lock"),
            format!("# generated by axol, do not edit\n\"{key}\" = \"{commit}\"\n")
        );
        assert_eq!(world.installed(), [folder("ana/lib", commit)]);
        assert_eq!(world.read("app/.axol/.gitignore").trim(), "*");
        assert!(
            !world
                .app()
                .join(".axol/libs")
                .join(folder("ana/lib", commit))
                .join(".git")
                .exists()
        );
        world.assert_nothing_in_tmp();
    }
}

/// Version 0 of git's protocol refuses commits that no branch or tag names.
#[test]
fn a_refused_commit_is_found_through_the_branches() {
    let world = World::new("git-refused", "");
    let first = world.library("ana/lib", "first");
    world.library("ana/lib", "second");

    let install = |commit: &str| {
        world.write(
            "app/axol.toml",
            &manifest(
                "app",
                &format!("lib = {{ git = \"github:ana/lib\", commit = \"{commit}\" }}"),
            ),
        );

        world
            .command(axol_bin(), &world.app())
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_1", "protocol.version")
            .env("GIT_CONFIG_VALUE_1", "0")
            .arg("install")
            .output()
            .unwrap()
    };

    assert_clean_success(&install(&first));
    assert_eq!(world.ok(&["run"]), "first\n");

    let output = install("0123456789abcdef0123456789abcdef01234567");
    assert_failure(&output);
    assert_stderr_contains(&output, "is not in the repository's branches and tags");
    assert_eq!(world.installed(), [folder("ana/lib", &first)]);
}

#[test]
fn the_lock_decides_the_commit() {
    let world = World::new(
        "git-lock",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }\ntag = { git = \"github:ana/lib\", version = \"v1\" }",
    );
    let first = world.library("ana/lib", "first");
    world.git("ana/lib", &["tag", "v1"]);
    world.ok(&["install"]);
    let lock = world.read("app/axol.lock");

    // The branch goes on and the tag moves.
    world.library("ana/lib", "second");
    world.git("ana/lib", &["tag", "--force", "v1"]);

    fs::remove_dir_all(world.app().join(".axol")).unwrap();
    world.ok(&["install"]);

    assert_eq!(world.ok(&["run"]), "first\n");
    assert_eq!(world.read("app/axol.lock"), lock);
    assert_eq!(world.installed(), [folder("ana/lib", &first)]);
}

#[test]
fn installed_libraries_need_no_network() {
    let world = World::new(
        "git-offline",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );
    world.library("ana/lib", "x");
    world.ok(&["install"]);
    world.delete_remote();

    let before = world.state();

    assert!(world.ok(&["install"]).contains("Nothing to do"));
    assert_eq!(world.ok(&["run"]), "x\n");
    assert_eq!(world.state(), before);

    // From a folder inside the project, too.
    let output = world
        .command(axol_bin(), &world.app().join("src"))
        .arg("install")
        .output()
        .unwrap();
    assert_clean_success(&output);
    assert!(!world.app().join("src/.axol").exists());
}

#[test]
fn dependencies_of_dependencies_and_two_versions_at_once() {
    // app -> lib -> base v2; app -> util (path) -> base v1.
    let world = World::new(
        "git-transitive",
        "lib = { git = \"github:ana/lib\", version = \"v1\" }\nutil = { path = \"../util\" }",
    );

    let base_1 = world.library("ana/base", "base 1");
    world.git("ana/base", &["tag", "v1"]);
    let base_2 = world.library("ana/base", "base 2");
    world.git("ana/base", &["tag", "v2"]);

    let get_base = "import(\"@base\") as _base;\nfunc get() { return _base:get(); }\n";
    let lib = world.commit(
        "ana/lib",
        &[
            (
                "axol.toml",
                &manifest(
                    "lib",
                    "base = { git = \"github:ana/base\", version = \"v2\" }",
                ),
            ),
            ("src/mod.fire", get_base),
            // A library's own lock and .axol are ignored.
            ("axol.lock", "not a lock"),
            (".axol/libs/x", ""),
        ],
    );
    world.git("ana/lib", &["tag", "v1"]);

    world.write(
        "util/axol.toml",
        &manifest(
            "util",
            "base = { git = \"github:ana/base\", version = \"v1\" }",
        ),
    );
    world.write("util/src/mod.fire", get_base);
    world.write(
        "app/src/main.fire",
        "import(\"io\") as io;\nimport(\"@lib\") as lib;\nimport(\"@util\") as util;\nfunc main() { io:println(lib:get(), util:get()); }\n",
    );

    world.ok(&["install"]);

    assert_eq!(world.ok(&["run"]), "base 2 base 1\n");
    assert_eq!(
        world.read("app/axol.lock"),
        format!(
            "# generated by axol, do not edit\n\"github:ana/base version=v1\" = \"{base_1}\"\n\"github:ana/base version=v2\" = \"{base_2}\"\n\"github:ana/lib version=v1\" = \"{lib}\"\n"
        )
    );
    assert_eq!(world.installed().len(), 3);
    assert!(!world.dir.join("util/.axol").exists());
    assert!(!world.dir.join("util/axol.lock").exists());

    // Not used anymore.
    world.write(
        "app/axol.toml",
        &manifest("app", "util = { path = \"../util\" }"),
    );
    world.delete_remote();
    world.ok(&["install"]);

    assert_eq!(world.installed(), [folder("ana/base", &base_1)]);
    assert_eq!(world.read("app/axol.lock").lines().count(), 2);
}

#[test]
fn the_same_commit_is_one_package() {
    let world = World::new(
        "git-same",
        "a = { git = \"github:ana/lib\", version = \"v1\" }\nb = { git = \"https://github.com/Ana/Lib.git\", branch = \"main\" }",
    );
    world.commit(
        "ana/lib",
        &[
            ("axol.toml", &manifest("lib", "")),
            ("src/mod.fire", "var count = 0;\nfunc bump() { count++; }\n"),
        ],
    );
    world.git("ana/lib", &["tag", "v1"]);
    std::fs::create_dir_all(world.dir.join("remote/Ana")).unwrap();
    let _ = std::os::unix::fs::symlink("../ana/lib", world.dir.join("remote/Ana/Lib.git"));

    world.write(
        "app/src/main.fire",
        "import(\"io\") as io;\nimport(\"@a\") as a;\nimport(\"@b\") as b;\nfunc main() { a:bump(); b:bump(); io:println(a:count, b:count); }\n",
    );
    world.ok(&["install"]);

    assert_eq!(world.ok(&["run"]), "2 2\n");
    assert_eq!(world.installed().len(), 1);
}

#[test]
fn add_chooses_the_highest_version() {
    let world = World::new("git-add", "");
    let original = "# my game\nname = \"app\"\nversion = \"0.1.0\" # first\n";
    world.write("app/axol.toml", original);

    for tag in ["v1.9.0", "v1.10.0", "v2.0.0-beta", "other"] {
        world.library("ana/lib", tag);
        world.git("ana/lib", &["tag", tag]);
    }

    world.ok(&["add", "--git", "github:ana/lib"]);

    let line = "lib = { git = \"github:ana/lib\", version = \"v1.10.0\" }\n";
    assert_eq!(
        world.read("app/axol.toml"),
        format!("{original}\n[dependencies]\n{line}")
    );
    assert_eq!(world.ok(&["run"]), "v1.10.0\n");

    // Without versions, the default branch.
    world.library("ana/other", "other");
    world.git("ana/other", &["branch", "--move", "trunk"]);
    world.ok(&["add", "--git", "github:ana/other", "--as", "other"]);

    assert_eq!(
        world.read("app/axol.toml"),
        format!(
            "{original}\n[dependencies]\n{line}other = {{ git = \"github:ana/other\", branch = \"trunk\" }}\n"
        )
    );

    // What was asked for.
    world.ok(&[
        "add",
        "--git",
        "github:ana/lib",
        "--version",
        "v1.9.0",
        "--as",
        "old",
    ]);
    assert!(
        world
            .read("app/axol.toml")
            .contains("old = { git = \"github:ana/lib\", version = \"v1.9.0\" }\n")
    );
    assert_eq!(world.installed().len(), 3);
    world.assert_nothing_in_tmp();
}

#[test]
fn add_path_is_relative_to_the_project() {
    let world = World::new("git-add-path", "");
    world.write("libs/util/axol.toml", &manifest("lib", ""));
    world.write(
        "libs/util/src/mod.fire",
        "func get() { return \"util\"; }\n",
    );
    world.write("empty/axol.toml", &manifest("empty", ""));

    let output = world
        .command(axol_bin(), &world.app().join("src"))
        .args(["add", "--path", "../../libs/util"])
        .output()
        .unwrap();

    assert_clean_success(&output);
    assert!(
        world
            .read("app/axol.toml")
            .contains("lib = { path = \"../libs/util\" }\n")
    );
    assert_eq!(world.ok(&["run"]), "util\n");

    // Nothing from git: no lock, no .axol.
    assert!(!world.app().join("axol.lock").exists());
    assert!(!world.app().join(".axol").exists());

    let before = world.state();

    for (path, expected) in [
        ("../libs/util", "'lib' is already in [dependencies]"),
        ("../nope", "failed to open '../nope'"),
        ("../libs", "no axol.toml in"),
        ("../empty", "exports nothing: no mod.fire in"),
    ] {
        let error = world.err(&["add", "--path", path]);
        assert!(error.contains(expected), "{path}: {error}");
        assert_eq!(world.state(), before);
    }
}

#[test]
fn a_failed_add_changes_nothing() {
    let world = World::new(
        "git-add-fails",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );
    world.library("ana/lib", "x");
    world.ok(&["install"]);

    // It is fine itself, but what it needs does not exist.
    world.commit(
        "ana/broken",
        &[
            (
                "axol.toml",
                &manifest(
                    "broken",
                    "gone = { git = \"github:ana/gone\", branch = \"main\" }",
                ),
            ),
            ("src/mod.fire", ""),
        ],
    );
    world.commit(
        "ana/named",
        &[
            ("axol.toml", &manifest("Bad Name", "")),
            ("src/mod.fire", ""),
        ],
    );

    let before = world.state();

    let cases: [(&[&str], &str); 8] = [
        (
            &["add", "--git", "github:ana/broken"],
            "failed to install library 'gone' (github:ana/gone branch=main): ",
        ),
        (
            &["add", "--git", "github:ana/lib", "--version", "v9"],
            "refs/tags/v9",
        ),
        (
            &["add", "--git", "github:ana/gone"],
            "failed to read 'github:ana/gone'",
        ),
        (
            &["add", "--git", "github:ana/lib"],
            "'lib' is already in [dependencies]",
        ),
        (
            &["add", "--git", "github:ana/broken", "--as", "lib"],
            "'lib' is already in [dependencies]",
        ),
        (
            &["add", "--git", "github:ana/named"],
            "invalid dependency name 'Bad Name'",
        ),
        (
            &["add", "--git", "https://ana:secret@github.com/ana/lib"],
            "can't have a password",
        ),
        (
            &[
                "add",
                "--git",
                "github:ana/lib",
                "--version",
                "v1",
                "--branch",
                "main",
            ],
            "exactly one of",
        ),
    ];

    for (args, expected) in cases {
        let error = world.err(args);

        assert!(error.contains(expected), "{args:?}: {error}");
        assert!(!error.contains("secret"), "{error}");
        assert_eq!(world.state(), before, "{args:?}");
        world.assert_nothing_in_tmp();
    }
}

#[test]
fn remove_keeps_what_others_use() {
    let world = World::new(
        "git-remove",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }\n# the base\nbase = { git = \"github:ana/base\", branch = \"main\" }",
    );
    let base = world.library("ana/base", "base");
    world.commit(
        "ana/lib",
        &[
            (
                "axol.toml",
                &manifest(
                    "lib",
                    "b = { git = \"github:ana/base\", branch = \"main\" }",
                ),
            ),
            (
                "src/mod.fire",
                "import(\"@b\") as _b;\nfunc get() { return _b:get(); }\n",
            ),
        ],
    );
    world.ok(&["install"]);
    world.delete_remote();

    let lock = world.read("app/axol.lock");
    world.ok(&["remove", "base"]);

    assert_eq!(
        world.read("app/axol.toml"),
        manifest(
            "app",
            "lib = { git = \"github:ana/lib\", branch = \"main\" }\n# the base"
        )
    );
    assert_eq!(world.read("app/axol.lock"), lock);
    assert!(world.installed().contains(&folder("ana/base", &base)));
    assert_eq!(world.ok(&["run"]), "base\n");

    let error = world.err(&["remove", "base"]);
    assert!(
        error.contains("library 'base' is not in the [dependencies]"),
        "{error}"
    );

    world.ok(&["remove", "lib"]);
    assert_eq!(world.installed(), [] as [String; 0]);
    assert_eq!(
        world.read("app/axol.lock"),
        "# generated by axol, do not edit\n"
    );
}

/// What a missing library needs is unknown, so its part of the lock stays.
#[test]
fn remove_without_the_other_libraries_keeps_the_lock() {
    let world = World::new(
        "git-remove-missing",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }\ngone = { path = \"../gone\" }",
    );
    world.library("ana/lib", "x");
    world.write("gone/axol.toml", &manifest("gone", ""));
    world.ok(&["install"]);
    let lock = world.read("app/axol.lock");

    fs::remove_dir_all(world.app().join(".axol")).unwrap();
    fs::remove_dir_all(world.dir.join("gone")).unwrap();

    let out = world.ok(&["remove", "gone"]);

    assert!(out.contains("run 'axol install'"), "{out}");
    assert!(!world.read("app/axol.toml").contains("gone"));
    assert_eq!(world.read("app/axol.lock"), lock);
}

#[test]
fn unusable_libraries_are_refused() {
    use std::os::unix::fs::symlink;

    let world = World::new("git-refuse", "");
    let good = manifest("lib", "");
    let link = |repo: &str, target: &str| {
        let path = world.dir.join("remote").join(repo).join("src/link");
        symlink(target, path).unwrap();
        world.commit(repo, &[]);
    };

    world.commit(
        "ana/path",
        &[
            ("axol.toml", &manifest("lib", "x = { path = \"x\" }")),
            ("src/mod.fire", ""),
        ],
    );
    world.commit("ana/no-mod", &[("axol.toml", &good), ("src/x.fire", "")]);
    world.commit("ana/no-manifest", &[("src/mod.fire", "")]);
    world.commit(
        "ana/bad-manifest",
        &[("axol.toml", "name = 1\n"), ("src/mod.fire", "")],
    );

    for (repo, target) in [
        ("ana/absolute", "/etc/passwd"),
        ("ana/outside", "../../x"),
        ("ana/git", "../.git/config"),
        ("ana/broken", "nothing"),
        ("ana/inside", "../src/mod.fire"),
    ] {
        world.commit(repo, &[("axol.toml", &good), ("src/mod.fire", "")]);
        link(repo, target);
    }

    let cases = [
        ("path", "a downloaded library can't use path dependencies"),
        ("no-mod", "exports nothing: no 'src/mod.fire'"),
        ("no-manifest", "the repository has no axol.toml"),
        ("bad-manifest", "invalid 'axol.toml': line 1"),
        ("absolute", "symbolic link 'src/link' leads out"),
        ("outside", "symbolic link 'src/link' leads out"),
        ("git", "symbolic link 'src/link' leads out"),
        ("broken", "symbolic link 'src/link' is broken"),
    ];

    for (repo, expected) in cases {
        world.write(
            "app/axol.toml",
            &manifest(
                "app",
                &format!("lib = {{ git = \"github:ana/{repo}\", branch = \"main\" }}"),
            ),
        );

        let error = world.err(&["install"]);

        assert!(error.contains(expected), "{repo}: {error}");
        assert!(
            error.contains(&format!("library 'lib' (github:ana/{repo} branch=main)")),
            "{error}"
        );
        assert_eq!(world.installed(), [] as [String; 0]);
        assert!(!world.app().join("axol.lock").exists());
        world.assert_nothing_in_tmp();
    }

    // A link to a file of the library is fine.
    world.write("app/axol.toml", &manifest("app", ""));
    world.ok(&["add", "--git", "github:ana/inside"]);
}

#[test]
fn an_invalid_lock_is_an_error() {
    let world = World::new(
        "git-bad-lock",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );
    world.library("ana/lib", "x");
    world.write("app/axol.lock", "<<<<<<< HEAD\n");

    let before = world.state();

    for args in [
        &["install"][..],
        &["run"],
        &["remove", "lib"],
        &["add", "--git", "github:ana/lib", "--as", "x"],
    ] {
        let error = world.err(args);

        assert!(error.contains("axol.lock': line 1"), "{args:?}: {error}");
        assert_eq!(world.state(), before);
    }
}

#[test]
fn git_must_be_installed() {
    let world = World::new(
        "git-missing",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );

    let output = world
        .command(axol_bin(), &world.app())
        .env("PATH", &world.dir)
        .arg("install")
        .output()
        .unwrap();

    assert_failure(&output);
    assert_stderr_contains(&output, "git is not installed");
    world.assert_nothing_in_tmp();
}

/// As when axol runs inside a git hook.
#[test]
fn repository_variables_are_ignored() {
    let world = World::new(
        "git-variables",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );
    world.library("ana/lib", "x");
    world.commit("me/mine", &[("a", "a")]);
    let mine = world.dir.join("remote/me/mine");

    let output = world
        .command(axol_bin(), &world.app())
        .env("GIT_DIR", mine.join(".git"))
        .env("GIT_WORK_TREE", &mine)
        .env("GIT_INDEX_FILE", mine.join(".git/index"))
        .arg("install")
        .output()
        .unwrap();

    assert_clean_success(&output);
    assert_eq!(world.ok(&["run"]), "x\n");
    assert_eq!(world.git("me/mine", &["status", "--porcelain"]), "");
}

#[test]
fn installs_at_the_same_time_agree() {
    let world = World::new(
        "git-parallel",
        "lib = { git = \"github:ana/lib\", branch = \"main\" }",
    );
    world.library("ana/lib", "x");

    let running: Vec<_> = (0..4)
        .map(|_| {
            world
                .command(axol_bin(), &world.app())
                .arg("install")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();

    for child in running {
        assert_clean_success(&child.wait_with_output().unwrap());
    }

    assert_eq!(world.ok(&["run"]), "x\n");
    assert_eq!(world.installed().len(), 1);
    world.assert_nothing_in_tmp();
}
