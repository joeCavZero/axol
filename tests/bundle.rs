//! `axol build`, and `axol run` of the `.axol` it makes.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use axol::bundle::FORMAT;
use axol::bundle::bytes::AxolCrc32;
use axol::bundle::code::{decode_unit, encode_unit};
use axol::execute::{AxolRunOptions, AxolTarget, execute_with_env, prepare};
use axol::standard::import::{AxolImporter, compile_file};
use common::*;
use fire::prelude::*;

/// Where the header has the format, the version, and the size and CRC32 of
/// the index, and where the index starts.
const FORMAT_AT: usize = 8;
const VERSION_AT: usize = 12;
const SIZE_AT: usize = 44;
const CRC_AT: usize = 52;
const INDEX_AT: usize = 56;

/// A folder with projects, and an empty one to be the system's temporary one.
struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = axol::project::canonicalize(temp_dir(name)).unwrap();

        fs::create_dir(dir.join("temp")).unwrap();
        fs::create_dir(dir.join("away")).unwrap();

        let world = Self { dir };

        for (path, text) in files {
            world.write(path, text);
        }

        world
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        write_file(&self.dir, path, text)
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.join(path)
    }

    fn command(&self, program: &str, args: &[&str], cwd: &str) -> Command {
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

    fn axol(&self, args: &[&str], cwd: &str) -> Output {
        self.command(axol_bin(), args, cwd)
            .output()
            .expect("failed to run axol")
    }

    fn ok(&self, args: &[&str], cwd: &str) -> String {
        let output = self.axol(args, cwd);

        assert_clean_success(&output);

        stdout(&output)
    }

    fn err(&self, args: &[&str], cwd: &str) -> String {
        let output = self.axol(args, cwd);

        assert_failure(&output);
        assert!(!stderr(&output).contains("panicked"), "{output:?}");

        stderr(&output)
    }

    /// Builds the project `app`, called `app`, and moves the `.axol` to
    /// `away/`. It may give warnings. Returns what the command said.
    fn build(&self) -> String {
        let output = self.axol(&["build"], "app");
        assert!(output.status.success(), "{}", stderr(&output));

        fs::rename(self.path("app/app.axol"), self.path("away/app.axol")).unwrap();

        stdout(&output)
    }

    /// Changes the name of every folder, but for the `.axol`: nothing in it
    /// can find them.
    fn hide_source(&self) {
        for name in ["app", "lib", "other", "remote"] {
            if self.path(name).exists() {
                fs::remove_dir_all(self.path(name)).unwrap();
            }
        }
    }

    /// The folders of `axol-run-*`.
    fn extracted(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path("temp"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();

        names.sort();
        names
    }
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!("name = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}\n")
}

const LIB: &str = "lib = { path = \"../lib\" }";

const RUN: &[&str] = &["run", "app.axol"];

fn contains(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

// ======================
// The code
// ======================

/// The bytes of a file, after making sure that they give the same bytes again.
fn round_trip(file: &Path, source: &str) -> Vec<u8> {
    let environment = prepare(FireEnv::new(), None, &AxolRunOptions::default()).unwrap();
    let mut fire = environment.fire;
    let importer = AxolImporter {
        file: file.to_path_buf(),
        package: None,
    };

    let (unit, prelude) = match compile_file(&mut fire, &environment.imports, importer, source) {
        Ok(compiled) => compiled,
        Err(e) => panic!("{}: {e:?}", file.display()),
    };

    let bytes = encode_unit(&fire, &unit, &prelude).unwrap();
    let decoded = decode_unit(&mut fire, &bytes, &prelude, 0).unwrap();
    let again = encode_unit(&fire, &decoded, &prelude).unwrap();

    assert!(bytes == again, "{} changed", file.display());

    bytes
}

#[test]
fn the_code_of_every_example_round_trips() {
    let mut files = fire_files(&examples_dir());
    files.extend(fire_files(&manifest_dir().join("tests/fixtures")));

    assert!(files.len() > 30);

    for file in files {
        let source = fs::read_to_string(&file).unwrap();

        // Each time in another environment, with other pointers.
        assert!(round_trip(&file, &source) == round_trip(&file, &source));
    }
}

/// Whatever the bytes are, reading them ends, with an error or not.
#[test]
fn changed_code_is_an_error_or_harmless() {
    let source = "var a = 1;\nfunc f(x, y...) { return [x, nil, 2.5f64, func() { return a; }]; }\noper o(a, b) { return a; }\nfunc main() { while a < 3 { a++; } f(1 o 2) is vec; }\n";
    let bytes = round_trip(Path::new("a.fire"), source);

    let environment = prepare(FireEnv::new(), None, &AxolRunOptions::default()).unwrap();
    let mut fire = environment.fire;
    let prelude = &environment.imports.base;

    for at in 0..bytes.len() {
        assert!(decode_unit(&mut fire, &bytes[..at], prelude, 0).is_err());

        for value in [0, 1, 60, 0xFF] {
            let mut changed = bytes.clone();
            changed[at] = value;
            let _ = decode_unit(&mut fire, &changed, prelude, 0);
        }
    }
}

const SMALL_OUTPUT: &str = "Hello, Fire (9, 6) 33\n";

/// The project of tests/fixtures/small, in a new folder.
fn small(name: &str) -> World {
    let world = World::new(name, &[]);
    let from = manifest_dir().join("tests/fixtures/small");

    for path in [
        "app/axol.toml",
        "app/assets/hello.txt",
        "app/src/main.fire",
        "app/src/shapes/mod.fire",
        "app/src/shapes/square.fire",
        "lib/axol.toml",
        "lib/src/mod.fire",
        "lib/src/words.fire",
    ] {
        world.write(path, &fs::read_to_string(from.join(path)).unwrap());
    }

    world
}

/// Types, special methods, operations, modules, threads, `try`, every kind of
/// constant...
#[test]
fn every_part_of_the_language_works() {
    let world = small("bundle-language");

    assert_eq!(world.ok(&["run"], "app"), SMALL_OUTPUT);

    world.ok(&["build"], "app");
    fs::rename(world.path("app/small.axol"), world.path("away/x.axol")).unwrap();
    world.hide_source();

    assert_eq!(world.ok(&["run", "x.axol"], "away"), SMALL_OUTPUT);
    assert_eq!(world.extracted(), Vec::<String>::new());
}

#[test]
fn the_collector_does_not_free_what_is_loaded() {
    let world = small("bundle-gc");
    world.ok(&["build"], "app");

    let mut fire = FireEnv::new();
    fire.set_garbage_collector_interval(Duration::ZERO);

    let result = execute_with_env(
        fire,
        &AxolTarget::Bundle(world.path("app/small.axol")),
        &AxolRunOptions::default(),
    );

    assert!(result.is_ok(), "{}", result.unwrap_err());
}

/// A `.axol` made when the format got its number.
#[test]
fn a_file_of_this_format_still_runs() {
    let world = World::new("bundle-fixture", &[]);
    let file = manifest_dir().join("tests/fixtures/small.axol");
    let output = world.axol(&["run", file.to_str().unwrap()], "away");

    assert!(
        output.status.success() && stdout(&output) == SMALL_OUTPUT,
        "tests/fixtures/small.axol, made by an earlier Axol with FORMAT {FORMAT}, no longer runs.\n\
         Programs that people already built are broken too. If the change is meant to be, add 1 to\n\
         FORMAT in src/bundle/index.rs, so that they get a clear error, and make the file again:\n\
         run `axol build` in tests/fixtures/small/app and move small.axol to tests/fixtures/.\n\n{}{}",
        stdout(&output),
        stderr(&output)
    );
}

#[test]
fn a_global_read_too_early_is_the_same_error() {
    let world = World::new(
        "bundle-uninitialized",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "const early = get();\nconst late = 1;\nfunc get() { return late; }\nfunc main() {}\n",
            ),
        ],
    );

    let from_source = world.err(&["run"], "app");
    assert!(
        from_source.contains("'late' is used before"),
        "{from_source}"
    );

    world.build();
    let error = world.err(RUN, "away");

    assert_eq!(error.lines().next(), from_source.lines().next());
    assert!(error.contains("in get at src/main.fire:3:"), "{error}");
}

// ======================
// Whole projects
// ======================

#[test]
fn it_runs_without_the_project() {
    let mut files = vec![
        ("app/axol.toml", manifest("app", LIB)),
        (
            "app/src/main.fire",
            r#"import("io") as io;
import("os") as os;
import("fs") as fs;
import("package") as package;
import("@lib") as lib;
import("/util") as util;

func main() {
    for each name in ["one", "two"] {
        io:println(import("/parts/" .. name):value);
    }

    io:println(try import("/main") else "no main", try import("@other") else "no other");
    io:println(util:text, lib:get(), lib:late(), os:args());
    io:println(fs:read(package:path("data/a b.txt")), fs:exists(package:path("src/main.fire")));
}
"#
            .to_string(),
        ),
        ("app/src/util.fire", "const text = \"util\";\n".to_string()),
        ("app/src/parts/one/mod.fire", "const value = 1;\n".to_string()),
        ("app/src/parts/two/mod.fire", "import(\"/parts/two/deep\") as _d;\n_d:value as value;\n".to_string()),
        ("app/src/parts/two/deep.fire", "const value = 2;\n".to_string()),
        ("app/data/a b.txt", "ação".to_string()),
        // A library that uses another, which uses it back.
        ("lib/axol.toml", manifest("lib", "other = { path = \"../other\" }")),
        (
            "lib/src/mod.fire",
            "import(\"@other\") as _other;\nconst name = \"lib\";\nfunc get() { return _other:get(); }\nfunc late() { return import(\"/util\"):text; }\n"
                .to_string(),
        ),
        ("lib/src/util.fire", "const text = \"lib util\";\n".to_string()),
        ("lib/src/main.fire", "this is not even Fire\n".to_string()),
        ("other/axol.toml", manifest("other", LIB)),
        (
            "other/src/mod.fire",
            "import(\"@lib\") as _lib;\nfunc get() { return \"other>\" .. _lib:name; }\n".to_string(),
        ),
    ];

    // Only the project's own files, in the source, tell where it runs.
    files.push(("app/tests/a.fire", "func test_a() {}\n".to_string()));

    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let world = World::new("bundle-project", &files);

    let expected = "1\n2\nno main no other\nutil other>lib lib util [\"x\", \"-y\"]\nação ";

    assert_eq!(
        world.ok(&["run", "--", "x", "-y"], "app"),
        format!("{expected}true\n")
    );

    let said = world.build();
    assert!(said.starts_with("created app.axol: 8 modules, "), "{said}");
    world.hide_source();

    // The source code is the only difference.
    assert_eq!(
        world.ok(&["run", "app.axol", "x", "-y"], "away"),
        format!("{expected}false\n")
    );
    assert_eq!(
        world.ok(&["run", "away/app.axol", "x", "-y"], "."),
        format!("{expected}false\n")
    );
}

#[cfg(unix)]
#[test]
fn git_libraries_go_with_it() {
    let world = World::new(
        "bundle-git",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"@vec\") as v;\nfunc main() { io:println(v:get()); }\n",
            ),
            ("remote/ana/vec/axol.toml", &manifest("vec", "")),
            (
                "remote/ana/vec/src/mod.fire",
                "import(\"fs\") as _fs;\nimport(\"package\") as _package;\nfunc get() { return _fs:read(_package:path(\"LICENSE\")); }\n",
            ),
            ("remote/ana/vec/LICENSE", "MIT"),
        ],
    );

    for args in [
        &["init", "--quiet", "--initial-branch=main"][..],
        &["add", "--all"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "--quiet",
            "-m",
            "x",
        ],
    ] {
        let output = world
            .command("git", args, "remote/ana/vec")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
    }

    let added = world.axol(
        &["add", "--git", "github:ana/vec", "--branch", "main"],
        "app",
    );
    assert!(added.status.success(), "{}", stderr(&added));
    assert_eq!(world.ok(&["run"], "app"), "MIT\n");

    let said = world.build();
    assert!(said.contains("    @vec/LICENSE (3 B)\n"), "{said}");
    assert!(!said.contains(".git"), "{said}");

    let bytes = fs::read(world.path("away/app.axol")).unwrap();
    assert!(!contains(&bytes, "github") && !contains(&bytes, "ana/vec"));

    // Not installed any more.
    fs::remove_dir_all(world.path("app/.axol")).unwrap();
    let error = world.err(&["build"], "app");
    assert!(
        error.contains("library 'vec' is not installed: run 'axol install'"),
        "{error}"
    );

    world.hide_source();
    assert_eq!(world.ok(RUN, "away"), "MIT\n");
}

#[test]
fn only_what_the_program_needs_is_there() {
    let world = World::new(
        "bundle-content",
        &[
            ("app/axol.toml", &manifest("app", LIB)),
            ("app/axol.lock", ""),
            (
                "app/src/main.fire",
                "// a comment-of-main\n/// a doc-comment\nfunc main() { /* a block-comment */ }\n",
            ),
            ("app/src/icon.png", "icon"),
            ("app/.env", "SECRET=env-secret"),
            ("app/.git/config", "git-secret"),
            ("app/data/.hidden/x", "hidden-secret"),
            ("app/data/old.axol", "old-secret"),
            ("app/data/tests/kept.txt", "kept"),
            ("app/tests/a.fire", "func test_a() {}"),
            ("app/tests/data.txt", "tests-secret"),
            ("app/vendor/axol.toml", &manifest("vendor", "")),
            ("app/vendor/data.txt", "vendor-secret"),
            ("app/README", "read me"),
            ("lib/axol.toml", &manifest("a-library", "")),
            ("lib/src/mod.fire", "// a comment-of-lib\n"),
            ("lib/LICENSE", "MIT"),
        ],
    );

    let said = world.build();
    let files: Vec<&str> = said.lines().skip(1).collect();

    assert_eq!(
        files,
        [
            "these files are in it too:",
            "    README (7 B)",
            "    data/tests/kept.txt (4 B)",
            "    src/icon.png (4 B)",
            "    @lib/LICENSE (3 B)",
        ]
    );

    let bytes = fs::read(world.path("away/app.axol")).unwrap();

    for text in ["comment", "secret", ".env", "../lib"] {
        assert!(!contains(&bytes, text), "{text}");
    }

    // Any part of the path of the project's folder.
    let folder = world.dir.file_name().unwrap().to_str().unwrap();
    assert!(!contains(&bytes, folder));

    // Nothing else is left in the project.
    let left: Vec<_> = fs::read_dir(world.path("app"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("axol-build") || name.ends_with(".axol"))
        .collect();
    assert_eq!(left, Vec::<String>::new());

    for _ in 0..3 {
        world.build();
        assert!(fs::read(world.path("away/app.axol")).unwrap() == bytes);
    }
}

#[cfg(unix)]
#[test]
fn links() {
    use std::os::unix::fs::symlink;

    let world = World::new(
        "bundle-links",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"fs\") as fs;\nimport(\"package\") as package;\nfunc value(path) { return import(path):value; }\nfunc main() {\n    for each path in [\"/in\", \"/in/deep\", \"/file/mod\"] { io:println(try value(path) else \"none\"); }\n    io:println(import(\"/in\"):bump(), import(\"/shared\"):bump(), fs:read(package:path(\"link.txt\")));\n}\n",
            ),
            (
                "app/src/shared/mod.fire",
                "const value = \"shared\";\nvar _n = 0;\nfunc bump() { _n++; return _n; }\n",
            ),
            ("app/src/shared/deep/mod.fire", "const value = \"deep\";\n"),
            ("app/a.txt", "a"),
            ("app/.env", "secret"),
            ("outside.txt", "outside"),
        ],
    );

    symlink("shared", world.path("app/src/in")).unwrap();
    symlink("a.txt", world.path("app/link.txt")).unwrap();

    // The same module by both names.
    let expected = "shared\ndeep\nnone\n1 2 a\n";
    assert_eq!(world.ok(&["run"], "app"), expected);

    let output = world.axol(&["build"], "app");
    assert!(output.status.success(), "{}", stderr(&output));
    assert_stderr_contains(&output, "warning: 'src/in' is a link to a folder");
    assert_eq!(world.ok(&["run", "../app/app.axol"], "away"), expected);

    for (target, expected) in [
        ("../outside.txt", "leads out of its project"),
        (".env", "which does not go in a .axol"),
        ("src/main.fire", "which does not go in a .axol"),
        ("nothing", "is broken"),
    ] {
        fs::remove_file(world.path("app/app.axol")).unwrap_or_default();
        fs::remove_file(world.path("app/link.txt")).unwrap();
        symlink(target, world.path("app/link.txt")).unwrap();

        let error = world.err(&["build"], "app");
        assert!(error.contains(expected), "{target}: {error}");
        assert!(!world.path("app/app.axol").exists());
    }
}

#[test]
fn imports_keep_their_rules_and_messages() {
    let world = World::new(
        "bundle-imports",
        &[
            ("app/axol.toml", &manifest("app", LIB)),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"os\") as os;\nimport(\"@lib\") as lib;\nfunc main() { io:println(\"here\"); lib:load(os:args()[0]); import(os:args()[0]); }\n",
            ),
            ("app/src/a/mod.fire", ""),
            ("app/src/a/private.fire", ""),
            ("app/src/both.fire", ""),
            ("app/src/both/mod.fire", ""),
            ("lib/axol.toml", &manifest("lib", "")),
            (
                "lib/src/mod.fire",
                "func load(path) { if path == \"/only_lib\" { import(path); } }\n",
            ),
            ("lib/src/only_lib.fire", ""),
            ("lib/src/main.fire", "func main() {}\n"),
        ],
    );

    world.build();
    world.hide_source();

    // These exist in the current folder, and must not be found.
    world.write("away/missing.fire", "");
    world.write("away/src/missing.fire", "");
    world.write("away/app.axol.d/src/missing.fire", "");

    for (path, expected) in [
        (
            "/a/private",
            "private.fire is private to its folder 'app.axol/src/a'",
        ),
        (
            "/both",
            "ambiguous: both both.fire and both/mod.fire exist in 'app.axol/src'",
        ),
        ("/main", "the entry file can't be imported"),
        (
            "/missing",
            "module not found: no missing.fire or missing/mod.fire in 'app.axol/src'",
        ),
        ("/only_lib", "module not found: no only_lib.fire"),
        (
            "/",
            "the project exports nothing: no mod.fire in 'app.axol/src'",
        ),
        (
            "@nope",
            "library 'nope' is not in the [dependencies] of 'app.axol/axol.toml'",
        ),
        ("@lib/x", "a library is imported whole"),
        ("./a", "'./' is not allowed"),
        ("nope", "module 'nope' not found"),
    ] {
        let error = world.err(&["run", "app.axol", path], "away");
        let expected = expected.replace('/', if cfg!(windows) { "" } else { "/" });
        let shown = error.replace(['\\', '/'], if cfg!(windows) { "" } else { "/" });

        assert!(shown.contains(&expected), "{path}: {error}");
    }

    for path in ["/a", "@lib", "io"] {
        assert_eq!(world.ok(&["run", "app.axol", path], "away"), "here\n");
    }
}

/// What works in the project must not start to fail later.
#[test]
fn an_import_that_would_not_work_stops_the_build() {
    let world = World::new(
        "bundle-hidden-import",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"/.hidden\") as hidden;\nfunc main() { hidden:x; }\n",
            ),
            ("app/src/.hidden/mod.fire", "const x = 1;\n"),
        ],
    );

    world.ok(&["run"], "app");

    let error = world.err(&["build"], "app");
    assert!(
        error.contains("import(\"/.hidden\") works here, but not in a .axol: module not found"),
        "{error}"
    );
    assert!(error.contains("--> src/main.fire:1:1"), "{error}");
}

// ======================
// Errors of the program
// ======================

#[test]
fn errors_say_where_they_are() {
    let world = World::new(
        "bundle-errors",
        &[
            (
                "app/axol.toml",
                &manifest(
                    "app",
                    "vec2 = { path = \"../lib\" }\nother = { path = \"../other\" }",
                ),
            ),
            (
                "app/src/main.fire",
                "import(\"os\") as os;\nimport(\"@vec2\") as vec2;\nimport(\"@other\") as other;\n\nfunc fail() {\n    return [1][5];\n}\n\nfunc main() {\n    const which = os:args()[0];\n    if which == \"app\" { fail(); }\n    if which == \"lib\" { vec2:Vec().fail(); }\n    other:fail();\n}\n",
            ),
            ("lib/axol.toml", &manifest("x", "")),
            (
                "lib/src/mod.fire",
                "type Vec {\n    func __new() { return Vec:{}; }\n    func fail(self) { return self.nope; }\n}\n",
            ),
            // Another library called vec2.
            (
                "other/axol.toml",
                &manifest("y", "vec2 = { path = \"deep\" }"),
            ),
            (
                "other/src/mod.fire",
                "import(\"@vec2\") as _vec2;\nfunc fail() { _vec2:fail(); }\n",
            ),
            ("other/deep/axol.toml", &manifest("z", "")),
            (
                "other/deep/src/mod.fire",
                "func fail() { throw(\"deep\"); }\n",
            ),
        ],
    );

    world.build();
    world.hide_source();

    // The same path, from the current folder.
    let decoy = "WRONG FILE\n".repeat(20);
    world.write("away/src/main.fire", &decoy);
    world.write("away/@vec2/src/mod.fire", &decoy);

    assert_eq!(
        world.err(&["run", "app.axol", "app"], "away"),
        "error: index out of bounds\n --> src/main.fire:6:12\n  = index 5, length 1\n  |\n  = stack trace:\n      in fail at src/main.fire:6:12\n      in main at src/main.fire:11:25\n"
    );

    let error = world.err(&["run", "app.axol", "lib"], "away");
    assert!(error.contains("--> @vec2/src/mod.fire:3:"), "{error}");
    assert!(
        error.contains("in Vec.fail at @vec2/src/mod.fire:3:"),
        "{error}"
    );
    assert!(error.contains("in main at src/main.fire:12:"), "{error}");
    assert!(!error.contains("WRONG"), "{error}");

    let error = world.err(&["run", "app.axol", "other"], "away");
    assert!(error.contains("error: deep"), "{error}");
    assert!(
        error.contains("in fail at @vec2-2/src/mod.fire:1:"),
        "{error}"
    );
    assert!(
        error.contains("in fail at @other/src/mod.fire:2:"),
        "{error}"
    );
}

// ======================
// The files of the program
// ======================

/// A project whose `main` runs `body`, with `file(path)`, and a library whose
/// `file()` is the path of one of its own.
fn files_world(name: &str, body: &str) -> World {
    let main = format!(
        "import(\"io\") as io;\nimport(\"fs\") as fs;\nimport(\"os\") as os;\nimport(\"process\") as process;\nimport(\"package\") as package;\nimport(\"@lib\") as lib;\nfunc main() {{\n{body}\n}}\n"
    );

    let world = World::new(
        name,
        &[
            ("app/axol.toml", &manifest("app", LIB)),
            ("app/src/main.fire", &main),
            ("app/data/a.txt", "of the app"),
            ("lib/axol.toml", &manifest("lib", "")),
            (
                "lib/src/mod.fire",
                "import(\"package\") as _package;\nfunc file() { return _package:path(\"data/a.txt\"); }\n",
            ),
            ("lib/data/a.txt", "of the lib"),
        ],
    );

    world.build();
    world.hide_source();
    world
}

#[test]
fn package_path_gives_real_files() {
    let world = files_world(
        "bundle-files",
        "    const path = package:path(\"data/a.txt\");
    os:set_current_dir(\"..\");
    io:println(fs:read(path), fs:read(lib:file()), package:path(\"data/a.txt\") == path);
    io:println(path);
    // Left open.
    const file = fs:open(path, \"read\");
    try package:path(\"../x\");",
    );

    let out = world.ok(RUN, "away");
    let lines: Vec<&str> = out.lines().collect();

    assert_eq!(lines[0], "of the app of the lib true");

    let path = Path::new(lines[1]);
    assert!(path.starts_with(world.path("temp")), "{out}");
    assert!(path.ends_with("data/a.txt"), "{out}");
    assert_eq!(world.extracted(), Vec::<String>::new());
}

#[test]
fn nothing_is_extracted_without_package_path() {
    let world = files_world(
        "bundle-no-files",
        "    try package:path(\"\");
    io:println(fs:list_dir(os:args()[0]).len());",
    );
    let temp = world.path("temp");

    assert_eq!(
        world.ok(&["run", "app.axol", temp.to_str().unwrap()], "away"),
        "0\n"
    );
}

#[test]
fn the_folder_goes_even_after_an_error() {
    let world = files_world(
        "bundle-files-error",
        "    package:path(\"x\");\n    [1][5];",
    );

    world.err(RUN, "away");
    assert_eq!(world.extracted(), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn an_executable_can_run() {
    use std::os::unix::fs::PermissionsExt;

    let world = World::new(
        "bundle-executable",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"process\") as process;\nimport(\"package\") as package;\nfunc main() {\n    const dir = package:path(\".\");\n    io:print(process:run(package:path(\"bin/hello\"), [\"you\"]).stdout);\n    io:print(process:run(\"ls\", [\"-ld\", dir .. \"/..\", dir .. \"/plain\"]).stdout);\n}\n",
            ),
            ("app/bin/hello", "#!/bin/sh\necho \"hello $1\"\n"),
            ("app/plain", ""),
        ],
    );

    fs::set_permissions(
        world.path("app/bin/hello"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    world.build();
    world.hide_source();

    let out = world.ok(RUN, "away");
    let lines: Vec<&str> = out.lines().collect();

    assert_eq!(lines[0], "hello you");
    // Only its user can enter the folder.
    assert!(lines[1].starts_with("drwx------"), "{out}");
    assert!(
        lines[2].starts_with("-rw-") && !lines[2][..10].contains('x'),
        "{out}"
    );
}

#[test]
fn abandoned_folders_are_deleted() {
    let world = files_world(
        "bundle-abandoned",
        "    package:path(\"x\");
    const what = os:args()[0];
    if what == \"exit\" { process:exit(7); }
    if what == \"wait\" {
        io:println(\"ready\");
        io:read_line();
        io:println(fs:read(package:path(\"data/a.txt\")));
    }",
    );
    let run = |what: &str| world.axol(&["run", "app.axol", what], "away");

    assert_eq!(run("exit").status.code(), Some(7));
    let abandoned = world.extracted();
    assert_eq!(abandoned.len(), 1);

    let mut waiting = world
        .command(axol_bin(), &["run", "app.axol", "wait"], "away")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(waiting.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), "ready");

    // The one that waits deleted the first, and has its own.
    let in_use = world.extracted();
    assert_eq!(in_use.len(), 1);
    assert_ne!(in_use, abandoned);

    // Not made by a run, or not a folder that can be locked.
    world.write("temp/axol-run-file", "");
    world.write("temp/axol-run-no-lock/x", "");
    world.write("temp/other/lock", "");

    #[cfg(unix)]
    {
        world.write("kept/lock", "");
        world.write("kept/x", "");
        std::os::unix::fs::symlink("../kept", world.path("temp/axol-run-link")).unwrap();
    }

    let before = world.extracted();

    assert_clean_success(&run("nothing"));
    assert_eq!(world.extracted(), before);

    assert_eq!(run("exit").status.code(), Some(7));
    assert_eq!(world.extracted().len(), before.len() + 1);
    assert_clean_success(&run("nothing"));
    assert_eq!(world.extracted(), before);

    #[cfg(unix)]
    assert!(world.path("kept/x").is_file() && world.path("kept/lock").is_file());

    waiting.stdin.take().unwrap().write_all(b"\n").unwrap();
    line.clear();
    out.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), "of the app");
    assert!(waiting.wait().unwrap().success());

    assert!(!world.extracted().contains(&in_use[0]));
}

/// The folder goes even if `ffi` still has one of its files open.
#[cfg(target_os = "linux")]
#[test]
fn a_native_library_can_be_opened() {
    let libm = [
        "/lib/x86_64-linux-gnu",
        "/lib/aarch64-linux-gnu",
        "/lib64",
        "/usr/lib",
    ]
    .iter()
    .map(|dir| Path::new(dir).join("libm.so.6"))
    .find(|path| path.is_file());

    let Some(libm) = libm else {
        eprintln!("no libm.so.6 to copy: nothing was tested");
        return;
    };

    let world = World::new(
        "bundle-ffi",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"ffi\") as ffi;\nimport(\"package\") as package;\nconst lib = ffi:open(package:path(\"native/libown.so\"));\nfunc main() { io:println(lib.bind(\"sqrt\", [\"f64\"], \"f64\")(16.0f64)); }\n",
            ),
        ],
    );

    fs::create_dir(world.path("app/native")).unwrap();
    fs::copy(libm, world.path("app/native/libown.so")).unwrap();
    world.build();
    world.hide_source();

    assert_eq!(world.ok(RUN, "away"), "4\n");
    assert_eq!(world.extracted(), Vec::<String>::new());
}

/// A library with a thread that never ends. The thread does not use the std:
/// what it keeps for each thread would not let the library be unloaded.
#[cfg(target_os = "linux")]
const BUSY_LIBRARY: &str = r#"
use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::{AtomicU64, Ordering};

static TURNS: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    fn pthread_create(
        thread: *mut usize,
        attributes: *const c_void,
        start: extern "C" fn(*mut c_void) -> *mut c_void,
        argument: *const c_void,
    ) -> i32;
}

extern "C" fn work(_: *mut c_void) -> *mut c_void {
    loop {
        TURNS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Returns once the thread is running.
#[unsafe(no_mangle)]
pub extern "C" fn start() -> i32 {
    let mut thread = 0;
    let problem = unsafe { pthread_create(&mut thread, null(), work, null()) };

    while problem == 0 && TURNS.load(Ordering::Relaxed) == 0 {
        std::thread::yield_now();
    }

    problem
}
"#;

/// Makes `app/native/libbusy.so`.
#[cfg(target_os = "linux")]
fn compile_busy_library(world: &World) {
    world.write("busy.rs", BUSY_LIBRARY);
    fs::create_dir(world.path("app/native")).unwrap();

    let compiled = world
        .command(
            "rustc",
            &[
                "--edition=2024",
                "--crate-type=cdylib",
                "-Copt-level=1",
                "-o",
                "app/native/libbusy.so",
                "busy.rs",
            ],
            ".",
        )
        .output()
        .expect("failed to run rustc");
    assert!(compiled.status.success(), "{}", stderr(&compiled));
}

/// The system ends the threads of a library with the process. Unloading it
/// before that would take the code from under them, and crash.
#[cfg(target_os = "linux")]
#[test]
fn a_library_with_a_running_thread_does_not_crash_the_end() {
    let world = World::new(
        "bundle-ffi-thread",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"io\") as io;
import(\"os\") as os;
import(\"ffi\") as ffi;
import(\"process\") as process;
import(\"package\") as package;
const lib = ffi:open(package:path(\"native/libbusy.so\"));
func main() {
    io:println(lib.bind(\"start\", [], \"i32\")());
    const what = os:args()[0];
    if what == \"error\" { [1][5]; }
    if what == \"exit\" { process:exit(7); }
}
",
            ),
        ],
    );

    compile_busy_library(&world);

    world.build();

    // A crash depends on when the thread runs: once could be luck.
    for _ in 0..5 {
        for (command, cwd) in [(&["run", "app.axol"], "away"), (&["run", "--"], "app")] {
            let run = |what: &str| world.axol(&[command[0], command[1], what], cwd);

            // It leaves the folder, which the next one deletes.
            let output = run("exit");
            assert_eq!(output.status.code(), Some(7), "{cwd}: {output:?}");

            let output = run("nothing");
            assert_eq!(output.status.code(), Some(0), "{cwd}: {output:?}");
            assert_eq!(stdout(&output), "0\n");
            assert_eq!(stderr(&output), "");
            assert_eq!(world.extracted(), Vec::<String>::new());

            let output = run("error");
            assert_eq!(output.status.code(), Some(1), "{cwd}: {output:?}");
            assert_eq!(stdout(&output), "0\n");
            assert!(
                stderr(&output).contains("error: index out of bounds"),
                "{output:?}"
            );
            assert_eq!(world.extracted(), Vec::<String>::new());
        }
    }
}

/// The same for `axol test`, with tests that pass and that fail.
#[cfg(target_os = "linux")]
#[test]
fn a_library_with_a_running_thread_does_not_crash_the_tests() {
    let world = World::new(
        "bundle-ffi-thread-test",
        &[
            ("app/axol.toml", &manifest("app", "")),
            ("app/src/main.fire", "func main() {}\n"),
            (
                "app/tests/a.fire",
                "import(\"ffi\") as ffi;
import(\"package\") as package;
func start(name) {
    ffi:open(package:path(\"native/\" .. name)).bind(\"start\", [], \"i32\")();
}
func test_good() {
    start(\"libbusy.so\");
    start(\"1.so\");
    start(\"2.so\");
    start(\"3.so\");
}
func test_bad() {
    start(\"libbusy.so\");
    [1][5];
}
",
            ),
        ],
    );

    compile_busy_library(&world);

    // Unloading several takes longer, so a crash has more time to happen.
    for name in ["1.so", "2.so", "3.so"] {
        fs::copy(
            world.path("app/native/libbusy.so"),
            world.path("app/native").join(name),
        )
        .unwrap();
    }

    for _ in 0..10 {
        let output = world.axol(&["test", "test_good"], "app");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(stdout(&output).contains("1 passed, 0 failed"), "{output:?}");

        let output = world.axol(&["test"], "app");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(stdout(&output).contains("1 passed, 1 failed"), "{output:?}");
    }
}

/// Windows does not delete a DLL in use, and unloading it could crash: the
/// folder waits for the next run that extracts something.
#[cfg(windows)]
#[test]
fn an_open_dll_leaves_the_folder_for_the_next_run() {
    let world = World::new(
        "bundle-ffi-dll",
        &[
            ("app/axol.toml", &manifest("app", "")),
            (
                "app/src/main.fire",
                "import(\"os\") as os;
import(\"ffi\") as ffi;
import(\"package\") as package;
const lib = ffi:open(package:path(\"native/own.dll\"));
func main() {
    if os:args()[0] == \"close\" { lib.close(); }
}
",
            ),
        ],
    );

    let system = std::env::var("SystemRoot").expect("no SystemRoot");

    fs::create_dir(world.path("app/native")).unwrap();
    fs::copy(
        Path::new(&system).join("System32").join("version.dll"),
        world.path("app/native/own.dll"),
    )
    .unwrap();
    world.build();

    assert_eq!(world.ok(&["run", "app.axol", "leave"], "away"), "");
    let first = world.extracted();
    assert_eq!(first.len(), 1);

    // Deletes the one of the first, and leaves its own.
    assert_eq!(world.ok(&["run", "app.axol", "leave"], "away"), "");
    let second = world.extracted();
    assert_eq!(second.len(), 1);
    assert_ne!(first, second);

    assert_eq!(world.ok(&["run", "app.axol", "close"], "away"), "");
    assert_eq!(world.extracted(), Vec::<String>::new());
}

// ======================
// Files that can't run, and projects that can't be built
// ======================

#[test]
fn damaged_files_are_errors() {
    let world = files_world(
        "bundle-damaged",
        "    io:println(\"ran\");\n    io:println(fs:read(lib:file()));",
    );

    let good = fs::read(world.path("away/app.axol")).unwrap();
    let run = |bytes: &[u8]| {
        fs::write(world.path("away/bad.axol"), bytes).unwrap();
        world.err(&["run", "bad.axol"], "away")
    };
    let changed = |at: usize| {
        let mut bytes = good.clone();
        bytes[at] ^= 0x10;
        bytes
    };

    for size in [8, 11, 20, 43, 50, INDEX_AT, 100, good.len() - 1] {
        let error = run(&good[..size]);
        assert!(error.contains("'bad.axol' is damaged ("), "{size}: {error}");
    }

    for at in [SIZE_AT, SIZE_AT + 7, CRC_AT, INDEX_AT, INDEX_AT + 200] {
        let error = run(&changed(at));
        assert!(error.contains("'bad.axol' is damaged ("), "{at}: {error}");
    }

    let mut longer = good.clone();
    longer.push(0);
    assert!(run(&longer).contains("'bad.axol' is damaged ("));

    // The last file is the one of the library, only read when it is needed.
    fs::write(world.path("away/bad.axol"), changed(good.len() - 1)).unwrap();
    let output = world.axol(&["run", "bad.axol"], "away");
    assert_failure(&output);
    assert_eq!(stdout(&output), "ran\n");
    assert_stderr_contains(&output, "'bad.axol' is damaged ('data/a.txt' changed)");
    assert_eq!(world.extracted(), Vec::<String>::new());

    for bytes in [&b""[..], b"func main() {}\n", &good[1..], &good[..7]] {
        let error = run(bytes);
        assert!(
            error.contains("'bad.axol' is not an Axol program"),
            "{error}"
        );
    }

    let error = world.err(&["run", "nothing.axol"], "away");
    assert!(error.contains("failed to open 'nothing.axol'"), "{error}");

    fs::create_dir(world.path("away/folder.axol")).unwrap();
    world.err(&["run", "folder.axol"], "away");
}

/// The rest of the file may be anything: it is another format.
#[test]
fn another_format_says_who_made_it() {
    let world = files_world("bundle-format", "");
    let mut bytes = fs::read(world.path("away/app.axol")).unwrap();

    bytes.truncate(SIZE_AT);
    bytes[FORMAT_AT..VERSION_AT].copy_from_slice(&(FORMAT + 1).to_le_bytes());
    bytes[VERSION_AT..SIZE_AT].fill(0);
    bytes[VERSION_AT..VERSION_AT + 6].copy_from_slice(b"9.8.\x1b7");
    fs::write(world.path("away/new.axol"), bytes).unwrap();

    assert_eq!(
        world.err(&["run", "new.axol"], "away"),
        format!(
            "error: 'new.axol' was made by Axol 9.8.7, and this is Axol {}, which can't run it: build it again with this version\n",
            env!("CARGO_PKG_VERSION")
        )
    );
}

/// Someone made it on purpose, with the right CRC32.
#[test]
fn a_path_can_not_leave_the_folder() {
    let world = files_world("bundle-evil", "    package:path(\"x\");");
    let mut bytes = fs::read(world.path("away/app.axol")).unwrap();

    let at = bytes
        .windows(10)
        .position(|window| window == b"data/a.txt")
        .unwrap();
    bytes[at..at + 10].copy_from_slice(b"../../evil");

    let size = u64::from_le_bytes(bytes[SIZE_AT..CRC_AT].try_into().unwrap()) as usize;
    let crc = AxolCrc32::of(&bytes[INDEX_AT..INDEX_AT + size]);
    bytes[CRC_AT..INDEX_AT].copy_from_slice(&crc.to_le_bytes());
    fs::write(world.path("away/app.axol"), bytes).unwrap();

    let error = world.err(RUN, "away");
    assert!(
        error.contains("'../../evil' is not a valid path"),
        "{error}"
    );
}

#[test]
fn check_has_nothing_to_check() {
    let world = files_world("bundle-check", "");
    let error = world.err(&["check", "app.axol"], "away");

    assert!(
        error.contains("'app.axol' has no source code to check"),
        "{error}"
    );
}

#[test]
fn projects_that_can_not_be_built() {
    let world = World::new(
        "bundle-refused",
        &[
            ("app/axol.toml", &manifest("app", LIB)),
            ("app/src/mod.fire", ""),
            ("lib/axol.toml", &manifest("lib", "")),
            ("lib/src/mod.fire", ""),
            ("lib/src/unused.fire", ""),
        ],
    );
    let refused = |expected: &str| {
        let error = world.err(&["build"], "app");
        assert!(error.contains(expected), "{expected}\n{error}");

        for entry in fs::read_dir(world.path("app")).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(
                !name.contains("axol-build") && !name.ends_with(".axol"),
                "{name}"
            );
        }
    };

    refused("this project is a library: only a program can be built (missing src/main.fire)");

    // The errors of `axol check`, with its warnings.
    world.write(
        "app/src/main.fire",
        "import(\"io\") as io;\nfunc main() { nope; }\n",
    );
    refused("src/main.fire:2:15");
    world.write(
        "app/src/main.fire",
        "import(\"io\") as io;\nfunc main() {}\n",
    );
    world.write("app/tests/a.fire", "func test_a( {}\n");
    refused("tests/a.fire:1:");
    fs::remove_dir_all(world.path("app/tests")).unwrap();

    let output = world.axol(&["build"], "app");
    assert!(output.status.success());
    assert_stderr_contains(&output, "warning: ");
    fs::remove_file(world.path("app/app.axol")).unwrap();

    // `axol check` does not see the code of the libraries.
    world.write("lib/src/unused.fire", "func f( {}\n");
    refused("unused.fire:1:");
    world.write("lib/src/unused.fire", "import(\"/nope\") as _nope;\n");
    refused("module not found: no nope.fire");
    fs::remove_file(world.path("lib/src/unused.fire")).unwrap();

    fs::remove_file(world.path("lib/src/mod.fire")).unwrap();
    refused("library 'lib' exports nothing");
    fs::remove_dir_all(world.path("lib")).unwrap();
    refused("library 'lib' not found");

    world.write("app/axol.toml", &manifest("a/b", ""));
    refused("the name in axol.toml, \"a/b\", can't name a file in every system");
}
