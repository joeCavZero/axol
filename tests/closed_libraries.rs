//! Libraries that are a `.axol`: how they are built, and who uses them.
//!
//! The ones of tests/fixtures/closed have something of everything: `rich` uses
//! `util`, and both have files of their own.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use axol::bundle::FORMAT;
use axol::lsp::json::Json;
use common::editor::{Editor, error_code, uri_of};
use common::world::*;
use common::*;

const RUN: &[&str] = &["run", "app.axol"];
const RICH: &str = "rich = { path = \"libs/rich.axol\" }";

const MAIN: &str = r#"import("io") as io;
import("@rich") as rich;

func main() {
    const counter = rich:Counter:{};
    counter.next();
    io:println(counter.next(), rich:util_text(), rich:own_file());

    const p = rich:Point(1, 2) + rich:origin;
    io:println(p.move(1, 1), p.get_id(), rich:area(rich:shapes:Square(3)));

    rich:change();
    io:println(rich:renamed(4), rich:lambda(1, 2), 1 rich:plus 2, rich:geo:extra);
    io:println(rich:changing, rich:maybe, rich:computed, rich:shown_private);
}
"#;

const OUTPUT: &str =
    "2 util data rich data\n(2, 3) 0 9\n5 1 3 1\ntext (1, 2) 3703701 private_value\n";

const TESTS: &str = r#"import("@rich") as rich;

func test_files() { if rich:own_file() != "rich data" { throw("not the file"); } }
func test_fail() { rich:fail(); }
"#;

/// The folders `rich` and `util`, and the project `app`, which finds `rich` in
/// its `libs/`.
fn world(name: &str) -> World {
    let world = World::new(
        name,
        &[
            ("app/axol.toml", &manifest("app", RICH)),
            ("app/src/main.fire", MAIN),
            ("app/tests/a.fire", TESTS),
        ],
    );

    copy(
        &manifest_dir().join("tests/fixtures/closed"),
        world.dir.as_path(),
    );

    world
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();

    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());

        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// `world`, with `rich` as a `.axol` and no other trace of it.
fn closed(name: &str) -> World {
    let world = world(name);

    world.ok(&["build", "--lib", "--out", "../app/libs"], "rich");
    remove(&world, &["rich", "util"]);
    world
}

fn remove(world: &World, folders: &[&str]) {
    for folder in folders {
        fs::remove_dir_all(world.path(folder)).unwrap();
    }
}

fn names_in(folder: &Path) -> BTreeSet<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

// ======================
// Using one
// ======================

#[test]
fn it_is_the_same_as_the_folder() {
    let world = world("closed-same");
    let open = manifest("app", "rich = { path = \"../rich\" }");

    world.write("app/axol.toml", &open);
    let all = |world: &World| {
        let test = world.axol(&["test"], "app");

        // On Windows, what is outside the project is shown with `\`.
        let slashed = |text: &str| text.replace('\\', "/");
        let dir = slashed(&world.dir.to_string_lossy());

        let shown = slashed(&stdout(&test))
            .replace("../rich/", "libs/rich.axol/")
            .replace(&format!("{dir}/rich/"), "libs/rich.axol/")
            .replace(&format!("{dir}/util/"), "libs/rich.axol/@util/");

        // Only the line of code of the first one is not in the other.
        let shown: Vec<String> = shown
            .lines()
            .filter(|line| !line.contains(" | ") && !line.trim().starts_with('|'))
            .map(|line| line.trim().to_string())
            .collect();

        (
            world.ok(&["run"], "app"),
            world.ok(&["check"], "app"),
            test.status.code(),
            shown,
        )
    };

    let from_folder = all(&world);
    assert_eq!(from_folder.0, OUTPUT);

    world.ok(&["build", "--lib", "--out", "../app/libs"], "rich");
    remove(&world, &["rich", "util"]);
    world.write("app/axol.toml", &manifest("app", RICH));

    assert_eq!(all(&world), from_folder);
    assert_eq!(world.extracted(), Vec::<String>::new());

    assert_eq!(
        world.ok(&["libs"], "app"),
        "app 0.1.0\n└── rich path libs/rich.axol (1.2.0)\n    └── util (0.3.0)\n"
    );

    for command in ["install", "update"] {
        world.ok(&[command], "app");
    }

    // The program has all of it.
    world.build();
    remove(&world, &["app"]);
    assert_eq!(world.ok(RUN, "away"), OUTPUT);
    assert_eq!(world.extracted(), Vec::<String>::new());
}

#[test]
fn errors_say_where_they_are_in_both() {
    let world = closed("closed-errors");

    world.write(
        "app/src/main.fire",
        "import(\"@rich\") as rich;\n\nfunc main() {\n    rich:fail();\n}\n",
    );

    let error = world.err(&["run"], "app");

    assert_eq!(
        error,
        "error: util: no\n  --> libs/rich.axol/@util/src/mod.fire:12:18\n   |\n   = stack trace:\n       in fail at libs/rich.axol/@util/src/mod.fire:12:18\n       in fail at libs/rich.axol/src/mod.fire:83:22\n       in main at src/main.fire:4:5\n"
    );

    // And the line, when it is the one of the project.
    world.write(
        "app/src/main.fire",
        "import(\"@rich\") as rich;\n\nfunc main() {\n    rich:nothing();\n}\n",
    );
    let error = world.err(&["run"], "app");
    assert!(error.contains("4 |     rich:nothing();"), "{error}");
}

#[test]
fn what_was_extracted_goes_away_after_an_error_too() {
    let world = closed("closed-temp");
    let failing = MAIN.replace("rich:change();", "rich:own_file(); rich:fail();");

    world.write("app/src/main.fire", &failing);
    world.err(&["run"], "app");
    assert_eq!(world.extracted(), Vec::<String>::new());

    let output = world.axol(&["test"], "app");
    assert!(stdout(&output).contains("1 passed, 1 failed"));
    assert_eq!(world.extracted(), Vec::<String>::new());

    // Even with the file still open.
    world.write(
        "app/src/main.fire",
        "import(\"@own\") as own;\nimport(\"io\") as io;\nfunc main() { const f = own:open(); io:println(f.read_all()); }\n",
    );
    world.write(
        "app/axol.toml",
        &manifest("app", "own = { path = \"own.axol\" }"),
    );
    world.write("own/axol.toml", &manifest("own", ""));
    world.write("own/a.txt", "own");
    world.write(
        "own/src/mod.fire",
        "import(\"fs\") as _fs;\nimport(\"package\") as _package;\nfunc open() { return _fs:open(_package:path(\"a.txt\"), \"read\"); }\n",
    );
    remove(&world, &["app/tests"]);
    world.ok(&["build", "--out", "../app"], "own");

    let output = world.ok(&["run"], "app");
    assert!(output.starts_with("own"), "{output}");
    assert_eq!(world.extracted(), Vec::<String>::new());
}

/// Each one has its files, its globals and its `util`.
#[test]
fn two_libraries_and_one_inside_another() {
    let world = World::new("closed-two", &[]);

    for (name, dependencies, extra) in [
        ("util", "", ""),
        ("a", "util = { path = \"../util\" }", ""),
        // It uses `a` as a `.axol`, twice, and `util` as a folder.
        (
            "b",
            "a = { path = \"a.axol\" }\nagain = { path = \"./a.axol\" }\nutil = { path = \"../util\" }",
            "import(\"@a\") as a;\nimport(\"@again\") as again;\n",
        ),
    ] {
        let util = if name == "util" {
            ""
        } else {
            "import(\"@util\") as util;\n"
        };

        world.write(&format!("{name}/axol.toml"), &manifest(name, dependencies));
        world.write(&format!("{name}/name.txt"), name);
        world.write(
            &format!("{name}/src/mod.fire"),
            &format!(
                "import(\"fs\") as _fs;\nimport(\"package\") as _package;\n{util}{extra}\nvar _count = 0;\nfunc count() {{ _count += 1; return _count; }}\nfunc name() {{ return _fs:read(_package:path(\"name.txt\")); }}\n"
            ),
        );
    }

    world.ok(&["build", "--out", "../b"], "a");
    world.ok(&["build", "--out", "../app/libs"], "b");
    world.ok(&["build", "--out", "../app/libs"], "a");
    remove(&world, &["a", "b", "util"]);

    world.write(
        "app/axol.toml",
        &manifest(
            "app",
            "a = { path = \"libs/a.axol\" }\nb = { path = \"libs/b.axol\" }",
        ),
    );
    world.write(
        "app/src/main.fire",
        r#"import("io") as io;
import("@a") as a;
import("@b") as b;

func main() {
    io:println(a:name(), b:name(), b:a:name(), b:a:util:name(), b:util:name());

    // The two ways to the same `.axol` are one, and the others are not.
    b:a:count();
    io:println(b:again:count(), a:count());
    b:a:util:count();
    io:println(b:util:count(), a:util:count());
}
"#,
    );

    let output = "a b a util util\n2 1\n1 1\n";
    assert_eq!(world.ok(&["run"], "app"), output);
    assert_eq!(world.extracted(), Vec::<String>::new());

    assert_eq!(
        world.ok(&["libs"], "app"),
        "app 0.1.0\n├── a path libs/a.axol (0.1.0)\n│   └── util (0.1.0)\n└── b path libs/b.axol (0.1.0)\n    ├── a (0.1.0)\n    │   └── util (0.1.0)\n    ├── again (0.1.0)\n    │   └── util (0.1.0)\n    └── util (0.1.0)\n"
    );

    world.build();
    remove(&world, &["app"]);
    assert_eq!(world.ok(RUN, "away"), output);
}

/// The folder of a library inside another has a name that nothing there has.
#[test]
fn a_folder_that_looks_like_a_library() {
    let world = World::new(
        "closed-label",
        &[
            (
                "a/axol.toml",
                "name = \"a\"\nversion = \"1\"\nentry = \"main.fire\"\n[dependencies]\nutil = { path = \"../util\" }\n",
            ),
            (
                "a/mod.fire",
                "import(\"@util\") as util;\nfunc find(path) { return try import(path) else nil; }\nfunc mine() { return import(\"/@util\"):who; }\n",
            ),
            ("a/@util/mod.fire", "const who = \"folder\";\n"),
            ("a/@util/x.txt", "x"),
            (
                "util/axol.toml",
                "name = \"util\"\nversion = \"1\"\nentry = \"main.fire\"\n",
            ),
            ("util/mod.fire", "const who = \"library\";\n"),
            (
                "app/axol.toml",
                &manifest("app", "a = { path = \"a.axol\" }"),
            ),
            (
                "app/src/main.fire",
                "import(\"io\") as io;\nimport(\"@a\") as a;\nfunc main() { io:println(a:util:who, a:mine(), a:find(\"/@util-2\")); }\n",
            ),
        ],
    );

    let built = world.ok(&["build", "--out", "../app"], "a");
    assert!(built.contains("    @util/x.txt (1 B)"), "{built}");
    remove(&world, &["a", "util"]);

    assert_eq!(world.ok(&["run"], "app"), "library folder nil\n");
}

#[test]
fn add_and_remove() {
    let world = closed("closed-add");

    world.write("app/axol.toml", "name = \"app\"\nversion = \"0.1.0\"\n");

    // From another folder: what is written starts at the `axol.toml`.
    let added = world.ok(&["add", "--path", "../libs/rich.axol"], "app/src");
    assert!(
        added.contains("Added rich = { path = \"libs/rich.axol\" }"),
        "{added}"
    );
    assert_eq!(world.ok(&["run"], "app"), OUTPUT);

    let error = world.err(&["add", "--path", "libs/rich.axol"], "app");
    assert!(error.contains("'rich' is already in"), "{error}");

    world.ok(&["add", "--path", "libs/rich.axol", "--as", "other"], "app");
    world.ok(&["remove", "rich"], "app");

    let text = fs::read_to_string(world.path("app/axol.toml")).unwrap();
    assert!(text.contains("other = { path = \"libs/rich.axol\" }"));
    assert!(!text.contains("rich = "), "{text}");
    assert!(world.path("app/libs/rich.axol").is_file());

    let error = world.err(&["add", "--path", "libs/nothing.axol"], "app");
    assert!(
        error.contains("failed to open 'libs/nothing.axol'"),
        "{error}"
    );
}

#[test]
fn a_folder_called_like_a_file_is_a_folder() {
    let world = world("closed-folder");

    fs::create_dir(world.path("app/libs")).unwrap();
    fs::rename(world.path("rich"), world.path("app/libs/rich.axol")).unwrap();
    fs::rename(world.path("util"), world.path("app/libs/util")).unwrap();

    assert_eq!(world.ok(&["run"], "app"), OUTPUT);
}

#[test]
fn files_that_are_not_a_library() {
    let world = closed("closed-bad");
    let good = fs::read(world.path("app/libs/rich.axol")).unwrap();

    let refused = |expected: &str| {
        for command in [
            &["run"][..],
            &["check"],
            &["install"],
            &["libs"],
            &["build"],
        ] {
            // `libs` shows what is missing, as it does with folders.
            if expected.contains("not found") && command == ["libs"] {
                let shown = world.ok(command, "app");
                assert!(shown.contains("(not found)"), "{shown}");
                continue;
            }

            let error = world.err(command, "app");
            assert!(error.contains("library 'rich'"), "{command:?}: {error}");
            assert!(error.contains(expected), "{command:?}: {error}");
        }
    };

    let write = |bytes: &[u8]| fs::write(world.path("app/libs/rich.axol"), bytes).unwrap();

    write(&good[..good.len() / 2]);
    refused("rich.axol' is damaged (");

    let mut changed = good.clone();
    changed[200] ^= 0x10;
    write(&changed);
    refused("is damaged (its index changed)");

    write(b"func main() {}\n");
    refused("is not an Axol library");

    let mut other = good.clone();
    other[8..12].copy_from_slice(&(FORMAT + 1).to_le_bytes());
    write(&other);
    refused("can't use it: ask its author for a new file, or build it again");

    world.write("prog/axol.toml", &manifest("rich", ""));
    world.write("prog/src/main.fire", "func main() {}\n");
    world.ok(&["build", "--out", "../app/libs"], "prog");
    refused("is a program, not a library: build the library with 'axol build --lib'");

    let error = world.err(&["add", "--path", "libs/rich.axol", "--as", "x"], "app");
    assert!(error.contains("is a program, not a library"), "{error}");

    fs::remove_file(world.path("app/libs/rich.axol")).unwrap();
    refused("library 'rich' not found: failed to open");

    // And a library does not run.
    write(&good);
    let error = world.err(&["run", "libs/rich.axol"], "app");
    assert!(
        error.contains("'libs/rich.axol' is a library, which does not run: add it to a project with 'axol add --path libs/rich.axol'"),
        "{error}"
    );
}

// ======================
// Building one
// ======================

#[test]
fn a_library_with_an_entry() {
    let world = world("closed-entry");

    world.ok(&["build"], "rich");
    let program = fs::read(world.path("rich/rich.axol")).unwrap();
    let output = world.ok(&["run", "../rich/rich.axol"], "away");
    assert_eq!(output, "rich main 3\n");

    world.ok(&["build", "--lib"], "rich");
    let library = fs::read(world.path("rich/rich.axol")).unwrap();

    assert!(contains(&program, "only_in_main"));
    assert!(!contains(&library, "only_in_main"));

    // The outlines are only for who writes code with it.
    for text in ["/// How many.", "//! A rich library.", "func add", "{}"] {
        assert!(!contains(&program, text), "{text}");
    }

    for text in ["/// How many.", "//! A rich library.", "{}"] {
        assert!(contains(&library, text), "{text}");
    }

    // Without an entry, it is a library without being asked.
    fs::remove_file(world.path("rich/src/main.fire")).unwrap();
    world.ok(&["build"], "rich");
    let error = world.err(&["run", "rich.axol"], "rich");
    assert!(error.contains("is a library"), "{error}");

    // Nor do they go in a program that uses the library.
    world.ok(&["build", "--out", "../app/libs"], "rich");
    world.build();
    let program = fs::read(world.path("away/app.axol")).unwrap();
    assert!(!contains(&program, "/// How many."));

    fs::remove_file(world.path("rich/src/mod.fire")).unwrap();
    for command in [&["build"][..], &["build", "--lib"]] {
        world.err(command, "rich");
    }
}

#[test]
fn lib_needs_a_module() {
    let world = World::new(
        "closed-no-module",
        &[
            ("app/axol.toml", &manifest("app", "")),
            ("app/src/main.fire", "func main() {}\n"),
        ],
    );

    let error = world.err(&["build", "--lib"], "app");
    assert!(
        error.contains("it exports nothing, with no mod.fire in '"),
        "{error}"
    );
}

/// The code of a function stays as numbers, but its texts are readable, as in any
/// program. The outline must not have them.
#[test]
fn what_an_outline_has() {
    let world = world("closed-outline");
    world.ok(&["build", "--lib"], "rich");

    let bytes = fs::read(world.path("rich/rich.axol")).unwrap();
    let start = bytes
        .windows(12)
        .position(|window| window == b"//! A rich l")
        .unwrap();
    let size = u32::from_le_bytes(bytes[start - 4..start].try_into().unwrap()) as usize;
    let outline = std::str::from_utf8(&bytes[start..start + size]).unwrap();

    for text in [
        "ordinary_comment",
        "block_comment",
        "inside_header",
        "1234567",
        "secret_item",
        "longer than",
        "body_text",
        "\"text\"",
        "\"no\"",
        "r.txt",
        "_hidden",
        "_renamed",
        "_private_const",
        "_private_var",
        "private_value",
        "_Unused",
        "unused_field",
        "return",
    ] {
        assert!(!outline.contains(text), "{text}\n{outline}");
    }

    for text in ["ordinary_comment", "block_comment", "inside_header"] {
        assert!(!contains(&bytes, text), "{text}");
    }

    for text in [
        "//! A rich library.\n//!\n//! With two paragraphs.\n",
        "import(\"@util\") as _util;\n",
        "_util:text as util_text;\n",
        "shapes:area as const area;\n",
        "/// How many.\nconst size: int = 3;\n",
        "const computed: int;\n",
        "const origin: Point;\n",
        "const names: vec[string];\n",
        "var changing: int|string = 1;\n",
        "var maybe: Point|nil = nil;\n",
        "var unknown_one;\n",
        "const shown_private: string;\n",
        "/// Documented private.\nfunc renamed(a: int, b...) -> int {}\n",
        "type _Base {\n",
        "/// A point.\ntype Point: _Base {\n    /// Across.\n    var x: int = 0;\n",
        "    ) -> Point {}\n",
        "func result() -> _Result {}\n",
        "    /// Pi, more or less.\n    const pi: f32 = 3.14;\n",
        "    var extra;\n",
        "const lambda = func(a, b) {};\n",
        "oper plus(a, b) {}\n",
        "func points() -> vec[Point] {}\n",
        "func fail() {}\n",
        "func handle() -> _fs:File {}\n",
    ] {
        assert!(outline.contains(text), "{text}\n{outline}");
    }
}

#[test]
fn the_same_library_gives_the_same_bytes() {
    let world = world("closed-bytes");

    for out in ["../one", "../two"] {
        world.ok(&["build", "--lib", "--out", out], "rich");
    }

    let read = |path: &str| fs::read(world.path(path)).unwrap();
    assert!(read("one/rich.axol") == read("two/rich.axol"));
}

/// Every library that there is here can be described.
#[test]
fn the_examples_can_be_built() {
    let world = World::new("closed-examples", &[]);

    copy(&examples_dir().join("libraries"), &world.dir);
    world.ok(&["build", "--out", "../game/libs"], "vec2");
    remove(&world, &["vec2"]);
    world.write(
        "game/axol.toml",
        &manifest("game", "vec2 = { path = \"libs/vec2.axol\" }"),
    );

    assert_eq!(
        world.ok(&["run"], "game"),
        "position: (4, 6)\nspeed squared: 25\n"
    );
}

// ======================
// Where it goes
// ======================

#[test]
fn out_chooses_the_folder() {
    let world = World::new(
        "closed-out",
        &[
            ("app/axol.toml", &manifest("app", "")),
            ("app/src/main.fire", "func main() {}\n"),
            ("app/here/x.txt", ""),
        ],
    );

    let build = |args: &[&str], cwd: &str, shown: &str, path: &str| {
        let built = world.ok(&[&["build"], args].concat(), cwd);

        assert!(
            built.starts_with(&format!("created {shown}: ")),
            "{shown}: {built}"
        );
        fs::remove_file(world.path(path)).unwrap();
    };

    build(&[], "app", "app.axol", "app/app.axol");
    build(&[], "app/src", "../app.axol", "app/app.axol");
    build(
        &["--out", "here"],
        "app",
        "here/app.axol",
        "app/here/app.axol",
    );

    // From the current folder, and made with the ones above it.
    build(
        &["--out", "new/deep"],
        "app/src",
        "new/deep/app.axol",
        "app/src/new/deep/app.axol",
    );

    let with_out = |out: &str| {
        world.write(
            "app/axol.toml",
            &format!("name = \"app\"\nversion = \"0.1.0\"\nout = \"{out}\"\n"),
        );
    };

    // From the `axol.toml`, wherever it is run.
    with_out("dist/a");
    build(&[], "app/src", "../dist/a/app.axol", "app/dist/a/app.axol");
    build(
        &["--out", "."],
        "app/here",
        "./app.axol",
        "app/here/app.axol",
    );

    for out in ["..", "../x", "a/../../x", "/tmp", ""] {
        with_out(out);
        let error = world.err(&["build"], "app");
        assert!(error.contains("axol.toml': out must "), "{out}: {error}");
    }

    with_out("dist.axol");
    let error = world.err(&["build"], "app");
    assert!(error.contains("'out' takes a folder"), "{error}");
}

/// A link inside the project may lead anywhere.
#[cfg(unix)]
#[test]
fn out_can_not_leave_by_a_link() {
    let world = World::new(
        "closed-out-link",
        &[
            (
                "app/axol.toml",
                "name = \"app\"\nversion = \"0.1.0\"\nout = \"link/x\"\n",
            ),
            ("app/src/main.fire", "func main() {}\n"),
        ],
    );

    std::os::unix::fs::symlink(world.path("away"), world.path("app/link")).unwrap();

    let error = world.err(&["build"], "app");
    assert!(error.contains("out must be a folder inside"), "{error}");
}

#[test]
fn out_is_not_the_name_of_a_file() {
    let world = World::new(
        "closed-out-file",
        &[
            ("app/axol.toml", &manifest("app", "")),
            ("app/src/main.fire", "func main() {}\n"),
            ("app/file", "mine"),
        ],
    );

    for (out, expected) in [
        ("file", "'file' is a file"),
        ("game.axol", "'game.axol' is the name of a file"),
        ("a/game.axol/", "'a/game.axol/' is the name of a file"),
        ("", "'--out' must not be empty"),
        ("file/x", "failed to create the folder"),
    ] {
        let error = world.err(&["build", "--out", out], "app");
        assert!(error.contains(expected), "{out}: {error}");
    }

    assert_eq!(fs::read_to_string(world.path("app/file")).unwrap(), "mine");
}

/// A library used as a dependency does not go anywhere.
#[test]
fn out_means_nothing_in_a_dependency() {
    let world = world("closed-out-ignored");
    let text = fs::read_to_string(world.path("rich/axol.toml")).unwrap();

    world.write("rich/axol.toml", &format!("out = \"../nowhere\"\n{text}"));
    world.write(
        "app/axol.toml",
        &manifest("app", "rich = { path = \"../rich\" }"),
    );

    assert_eq!(world.ok(&["run"], "app"), OUTPUT);
}

#[test]
fn a_build_that_fails_leaves_nothing() {
    let world = World::new(
        "closed-nothing",
        &[
            ("app/axol.toml", &manifest("app", "")),
            ("app/src/main.fire", "func main() { nope; }\n"),
        ],
    );

    world.err(&["build", "--out", "new/deep"], "app");
    assert!(!world.path("app/new").exists());

    // Only seen after the file was written: hidden folders do not go there.
    world.write("app/src/.hidden/mod.fire", "");
    world.write(
        "app/src/main.fire",
        "import(\"/.hidden\") as _hidden;\nfunc main() {}\n",
    );
    let output = world.axol(&["build", "--out", "new/deep"], "app");
    assert_failure(&output);
    assert_stderr_contains(&output, "but not in a .axol");
    assert!(!world.path("app/new").exists());

    // The folder that was there stays, with what it had.
    world.write("app/old/mine.txt", "");
    assert_failure(&world.axol(&["build", "--out", "old"], "app"));
    assert_eq!(
        names_in(&world.path("app/old")),
        BTreeSet::from(["mine.txt".to_string()])
    );
}

// ======================
// The editor
// ======================

/// What the editor shows of each part of `text`, in the file `uri`.
fn everything(editor: &mut Editor, uri: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();

    let warnings = editor.check_all(uri, text);
    found.extend(warnings.iter().map(|warning| format!("{warning:?}")));

    for (line, content) in text.lines().enumerate() {
        for (character, c) in content.char_indices() {
            let before = content[..character].chars().last().unwrap_or(' ');
            let starts_name = c.is_alphabetic() && !before.is_alphanumeric() && before != '_';

            let methods: &[&str] = if starts_name && matches!(before, ':' | '.') {
                &["hover", "completion"]
            } else if starts_name {
                &["hover"]
            } else if c == ')' || c == ',' {
                &["signatureHelp"]
            } else {
                continue;
            };

            for method in methods {
                let answer = editor.request(
                    &format!("textDocument/{method}"),
                    &format!(
                        "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{line},\"character\":{character}}}}}",
                        Json::string(uri)
                    ),
                );

                found.push(format!(
                    "{line}:{character} {method} {}",
                    answer.get("result").unwrap()
                ));
            }
        }
    }

    found
}

const USES: &str = r#"import("@rich") as rich;

func main() {
    const all = [rich:size, rich:computed, rich:long, rich:origin, rich:names, rich:state];
    const more = [rich:changing, rich:maybe, rich:unknown_one, rich:shown_private];
    var p = rich:Point(1, 2);
    p.move(1, 2).x; p.get_id(); p.y; p.label; p.id; p._cache; p.nothing;
    rich:origin.x; rich:origin.move(1, 2).label;
    const sum = p + p;
    sum.move(3, 4);
    const r = rich:result(); r.ok;
    rich:geo:pi; rich:geo:last; rich:geo:twice(2); rich:geo:Inner(); rich:geo:extra; rich:geo:none;
    rich:lambda(1, 2); 1 rich:plus 2; rich:renamed(1, 2); rich:area(rich:shapes:Square(2));
    const list = rich:points(); list[0].x; list.push(p);
    const c = rich:Counter:{count = 2}; c.next();
    const texts = [rich:util_text(), rich:own_file(), rich:none(), rich:change()];
    rich:handle().read();
    rich:sizes; rich:shapes:squares; rich:fail(); rich:util_texts;
    all; more; r; texts;
}
"#;

#[test]
fn the_editor_shows_the_same_as_with_the_folder() {
    let world = world("closed-editor");
    let uri = uri_of(&world.path("app/src/main.fire"));

    let shown = || {
        let mut editor = Editor::initialized();

        everything(&mut editor, &uri, USES)
    };

    world.write(
        "app/axol.toml",
        &manifest("app", "rich = { path = \"../rich\" }"),
    );
    let from_folder = shown();

    world.ok(&["build", "--lib", "--out", "../app/libs"], "rich");
    remove(&world, &["rich", "util"]);
    world.write("app/axol.toml", &manifest("app", RICH));
    let from_file = shown();

    let warnings = from_file
        .iter()
        .filter(|line| line.contains("severity: \"2\""));
    assert!(warnings.count() >= 4, "{from_file:#?}");
    assert!(from_file.iter().any(|line| line.contains("Across.")));

    // The names it could not have: they are private.
    let without = |line: &str| {
        line.replace("   // inside_header", "")
            .replace("_renamed as renamed\\nfunc _renamed", "func renamed")
            .replace("func _renamed", "func renamed")
            .replace(
                "const shown_private: string = _private_const\\nconst _private_const: string = \\\"private_value\\\"",
                "const shown_private: string",
            )
            .replace(
                "const _private_const = \\\"private_value\\\"",
                "const shown_private",
            )
    };

    for (folder, file) in from_folder.iter().zip(&from_file) {
        // `geo:extra = 1;` is in a function: only the outline can show it.
        if file.contains("var extra") {
            continue;
        }

        let (folder, file) = (without(folder), without(file));

        // Only where they start to differ: a list is long.
        let same = folder.bytes().zip(file.bytes()).take_while(|(a, b)| a == b);
        let from = same.count().saturating_sub(100);
        let part = |text: &str| -> String { text.chars().skip(from).take(300).collect() };

        assert_eq!(part(&folder), part(&file), "{}", &folder[..20]);
    }

    assert_eq!(from_folder.len(), from_file.len());
}

/// Real code: every example, as a module of one library.
#[test]
fn the_names_of_every_example_are_shown_the_same() {
    let world = World::new(
        "closed-hovers",
        &[
            ("lib/axol.toml", &manifest("lib", "")),
            (
                "app/axol.toml",
                &manifest("app", "lib = { path = \"../lib\" }"),
            ),
        ],
    );

    let mut module = String::new();
    let mut uses = String::from("import(\"@lib\") as lib;\nfunc main() {\n");
    let mut files = fire_files(&examples_dir());
    files.extend(fire_files(&manifest_dir().join("tests/fixtures")));
    files.extend(fire_files(&manifest_dir().join("tests/inferred")));

    for (number, file) in files.iter().enumerate() {
        let text = fs::read_to_string(file).unwrap();

        // What it imports is not here.
        if text.contains("import(\"/") || text.contains("import(\"@") {
            continue;
        }

        let name = format!("m{number}");
        world.write(&format!("lib/src/{name}/mod.fire"), &text);
        module.push_str(&format!("import(\"/{name}\") as {name};\n"));

        let index = axol::lsp::index::AxolIndex::new(&text);

        for symbol in index.globals() {
            let global = &index.symbols[symbol];

            if !global.name.starts_with('_') {
                uses.push_str(&format!("    lib:{name}:{};\n", global.name));
            }

            for member in index.members(symbol) {
                uses.push_str(&format!(
                    "    lib:{name}:{}.{};\n",
                    global.name, index.symbols[member].name
                ));
            }
        }
    }

    uses.push_str("}\n");
    assert!(uses.lines().count() > 200, "{}", uses.lines().count());
    world.write("lib/src/mod.fire", &module);

    let main = world.write("app/src/main.fire", &uses);
    let uri = uri_of(&main);

    let shown = || {
        let mut editor = Editor::initialized();
        editor.check_all(&uri, &uses);

        let hovers = uses
            .lines()
            .enumerate()
            .filter(|(_, line)| line.starts_with("    "));

        hovers
            .map(|(line, text)| {
                let character = text.rfind([':', '.']).unwrap() + 1;
                let answer = editor.request(
                    "textDocument/hover",
                    &format!(
                        "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{line},\"character\":{character}}}}}",
                        Json::string(&uri)
                    ),
                );

                format!("{text} {}", answer.get("result").unwrap())
            })
            .collect::<Vec<_>>()
    };

    let from_folder = shown();

    // It warns about variables that nothing uses.
    let output = world.axol(&["build", "--out", "../app"], "lib");
    assert!(output.status.success(), "{}", stderr(&output));

    remove(&world, &["lib"]);
    world.write(
        "app/axol.toml",
        &manifest("app", "lib = { path = \"lib.axol\" }"),
    );
    let from_file = shown();

    let different: Vec<_> = from_folder
        .iter()
        .zip(&from_file)
        // `var __type = Score;` is not a literal: its value stays out.
        .filter(|(folder, file)| folder != file && !folder.contains(".__type;"))
        .collect();

    assert!(
        different.is_empty(),
        "{} of {}\n{different:#?}",
        different.len(),
        from_file.len()
    );
}

/// The answer to a request about the first `name` in `text`.
fn ask(editor: &mut Editor, method: &str, uri: &str, text: &str, name: &str, more: &str) -> Json {
    let at = text.find(name).unwrap();
    let line = text[..at].matches('\n').count();
    let character = at - text[..at].rfind('\n').map_or(0, |end| end + 1);

    editor.request(
        &format!("textDocument/{method}"),
        &format!(
            "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{line},\"character\":{character}}}{more}}}",
            Json::string(uri)
        ),
    )
}

/// The file that a definition leads to: its URI, its text and the line.
fn followed(answer: &Json) -> (String, String, usize) {
    let result = answer.get("result").unwrap();
    let uri = result.get("uri").unwrap_or_else(|| panic!("{answer}"));
    let uri = uri.as_str().unwrap().to_string();

    let line = result.at(&["range", "start", "line"]).unwrap().to_string();
    let path = axol::lsp::uri::file_path(&uri).unwrap();
    let text = fs::read_to_string(path).unwrap();

    (uri, text, line.parse().unwrap())
}

#[test]
fn definitions_open_a_file_that_can_only_be_read() {
    let world = closed("closed-definition");
    let uri = uri_of(&world.path("app/src/main.fire"));
    let mut editor = Editor::initialized();

    editor.check_all(&uri, MAIN);

    let answer = ask(&mut editor, "definition", &uri, MAIN, "renamed(4)", "");
    let (file, text, line) = followed(&answer);
    assert_eq!(
        text.lines().nth(line),
        Some("func renamed(a: int, b...) -> int {}")
    );
    assert!(file.contains("/axol/libraries/rich-"), "{file}");

    // No errors, no buttons, and nothing in it can get another name.
    assert_eq!(editor.check_all(&file, &text), []);

    let answer = editor.request(
        "textDocument/codeLens",
        &format!("{{\"textDocument\":{{\"uri\":{}}}}}", Json::string(&file)),
    );
    assert_eq!(answer.get("result"), Some(&Json::Array(Vec::new())));

    for (uri, text, name) in [
        (&uri, MAIN, "renamed(4)"),
        (&file, text.as_str(), "renamed(a"),
    ] {
        for (method, more) in [("prepareRename", ""), ("rename", ",\"newName\":\"x\"")] {
            let answer = ask(&mut editor, method, uri, text, name, more);

            error_code(&answer);
            assert!(
                answer.to_string().contains(
                    "'renamed' is declared in the library 'rich.axol', whose code is not here"
                ),
                "{answer}"
            );
        }
    }

    // What only reads it works.
    for (method, more) in [
        ("references", ",\"context\":{\"includeDeclaration\":true}"),
        ("documentHighlight", ""),
        ("documentSymbol", ""),
    ] {
        let answer = ask(&mut editor, method, &file, &text, "renamed(a", more);
        let result = answer.get("result").unwrap_or_else(|| panic!("{answer}"));

        assert!(
            matches!(result, Json::Array(found) if !found.is_empty()),
            "{method}: {answer}"
        );
    }

    // From there to a library that it uses, and to its files.
    for (name, expected, place) in [
        (
            "text as util",
            "func text() -> string {}",
            "/@util/src/mod.fire",
        ),
        ("area as const", "_sq:area as area;", "/src/shapes/mod.fire"),
    ] {
        let answer = ask(&mut editor, "definition", &file, &text, name, "");
        let (file, text, line) = followed(&answer);

        assert_eq!(text.lines().nth(line), Some(expected));
        assert!(file.replace("%40", "@").ends_with(place), "{file}");
    }

    let answer = ask(&mut editor, "hover", &file, &text, "origin", "");
    assert!(
        answer.to_string().contains("const origin: Point"),
        "{answer}"
    );
}

#[test]
fn a_library_that_changes_is_read_again() {
    let world = World::new(
        "closed-changes",
        &[
            ("lib/axol.toml", &manifest("lib", "")),
            ("lib/src/mod.fire", "func one(a) {}\n"),
            (
                "app/axol.toml",
                &manifest("app", "lib = { path = \"lib.axol\" }"),
            ),
        ],
    );
    let text = "import(\"@lib\") as lib;\nfunc main() { lib:one(1); lib:two(1); }\n";
    let main = world.write("app/src/main.fire", text);
    let uri = uri_of(&main);

    let mut editor = Editor::initialized();
    let missing = editor.check_all(&uri, text);
    assert!(missing[0].message.contains("library 'lib' not found"));

    for (code, expected) in [
        ("func one(a) {}\n", "'lib' has no 'two'"),
        ("func two(b) {}\n", "'lib' has no 'one'"),
        // Of the same size.
        ("func one(c) {}\n", "'lib' has no 'two'"),
    ] {
        world.write("lib/src/mod.fire", code);
        world.ok(&["build", "--out", "../app"], "lib");

        editor.notify("workspace/didChangeWatchedFiles", "{\"changes\":[]}");
        let found = editor.published(&uri).diagnostics;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.starts_with(expected), "{found:?}");

        let name = &code[5..8];
        let answer = ask(&mut editor, "hover", &uri, text, name, "");
        assert!(answer.to_string().contains(&code[..11]), "{answer}");
    }

    // The import shows what the file says at the top.
    world.write("lib/src/mod.fire", "//! At the top.\nfunc one() {}\n");
    world.ok(&["build", "--out", "../app"], "lib");
    let answer = ask(&mut editor, "hover", &uri, text, "@lib", "");
    assert!(answer.to_string().contains("At the top."), "{answer}");
}
