//! `axol lsp`: talks to the real process, as an editor does. No wait is
//! forever: a server that stops answering fails the test.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use axol::lsp::json::Json;
use common::editor::*;
use common::*;

const MAIN: &str = "func main() {}\n";

/// A project with a correct `src/main.fire`, and the URI of `file` in it.
fn project_with(name: &str, file: &str) -> (PathBuf, String) {
    let root = write_project(name, &[("src/main.fire", MAIN)]);
    let uri = uri_of(&root.join(file));

    (root, uri)
}

#[test]
fn an_error_appears_and_disappears() {
    let mut editor = Editor::initialized();
    let (_, uri) = project_with("lsp-life", "src/main.fire");

    // The file on disk has no error: what counts is the editor's text.
    let errors = editor.check(&uri, "func main() {\n    var x = 1\n}\n");

    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].severity, "1");
    assert_eq!(
        errors[0].message,
        "missing ';' after variable declaration\nexpected ';', found '}'"
    );
    assert_eq!(errors[0].at(), ("1:12", "1:13"));

    editor.change(&uri, 2, MAIN);
    let published = editor.published(&uri);
    assert_eq!(published.diagnostics, []);
    assert_eq!(published.version.as_deref(), Some("2"));

    editor.change(&uri, 3, "nope");
    assert_eq!(editor.published(&uri).diagnostics.len(), 1);

    editor.close(&uri);
    let published = editor.published(&uri);
    assert_eq!(published.diagnostics, []);
    assert_eq!(published.version, None);
}

#[test]
fn the_text_of_the_editor_wins_over_the_disk() {
    let mut editor = Editor::initialized();
    let (root, uri) = project_with("lsp-unsaved", "src/a.fire");

    fs::write(root.join("src/a.fire"), "nope").unwrap();

    assert_eq!(editor.check(&uri, "const x = 1;\n"), []);
}

#[test]
fn positions_are_in_utf16_units() {
    let mut editor = Editor::initialized();

    for (index, (text, start, end)) in [
        // The emoji counts as 2.
        ("const x = \"é😀\" + nope;\n", "0:18", "0:22"),
        ("\n\tconst x = nope;\n", "1:11", "1:15"),
        ("const a = 1;\r\nconst x = nope;\r\n", "1:10", "1:14"),
        ("const a = 1;\r\n\tconst é = nope;\r\n", "1:11", "1:15"),
        // Not closed: up to the end of its first line.
        ("const \"é😀\r\nabc\n", "0:6", "0:10"),
        ("import(\"nope\") as n;\n", "0:0", "0:6"),
    ]
    .into_iter()
    .enumerate()
    {
        let errors = editor.check(&format!("untitled:{index}"), text);

        assert_eq!(errors.len(), 1, "{text:?}: {errors:?}");
        assert_eq!(errors[0].at(), (start, end), "{text:?}: {errors:?}");
    }
}

#[test]
fn an_import_and_a_compile_error_in_the_same_file() {
    let mut editor = Editor::initialized();
    let (_, uri) = project_with("lsp-two", "src/a.fire");
    let errors = editor.check(
        &uri,
        "import(\"/missing\") as m;\nimport(\"no\") as n;\nfunc f() { return nope; }\n",
    );

    let found: Vec<_> = errors
        .iter()
        .map(|error| (error.message.split([':', '\n']).next().unwrap(), error.at()))
        .collect();

    assert_eq!(
        found,
        [
            ("unknown value 'nope'", ("2:18", "2:22")),
            ("import(\"/missing\") failed", ("0:0", "0:6")),
            ("module 'no' not found", ("1:0", "1:6")),
        ]
    );
}

/// The same messages as `axol check`, in the same order.
#[test]
fn the_messages_are_the_ones_of_axol_check() {
    let mut editor = Editor::initialized();

    for source in [
        "import(\"/x\") as x;\nimport(\"@y\") as y;\nfunc main() { x = 1; }\n",
        "const x = 1;\n",
        "const x = 1\n",
        "const x = 12abc;\n",
        "func main() { return 1 +; }\n",
        "func main() { break; }\n",
    ] {
        let root = write_project("lsp-same", &[("src/main.fire", source)]);
        let shown = stderr(&run_axol(&["check"], &root));
        let expected: Vec<&str> = shown
            .lines()
            .filter_map(|line| line.strip_prefix("error: "))
            .collect();

        let errors = editor.check(&uri_of(&root.join("src/main.fire")), source);
        let found: Vec<&str> = errors
            .iter()
            .map(|error| error.message.lines().next().unwrap())
            .collect();

        assert!(!expected.is_empty(), "{source}");
        assert_eq!(found, expected, "{source}");
    }
}

#[test]
fn an_import_works_once_the_file_is_created() {
    let mut editor = Editor::initialized();
    let (root, uri) = project_with("lsp-created", "src/a.fire");

    let errors = editor.check(&uri, "import(\"/shapes\") as s;\n");
    assert!(errors[0].message.contains("module not found"), "{errors:?}");

    write_file(&root, "src/shapes/mod.fire", "");
    editor.notify("workspace/didChangeWatchedFiles", "{\"changes\":[]}");
    assert_eq!(editor.published(&uri).diagnostics, []);

    // Saving any file checks all the open ones too.
    fs::remove_file(root.join("src/shapes/mod.fire")).unwrap();
    editor.notify(
        "textDocument/didSave",
        "{\"textDocument\":{\"uri\":\"file:///other.fire\"}}",
    );
    assert_eq!(editor.published(&uri).diagnostics.len(), 1);
}

/// A server can only ask for the notifications above after `initialize`.
#[test]
fn asks_an_editor_that_can_watch_files_to_do_it() {
    let mut editor = Editor::start();

    editor.request(
        "initialize",
        "{\"capabilities\":{\"workspace\":{\"didChangeWatchedFiles\":{\"dynamicRegistration\":true}}}}",
    );
    editor.notify("initialized", "{}");

    let message = editor.receive();
    let id = message.get("id").unwrap();

    assert_eq!(
        message.get("method").and_then(Json::as_str),
        Some("client/registerCapability")
    );
    assert!(message.to_string().contains("**/*.fire"), "{message}");

    // Whatever the editor answers.
    editor.send_raw(&format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":null}}"
    ));
    editor.send_raw(&format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":1,\"message\":\"no\"}}}}"
    ));
    editor.assert_alive();
}

#[test]
fn a_file_on_its_own() {
    let mut editor = Editor::initialized();
    let dir = temp_dir("lsp-alone");

    // Neither is on disk, and the second not even in a folder.
    for uri in [uri_of(&dir.join("new.fire")), "untitled:Untitled-1".into()] {
        // No `func main` yet: not an error.
        assert_eq!(editor.check(&uri, ""), []);
        assert_eq!(editor.check(&uri, "import(\"io\") as io;\n"), []);

        let errors = editor.check(&uri, "import(\"/x\") as x;\n");
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].message.contains("local imports need a project"),
            "{errors:?}"
        );
    }

    // In a project, but not where its code is.
    let (_, uri) = project_with("lsp-outside", "notes/a.fire");
    let errors = editor.check(&uri, "import(\"/\") as x;\n");
    assert!(
        errors[0].message.contains("local imports need a project"),
        "{errors:?}"
    );

    // Not Fire code.
    let (_, uri) = project_with("lsp-manifest", "axol.toml");
    assert_eq!(editor.check(&uri, "name = \"x\"\n"), []);
}

#[test]
fn files_of_a_project() {
    let mut editor = Editor::initialized();
    let root = write_project(
        "lsp-project",
        &[
            ("src/shapes/mod.fire", ""),
            ("src/shapes/circle.fire", ""),
            (".axol/libs/a/axol.toml", "name = \"a\"\nversion = \"1\"\n"),
        ],
    );
    let uri = |file: &str| uri_of(&root.join(file));

    // Only the entry needs a main, even before it is on disk.
    let errors = editor.check(&uri("src/main.fire"), "\n  const x = 1;\n");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, "'src/main.fire' must declare func main");
    assert_eq!(errors[0].at(), ("0:0", "0:0"));
    assert_eq!(editor.check(&uri("src/other.fire"), "const x = 1;\n"), []);

    // A private file: only tests import it from another folder.
    let private = "import(\"/shapes/circle\") as c;\n";
    assert_eq!(editor.check(&uri("tests/deep/a.fire"), private), []);
    let errors = editor.check(&uri("src/new/a.fire"), private);
    assert!(
        errors[0].message.contains("private to its folder"),
        "{errors:?}"
    );

    // A library that was downloaded.
    assert_eq!(editor.check(&uri(".axol/libs/a/src/mod.fire"), "nope"), []);
}

#[test]
fn an_invalid_manifest() {
    let mut editor = Editor::initialized();
    let (root, uri) = project_with("lsp-bad-manifest", "src/main.fire");
    let manifest = fs::read_to_string(root.join("axol.toml")).unwrap();

    fs::write(root.join("axol.toml"), "nme = \"x\"\n").unwrap();

    let errors = editor.check(&uri, "  func main() {} \n\nnope");
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].message.contains("line 1: unknown field 'nme'"),
        "{errors:?}"
    );
    assert_eq!(errors[0].at(), ("0:2", "0:16"));

    fs::write(root.join("axol.toml"), manifest).unwrap();
    editor.change(&uri, 2, MAIN);
    assert_eq!(editor.published(&uri).diagnostics, []);
}

#[test]
fn a_folder_with_spaces_and_accents() {
    let mut editor = Editor::initialized();
    let dir = temp_dir("lsp-names").join("código do João 100%");

    write_file(&dir, "axol.toml", "name = \"a\"\nversion = \"1\"\n");
    write_file(&dir, "src/é/mod.fire", "");

    let uri = uri_of(&dir.join("src/main.fire"));
    assert!(uri.contains("c%C3%B3digo%20do"), "{uri}");

    let text = "import(\"/é\") as e;\nfunc main() {}\n";
    assert_eq!(editor.check(&uri, text), []);
    editor.close(&uri);
    editor.published(&uri);

    // Another way to write it: the answer has the same one.
    let uri = uri.replace("%C3%B3", "ó").replace("/src", "/%73rc");
    assert_eq!(editor.check(&uri, text), []);
    assert_eq!(editor.check(&uri, "nope").len(), 1);
}

#[cfg(unix)]
#[test]
fn links_are_followed_but_the_uri_is_kept() {
    use std::os::unix::fs::symlink;

    let mut editor = Editor::initialized();
    let (root, _) = project_with("lsp-links", "");
    let link = temp_dir("lsp-link").join("project");

    write_file(&root, "shared/mod.fire", "");
    write_file(&root, "shared/one.fire", "");
    write_file(&root, "app/start.fire", MAIN);
    symlink(&root, &link).unwrap();
    symlink("../shared", root.join("src/shared")).unwrap();

    let import = "import(\"/shared\") as s;\n";
    assert_eq!(editor.check(&uri_of(&link.join("src/a.fire")), import), []);

    // `axol check` finds it through src/shared.
    let uri = uri_of(&link.join("src/shared/mod.fire"));
    assert_eq!(editor.check(&uri, import), []);

    // The entry is a link.
    fs::remove_file(root.join("src/main.fire")).unwrap();
    symlink("../app/start.fire", root.join("src/main.fire")).unwrap();
    let errors = editor.check(&uri_of(&link.join("src/main.fire")), import);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("must declare func main"));
}

#[test]
fn only_the_last_version_is_checked() {
    let mut editor = Editor::initialized();
    let (_, uri) = project_with("lsp-typing", "src/main.fire");

    editor.open(&uri, MAIN);

    for version in 2..=200 {
        editor.change(&uri, version, "nope");
    }

    editor.change(&uri, 201, "func main() { nope; }\n");

    // On a slow machine there may be others before.
    let last = loop {
        let published = editor.published(&uri);

        if published.version.as_deref() == Some("201") {
            break published;
        }
    };

    assert_eq!(last.diagnostics[0].at(), ("0:14", "0:18"));

    // Nothing comes after it: the next message is this answer.
    thread::sleep(Duration::from_millis(400));
    editor.send_raw("{\"id\":\"last\",\"method\":\"x\"}");
    assert_eq!(editor.receive().get("id"), Some(&Json::string("last")));
}

#[test]
fn nothing_runs() {
    let mut editor = Editor::initialized();
    let (root, uri) = project_with("lsp-nothing-runs", "src/main.fire");
    let created = root.join("created.txt");
    let lib = "import(\"fs\") as _fs;\nvar _x = _fs:write(CREATED, \"ran\");\nfunc main() {}\n"
        .replace(
            "CREATED",
            &Json::string(created.to_string_lossy()).to_string(),
        );
    let main = format!("import(\"/lib\") as lib;\n{lib}");

    write_file(&root, "src/lib.fire", &lib);

    assert_eq!(editor.check(&uri, &main), []);
    assert!(!created.exists());

    // It would, if anything ran.
    write_file(&root, "src/main.fire", &main);
    assert_clean_success(&run_project_in(&root, &[]));
    assert!(created.exists());
}

#[test]
fn the_life_of_a_server() {
    let mut editor = Editor::start();

    // Too early.
    assert_eq!(error_code(&editor.request("shutdown", "null")), "-32002");
    editor.open("untitled:a", "nope");

    let answer = editor.request("initialize", "{}");
    assert_eq!(
        answer.at(&["result", "capabilities", "textDocumentSync", "change"]),
        Some(&Json::number(1))
    );
    assert_eq!(error_code(&editor.request("initialize", "{}")), "-32600");

    // What it does not know, and what makes no sense.
    assert_eq!(
        error_code(&editor.request("textDocument/formatting", "{}")),
        "-32601"
    );

    for provider in ["hover", "definition", "documentSymbol"] {
        assert_eq!(
            answer.at(&["result", "capabilities", &format!("{provider}Provider")]),
            Some(&Json::Bool(true))
        );
    }

    editor.notify("$/setTrace", "{\"value\":\"off\"}");
    editor.change("untitled:never-opened", 2, "nope");
    editor.close("untitled:never-opened");
    editor.notify("textDocument/didOpen", "[1]");
    editor.notify("textDocument/didChange", "{\"textDocument\":{}}");
    editor.assert_alive();

    for (body, code) in [
        ("{", "-32700"),
        ("", "-32700"),
        (&"[".repeat(100_000), "-32700"),
        ("[]", "-32600"),
        ("{\"id\":1}", "-32600"),
    ] {
        editor.send_raw(body);
        assert_eq!(error_code(&editor.receive()), code);
    }

    let stdin = editor.stdin.as_mut().unwrap();
    stdin.write_all(b"Content-Length: x\r\n\r\n{}").unwrap();
    editor.assert_alive();

    let answer = editor.request("shutdown", "null");
    assert_eq!(answer.get("result"), Some(&Json::Null));
    assert_eq!(error_code(&editor.request("shutdown", "null")), "-32600");

    editor.notify("exit", "null");
    assert_eq!(editor.exit_code(), Some(0));
}

#[test]
fn ends_without_a_shutdown() {
    let mut editor = Editor::initialized();
    editor.notify("exit", "null");
    assert_eq!(editor.exit_code(), Some(1));

    // The editor is gone.
    let mut editor = Editor::initialized();
    editor.open("untitled:a", "nope");
    editor.stdin = None;
    assert_eq!(editor.exit_code(), Some(1));
}

const TOO_DEEP: &str = "code is nested too deeply to check in the editor";

#[test]
fn too_many_open_brackets() {
    let mut editor = Editor::initialized();

    for open in ["{", "[", "("] {
        let errors = editor.check("untitled:open", &format!("\n{}", open.repeat(100_000)));

        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, TOO_DEEP);
        assert_eq!(errors[0].severity, "2");
        assert_eq!(errors[0].at(), ("1:1000", "1:1001"));
        editor.assert_alive();
    }
}

/// `code`, inside a function, is checked and has no error.
fn assert_checked(code: &str) {
    let mut editor = Editor::initialized();

    let text = |code: &str| format!("func main() {{\n{code}\n}}\n");
    assert_eq!(editor.check("untitled:deep", &text(code)), []);
    editor.assert_alive();

    // It really was: an error after the deep code is found.
    let errors = editor.check("untitled:deep", &text(&format!("{code}\nnope;")));
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].at(), ("2:0", "2:4"));
    editor.assert_alive();
}

/// `code`, inside a function, is not checked.
fn assert_too_deep(code: &str) {
    let mut editor = Editor::initialized();
    let errors = editor.check("untitled:deep", &format!("func main() {{\n{code}\n}}\n"));

    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].message, TOO_DEEP);
    editor.assert_alive();
}

#[test]
fn a_long_sum() {
    assert_checked(&format!("var x = {}1;", "1+".repeat(4999)));
    assert_too_deep(&format!("var x = {}1;", "1+".repeat(200_000)));
}

#[test]
fn many_nots() {
    assert_checked(&format!("var x = {}true;", "!".repeat(5000)));
    assert_too_deep(&format!("var x = {}true;", "!".repeat(200_000)));
}

#[test]
fn a_long_else_if() {
    assert_checked(&format!(
        "var a = 1;if a == 0 {{}}{}",
        " else if a == 1 {}".repeat(5000)
    ));
    assert_too_deep(&format!(
        "if true {{}}{}",
        " else if true {}".repeat(20_000)
    ));
}

/// Every text a file goes through while it is typed.
#[test]
fn a_file_cut_at_every_position() {
    let mut editor = Editor::initialized();
    let text = fs::read_to_string(examples_dir().join("operators.fire")).unwrap();

    let cuts: Vec<usize> = (0..=text.len())
        .filter(|index| text.is_char_boundary(*index))
        .collect();

    // All open at once: one wait instead of one for each.
    for cut in &cuts {
        editor.open(&format!("untitled:{cut}"), &text[..*cut]);
    }

    let mut with_errors = 0;

    for cut in &cuts {
        let published = editor.published(&format!("untitled:{cut}"));

        with_errors += usize::from(!published.diagnostics.is_empty());

        if *cut == text.len() {
            assert_eq!(published.diagnostics, []);
        }
    }

    assert!(with_errors > cuts.len() / 2, "{with_errors}");
    editor.assert_alive();
}

/// Where the cursor is.
const CURSOR: char = '‸';

/// `marked` without its cursor, and the `position` of the cursor.
fn cursor(marked: &str) -> (String, String) {
    let (before, after) = marked.split_once(CURSOR).expect("no cursor");
    let line = before.rsplit('\n').next().unwrap();

    let position = format!(
        "{{\"line\":{},\"character\":{}}}",
        before.matches('\n').count(),
        line.encode_utf16().count()
    );

    (format!("{before}{after}"), position)
}

/// A range as `line:start-end`, or `line:start-line:end`.
fn range_text(range: &Json) -> String {
    let part = |end: &str, part: &str| range.at(&[end, part]).unwrap().to_string();
    let (line, last) = (part("start", "line"), part("end", "line"));
    let (start, end) = (part("start", "character"), part("end", "character"));

    if line == last {
        format!("{line}:{start}-{end}")
    } else {
        format!("{line}:{start}-{last}:{end}")
    }
}

impl Editor {
    /// Opens `uri` with the text of `marked`, and asks about its cursor.
    fn ask(&mut self, method: &str, uri: &str, marked: &str) -> Json {
        let (text, position) = cursor(marked);

        self.open(uri, &text);
        self.ask_at(method, uri, &position)
    }

    fn ask_at(&mut self, method: &str, uri: &str, position: &str) -> Json {
        let answer = self.request(
            &format!("textDocument/{method}"),
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"position\":{position}}}",
                Json::string(uri)
            ),
        );

        answer
            .get("result")
            .unwrap_or_else(|| panic!("no result: {answer}"))
            .clone()
    }

    /// The text at the cursor; empty if there is none.
    fn hover(&mut self, uri: &str, marked: &str) -> String {
        match self.ask("hover", uri, marked) {
            Json::Null => String::new(),

            answer => {
                assert_eq!(
                    answer.at(&["contents", "kind"]),
                    Some(&Json::string("markdown"))
                );

                let text = answer.at(&["contents", "value"]).unwrap();
                text.as_str().unwrap().to_string()
            }
        }
    }

    /// The file and the range that the name at the cursor leads to.
    fn definition(&mut self, uri: &str, marked: &str) -> Option<(String, String)> {
        match self.ask("definition", uri, marked) {
            Json::Null => None,

            answer => Some((
                answer.get("uri").unwrap().as_str().unwrap().to_string(),
                range_text(answer.get("range").unwrap()),
            )),
        }
    }

    /// The text of the declaration in the same file, from the name on.
    fn declared(&mut self, marked: &str) -> String {
        let uri = "untitled:declared";

        let Some((found, range)) = self.definition(uri, marked) else {
            return String::new();
        };

        assert_eq!(found, uri);

        let (text, _) = cursor(marked);
        let (line, columns) = range.split_once(':').unwrap();
        let (start, _) = columns.split_once('-').unwrap();
        let line = text.lines().nth(line.parse().unwrap()).unwrap();
        let units: Vec<u16> = line.encode_utf16().skip(start.parse().unwrap()).collect();

        String::from_utf16(&units).unwrap()
    }

    /// The tree of `uri`, one line for each: kind, name and its range.
    fn outline(&mut self, uri: &str, text: &str) -> Vec<String> {
        fn add(symbols: &Json, level: usize, lines: &mut Vec<String>) {
            for symbol in symbols.as_array().unwrap() {
                lines.push(format!(
                    "{}{} {} {}",
                    "  ".repeat(level),
                    symbol.get("kind").unwrap(),
                    symbol.get("name").unwrap().as_str().unwrap(),
                    range_text(symbol.get("selectionRange").unwrap()),
                ));

                add(symbol.get("children").unwrap(), level + 1, lines);
            }
        }

        self.open(uri, text);

        let mut lines = Vec::new();
        add(&self.ask_at("documentSymbol", uri, "null"), 0, &mut lines);
        lines
    }
}

/// The hover of a signature with documentation.
fn shown(signature: &str, docs: &str) -> String {
    let block = format!("```fire\n{signature}\n```");

    if docs.is_empty() {
        block
    } else {
        format!("{block}\n\n{docs}")
    }
}

#[test]
fn hover_shows_the_signature_and_the_documentation() {
    let mut editor = Editor::initialized();

    for (marked, signature, docs) in [
        // On the declaration and on a use.
        (
            "/// Adds.\n///\n///  - `a`\nfunc a‸dd(a: int, b...) -> int { return 1; }",
            "func add(a: int, b...) -> int",
            "Adds.\n\n - `a`",
        ),
        (
            "/// Adds.\nfunc add(a) {}\nfunc f() { add‸(1); }",
            "func add(a)",
            "Adds.",
        ),
        (
            "/// A.\nconst func f(\n    a,\n    b\n) {}\nfunc g() { ‸f(); }",
            "const func f(\n    a,\n    b\n)",
            "A.",
        ),
        ("///A.\ntype P: A‸, B {}\ntype A {}", "type A", ""),
        ("/// A.\ntype ‸P: A, B {}\ntype A {}", "type P: A, B", "A."),
        ("/// A.\noper p‸lus(a, b) { }", "oper plus(a, b)", "A."),
        ("/// A.\nmod ‸m { }", "mod m", "A."),
        // A `const` with a short literal, and nothing else, shows it.
        ("/// A.\nconst ‸x = 12;", "const x: int = 12", "A."),
        ("const ‸x: int = -1;", "const x: int = -1", ""),
        ("const ‸x = \"```\";", "", ""),
        ("const ‸x = 1 + 2;", "const x: int", ""),
        ("const ‸x = f(1);", "const x", ""),
        ("/// A.\nvar ‸x = 12;", "var x: int", "A."),
        ("/// A.\nvar a, ‸b: int = 1, 2;", "var b: int", "A."),
        (
            "/// A.\nconst ‸f = func(a) -> int { return a; };",
            "const f = func(a) -> int",
            "A.",
        ),
        // Members, locals and parameters.
        (
            "type T {\n    /// X.\n    var x: int;\n    /// F.\n    func f(self) {\n        self.‸x;\n    }\n}",
            "var x: int",
            "X.",
        ),
        (
            "type T {\n    /// X.\n    var x: int;\n    /// F.\n    func f(\n        self\n    ) {\n        self.‸f();\n    }\n}",
            "func f(\n    self\n)",
            "Method of `T`.\n\nF.",
        ),
        ("func f(a: int) { ‸a; }", "a: int", ""),
        ("func f() { for each i, v in [1] { ‸v; } }", "v: int", ""),
        (
            "func f() {\n    /// L.\n    var l = 1;\n    ‸l;\n}",
            "var l: int",
            "L.",
        ),
        // Another name shows the original.
        (
            "/// F.\nfunc f(a) {}\nf as g;\nfunc h() { ‸g(1); }",
            "f as g\nfunc f(a)",
            "F.",
        ),
        (
            "/// F.\nfunc f(a) {}\n/// G.\nf as g;\nfunc h() { ‸g(1); }",
            "f as g\nfunc f(a)",
            "G.",
        ),
        // What is not documentation of what is below.
        ("/// A.\n\nvar ‸x = 1;", "var x: int", ""),
        ("//// A.\nvar ‸x = 1;", "var x: int", ""),
        ("/** A. */\nvar ‸x = 1;", "var x: int", ""),
        ("// A.\nvar ‸x = 1;", "var x: int", ""),
        ("var y; /// A.\nvar ‸x = 1;", "var x: int", ""),
        ("/// Y.\nvar y; var ‸x = 1;", "var x: int", ""),
        ("/// A.\n// B.\nvar ‸x = 1;", "var x: int", ""),
        ("///\nvar ‸x = 1;", "var x: int", ""),
        ("/// A.\n//\n/// B.\nvar ‸x = 1;", "var x: int", "B."),
        // The std, by all the ways to its files.
        (
            "import(\"io\") as ‸io;",
            "import(\"io\") as io",
            "Standard input and output.",
        ),
        (
            "import(\"i‸o\") as io;",
            "import(\"io\")",
            "Standard input and output.",
        ),
        (
            "import(\"io\") as io;\nfunc f() { io:‸read_line(); }",
            "func read_line() -> string|nil",
            "The next line of the input, without its line ending, or `nil` at the end.\nFails if it is not UTF-8.",
        ),
        (
            "import(\"math\"):pi as ‸pi;",
            "import(\"math\"):pi as pi\nconst pi: f64 = 3.141592653589793f64",
            "The number π.",
        ),
        (
            "import(\"math\") as math;\nfunc f() { math:‸inf; }",
            "const inf: f64",
            "Infinity. The negative one is `-math:inf`.",
        ),
        (
            "import(\"fs\") as fs;\nfunc f() { const f = fs:open(\"a\", \"read\"); f.‸read_line(); }",
            "func read_line(self) -> string|nil",
            "Method of `File`.\n\nThe next line, without its line ending, or `nil` at the end. Fails if it\nis not UTF-8.",
        ),
        (
            "func f() { \"a\".‸len(); }",
            "func len(self) -> int",
            "Method of `string`.\n\nHow many characters it has.",
        ),
        // What the program declares wins.
        (
            "/// Mine.\nfunc throw(a) {}\nfunc f() { ‸throw(1); }",
            "func throw(a)",
            "Mine.",
        ),
    ] {
        let expected = if signature.is_empty() {
            "````fire\nconst x: string = \"```\"\n````".to_string()
        } else {
            shown(signature, docs)
        };

        assert_eq!(editor.hover("untitled:hover", marked), expected, "{marked}");
    }

    // Nothing to show.
    for marked in [
        "func f() { ‸nope; }",
        "f‸unc f() {}",
        "import(\"io\") as io;\nfunc f() { io:‸prinln(1); }",
        "import(\"n‸ope\") as io;",
        "import(\"global‸s\") as io;",
        "import(\"method‸s\") as io;",
        "var x = \"‸x\";",
        "// ‸x\nvar x = 1;",
        "var x = 1; ‸",
        "‸",
    ] {
        assert_eq!(editor.hover("untitled:hover", marked), "", "{marked}");
    }
}

#[test]
fn names_are_where_the_language_sees_them() {
    let mut editor = Editor::initialized();

    for (marked, expected) in [
        // The innermost one, from its declaration on.
        ("var a = 1;\nfunc f() { ‸a; }", "a = 1;"),
        ("var a = 1;\nfunc f(a, b) {\n‸a; }", "a, b) {"),
        ("var a = 1;\nfunc f() {\n‸a;\nvar a = 2; }", "a = 1;"),
        ("var a = 1;\nfunc f() {\nvar a = ‸a; }", "a = 1;"),
        ("func f() {\nvar a = 1; {\nvar a = 2; }\n‸a; }", "a = 1; {"),
        ("func f() {\nvar a = 1; {\nvar a = 2;\n‸a; } }", "a = 2;"),
        ("func f() {\nvar a = 1;\nvar a = 2;\n‸a; }", "a = 2;"),
        (
            "func f() {\nfor (var i = 0; ‸i < 1; i++) {} }",
            "i = 0; i < 1; i++) {} }",
        ),
        ("func f() {\nfor (var i = 0; i < 1; i++) {}\n‸i; }", ""),
        ("func f(v) {\nfor each v in ‸v {} }", "v) {"),
        // A function does not see the names around it.
        ("func f() {\nvar a = 1;\nvar g = func() { ‸a; }; }", ""),
        (
            "func f() {\nvar a = 1;\nmod m { const b = ‸a; } }",
            "a = 1;",
        ),
        // Members never go alone.
        ("mod m {\nvar a = 1;\nfunc f() { ‸a; } }", ""),
        ("mod m {\nvar a = 1;\nfunc f() { m:‸a; } }", "a = 1;"),
        ("type T {\nvar a = 1;\nfunc f(self) { ‸a; } }", ""),
        // Not names: an attribute, a word of `for each`.
        ("var a;\nvar b;\nfunc f() { b.‸a; }", ""),
        ("var each;\nfunc f() { for ‸each a in b {} }", ""),
        // The cursor after the last letter.
        ("var abc = 1;\nfunc f() { abc‸(); }", "abc = 1;"),
        ("var abc = 1;\nfunc f() { abc‸ }", "abc = 1;"),
        ("var a = 1;\nvar b = 2;\nfunc f() { a+‸b; }", "b = 2;"),
        // An accent and an emoji before it, there and here.
        (
            "func f() {\n/* é😀 */ var é = 1;\nprint(\"é😀\", ‸é); }",
            "é = 1;",
        ),
        (
            "func f() {\r\n\tvar é = \"😀\"; é;\r\n\"😀\" .. ‸é; }",
            "é = \"😀\"; é;",
        ),
        // A path, and a circle of them.
        (
            "mod m { mod n {\nvar a = 1; } }\nm:n as o;\nfunc f() { o:‸a; }",
            "a = 1; } }",
        ),
        ("a as b;\nb as a;\nfunc f() { a:‸c; }", ""),
        ("const a = a;\nfunc f() { a:‸c; }", ""),
        // An operation with a name.
        (
            "oper plus(a, b) {}\nfunc f() { 1 ‸plus 2; }",
            "plus(a, b) {}",
        ),
        (
            "mod m {\noper plus(a, b) {} }\nfunc f() { 1 m:‸plus 2; }",
            "plus(a, b) {} }",
        ),
        // Its own `import` is not Axol's.
        (
            "func import(a) {}\nfunc f() { ‸import(\"io\"); }",
            "import(a) {}",
        ),
    ] {
        assert_eq!(editor.declared(marked), expected, "{marked}");
    }
}

#[test]
fn members_need_a_type_that_is_known() {
    let mut editor = Editor::initialized();

    let types = "type B {\nvar b: int; func __new() { return B:{b = 1}; } }\n\
                 type P: B {\nvar x: int; func __new() { return P:{x = 1}; }\n\
                 func area(self) {} }\nfunc make() -> P {}\nfunc any() {}\n";

    for (code, found) in [
        ("func f(p: P) { p.‸x; }", true),
        ("func f(p: P|nil) { p.‸x; }", true),
        ("func f(p: P|B) { p.‸x; }", false),
        ("func f(p: vec[P]) { p.‸x; }", false),
        ("func f(p...: P) { p.‸x; }", false),
        ("func f(p) { p.‸x; }", false),
        ("func f() { P().‸x; }", true),
        ("func f() { P:{x = 1}.‸x; }", true),
        ("func f() { (P()).‸x; }", true),
        ("func f() { P:{‸x = 1}; }", true),
        ("func f() { make().‸x; }", true),
        ("func f() { any().‸x; }", false),
        ("func f() { (make() + 1).‸x; }", false),
        ("func f() { 1 make (P()).‸x; }", true),
        ("func f() { var p = P(); p.‸x; }", true),
        ("func f() { const p = make(); const q = p; q.‸x; }", true),
        ("func f() { P() as p; p.‸x; }", true),
        // Another value, somewhere in the file.
        ("func f() { var p = P(); p.‸x; p = 1; }", false),
        ("func f() { var p = P(); p.‸x; p += 1; }", false),
        ("func f() { var p = P(); p.‸x; var a; a, p = 1, 2; }", false),
        ("func f() { var p: P = P(); p.‸x; p = make(); }", true),
        ("func f() { var p = P(); p.‸x; p.x = 1; }", true),
        (
            "func f() { var p = P(); p.‸x; { var p = 1; p = 2; } }",
            true,
        ),
        (
            "var p = P();\nfunc f() { p.‸x; }\nfunc g() { p = 1; }",
            false,
        ),
        ("mod m { var p = P(); }\nfunc f() { m:p.‸x; }", true),
        (
            "mod m { var p = P(); }\nfunc f() { m:p.‸x; m:p = 1; }",
            false,
        ),
        // A type is a value too.
        ("const Q = P;\nfunc f() { Q().‸x; }", true),
        ("var Q = P;\nfunc f() { Q().‸x; Q = 1; }", false),
        // `self` is only one in a method.
        ("type C: P { func g(self) { self.‸x; } }", true),
        ("type C: P { func g(a, self) { self.‸x; } }", false),
        ("func f(self) { self.‸x; }", false),
        // A supertype that is not known may have it.
        ("type C: P, nope { func g(self) { self.‸x; } }", false),
        ("type C: nope, P { func g(self) { self.‸x; } }", true),
        // The inherited constructor makes the parent.
        ("type C: B {\nvar x: int; }\nfunc f() { C().‸x; }", false),
        // A circle.
        ("type C: D {}\ntype D: C {}\nfunc f(c: C) { c.‸x; }", false),
        // Still being written.
        ("func f(p: P) { p.‸x", true),
        ("func f(p: P) { foo(a, [p.‸x\nvar q = \n}", true),
    ] {
        let expected = match found {
            true => "x: int; func __new() { return P:{x = 1}; }",
            false => "",
        };

        assert_eq!(
            editor.declared(&format!("{types}{code}")),
            expected,
            "{code}"
        );
    }

    // The last supertype wins, and what a type has itself wins over all.
    let types = "type A {\nvar x = 1; }\ntype B {\nvar x = 2; }\ntype C: A, B {}\n\
                 type D: A {\nvar x = 3; }\n";

    for (code, expected) in [
        ("func f(c: C) { c.‸x; }", "x = 2; }"),
        ("func f(d: D) { d.‸x; }", "x = 3; }"),
    ] {
        assert_eq!(editor.declared(&format!("{types}{code}")), expected);
    }
}

/// The type that each method is of, by what the hover says.
#[test]
fn the_values_of_the_std_are_known() {
    let mut editor = Editor::initialized();

    let start = "import(\"io\") as io;\nimport(\"fs\") as fs;\nimport(\"net\") as net;\n\
                 import(\"threads\") as threads;\nimport(\"time\") as time;\n\
                 type P { var x: int; func keys(self) {} }\ntype Q: nope {}\n\
                 mod m { func len() {} }\n";

    for (code, owner) in [
        // By what is written.
        ("\"a,b\".split(\",\").‸len();", "vec"),
        ("\"a\".split(\",\").join(\"\").‸len();", "string"),
        ("[1, 2].‸len();", "vec"),
        ("const v = [1]; v.‸push(2);", "vec"),
        ("const m = {\"a\" = 1}; m.‸has(1);", "map"),
        ("{\"a\" = 1}.‸keys();", "map"),
        ("(\"a\").‸len();", "string"),
        ("const v = [1].freeze(); v.‸len();", "vec"),
        ("[1][0].‸len();", ""),
        ("(\"a\" + b).‸len();", ""),
        ("var v = [1]; v.‸len(); v = 1;", ""),
        ("[1].‸upper();", ""),
        ("\"a\".‸keys();", ""),
        ("1.‸len();", ""),
        // By a type hint.
        ("var v: vec = g(); v.‸len();", "vec"),
        ("var v: vec[int|string]|nil = g(); v.‸len();", "vec"),
        ("var m: map[string -> vec[int]]; m.‸len();", "map"),
        ("var s: nil|string; s.‸len();", "string"),
        ("var s: string|vec; s.‸len();", ""),
        ("var s: any; s.‸len();", ""),
        ("var t: type; t.‸len();", "type"),
        ("var t: mod; t.‸len();", "module"),
        // By what the std says that it returns.
        ("fs:open(\"a\", \"read\").‸close();", "File"),
        (
            "const f = try fs:open(\"a\", \"read\"); f.‸close();",
            "File",
        ),
        ("fs:read(\"a\").‸lines();", "string"),
        ("fs:list_dir(\"a\").‸len();", "vec"),
        ("net:connect(\"a\").read_line().‸len();", "string"),
        ("net:bind(\"a\").recv(1).data.‸len();", "vec"),
        ("net:listen(\"a\").accept().‸peer_addr();", "TcpStream"),
        ("threads:spawn(g).‸join();", "thread"),
        // Objects, types and modules, unless the name is theirs.
        ("P:{x = 1}.‸len();", "object"),
        ("P:{x = 1}.‸keys();", "P"),
        ("time:date(0).‸keys();", "object"),
        ("Q:{x = 1}.‸keys();", ""),
        ("P.‸len();", "type"),
        ("io.‸keys();", "module"),
        ("m.‸keys();", "module"),
        ("m.‸len();", ""),
        ("io:‸keys();", ""),
        ("P:{‸len = 1};", ""),
    ] {
        let shown = editor.hover("untitled:std", &format!("{start}func f() {{ {code} }}"));

        let found = shown
            .split_once("Method of `")
            .map_or("", |(_, rest)| rest.split('`').next().unwrap());

        assert_eq!(found, owner, "{code}: {shown}");
    }

    // The rest of the arguments are a vector.
    let shown = editor.hover("untitled:std", "func f(a...: int) { a.‸len(); }");
    assert!(shown.contains("Method of `vec`."), "{shown}");

    for (code, signature) in [
        ("1 ‸is int;", "oper is(value: any, of: type) -> bool"),
        (
            "1 ‸impls int;",
            "oper impls(value: any, of: type|vec[type]) -> bool",
        ),
        ("‸import(\"io\");", "func import(path: string) -> mod"),
        ("time:date(0).‸year;", "var year: int"),
        ("time:‸Date;", "type Date"),
    ] {
        let shown = editor.hover("untitled:std", &format!("{start}func f() {{ {code} }}"));

        assert!(
            shown.starts_with(&format!("```fire\n{signature}\n```\n\n")),
            "{code}: {shown}"
        );
    }
}

/// The files of the std are in the program: going to one puts it on the disk.
#[test]
fn definitions_in_the_std() {
    let mut editor = Editor::initialized();
    let uri = "untitled:std";

    let mut open = |marked: &str| {
        let (found, range) = editor.definition(uri, marked).unwrap();
        let path = axol::lsp::uri::file_path(&found).unwrap();
        let path = path.to_string_lossy().replace('\\', "/");
        let line: usize = range.split(':').next().unwrap().parse().unwrap();
        let text = fs::read_to_string(&path).unwrap();

        (found, path, text.lines().nth(line).unwrap().to_string())
    };

    let (methods, path, line) = open("func f() { \"a\".‸upper(); }");
    assert!(path.ends_with("/methods.fire"), "{path}");
    assert_eq!(line, "    func upper(self) -> string {}");

    let (_, path, line) = open("func f() { ‸throw(1); }");
    assert!(path.ends_with("/globals.fire"), "{path}");
    assert!(line.starts_with("func throw("), "{line}");

    let (_, path, line) = open("import(\"i‸o\") as io;");
    assert!(path.ends_with("/io.fire"), "{path}");
    assert_eq!(line, "//! Standard input and output.");

    let marked = "import(\"fs\") as fs;\nfunc f() { fs:‸open(\"a\", \"read\"); }";
    let (file, path, _) = open(marked);

    // One that was changed is written again.
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, "").unwrap();
    open(marked);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);

    // Open in the editor, it has no errors, although its functions are empty,
    // and its names lead to the same places.
    let mut editor = Editor::initialized();
    assert_eq!(editor.check(&file, &text), []);

    let inside = text.replacen("-> File {}", "-> ‸File {}", 1);
    let (found, _) = editor.definition(&file, &inside).unwrap();
    assert_eq!(found, file);

    let text = fs::read_to_string(axol::lsp::uri::file_path(&methods).unwrap()).unwrap();
    let mut editor = Editor::initialized();
    assert_eq!(editor.check(&methods, &text), []);

    // Declarations are of the type they are in there too.
    let marked = text.replacen("func upper", "func ‸upper", 1);
    let shown = editor.hover(&methods, &marked);
    assert!(shown.contains("Method of `string`."), "{shown}");

    let _ = fs::remove_dir_all(cache_dir());
}

const SHAPES: &str = "//! Shapes.\n\nimport(\"/shapes/square\") as _square;\n\n\
                      _square:area as square_area;\nvar _hidden = 1;\n";

const SQUARE: &str = "/// The area.\nfunc area(side: int) -> int {\n    return side * side;\n}\n\
                      /// A square.\ntype Square { var side: int; }\n\
                      func make() -> Square {}\n";

fn shapes(name: &str) -> PathBuf {
    let root = write_project(
        name,
        &[
            ("src/main.fire", MAIN),
            ("src/shapes/mod.fire", SHAPES),
            ("src/shapes/square.fire", SQUARE),
        ],
    );

    axol::project::canonicalize(root).unwrap()
}

#[test]
fn names_of_other_files() {
    let mut editor = Editor::initialized();
    let root = shapes("lsp-names");
    let main = uri_of(&root.join("src/main.fire"));
    let module = uri_of(&root.join("src/shapes/mod.fire"));
    let square = uri_of(&root.join("src/shapes/square.fire"));

    let import = "import(\"/shapes\") as shapes;\nfunc main() {\n";
    let using = |code: &str| format!("{import}{code}\n}}");

    // An alias: where it was given, and the documentation of the original.
    let marked = using("shapes:square‸_area(2);");
    assert_eq!(
        editor.definition(&main, &marked),
        Some((module.clone(), "4:16-27".to_string()))
    );
    assert_eq!(
        editor.hover(&main, &marked),
        shown(
            "_square:area as square_area\nfunc area(side: int) -> int",
            "The area."
        )
    );

    // An import has the documentation of the module, unless it has its own.
    let docs = shown("import(\"/shapes\") as shapes", "Shapes.");
    assert_eq!(editor.hover(&main, &using("‸shapes;")), docs);
    assert_eq!(
        editor.hover(&main, &format!("/// Mine.\n{}", using("‸shapes;"))),
        shown("import(\"/shapes\") as shapes", "Mine.")
    );
    assert_eq!(
        editor.definition(&main, &using("‸shapes;")),
        Some((main.clone(), "0:21-27".to_string()))
    );

    // The text of the import is the file.
    let marked = "import(\"/sh‸apes\") as shapes;";
    assert_eq!(
        editor.definition(&main, marked),
        Some((module.clone(), "0:0-0".to_string()))
    );
    assert_eq!(
        editor.hover(&main, marked),
        shown("import(\"/shapes\")", "Shapes.")
    );
    assert_eq!(
        editor.definition(&main, "import(\"/nope‸\") as shapes;"),
        None
    );

    // Private names, seen from outside and from inside.
    for code in [
        "shapes:‸_hidden;",
        "shapes:‸_square;",
        "shapes:_square:‸area;",
    ] {
        assert_eq!(editor.definition(&main, &using(code)), None, "{code}");
    }

    let marked = SHAPES.replace("_square:area", "_square:‸area");
    assert_eq!(
        editor.definition(&module, &marked),
        Some((square.clone(), "1:5-9".to_string()))
    );

    // The type comes from there, and this file is broken.
    let marked = "import(\"/shapes/square\") as sq;\nvar s = sq:make();\nfoo(a, [1\ns.‸side";
    assert_eq!(
        editor.definition(&module, marked),
        Some((square.clone(), "5:18-22".to_string()))
    );

    // What was not saved wins over the disk.
    editor.open(&square, "\n\n/// New.\nfunc area() {}\n");
    editor.open(&module, SHAPES);
    let marked = using("shapes:‸square_area();");
    assert_eq!(
        editor.hover(&main, &marked),
        shown("_square:area as square_area\nfunc area()", "New.")
    );

    // And closing it goes back.
    editor.close(&square);
    assert!(editor.hover(&main, &marked).contains("The area."));

    // Everything here was asked, and nothing was run or written.
    assert_eq!(
        fs::read_to_string(root.join("src/shapes/mod.fire")).unwrap(),
        SHAPES
    );
}

#[test]
fn circles_of_files() {
    let mut editor = Editor::initialized();
    let root = write_project(
        "lsp-circle",
        &[
            ("src/main.fire", MAIN),
            (
                "src/a.fire",
                "import(\"/b\") as b;\nb:x as x;\nb:y as y;\nb:T as T;\ntype U: T {}\nvar u: U;\n",
            ),
            (
                "src/b.fire",
                "import(\"/a\") as a;\na:x as x;\n/// Y.\nvar y = 1;\na:U as T;\n",
            ),
        ],
    );
    let uri = uri_of(&root.join("src/main.fire"));

    let using = |code: &str| format!("import(\"/a\") as a;\nfunc main() {{ {code} }}");

    // The name that is there, and no original.
    assert_eq!(editor.hover(&uri, &using("a:‸x;")), shown("b:x as x", ""));
    assert_eq!(editor.hover(&uri, &using("a:x:‸x;")), "");
    assert_eq!(editor.hover(&uri, &using("a:u.‸x;")), "");

    // Around the circle, up to what does have one.
    assert_eq!(
        editor.hover(&uri, &using("a:b:a:b:a:‸y;")),
        shown("b:y as y: int\nvar y: int", "Y.")
    );
    editor.assert_alive();
}

#[test]
fn names_of_libraries() {
    let mut editor = Editor::initialized();
    let vec2 = examples_dir().join("libraries/vec2/src");
    let game = uri_of(&examples_dir().join("libraries/game/src/main.fire"));

    let using = |code: &str| format!("import(\"@vec2\") as vec2;\nfunc main() {{\n{code}\n}}");

    let (uri, _) = editor
        .definition(&game, &using("vec2:add‸(1, 2);"))
        .unwrap();
    assert_eq!(uri, uri_of(&vec2.join("mod.fire")));

    let hover = editor.hover(&game, &using("vec2:add(vec2:Vec2(1, 2), 1).‸x;"));
    assert_eq!(hover, shown("var x: int", "How far to the right."));

    let hover = editor.hover(&game, &using("‸vec2;"));
    assert!(hover.contains("Vectors of two whole numbers."), "{hover}");

    // In the library, its own project counts.
    let marked = "import(\"/form‸at\") as f;";
    let (uri, _) = editor
        .definition(&uri_of(&vec2.join("mod.fire")), marked)
        .unwrap();
    assert_eq!(uri, uri_of(&vec2.join("format.fire")));
}

/// Downloaded code has no diagnostics, but its names are known, and those of
/// the libraries it uses, which are next to it.
#[test]
fn names_of_downloaded_libraries() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let git = |name: &str| format!("{name} = {{ git = \"github:ana/{name}\", version = \"v1\" }}");
    let manifest = |name: &str, dependencies: &str| {
        format!("name = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}\n")
    };

    let dir = temp_dir("lsp-downloaded");
    let write = |path: &str, text: &str| write_file(&dir, path, text);
    let folder = |name: &str| format!(".axol/libs/github.com/ana/{name}/{}", &commit[..12]);

    write("axol.toml", &manifest("app", &git("one")));
    write("src/main.fire", MAIN);
    write(
        "axol.lock",
        &format!(
            "# generated by axol, do not edit\n\"github:ana/one version=v1\" = \"{commit}\"\n\
             \"github:ana/two version=v1\" = \"{commit}\"\n"
        ),
    );

    let one = "import(\"@two\") as two;\ntwo:f as f;\n";
    write(
        &format!("{}/axol.toml", folder("one")),
        &manifest("one", &git("two")),
    );
    write(&format!("{}/src/mod.fire", folder("one")), one);
    write(
        &format!("{}/axol.toml", folder("two")),
        &manifest("two", ""),
    );
    write(
        &format!("{}/src/mod.fire", folder("two")),
        "/// Two.\nfunc f() {}\n",
    );

    let mut editor = Editor::initialized();
    let dir = axol::project::canonicalize(&dir).unwrap();
    let main = uri_of(&dir.join("src/main.fire"));
    let one_uri = uri_of(&dir.join(folder("one")).join("src/mod.fire"));
    let two_uri = uri_of(&dir.join(folder("two")).join("src/mod.fire"));

    // From the project.
    let marked = "import(\"@one\") as one;\nfunc main() { one:‸f(); }";
    assert_eq!(
        editor.hover(&main, marked),
        shown("two:f as f\nfunc f()", "Two.")
    );
    assert_eq!(
        editor.definition(&main, marked),
        Some((one_uri.clone(), "1:9-10".to_string()))
    );

    // From the library.
    let marked = one.replace("two:f", "two:‸f");
    assert_eq!(
        editor.definition(&one_uri, &marked),
        Some((two_uri.clone(), "1:5-6".to_string()))
    );
    assert_eq!(editor.outline(&two_uri, "func f() {}"), ["12 f 0:5-6"]);
}

#[cfg(unix)]
#[test]
fn other_files_are_shown_by_the_link_that_was_opened() {
    let mut editor = Editor::initialized();
    let root = shapes("lsp-names-real");
    let link = temp_dir("lsp-names-link").join("project");

    std::os::unix::fs::symlink(&root, &link).unwrap();

    let (uri, _) = editor
        .definition(
            &uri_of(&link.join("src/main.fire")),
            "import(\"/sha‸pes\") as s;",
        )
        .unwrap();

    assert_eq!(uri, uri_of(&link.join("src/shapes/mod.fire")));
}

#[test]
fn the_symbols_of_a_file() {
    let mut editor = Editor::initialized();

    let text = "import(\"io\") as io;\nconst A, b = 1, 2;\ntype T {\n    var x: int;\n    \
                func f(self) { var local = 1; }\n}\nmod m { const T = type { var y; }; }\n\
                oper plus(a, b) {}\nconst g = func(a) {};\nvar é = foo(a, [1\n\
                func main() { x.\n";

    let expected = [
        "2 io 0:16-18",
        "14 A 1:6-7",
        "14 b 1:9-10",
        "5 T 2:5-6",
        "  8 x 3:8-9",
        "  6 f 4:9-10",
        "2 m 6:4-5",
        "  5 T 6:14-15",
        "    8 y 6:29-30",
        "25 plus 7:5-9",
        "12 g 8:6-7",
        "13 é 9:4-5",
        "12 main 10:5-9",
    ];

    assert_eq!(editor.outline("untitled:symbols", text), expected);

    // The whole declaration.
    let answer = editor.ask_at("documentSymbol", "untitled:symbols", "null");
    let ranges: Vec<String> = answer
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| range_text(symbol.get("range").unwrap()))
        .collect();

    assert_eq!(ranges[..4], ["0:0-19", "1:0-18", "1:0-18", "2:0-5:1"]);
    assert_eq!(editor.outline("untitled:symbols", ""), [""; 0]);
}

#[test]
fn questions_with_no_answer() {
    let mut editor = Editor::initialized();
    let uri = "untitled:questions";

    editor.open(uri, "var é = 1;\r\nvar b = 2;");

    for method in ["hover", "definition"] {
        assert_ne!(
            editor.ask_at(method, uri, "{\"line\":1,\"character\":4}"),
            Json::Null
        );

        for position in [
            "{\"line\":0,\"character\":11}",
            "{\"line\":2,\"character\":0}",
            "{\"line\":99999999999999999999999,\"character\":0}",
            "{\"line\":1,\"character\":4294967295}",
            "{\"line\":-1,\"character\":0}",
            "{}",
            "null",
        ] {
            assert_eq!(
                editor.ask_at(method, uri, position),
                Json::Null,
                "{position}"
            );
        }

        for other in ["untitled:never-opened", "file:///nope.fire", ""] {
            let position = "{\"line\":0,\"character\":0}";
            assert_eq!(editor.ask_at(method, other, position), Json::Null);
        }

        let answer = editor.request(&format!("textDocument/{method}"), "null");
        assert_eq!(answer.get("result"), Some(&Json::Null));
    }

    for other in ["untitled:never-opened", ""] {
        assert_eq!(
            editor.ask_at("documentSymbol", other, "null"),
            Json::Array(Vec::new())
        );
    }

    // Not Fire code, even if the editor sends it.
    editor.open("file:///axol.toml", "var x = 1;");
    assert_eq!(
        editor.ask_at("documentSymbol", "file:///axol.toml", "null"),
        Json::Array(Vec::new())
    );
    editor.assert_alive();
}

/// Asks everything about the name `x` at the end of `text`, and about the
/// one in its second line.
fn assert_answers(text: &str) {
    let mut editor = Editor::initialized();
    let uri = "untitled:deep";

    let text = format!("var x = 1;\nx;\n{text}\nx");
    let last = text.matches('\n').count();

    editor.open(uri, &text);

    for method in ["hover", "definition"] {
        let first = editor.ask_at(method, uri, "{\"line\":1,\"character\":0}");
        assert_ne!(first, Json::Null);

        editor.ask_at(method, uri, &format!("{{\"line\":{last},\"character\":1}}"));
    }

    let symbols = editor.ask_at("documentSymbol", uri, "null");
    assert!(!symbols.as_array().unwrap().is_empty());

    editor.assert_alive();
}

#[test]
fn deep_code_has_answers() {
    let texts = [
        "{".repeat(100_000),
        "(".repeat(100_000),
        "[".repeat(100_000),
        format!("{}x{}.", "(".repeat(100_000), ")".repeat(100_000)),
        format!("x{}.", "()".repeat(100_000)),
        format!("x{}.", ":x".repeat(100_000)),
        "mod m { ".repeat(20_000),
        "type T { var a = ".repeat(20_000),
        "func x(a) { ".repeat(20_000),
        "x as x;\n".repeat(20_000),
        "x = x;\n".repeat(20_000),
    ];

    thread::scope(|scope| {
        for text in &texts {
            scope.spawn(|| assert_answers(text));
        }
    });
}

// ======================
// While typing
// ======================

/// An item as `name`, `name|detail` or `name|detail|types`, without what is
/// empty at the end.
fn item_text(item: &Json) -> String {
    let part = |names: &[&str]| item.at(names).and_then(Json::as_str).unwrap_or("");

    let text = format!(
        "{}|{}|{}",
        part(&["label"]),
        part(&["labelDetails", "detail"]),
        part(&["labelDetails", "description"]),
    );

    text.trim_end_matches('|').to_string()
}

impl Editor {
    /// What can be written at the cursor, in the order the editor shows it.
    fn items(&mut self, uri: &str, marked: &str) -> Vec<Json> {
        let mut items = match self.ask("completion", uri, marked) {
            Json::Null => Vec::new(),
            answer => answer.as_array().unwrap().to_vec(),
        };

        items.sort_by_key(|item| item.get("sortText").unwrap().as_str().unwrap().to_string());
        items
    }

    fn completions(&mut self, uri: &str, marked: &str) -> Vec<String> {
        self.items(uri, marked).iter().map(item_text).collect()
    }

    /// Only the names.
    fn labels(&mut self, uri: &str, marked: &str) -> Vec<String> {
        self.items(uri, marked)
            .iter()
            .map(|item| item.get("label").unwrap().as_str().unwrap().to_string())
            .collect()
    }

    /// The signature at the cursor, with the current parameter between `«` and
    /// `»`.
    fn arguments(&mut self, uri: &str, marked: &str) -> String {
        let answer = self.ask("signatureHelp", uri, marked);

        let Some([signature]) = answer.get("signatures").and_then(Json::as_array) else {
            assert_eq!(answer, Json::Null);
            return String::new();
        };

        let label = signature.get("label").unwrap().as_str().unwrap();
        let number = |json: &Json| json.to_string().parse::<usize>().unwrap();
        let active = number(answer.get("activeParameter").unwrap());

        let params = signature.get("parameters").unwrap().as_array().unwrap();

        let Some(param) = params.get(active) else {
            return label.to_string();
        };

        let range = param.get("label").unwrap().as_array().unwrap();
        let units: Vec<u16> = label.encode_utf16().collect();
        let text = |units: &[u16]| String::from_utf16(units).unwrap();
        let (start, end) = (number(&range[0]), number(&range[1]));

        format!(
            "{}«{}»{}",
            text(&units[..start]),
            text(&units[start..end]),
            text(&units[end..])
        )
    }

    fn with_label_offsets() -> Self {
        let mut editor = Self::start();

        editor.request(
            "initialize",
            "{\"capabilities\":{\"textDocument\":{\"signatureHelp\":{\"signatureInformation\":\
             {\"parameterInformation\":{\"labelOffsetSupport\":true}}}}}}",
        );
        editor.notify("initialized", "{}");
        editor
    }
}

fn has(labels: &[String], label: &str) -> bool {
    labels.iter().any(|found| found == label)
}

/// What is under the line being written, in all these tests: valid code.
const BELOW: &str =
    "\n    var below = 1;\n    io:println(below);\n}\n\nfunc last(a) { return a; }\n";

#[test]
fn completes_names() {
    let mut editor = Editor::initialized();
    let uri = "untitled:names";

    let above = "import(\"io\") as io;\n/// Adds.\nfunc add(a: int, b...) -> int { return a; }\n\
                 var _hidden = 1;\nconst total = 2;\ntype P { var x: int; }\n\
                 func main(total: string) {\n    var near = 1;\n    { var inner = 2; }\n    ";

    let labels = editor.labels(uri, &format!("{above}va‸{BELOW}"));

    // The order: what is near, the file, Axol and the reserved words.
    assert_eq!(
        labels[..12],
        [
            "near", "total", "P", "_hidden", "add", "io", "last", "main", "impls", "import", "is",
            "throw"
        ]
    );

    for word in ["var", "return", "string", "nil", "match"] {
        assert!(has(&labels, word), "{word}");
    }

    // Not visible there, or only in a `for each`.
    for word in ["inner", "below", "a", "x", "each", "in"] {
        assert!(!has(&labels, word), "{word}");
    }

    let mut sorted = labels.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), labels.len());

    // The innermost one of a repeated name, and functions without `()`.
    let items = editor.items(uri, &format!("{above}va‸{BELOW}"));
    let find = |label: &str| {
        items
            .iter()
            .find(|item| item.get("label") == Some(&Json::string(label)))
            .unwrap()
    };

    assert_eq!(
        find("total").get("detail"),
        Some(&Json::string("total: string"))
    );
    assert_eq!(item_text(find("add")), "add|(a: int, b...) -> int");
    assert_eq!(
        find("add").at(&["textEdit", "newText"]),
        Some(&Json::string("add"))
    );
    assert_eq!(find("add").get("kind"), Some(&Json::number(3)));
    assert_eq!(find("P").get("kind"), Some(&Json::number(7)));
    assert_eq!(find("io").get("kind"), Some(&Json::number(9)));

    // The documentation comes later.
    assert_eq!(find("add").get("documentation"), None);
    let resolved = editor.request("completionItem/resolve", &find("add").to_string());
    assert_eq!(
        resolved.at(&["result", "documentation", "value"]),
        Some(&Json::string("Adds."))
    );
    assert_eq!(
        resolved.at(&["result", "label"]),
        Some(&Json::string("add"))
    );

    // An item of a list that is gone, or something else, comes back as it is.
    let old = find("add").to_string();
    editor.labels(uri, "‸");
    for item in [old.as_str(), "{\"label\":\"x\"}", "null", "[]"] {
        let answer = editor.request("completionItem/resolve", item);
        assert_eq!(answer.get("result").unwrap(), &Json::parse(item).unwrap());
    }

    // What the file declares hides what Axol has.
    let labels = editor.completions(uri, "func throw(mine) {}\nfunc f() { ‸ }");
    let throws: Vec<_> = labels.iter().filter(|l| l.starts_with("throw")).collect();
    assert_eq!(throws, ["throw|(mine)"]);

    // In a type there are only declarations.
    assert_eq!(
        editor.labels(uri, "type T {\n    var x = 1;\n    f‸\n    func g() {}\n}"),
        ["const", "func", "var"]
    );
}

#[test]
fn completes_the_whole_word() {
    let mut editor = Editor::initialized();
    let uri = "untitled:word";

    for (marked, range) in [
        ("func f() { r‸eturn 1; }", "0:11-17"),
        ("func f() { ‸return 1; }", "0:11-17"),
        ("func f() { return‸ 1; }", "0:11-17"),
        ("func f() { ‸ }", "0:11-11"),
        ("var é😀;\r\nvar a = \"😀\" + çé‸ã_1;", "1:15-20"),
        (
            "import(\"io\") as io;\nfunc f() { io:pri‸ntln(1); }",
            "1:14-21",
        ),
        ("func f(a: string) { a.sp‸lit(1); }", "0:22-27"),
        ("import(\"m‸a\") as a;", "0:8-10"),
    ] {
        let items = editor.items(uri, marked);
        assert!(!items.is_empty(), "{marked}");

        for item in items {
            let found = range_text(item.at(&["textEdit", "range"]).unwrap());
            assert_eq!(found, range, "{marked}");
        }
    }
}

#[test]
fn completes_modules_and_members() {
    let mut editor = Editor::initialized();
    let uri = "untitled:members";

    let above = "import(\"io\") as io;\nimport(\"fs\") as fs;\nimport(\"io\") as same;\n\
                 mod geo {\n    mod shapes { func area(side: int) {} var _own = 1; }\n    var x = 1;\n}\n\
                 geo:shapes as alias;\n\
                 type A { var a: int; var both: A; func __new(a) { return A:{a = a}; } }\n\
                 type P: A {\n    var x: int;\n    func move(self, by: int) -> P {}\n    \
                 func both(self) {}\n    func len(self) {}\n}\n\
                 func main(p: P, n: int, what: any) {\n    ";

    let mut ask = |code: &str| editor.completions(uri, &format!("{above}{code}{BELOW}"));

    // A module: only what it shows.
    let io = ask("io:‸");
    assert!(has(&io, "println|(values...: any) -> nil"), "{io:?}");
    assert!(has(&io, "read_line|() -> string|nil"), "{io:?}");
    assert!(!has(&io, "var") && !has(&io, "main|(p: P, n: int, what: any)"));
    assert_eq!(ask("same:‸"), io);
    assert_eq!(ask("import(\"io\"):‸"), io);
    assert_eq!(ask("io:‸println(1);"), io);

    assert_eq!(ask("geo:‸"), ["shapes", "x"]);
    assert_eq!(ask("geo:shapes:‸"), ["_own", "area|(side: int)"]);
    assert_eq!(ask("alias:a‸"), ["_own", "area|(side: int)"]);

    // Not a module.
    for code in ["P:‸", "p:‸", "nope:‸", "P:‸{x = 1}", "n:‸"] {
        assert_eq!(ask(code), [""; 0], "{code}");
    }

    // The fields of a type, in its braces.
    assert_eq!(ask("var q = P:{‸"), ["a", "x"]);
    assert_eq!(ask("var q = P:{x = 1, ‸};"), ["a", "x"]);

    // A known type: its own, what it extends, and what every object has.
    let own = [
        "a",
        "both|()",
        "len|()",
        "move|(by: int) -> P",
        "x",
        "freeze|() -> any",
        "is_frozen|() -> bool",
        "keys|() -> vec[string]",
        "__new|()",
    ];

    for code in [
        "p.‸",
        "p.m‸ove(1);",
        "p.move(1).‸",
        "P:{x = 1}.‸",
        "foo(1, [p.‸",
    ] {
        assert_eq!(ask(code), own, "{code}");
    }

    assert!(has(
        &ask("const f = fs:open(\"a\", \"read\");\n    f.‸"),
        "seek|(position: int) -> nil"
    ));
    assert!(has(&ask("\"a\".‸"), "split|(sep: string) -> vec[string]"));
    assert_eq!(ask("io.‸"), ["keys|() -> vec[string]", "len|() -> int"]);

    // Numbers and functions have nothing.
    for code in ["n.‸", "main.‸"] {
        assert_eq!(ask(code), [""; 0], "{code}");
    }

    // An unknown type: the methods of all the values, with the type they are
    // of, and what the types of the file have.
    for code in ["what.‸", "nope.‸", "foo(what.‸)"] {
        let found = ask(code);

        for item in [
            "split|(sep: string) -> vec[string]|string",
            "push|(item: any) -> nil|vec",
            "move|(by: int) -> P|P",
            "x||P",
            "a||A",
            "both||A, P",
            "len||P, vec, string, map, object, type, module",
        ] {
            assert!(has(&found, item), "{code}: {item}: {found:?}");
        }

        assert!(!has(&found, "var") && !has(&found, "main"));
    }

    // Each type has its documentation there.
    let marked = format!("{above}what.‸{BELOW}");
    let items = editor.items(uri, &marked);
    let len = items
        .iter()
        .find(|item| item.get("label") == Some(&Json::string("len")))
        .unwrap();
    let resolved = editor.request("completionItem/resolve", &len.to_string());
    let docs = resolved.at(&["result", "documentation", "value"]).unwrap();
    let docs = docs.as_str().unwrap();
    assert!(docs.contains("Method of `string`.\n\nHow many characters it has."));
    assert!(docs.contains("Method of `vec`.\n\nHow many items it has."));
}

#[test]
fn completes_types() {
    let mut editor = Editor::initialized();
    let uri = "untitled:types";

    let above = "import(\"io\") as io;\nimport(\"fs\") as fs;\nfs:File as File;\n\
                 mod empty { var x = 1; }\nmod geo { type P {} func f() {} }\n\
                 type A {}\nconst B = type { var x; };\nconst n = 1;\nfunc f() {}\n";

    let words = [
        "any", "bool", "byte", "f32", "f64", "func", "int", "map", "mod", "nil", "oper", "string",
        "thread", "type", "uint", "vec",
    ];

    let own = ["A", "B", "File", "fs", "geo"];
    let all: Vec<&str> = own.iter().chain(&words).copied().collect();

    for code in [
        "var a: ‸\nvar b = 1;\n",
        "var a: ‸ = 1;",
        "func g(a: ‸\nvar b = 1;\n",
        "func g(a: ‸) {}",
        "func g(a: int|‸) {}",
        "func g() -> ‸\nvar b = 1;\n",
        "func g() -> ‸ {}",
        "var a: vec[‸",
        "var a: map[int -> ‸];",
        "func g() { v.maps(func(x) -> ‸",
        "func g(x) { var y = x as ‸; }",
        "func g() { for each v: ‸ in [1] {} }",
        "mod m { var x: ‸\n}",
    ] {
        assert_eq!(editor.labels(uri, &format!("{above}{code}")), all, "{code}");
    }

    // What a type extends is not one of the language.
    for code in [
        "type T: ‸",
        "type T: ‸ {}",
        "type T: A, ‸ {}",
        "type T: ‸\nvar b = 1;\n",
    ] {
        let labels = editor.labels(uri, &format!("{above}{code}"));
        assert_eq!(labels, own, "{code}");
    }

    // Of a module, only its types.
    assert_eq!(editor.labels(uri, &format!("{above}var a: geo:‸")), ["P"]);
    assert_eq!(
        editor.labels(uri, &format!("{above}var a: fs:‸;")),
        ["File", "Metadata"]
    );
}

#[test]
fn places_with_nothing_to_complete() {
    let mut editor = Editor::initialized();
    let uri = "untitled:nothing";

    for code in [
        "// va‸",
        "/// va‸",
        "/* io:‸ */",
        "/* io:\n‸",
        "/* a */ /* ‸ */",
        "a; //‸",
        "io:println(\"va‸\");",
        "io:println(\"io:‸",
        "const s = \"a\n‸b\";",
        "var ‸",
        "var x‸ = 1;",
        "var a, ‸",
        "const ‸",
        "func ‸",
        "type ‸",
        "mod ‸",
        "oper ‸",
        "const func ‸",
        "for each ‸",
        "for each i, ‸",
        "for each v‸ in [1] {}",
        "import(\"io\") as ‸",
        "func g(‸",
        "func g(a, ‸) {}",
        "var n = 1‸;",
        "var n = 1.‸",
    ] {
        for below in ["", "\nvar below = 1;\nio:println(below);\n"] {
            let marked = format!("import(\"io\") as io;\n{code}{below}");
            assert_eq!(editor.labels(uri, &marked), [""; 0], "{marked}");
        }
    }

    // The words of a `for each`, only there.
    for (code, expected) in [
        ("for ‸", "each"),
        ("for e‸ach v in [1] {}", "each"),
        ("for each v ‸", "in"),
        ("for each i, v: int i‸ [1] {}", "in"),
    ] {
        assert_eq!(editor.labels(uri, code), [expected], "{code}");
    }

    assert!(has(&editor.labels(uri, "for each v in ‸"), "import"));

    // The editor asks because of a character that means something else there.
    let mut ask = |code: &str, trigger: &str| {
        let (text, position) = cursor(code);
        editor.open(uri, &text);

        let answer = editor.request(
            "textDocument/completion",
            &format!(
                "{{\"textDocument\":{{\"uri\":\"{uri}\"}},\"position\":{position},\
                 \"context\":{{\"triggerKind\":2,\"triggerCharacter\":{}}}}}",
                Json::string(trigger)
            ),
        );

        answer.get("result").unwrap() != &Json::Null
    };

    for (code, trigger, expected) in [
        ("var a = 1 /‸", "/", false),
        ("var a = b..‸", ".", false),
        ("func f(a...‸", ".", false),
        ("var a = \"\"‸", "\"", false),
        ("var a = \"x/‸\"", "/", false),
        ("P:‸{x = 1}", ":", false),
        ("var a = b.‸", ".", true),
        ("var a:‸", ":", true),
        ("import(\"‸\")", "\"", true),
        ("import(\"/‸\")", "/", true),
    ] {
        assert_eq!(ask(code, trigger), expected, "{code}");
    }
}

#[test]
fn completes_imports() {
    let mut editor = Editor::initialized();

    let root = write_project(
        "lsp-imports",
        &[
            ("src/main.fire", MAIN),
            ("src/util.fire", "//! Useful.\nfunc one() {}\n"),
            ("src/shapes/mod.fire", SHAPES),
            ("src/shapes/square.fire", SQUARE),
            ("src/plain/thing.fire", "var a = 1;\n"),
            ("tests/all.fire", ""),
            ("lib/axol.toml", "name = \"lib\"\nversion = \"0.1.0\"\n"),
            (
                "lib/src/mod.fire",
                "//! A library.\n/// Two.\nfunc two(a: int) {}\nvar _no = 1;\n",
            ),
            ("lib/src/main.fire", MAIN),
            ("empty/axol.toml", "name = \"empty\"\nversion = \"0.1.0\"\n"),
        ],
    );

    let root = axol::project::canonicalize(root).unwrap();
    let manifest = root.join("axol.toml");
    let text = fs::read_to_string(&manifest).unwrap();

    fs::write(
        &manifest,
        format!(
            "{text}\n[dependencies]\nlib = {{ path = \"lib\" }}\nempty = {{ path = \"empty\" }}\n\
             gone = {{ path = \"gone\" }}\n"
        ),
    )
    .unwrap();

    let main = uri_of(&root.join("src/main.fire"));
    let square = uri_of(&root.join("src/shapes/square.fire"));
    let test = uri_of(&root.join("tests/all.fire"));

    let std = [
        "bits",
        "bytes",
        "channels",
        "collections",
        "ffi",
        "fs",
        "io",
        "math",
        "net",
        "os",
        "package",
        "path",
        "process",
        "random",
        "strings",
        "threads",
        "time",
    ];

    let mut check = |uri: &str, marked: &str, local: &[&str]| {
        let labels = editor.labels(uri, marked);
        let expected: Vec<&str> = local.iter().chain(&std).copied().collect();

        assert_eq!(labels, expected, "{marked}");
    };

    // Not the entry, nor the private files of another folder, nor libraries
    // that are not there or export nothing.
    let from_main = ["/shapes", "/util", "@lib"];

    for marked in [
        "import(\"‸",
        "import(\"‸\n\nfunc main() { var x = \"a\"; }\n",
        "import(\"‸) as x;\n",
        "import(\"‸\") as x;\n",
        "import(\"/sh‸apes\") as x;\n",
        "import(\"@‸\") as x;\n",
        "func main() { foo(import(\"i‸",
    ] {
        check(&main, marked, &from_main);
    }

    // The files of its own folder, but itself.
    check(&square, "import(\"‸", &["/shapes", "@lib"]);

    // Tests can import any.
    check(
        &test,
        "import(\"‸",
        &["/plain/thing", "/shapes", "/shapes/square", "/util", "@lib"],
    );

    // A file on its own.
    check("untitled:alone", "import(\"‸", &[]);

    // Another `import`.
    for marked in [
        "func import(a) {}\nfunc f() { import(\"‸\"); }",
        "func f() { a.import(\"‸\"); }",
        "func f() { import(a, \"‸\"); }",
        "func f() { exports(\"‸\"); }",
    ] {
        assert_eq!(editor.labels(&main, marked), [""; 0], "{marked}");
    }

    // The documentation of the file, from the disk and from the editor.
    let docs = |editor: &mut Editor, label: &str| {
        let items = editor.items(&main, "import(\"‸");
        let item = items
            .iter()
            .find(|item| item.get("label") == Some(&Json::string(label)))
            .unwrap();

        let resolved = editor.request("completionItem/resolve", &item.to_string());
        let docs = resolved.at(&["result", "documentation", "value"]);
        docs.map(|docs| docs.as_str().unwrap().to_string())
    };

    assert_eq!(docs(&mut editor, "/util").unwrap(), "Useful.");
    assert_eq!(docs(&mut editor, "@lib").unwrap(), "A library.");
    assert!(docs(&mut editor, "io").unwrap().contains("Standard input"));
    editor.open(&uri_of(&root.join("src/util.fire")), "//! New.\n");
    assert_eq!(docs(&mut editor, "/util").unwrap(), "New.");

    editor.open(&square, SQUARE);

    // What a file of the project and a library show: nothing private, and
    // another name is what it is in the end.
    let above = "import(\"/shapes\") as shapes;\nimport(\"@lib\") as lib;\nfunc main() {\n    ";

    for (code, expected) in [
        ("shapes:‸", "square_area|(side: int) -> int"),
        ("lib:‸", "two|(a: int)"),
    ] {
        let found = editor.completions(&main, &format!("{above}{code}{BELOW}"));
        assert_eq!(found, [expected]);
    }
}

#[test]
fn the_arguments_of_a_call() {
    let mut editor = Editor::with_label_offsets();
    let uri = "untitled:arguments";

    let above = "import(\"io\") as io;\nimport(\"fs\") as fs;\n\
                 /// Adds.\nfunc add(a: int, áé😀b: int, rest...) -> int {}\nadd as plus;\n\
                 func none() {}\nfunc two(a, b) {}\nconst lit = func(x: int) -> int { return x; };\n\
                 /// A point.\ntype P {\n    var x: int;\n    func __new(x, y) { return P:{x = x}; }\n    \
                 func move(self, dx: int, dy: int) -> P {}\n}\ntype Q: P {}\ntype R {}\n\
                 oper times(a, b) { return a; }\nfunc main(p: P, what) {\n    "
        .replace("áé😀b", "áéb");

    for (code, expected) in [
        ("add(‸", "add(«a: int», áéb: int, rest...) -> int"),
        ("add(‸);", "add(«a: int», áéb: int, rest...) -> int"),
        ("add(1‸, 2);", "add(«a: int», áéb: int, rest...) -> int"),
        ("add(1,‸", "add(a: int, «áéb: int», rest...) -> int"),
        ("plus(1, 2, ‸", "plus(a: int, áéb: int, «rest...») -> int"),
        (
            "add(1, 2, 3, 4, ‸",
            "add(a: int, áéb: int, «rest...») -> int",
        ),
        ("two(1, 2, ‸", "two(a, b)"),
        ("none(‸", "none()"),
        ("lit(‸", "lit(«x: int») -> int"),
        // The commas of something else.
        ("two([1, 2], ‸", "two(a, «b»)"),
        ("two([1, 2‸", "two(«a», b)"),
        ("two({\"a\" = 1, \"b\" = 2‸", "two(«a», b)"),
        ("two(\"a, (b\", ‸", "two(a, «b»)"),
        ("two(\"a, ‸b\", 1);", "two(«a», b)"),
        ("two(add(1, 2), ‸", "two(a, «b»)"),
        ("two((1), ‸", "two(a, «b»)"),
        ("two(func(a, b) { return a; }, ‸", "two(a, «b»)"),
        ("two(1, /* , */ ‸", "two(a, «b»)"),
        // The innermost call.
        (
            "two(1, add(‸), 3);",
            "add(«a: int», áéb: int, rest...) -> int",
        ),
        ("two(add(1)‸, 3);", "two(«a», b)"),
        // Methods, constructors and the std.
        ("p.move(‸", "move(«dx: int», dy: int) -> P"),
        ("p.move(1, ‸", "move(dx: int, «dy: int») -> P"),
        ("P.move(‸", "move(«self», dx: int, dy: int) -> P"),
        ("P(1, ‸", "P(x, «y»)"),
        ("Q(‸", "Q(«x», y)"),
        ("R(‸", ""),
        ("P(1, 2).move(‸", "move(«dx: int», dy: int) -> P"),
        (
            "fs:open(\"a\", ‸",
            "open(path: string, «mode: string») -> File",
        ),
        ("io:println(1, 2, ‸", "println(«values...: any») -> nil"),
        ("\"a\".split(‸", "split(«sep: string») -> vec[string]"),
        ("import(‸", "import(«path: string») -> mod"),
        // Not a call, or not known which.
        ("what.move(‸", ""),
        ("nope(‸", ""),
        ("if (‸", ""),
        ("(1, ‸", ""),
        ("1 times (‸", ""),
        ("add(1);‸", ""),
        ("add(1)‸", ""),
        ("add‸(1);", ""),
        ("func inner(‸", ""),
        ("two(func(a, ‸", ""),
        ("two(func(a) { return ‸", ""),
        ("two(1, \n    var x = ‸", ""),
    ] {
        let marked = format!("{above}{code}{BELOW}");
        assert_eq!(editor.arguments(uri, &marked), expected, "{code}");
    }

    let docs = |editor: &mut Editor, code: &str| {
        let answer = editor.ask("signatureHelp", uri, &format!("{above}{code}{BELOW}"));
        let signature = &answer.get("signatures").unwrap().as_array().unwrap()[0];

        signature
            .at(&["documentation", "value"])
            .map(|docs| docs.as_str().unwrap().to_string())
    };

    assert_eq!(docs(&mut editor, "plus(‸").unwrap(), "Adds.");
    assert!(
        docs(&mut editor, "\"a\".split(‸")
            .unwrap()
            .starts_with("Method of `string`.")
    );

    // An editor that only looks for the text of the parameter.
    let mut editor = Editor::initialized();
    let answer = editor.ask("signatureHelp", uri, &format!("{above}add(‸{BELOW}"));
    let signature = &answer.get("signatures").unwrap().as_array().unwrap()[0];
    let params = signature.get("parameters").unwrap().as_array().unwrap();
    assert_eq!(params[0].get("label"), Some(&Json::string("a: int")));
}

/// What was just typed counts, before it is checked.
#[test]
fn completes_before_checking() {
    let mut editor = Editor::initialized();
    let uri = "untitled:fresh";

    editor.open(uri, "func f() {}\n");
    editor.change(uri, 2, "var fresh = 1;\nfunc f() {  }\n");

    // Not `request`, which skips the diagnostics.
    editor.send_raw(&format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":\"c\",\"method\":\"textDocument/completion\",\"params\":\
         {{\"textDocument\":{{\"uri\":\"{uri}\"}},\"position\":{{\"line\":1,\"character\":11}}}}}}"
    ));

    let first = editor.receive();
    assert_eq!(first.get("id"), Some(&Json::string("c")), "{first}");
    assert!(first.to_string().contains("\"fresh\""));
}

/// Every position of a file gets an answer, that is never an error.
#[test]
fn completes_everywhere() {
    // The three questions about each position of a part of the file. Each part
    // has a server, all at the same time.
    const PARTS: usize = 4;

    let path = examples_dir().join("constructor.fire");
    let text = fs::read_to_string(&path).unwrap();
    let uri = uri_of(&axol::project::canonicalize(path).unwrap());

    let positions: Vec<(usize, usize)> = text
        .lines()
        .enumerate()
        .flat_map(|(line, text)| (0..=text.encode_utf16().count()).map(move |at| (line, at)))
        .collect();

    thread::scope(|scope| {
        for part in 0..PARTS {
            let (text, uri, positions) = (&text, &uri, &positions);

            scope.spawn(move || {
                let mut editor = Editor::initialized();
                editor.open(uri, text);

                for (line, character) in positions.iter().skip(part).step_by(PARTS) {
                    let position = format!("{{\"line\":{line},\"character\":{character}}}");

                    // They panic if there is no result.
                    editor.ask_at("completion", uri, &position);
                    editor.ask_at("signatureHelp", uri, &position);
                }

                editor.assert_alive();
            });
        }
    });

    // The same, with the file cut there: it is how it looks while it is
    // written.
    let cuts: Vec<usize> = text.char_indices().map(|(at, _)| at).step_by(5).collect();

    thread::scope(|scope| {
        for part in 0..PARTS {
            let (text, uri, cuts) = (&text, &uri, &cuts);

            scope.spawn(move || {
                let mut editor = Editor::initialized();

                for cut in cuts.iter().skip(part).step_by(PARTS) {
                    let marked = format!("{}‸", &text[..*cut]);

                    editor.ask("completion", uri, &marked);
                    editor.ask("signatureHelp", uri, &marked);
                }

                editor.assert_alive();
            });
        }
    });
}

// Renaming and uses
// =================

/// What a rename does to each file, by its path from the root (or its URI), or
/// why it can't be done.
type Renamed = Result<BTreeMap<String, String>, String>;

impl Editor {
    /// Asks to rename the name at the cursor of `marked`, which stays open.
    fn ask_rename(&mut self, uri: &str, marked: &str, new: &str) -> Json {
        let (text, position) = cursor(marked);

        self.open(uri, &text);
        self.request(
            "textDocument/rename",
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"position\":{position},\"newName\":{}}}",
                Json::string(uri),
                Json::string(new)
            ),
        )
    }

    /// The text of a file on its own after the rename.
    fn rename(&mut self, marked: &str, new: &str) -> Result<String, String> {
        let uri = "untitled:rename";
        let answer = self.ask_rename(uri, marked, new);
        let (text, _) = cursor(marked);

        changes(&answer).map(|changes| match changes.get(uri) {
            Some(edits) => {
                assert_eq!(changes.len(), 1, "{marked}");
                apply(&text, edits)
            }

            None => text,
        })
    }

    /// The files of a project that change with the rename.
    fn rename_in(&mut self, root: &Path, file: &str, marked: &str, new: &str) -> Renamed {
        let uri = uri_of(&root.join(file));
        let answer = self.ask_rename(&uri, marked, new);
        let (text, _) = cursor(marked);

        changes(&answer).map(|changes| {
            let changed = changes.into_iter().map(|(changed, edits)| {
                let path = axol::lsp::uri::file_path(&changed).unwrap();
                let name = path.strip_prefix(root).unwrap().to_string_lossy();

                let text = if changed == uri {
                    text.clone()
                } else {
                    fs::read_to_string(&path).unwrap()
                };

                (name.replace('\\', "/"), apply(&text, &edits))
            });

            changed.collect()
        })
    }
}

/// The edits of a `changes`, by URI, or the message of the error.
fn changes(answer: &Json) -> Result<BTreeMap<String, Vec<Json>>, String> {
    if let Some(problem) = answer.at(&["error", "message"]) {
        assert_eq!(error_code(answer), "-32803");
        return Err(problem.as_str().unwrap().to_string());
    }

    let Some(Json::Object(files)) = answer.at(&["result", "changes"]) else {
        panic!("no changes: {answer}");
    };

    Ok(files
        .iter()
        .map(|(uri, edits)| (uri.clone(), edits.as_array().unwrap().to_vec()))
        .collect())
}

/// `text` with each `«name»` as `name`, with the cursor in the one that has it, and
/// with all of them as `new`.
fn uses(text: &str, new: &str) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();

    for (index, part) in text.split(['«', '»']).enumerate() {
        before.push_str(part);
        after.push_str(if index % 2 == 1 { new } else { part });
    }

    (before, after)
}

#[test]
fn renames_every_use_and_nothing_else() {
    let mut editor = Editor::initialized();

    for text in [
        // Locals and parameters.
        "func f() {\n    var «a‸» = 1;\n    «a» += «a»;\n    return «a»;\n}\nfunc g(a) { return a; }",
        "func f(«a», b) { return «‸a» + b; }\nconst a = 1;",
        "func f(«a‸»: int) { «a» = 2; g(«a»); }\nfunc g(a) {}",
        "func f() { for each i, «v‸» in [1] { i + «v»; } var v = 1; return v; }",
        "func f() { for (var «i‸» = 0; «i» < 3; «i»++) { «i»; } }",
        // One inside another.
        "func f() { var «a‸» = 1; { var a = 2; a; } «a»; }",
        "func f() { var a = 1; { var «a‸» = 2; «a»; } a; }",
        // One after another: the second does not see itself in its value.
        "func f() { var «a‸» = 1; var a = «a»; a; }",
        "func f() { var a = 1; var «a‸» = a; «a»; }",
        // A function does not see the names around it.
        "const «a‸» = 1;\nfunc f() { var g = func() { return «a»; }; var a = 2; a; }",
        "func f() { var «a‸» = 1; var g = func(a) { return a; }; «a»; }",
        // Functions, operations, types and modules, before and after.
        "func g() { «f»(1); [1].maps(«f»); }\nfunc «f‸»(x) {}",
        "oper «plus‸»(a, b) { return a; }\nfunc f(a, b) { return a «plus» b; }",
        "type «P‸» { func __new() { return «P»:{}; } }\ntype Q: «P» {}\n\
         func f(a: vec[«P»]) -> «P»|nil { return a as «P»; }",
        "mod «m‸» { var x = 1; }\nfunc f() { return «m»:x; }",
        "mod m { var «x‸» = 1; var y = 2; }\nfunc f(p) { m:«x» = m:y; return m.«x»; }\nconst x = m:«x»;",
        // Fields and methods.
        "type P { var «x‸»: int; func get(self) { return self.«x»; } }\n\
         func f(p: P) { p.«x» = 1; const x = P:{«x» = 2}; x.«x»; return {x = 1}; }",
        "type P { func «move‸»(self) { self.«move»(); } }\nfunc f(p: P) { p.«move»(); move(); }\nfunc move() {}",
        "type P { var x; }\ntype Q { var «x‸»; }\nfunc f(p: P, q: Q) { p.x; q.«x»; }",
        // Another name is another declaration.
        "mod m { func «area‸»() {} }\nm:«area» as size;\nfunc f() { size(); }",
        "mod m { func area() {} }\nm:area as «size‸»;\nfunc f() { «size»(); m:area(); }",
        "import(\"math\") as «math‸»;\nfunc f() { return «math»:pi; }",
        "func f() { 1 as «n‸»; return «n» as int; }",
        // What is not code.
        "const «a‸» = 1; // a\nconst b = \"a\" .. «a»; /* a */",
        // After characters of two units and of more than one byte.
        "func f(«é‸») { return \"é😀\" .. «é» .. \"😀\" .. «é»; }",
        // With an error in the file.
        "func f() { var «a‸» = 1\n    return g(«a»\n}\nfunc h(a) { return a +; }",
        "const «a‸» = 1;\r\nconst b = «a»;\r\n",
    ] {
        let (marked, expected) = uses(text, "other");

        assert_eq!(editor.rename(&marked, "other"), Ok(expected), "{text}");
    }

    // The same name changes nothing.
    let text = "const a‸ = 1;";
    assert_eq!(editor.rename(text, "a"), Ok("const a = 1;".to_string()));
}

/// Of a type and what it extends, the members with the same name are one.
#[test]
fn renames_inherited_members() {
    let mut editor = Editor::initialized();

    let text = "type A { func «go»(self) {} var x; }\n\
                type B: A { func «go»(self) {} func x(self) {} }\n\
                type C: B {}\n\
                type D: C { func «go»(self) { self.«go»(); } }\n\
                type Other { func go(self) {} }\n\
                func f(a: A, c: C, d: D, o: Other) { a.«go»(); c.«go»(); d.«go»(); o.go(); }\n";

    let (before, after) = uses(text, "run");

    // From each declaration, and from a use.
    for (at, _) in text.match_indices("«go»") {
        let before_it = uses(&text[..at], "run").0.len();
        let mut marked = before.clone();
        marked.insert(before_it, CURSOR);

        assert_eq!(editor.rename(&marked, "run"), Ok(after.clone()), "{marked}");
    }

    // `C` has both in one, although neither extends the other.
    let (marked, expected) = uses(
        "type A { var «x‸»; }\ntype B { var «x»; }\ntype C: A, B {}\ntype D: E { var x; }\ntype E {}\ntype F: E { var x; }",
        "y",
    );
    assert_eq!(editor.rename(&marked, "y"), Ok(expected));
}

const AREA: &str = "func area(side) { return side; }\nvar count = 0;\nfunc _hidden() {}\n";

fn areas(name: &str) -> PathBuf {
    let root = write_project(
        name,
        &[
            (
                "src/main.fire",
                "import(\"/shapes\") as shapes;\nfunc main() { shapes:square_area(1); area(); }\nfunc area() {}\n",
            ),
            (
                "src/shapes/mod.fire",
                "import(\"/shapes/square\") as _square;\n_square:area as square_area;\n_square:area(2);\n",
            ),
            ("src/shapes/square.fire", AREA),
            (
                "tests/deep/a.fire",
                "import(\"/shapes/square\"):area as first;\nimport(\"/shapes/square\") as s;\nfunc test_a() { s:area(1); first(1); }\n",
            ),
        ],
    );

    axol::project::canonicalize(root).unwrap()
}

#[test]
fn renames_in_all_the_files_of_the_project() {
    let mut editor = Editor::initialized();
    let root = areas("rename-files");

    let marked = AREA.replacen("area", "ar‸ea", 1);
    let changed = editor
        .rename_in(&root, "src/shapes/square.fire", &marked, "size")
        .unwrap();

    let expected = [
        (
            "src/shapes/mod.fire",
            "import(\"/shapes/square\") as _square;\n_square:size as square_area;\n_square:size(2);\n",
        ),
        ("src/shapes/square.fire", &AREA.replacen("area", "size", 1)),
        (
            "tests/deep/a.fire",
            "import(\"/shapes/square\"):size as first;\nimport(\"/shapes/square\") as s;\nfunc test_a() { s:size(1); first(1); }\n",
        ),
    ];

    let expected = expected.map(|(file, text)| (file.to_string(), text.to_string()));
    assert_eq!(changed, BTreeMap::from(expected));

    // The other name, from where it is used.
    let marked = "import(\"/shapes\") as shapes;\nfunc main() { shapes:‸square_area(1); }\n";
    let changed = editor
        .rename_in(&root, "src/main.fire", marked, "size")
        .unwrap();

    assert_eq!(
        changed.keys().collect::<Vec<_>>(),
        ["src/main.fire", "src/shapes/mod.fire"]
    );
    assert!(changed["src/shapes/mod.fire"].contains("_square:area as size;"));

    // What the editor has wins over the disk, although it was not saved.
    let module = uri_of(&root.join("src/shapes/mod.fire"));
    editor.open(&module, "\n\nimport(\"/shapes/square\"):area as other;\n");

    let answer = editor.ask_rename(
        &uri_of(&root.join("src/shapes/square.fire")),
        &AREA.replacen("area", "ar‸ea", 1),
        "size",
    );
    let edits = &changes(&answer).unwrap()[&module];

    assert_eq!(edits.len(), 1);
    assert_eq!(range_text(edits[0].get("range").unwrap()), "2:25-29");
}

#[test]
fn renames_that_are_refused() {
    let mut editor = Editor::initialized();
    let here = |line: usize| format!("'other' already exists here (untitled:rename:{line})");

    for (marked, expected) in [
        // What has no other name.
        ("func ‸main() {}", "'main' is where the program starts"),
        ("func f() { ‸throw(1); }", "'throw' is part of Axol"),
        (
            "import(\"io\") as io;\nfunc f() { io:prin‸tln(); }",
            "'println' is part of Axol",
        ),
        ("func f() { [1].‸len(); }", "'len' is part of Axol"),
        (
            "type T { func f(self) { se‸lf; } }",
            "'self' is the name that the object of a method always has",
        ),
        (
            "type T { func __‸new() {} }",
            "'__new' has a meaning for Fire, with this name",
        ),
        ("‸func f() {}", "'func' is a word of the language"),
        (
            "func f() { for e‸ach a in [1] {} }",
            "'each' is a word of the language",
        ),
        ("func f(a: in‸t) {}", "'int' is a word of the language"),
        (
            "import(\"i‸o\") as io;",
            "this is the name of a file or module, not of a declaration",
        ),
        ("const a = \"b‸c\";", "there is no name here"),
        ("// a‸b\n", "there is no name here"),
        ("func f() { 1 ‸ + 2; }", "there is no name here"),
        (
            "func f() { n‸ope; }",
            "it is not known where 'nope' is declared",
        ),
        (
            "func f(a) { a.x‸; }",
            "the type of the value is not known, so it can't be told which 'x' this is: rename it where it is declared",
        ),
        // A name that is not free, in the same place.
        ("const ‸a = 1;\nvar other = 2;", &here(2)),
        ("func f(‸a, other) {}", &here(1)),
        ("func f(other) {\n    var ‸a;\n}", &here(1)),
        ("mod m {\n    var ‸a;\n    func other() {}\n}", &here(3)),
        (
            "type T {\n    var ‸a;\n    func other(self) {}\n}",
            &here(3),
        ),
        // In another one, where one of them would hide the other.
        (
            "const ‸a = 1;\nfunc f() {\n    var other = 2;\n    a;\n}",
            &here(3),
        ),
        (
            "const other = 1;\nfunc f() {\n    var ‸a = 2;\n    other;\n}",
            &here(1),
        ),
        (
            "func f() {\n    var ‸a;\n    {\n        var other;\n        a;\n    }\n}",
            &here(4),
        ),
        // A member that the type gets from another, or gives to it.
        (
            "type A { var ‸a; }\ntype B: A {\n    var other;\n}",
            &here(3),
        ),
        (
            "type A { var other; }\ntype B: A {\n    var ‸a;\n}",
            &here(1),
        ),
        (
            "type A { var ‸a; }\ntype B { var other; }\ntype C: A, B {}",
            &here(2),
        ),
    ] {
        assert_eq!(
            editor.rename(marked, "other"),
            Err(expected.to_string()),
            "{marked}"
        );
    }

    // A name of Axol that is used there.
    assert_eq!(
        editor.rename("const ‸a = 1;\nfunc f() {\n    throw(1);\n}", "throw"),
        Err("'throw' already exists here (untitled:rename:3)".to_string())
    );

    // One that hides nothing.
    for marked in [
        "const other = 1;\nfunc f() { var ‸a = 2; a; }",
        "func f() { var ‸a; a; { var other; other; } }",
        "func f(‸a) { a; }\nfunc g(other) { other; }",
    ] {
        assert!(editor.rename(marked, "other").is_ok(), "{marked}");
    }

    for (new, expected) in [
        ("", "'' is not a valid name"),
        ("a b", "'a b' is not a valid name"),
        (" b", "' b' is not a valid name"),
        ("b;", "'b;' is not a valid name"),
        ("1b", "'1b' is not a valid name"),
        ("\"b\"", "'\"b\"' is not a valid name"),
        ("b//", "'b//' is not a valid name"),
        ("var", "'var' is a word of the language"),
        ("true", "'true' is a word of the language"),
        ("import", "'import' already has a meaning in the language"),
        ("in", "'in' already has a meaning in the language"),
        (
            "__b",
            "'__b' can't be used: names that start with '__' are the ones Fire calls",
        ),
    ] {
        assert_eq!(
            editor.rename("const ‸a = 1;", new),
            Err(expected.to_string()),
            "{new}"
        );
    }
}

#[test]
fn renames_that_are_refused_in_a_project() {
    let mut editor = Editor::initialized();
    let root = areas("rename-refused");
    let square = "src/shapes/square.fire";

    let mut refused = |file: &str, marked: &str, new: &str| {
        editor.rename_in(&root, file, marked, new).unwrap_err()
    };

    // The other files would not see it.
    let marked = AREA.replacen("area", "ar‸ea", 1);
    assert_eq!(
        refused(square, &marked, "_area"),
        "'_area' would not be seen here (src/shapes/mod.fire:2)"
    );

    assert_eq!(
        refused(square, &marked, "count"),
        "'count' already exists here (src/shapes/square.fire:2)"
    );

    assert_eq!(
        refused("src/main.fire", "func m‸ain() {}", "other"),
        "'main' is where the program starts"
    );

    // Of a library, by both ways.
    write_file(
        &root,
        "lib/axol.toml",
        "name = \"lib\"\nversion = \"0.1.0\"\n",
    );
    write_file(
        &root,
        "lib/src/mod.fire",
        "type Base { var x; }\nfunc run() {}\n",
    );
    write_file(
        &root,
        "axol.toml",
        "name = \"a\"\nversion = \"0.1.0\"\n[dependencies]\nlib = { path = \"lib\" }\n",
    );

    for marked in [
        "import(\"@lib\") as lib;\nfunc f() { lib:ru‸n(); }",
        // It is also the one of the library.
        "import(\"@lib\") as lib;\ntype T: lib:Base { var x‸; }",
    ] {
        let problem = refused("src/b.fire", marked, "other");

        assert!(
            problem.contains("is declared outside the project, in '"),
            "{problem}"
        );
    }

    write_file(&root, ".axol/git/x/src/a.fire", "");
    assert_eq!(
        refused(".axol/git/x/src/a.fire", "const ‸a = 1;", "b"),
        "'a' is declared in a library that was downloaded"
    );

    // Without its rules, the other files are not known.
    write_file(&root, "axol.toml", "nope");
    let problem = refused(square, &marked, "size");
    assert!(problem.contains("axol.toml"), "{problem}");
}

/// The range of the name, or the message.
#[test]
fn prepares_a_rename() {
    let mut editor = Editor::initialized();

    for (marked, expected) in [
        ("const é = \"😀\" .. ab‸c;\nvar abc;", Ok("0:18-21")),
        ("const é = \"😀\" .. abc‸;\nvar abc;", Ok("0:18-21")),
        ("func ‸main() {}", Err("'main' is where the program starts")),
        ("v‸ar a;", Err("'var' is a word of the language")),
    ] {
        let (text, position) = cursor(marked);
        editor.open("untitled:a", &text);

        let answer = editor.request(
            "textDocument/prepareRename",
            &format!("{{\"textDocument\":{{\"uri\":\"untitled:a\"}},\"position\":{position}}}"),
        );

        match expected {
            Ok(range) => assert_eq!(range_text(answer.get("result").unwrap()), range),

            Err(problem) => {
                assert_eq!(error_code(&answer), "-32803");
                assert_eq!(
                    answer.at(&["error", "message"]),
                    Some(&Json::string(problem))
                );
            }
        }
    }
}

#[test]
fn uses_of_a_value_that_is_not_known() {
    let marked = "type P { var ‸x; }\nfunc f(p: P, other) {\n    p.x;\n    other.x;\n    other:{x = 1};\n    other:x;\n    \"\".x;\n}\n";

    // The editor asks the person.
    let mut editor = Editor::with(
        "{\"workspace\":{\"workspaceEdit\":{\"documentChanges\":true,\"changeAnnotationSupport\":{\"groupsOnLabel\":true}}}}",
    );

    let answer = editor.ask_rename("untitled:a", marked, "y");
    let result = answer.get("result").unwrap();

    let [file] = result.get("documentChanges").unwrap().as_array().unwrap() else {
        panic!("not one file: {answer}");
    };

    assert_eq!(
        file.get("textDocument").unwrap().to_string(),
        "{\"uri\":\"untitled:a\",\"version\":1}"
    );

    let found: Vec<(String, bool)> = file
        .get("edits")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            let annotation = edit.get("annotationId");

            if let Some(id) = annotation {
                assert_eq!(
                    result
                        .at(&["changeAnnotations", id.as_str().unwrap()])
                        .unwrap()
                        .to_string(),
                    "{\"label\":\"The type of the value is not known\",\"needsConfirmation\":true}"
                );
            }

            (range_text(edit.get("range").unwrap()), annotation.is_some())
        })
        .collect();

    assert_eq!(
        found,
        [
            ("0:13-14".to_string(), false),
            ("2:6-7".to_string(), false),
            ("3:10-11".to_string(), true),
            ("4:11-12".to_string(), true),
        ]
    );

    // It can't ask: only what is certain changes, and the person is told.
    for capabilities in [
        "{}",
        "{\"workspace\":{\"workspaceEdit\":{\"changeAnnotationSupport\":{}}}}",
    ] {
        let mut editor = Editor::with(capabilities);
        let answer = editor.ask_rename("untitled:a", marked, "y");

        assert_eq!(changes(&answer).unwrap()["untitled:a"].len(), 2);

        let message = loop {
            let message = editor.receive();

            if message.get("method") == Some(&Json::string("window/showMessage")) {
                break message;
            }
        };

        assert_eq!(
            message.at(&["params", "message"]),
            Some(&Json::string(
                "2 uses were not renamed, because the type of the value is not known: see untitled:a:4"
            ))
        );
    }
}

#[test]
fn finds_the_uses_of_a_name() {
    let mut editor = Editor::initialized();
    let root = areas("references");
    let uri = uri_of(&root.join("src/shapes/square.fire"));
    let (text, position) = cursor(&AREA.replacen("area", "ar‸ea", 1));

    editor.open(&uri, &text);

    let mut found = |uri: &str, position: &str, with_declaration: bool| -> Vec<String> {
        let answer = editor.request(
            "textDocument/references",
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"position\":{position},\"context\":{{\"includeDeclaration\":{with_declaration}}}}}",
                Json::string(uri)
            ),
        );

        let locations = answer.get("result").unwrap().as_array().unwrap();

        locations
            .iter()
            .map(|location| {
                let uri = location.get("uri").unwrap().as_str().unwrap();
                let name = uri.rsplit('/').next().unwrap();

                format!("{name} {}", range_text(location.get("range").unwrap()))
            })
            .collect()
    };

    let uses = [
        "mod.fire 1:8-12",
        "mod.fire 2:8-12",
        "a.fire 0:25-29",
        "a.fire 2:18-22",
    ];

    assert_eq!(found(&uri, &position, false), uses);
    assert_eq!(
        found(&uri, &position, true),
        [&["square.fire 0:5-9"], &uses[..]].concat()
    );

    // Something of the std, and what is not certain.
    let text =
        "import(\"io\") as io;\ntype T { var print; }\nfunc f(a) { io:print(1); a.print; }\n";
    editor.open("untitled:std", text);

    let mut found = |position: &str, with_declaration: bool| -> usize {
        let answer = editor.request(
            "textDocument/references",
            &format!(
                "{{\"textDocument\":{{\"uri\":\"untitled:std\"}},\"position\":{position},\"context\":{{\"includeDeclaration\":{with_declaration}}}}}"
            ),
        );

        answer.get("result").unwrap().as_array().unwrap().len()
    };

    assert_eq!(found("{\"line\":2,\"character\":16}", false), 1);
    assert_eq!(found("{\"line\":2,\"character\":16}", true), 2);
    assert_eq!(found("{\"line\":1,\"character\":14}", true), 1);
}

#[test]
fn highlights_reading_and_writing() {
    let mut editor = Editor::initialized();

    for (marked, expected) in [
        (
            "func f() { var ‸a = 1; a = a + 1; a++; g(a); }",
            &["15-16 3", "22-23 3", "26-27 2", "33-34 3", "40-41 2"][..],
        ),
        (
            "type T { var ‸x; }\nfunc f(t: T) { t.x = t.x; T:{x = 1}; }",
            &["13-14 3", "17-18 3", "23-24 2", "29-30 3"],
        ),
        ("func f(a) { a.x‸; }", &[]),
    ] {
        let answer = editor.ask("documentHighlight", "untitled:a", marked);

        let found: Vec<String> = answer
            .as_array()
            .unwrap_or_default()
            .iter()
            .map(|use_| {
                let range = range_text(use_.get("range").unwrap());
                let (_, columns) = range.split_once(':').unwrap();

                format!("{columns} {}", use_.get("kind").unwrap())
            })
            .collect();

        assert_eq!(found, expected, "{marked}");
    }
}

#[test]
fn finds_the_symbols_of_the_project() {
    let root = areas("symbols");

    let search = |editor: &mut Editor, query: &str| -> Vec<String> {
        let answer = editor.request("workspace/symbol", &format!("{{\"query\":\"{query}\"}}"));

        answer
            .get("result")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|symbol| {
                let text = |names: &[&str]| symbol.at(names).unwrap().as_str().unwrap();
                let uri = text(&["location", "uri"]);

                format!(
                    "{} {}{}",
                    text(&["name"]),
                    uri.rsplit('/').next().unwrap(),
                    symbol
                        .get("containerName")
                        .map(|owner| format!(" {}", owner.as_str().unwrap()))
                        .unwrap_or_default()
                )
            })
            .collect()
    };

    // By an open file, whose text in the editor counts.
    let mut editor = Editor::initialized();
    assert_eq!(search(&mut editor, "area"), [""; 0]);

    editor.open(
        &uri_of(&root.join("src/main.fire")),
        "type Areas { var bigArea; func f(area) { var area; } }\n",
    );

    assert_eq!(
        search(&mut editor, "aReA"),
        [
            "area square.fire",
            "Areas main.fire",
            "bigArea main.fire Areas",
            "square_area mod.fire",
        ]
    );

    editor.open("untitled:a", &"var area;\n".repeat(300));
    assert_eq!(search(&mut editor, "").len(), 200);

    // By the folder, with no open file.
    for (name, value) in [
        ("rootUri", Json::string(uri_of(&root)).to_string()),
        (
            "workspaceFolders",
            format!(
                "[{{\"uri\":{},\"name\":\"a\"}}]",
                Json::string(uri_of(&root))
            ),
        ),
    ] {
        let mut editor = Editor::start();

        editor.request(
            "initialize",
            &format!("{{\"capabilities\":{{}},\"{name}\":{value}}}"),
        );

        assert_eq!(
            search(&mut editor, "area"),
            ["area main.fire", "area square.fire", "square_area mod.fire"]
        );
    }
}

/// Each use has a limit of its own: none is missing in a big project.
#[test]
fn finds_all_the_uses_in_a_big_project() {
    let mut editor = Editor::initialized();
    let root = areas("references-big");
    let user = format!(
        "import(\"/shapes/square\") as s;\nfunc f() {{\n{}}}\n",
        "    s:area(1);\n".repeat(500)
    );

    let files: Vec<String> = (0..8).map(|n| format!("src/shapes/f{n}.fire")).collect();

    for file in &files {
        write_file(&root, file, &user);
    }

    let marked = AREA.replacen("area", "ar‸ea", 1);
    let changed = editor
        .rename_in(&root, "src/shapes/square.fire", &marked, "size")
        .unwrap();

    for file in &files {
        assert_eq!(changed[file], user.replace("area", "size"));
    }
}

// Warnings and fixes
// ==================

#[test]
fn warnings_in_the_editor() {
    let mut editor = Editor::initialized();
    let uri = "untitled:warnings";

    let found = editor.check_all(
        uri,
        "import(\"io\") as io;\nimport(\"math\") as é;\nfunc f() {\n    \"😀\"; io:prinln(1);\n    var x = 1;\n}\n",
    );

    let shown: Vec<_> = found
        .iter()
        .map(|found| {
            assert_eq!(found.severity, "2");
            (found.message.as_str(), found.at(), found.is_unused)
        })
        .collect();

    assert_eq!(
        shown,
        [
            ("'é' is imported but never used", ("1:0", "1:20"), true),
            (
                "'io' has no 'prinln'; did you mean 'println'?",
                ("3:13", "3:19"),
                false
            ),
            ("'x' is never used", ("4:8", "4:9"), true),
        ]
    );

    // With an error of another kind they are still there, but not when the file
    // is being written.
    let found = editor.check_all(uri, "func f() { var x = nope; }\n");
    assert_eq!(found.len(), 2, "{found:?}");

    let found = editor.check_all(uri, "func f() { var x = 1; \n");
    assert_eq!(found.len(), 1, "{found:?}");

    // What the editor has of another file wins.
    let root = areas("warnings-unsaved");
    let user = uri_of(&root.join("src/shapes/user.fire"));
    let square = uri_of(&root.join("src/shapes/square.fire"));
    let text = "import(\"/shapes/square\") as s;\nfunc f() { s:fresh; s:area; }\n";

    assert_eq!(editor.check(&user, text).len(), 1);
    assert_eq!(editor.check(&square, "const fresh = 1;\n"), []);

    let found = editor.check(&user, text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].message, "'s' has no 'area'");

    // One with an error may have anything.
    editor.check(&square, "const fresh = 1\n");
    assert_eq!(editor.check(&user, text), []);
}

impl Editor {
    /// What can be done at the cursor, as the title and the text after it. Each one
    /// solves its problem and makes no other.
    fn fixes(&mut self, uri: &str, marked: &str, only: &str) -> Vec<(String, String)> {
        let (text, position) = cursor(marked);
        let before = self.check_all(uri, &text);

        let answer = self.request(
            "textDocument/codeAction",
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"range\":{{\"start\":{position},\"end\":{position}}},\
                 \"context\":{{\"diagnostics\":[]{only}}}}}",
                Json::string(uri)
            ),
        );

        let actions = answer.get("result").unwrap().as_array().unwrap().to_vec();

        actions
            .iter()
            .map(|action| {
                let title = action.get("title").unwrap().as_str().unwrap();

                let edits = action.at(&["edit", "changes", uri]).unwrap();
                let after = apply(&text, edits.as_array().unwrap());

                let solved: Vec<String> = action
                    .get("diagnostics")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .map(|problem| Diagnostic::read(problem).message)
                    .collect();

                let count = |found: &[Diagnostic], message: &str| {
                    found
                        .iter()
                        .filter(|found| found.message == message)
                        .count()
                };

                let left = self.check_all(uri, &after);

                for message in &solved {
                    assert!(count(&left, message) < count(&before, message), "{after}");
                }

                for problem in &left {
                    let message = &problem.message;

                    assert!(
                        count(&left, message) <= count(&before, message),
                        "{message}\n{after}"
                    );
                }

                (title.to_string(), after)
            })
            .collect()
    }
}

#[test]
fn fixes_of_each_problem() {
    let mut editor = Editor::initialized();
    let uri = "untitled:fixes";

    let all: &[(&str, &[(&str, &str)])] = &[
        // A module that was not imported.
        (
            "import(\"io\") as io;\n\nfunc f() { io:println(ma‸th:pi); }\n",
            &[(
                "Add import(\"math\") as math;",
                "import(\"io\") as io;\nimport(\"math\") as math;\n\nfunc f() { io:println(math:pi); }\n",
            )],
        ),
        (
            "import(\"io\") as io; // Shows.\r\nfunc f() { io:println(math‸:pi); }\r\n",
            &[(
                "Add import(\"math\") as math;",
                "import(\"io\") as io; // Shows.\r\nimport(\"math\") as math;\r\nfunc f() { io:println(math:pi); }\r\n",
            )],
        ),
        (
            "func f() { return ‸math:pi; }",
            &[(
                "Add import(\"math\") as math;",
                "import(\"math\") as math;\n\nfunc f() { return math:pi; }",
            )],
        ),
        (
            "//! About the file.\n//! More.\n\n/// F.\nfunc f() { return ‸math:pi; }",
            &[(
                "Add import(\"math\") as math;",
                "//! About the file.\n//! More.\n\nimport(\"math\") as math;\n\n/// F.\nfunc f() { return math:pi; }",
            )],
        ),
        // At the top, the import has to come before.
        (
            "const x = ‸math:pi;\nimport(\"io\") as io;\nfunc f() { io:println(x); }",
            &[(
                "Add import(\"math\") as math;",
                "import(\"math\") as math;\n\nconst x = math:pi;\nimport(\"io\") as io;\nfunc f() { io:println(x); }",
            )],
        ),
        // Another in the same line, which is a function.
        (
            "import(\"io\") as io; func f() {\n    io:println(‸math:pi);\n}",
            &[(
                "Add import(\"math\") as math;",
                "import(\"io\") as io;\nimport(\"math\") as math; func f() {\n    io:println(math:pi);\n}",
            )],
        ),
        // Similar names, the closest first.
        (
            "func f(count, counts) { return c‸ont; }",
            &[
                (
                    "Change to 'count'",
                    "func f(count, counts) { return count; }",
                ),
                (
                    "Change to 'counts'",
                    "func f(count, counts) { return counts; }",
                ),
            ],
        ),
        (
            "func f(abca, abcb, abcc, abcd) { return ‸abc; }",
            &[
                (
                    "Change to 'abca'",
                    "func f(abca, abcb, abcc, abcd) { return abca; }",
                ),
                (
                    "Change to 'abcb'",
                    "func f(abca, abcb, abcc, abcd) { return abcb; }",
                ),
                (
                    "Change to 'abcc'",
                    "func f(abca, abcb, abcc, abcd) { return abcc; }",
                ),
            ],
        ),
        (
            "func f() { thro‸(1); }",
            &[("Change to 'throw'", "func f() { throw(1); }")],
        ),
        ("func f(count) { return ‸something; }", &[]),
        ("func f(ab) { return ‸x; }", &[]),
        // A constant can't be assigned to, nor can a module.
        (
            "func f() { const count = 1; ‸cont = 2; return count; }",
            &[],
        ),
        ("func f() { ‸math = 2; }", &[]),
        (
            "func f() { var count = 1; ‸cont = 2; return count; }",
            &[(
                "Change to 'count'",
                "func f() { var count = 1; count = 2; return count; }",
            )],
        ),
        // Members.
        (
            "import(\"io\") as io;\nfunc f() { io:prin‸ln(1); }",
            &[
                (
                    "Change to 'println'",
                    "import(\"io\") as io;\nfunc f() { io:println(1); }",
                ),
                (
                    "Change to 'eprintln'",
                    "import(\"io\") as io;\nfunc f() { io:eprintln(1); }",
                ),
                (
                    "Change to 'print'",
                    "import(\"io\") as io;\nfunc f() { io:print(1); }",
                ),
            ],
        ),
        // The missing `;`.
        (
            "func f() {\n    var é = \"😀‸\"\n    return é;\n}",
            &[(
                "Add the missing ';'",
                "func f() {\n    var é = \"😀\";\n    return é;\n}",
            )],
        ),
        (
            "func f() { return 1‸ }",
            &[("Add the missing ';'", "func f() { return 1; }")],
        ),
        ("const a = 1‸", &[("Add the missing ';'", "const a = 1;")]),
        (
            "import(\"io\") as io‸\nfunc f() { io:println(1); }",
            &[(
                "Add the missing ';'",
                "import(\"io\") as io;\nfunc f() { io:println(1); }",
            )],
        ),
        // Imports that nothing uses.
        (
            "// First.\n\n/// The io.\n/// Of the std.\nimport(\"io\") as i‸o; // Shows.\nfunc f() {}\n",
            &[("Remove the unused import", "// First.\n\nfunc f() {}\n")],
        ),
        (
            "func f() {\r\n    const io = ‸import(\"io\");\r\n    return 1;\r\n}\r\n",
            &[(
                "Remove the unused import",
                "func f() {\r\n    return 1;\r\n}\r\n",
            )],
        ),
        (
            "import(\"io\") as ‸io; func f() {}",
            &[("Remove the unused import", "func f() {}")],
        ),
        (
            "func f() {} import(\"io\") as ‸io;\n",
            &[("Remove the unused import", "func f() {}\n")],
        ),
        (
            "import(\"i‸o\") as io;",
            &[("Remove the unused import", "")],
        ),
        ("const io, x = import(\"i‸o\"), 1;", &[]),
        // Only what is at the cursor.
        ("import(\"io\") as io;\nfunc f‸() { nope; }", &[]),
        ("func f() { var ‸x = 1; }", &[]),
        (
            "func import(x) { return x; }\nfunc f() { return ‸math; }",
            &[],
        ),
    ];

    for (marked, expected) in all {
        let found = editor.fixes(uri, marked, ",\"only\":[\"quickfix\"]");
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(title, text)| (title.to_string(), text.to_string()))
            .collect();

        assert_eq!(found, expected, "{marked}");
    }
}

#[test]
fn fixes_one_error_of_two() {
    let mut editor = Editor::initialized();
    let uri = "untitled:two";
    let text = "func f(count) { return cont; }\nfunc g() { return nothing; }";

    // The compiler stops at the first one, so the other shows up only later.
    editor.check(uri, text);

    let answer = editor.request(
        "textDocument/codeAction",
        "{\"textDocument\":{\"uri\":\"untitled:two\"},\"context\":{\"diagnostics\":[]},\
         \"range\":{\"start\":{\"line\":0,\"character\":24},\"end\":{\"line\":0,\"character\":24}}}",
    );

    let actions = answer.get("result").unwrap().as_array().unwrap();
    assert_eq!(actions.len(), 1);

    let edits = actions[0].at(&["edit", "changes", uri]).unwrap();
    let after = apply(text, edits.as_array().unwrap());

    assert_eq!(after, text.replace("cont;", "count;"));

    let left = editor.check(uri, &after);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].message, "unknown value 'nothing'");
}

#[test]
fn fixes_with_the_files_of_the_project() {
    let mut editor = Editor::initialized();
    let root = areas("fixes-files");

    write_file(&root, "src/math.fire", "const pi = 1;\n");
    write_file(&root, "lib/axol.toml", "name = \"math\"\nversion = \"1\"\n");
    write_file(&root, "lib/src/mod.fire", "const pi = 1;\n");
    write_file(
        &root,
        "axol.toml",
        "name = \"a\"\nversion = \"1\"\n[dependencies]\nmath = { path = \"lib\" }\n",
    );

    let mut titles = |file: &str, marked: &str| -> Vec<String> {
        let uri = uri_of(&root.join(file));
        let found = editor.fixes(&uri, marked, ",\"only\":[\"quickfix\"]");

        found.into_iter().map(|(title, _)| title).collect()
    };

    // One for each place it may be in.
    assert_eq!(
        titles("src/a.fire", "func f() { return ‸math:pi; }"),
        [
            "Add import(\"math\") as math;",
            "Add import(\"/math\") as math;",
            "Add import(\"@math\") as math;",
        ]
    );

    assert_eq!(
        titles("src/a.fire", "func f() { return ‸shapes:x; }"),
        ["Add import(\"/shapes\") as shapes;"]
    );

    // It is private to its folder.
    assert_eq!(
        titles("src/a.fire", "func f() { return ‸square:area; }"),
        [""; 0]
    );
    assert_eq!(
        titles("src/shapes/a.fire", "func f() { return ‸square:area; }"),
        ["Add import(\"/shapes/square\") as square;"]
    );
}

#[test]
fn removes_all_the_unused_imports() {
    let mut editor = Editor::initialized();
    let uri = "untitled:organize";

    let text = "/// A.\nimport(\"time\") as time;\nimport(\"io\") as io;\nimport(\"os\") as os; import(\"fs\") as fs;\n\
                import(\"path\") as path; import(\"math\") as math;\n‸func f() { io:println(math:pi); }\nimport(\"net\") as net;";

    let expected =
        "import(\"io\") as io;\n\nimport(\"math\") as math;\nfunc f() { io:println(math:pi); }\n";

    for only in [
        "",
        ",\"only\":[\"source\"]",
        ",\"only\":[\"source.organizeImports\"]",
    ] {
        assert_eq!(
            editor.fixes(uri, text, only),
            [(
                "Remove all the unused imports".to_string(),
                expected.to_string()
            )]
        );
    }

    // Nothing to do, or something else was asked for.
    assert_eq!(editor.fixes(uri, "func f() {}‸", ""), []);
    assert_eq!(editor.fixes(uri, text, ",\"only\":[\"refactor\"]"), []);
    assert_eq!(editor.fixes(uri, text, ",\"only\":[\"source.fixAll\"]"), []);
}

#[test]
fn completes_modules_that_were_not_imported() {
    let mut editor = Editor::initialized();
    let uri = "untitled:complete";

    let marked = "import(\"io\") as io;\nfunc f() { return ma‸; }\n";
    let items = editor.items(uri, marked);

    let math = items
        .iter()
        .position(|item| item_text(item) == "math||import(\"math\")")
        .expect("no math");

    // After everything else.
    assert!(
        items[math..]
            .iter()
            .all(|item| item.get("additionalTextEdits").is_some())
    );
    assert!(
        items[..math]
            .iter()
            .any(|item| item.get("additionalTextEdits").is_none())
    );

    let (text, _) = cursor(marked);
    let mut edits = vec![items[math].get("textEdit").unwrap().clone()];
    let import = items[math].get("additionalTextEdits").unwrap();
    edits.extend(import.as_array().unwrap().iter().cloned());

    assert_eq!(
        apply(&text, &edits),
        "import(\"io\") as io;\nimport(\"math\") as math;\nfunc f() { return math; }\n"
    );

    let docs = editor.request("completionItem/resolve", &items[math].to_string());
    let docs = docs.at(&["result", "documentation", "value"]).unwrap();
    assert!(!docs.as_str().unwrap().is_empty());

    // It is there already, or it is another thing, or it can't go there.
    for marked in [
        "import(\"math\") as math;\nfunc f() { return ma‸; }",
        "func f(math) { return ma‸; }",
        "func f() { return ma‸; }\nfunc g() { var math = 1; return math; }",
        "func f(x) { return x.ma‸; }",
        "import(\"io\") as io;\nfunc f() { return io:ma‸; }",
        "func f(x: ma‸) {}",
        "func import(x) {}\nfunc f() { return ma‸; }",
        "ma‸",
    ] {
        let found = editor.items(uri, marked);

        assert!(
            !found
                .iter()
                .any(|item| item_text(item).starts_with("math||import")),
            "{marked}"
        );
    }
}

// Buttons
// =======

/// An editor with the commands of the buttons.
fn with_buttons() -> Editor {
    let mut editor = Editor::start();

    let answer = editor.request(
        "initialize",
        "{\"capabilities\":{\"workspace\":{\"codeLens\":{\"refreshSupport\":true}}},\
         \"initializationOptions\":{\"runButtons\":true}}",
    );

    assert!(
        answer
            .at(&["result", "capabilities", "codeLensProvider"])
            .is_some()
    );

    editor.notify("initialized", "{}");
    editor
}

impl Editor {
    /// The buttons of `uri`: the line, the title, the command, the folder and what to
    /// run.
    fn buttons(&mut self, uri: &str, text: &str) -> Vec<String> {
        self.open(uri, text);

        let answer = self.request(
            "textDocument/codeLens",
            &format!("{{\"textDocument\":{{\"uri\":{}}}}}", Json::string(uri)),
        );

        let found = answer.get("result").unwrap().as_array().unwrap().to_vec();

        found
            .iter()
            .map(|lens| {
                let text = |path: &[&str]| lens.at(path).unwrap().as_str().unwrap().to_string();
                let arguments = lens.at(&["command", "arguments"]).unwrap();
                let arguments = arguments.as_array().unwrap();
                let folder = PathBuf::from(arguments[0].as_str().unwrap());

                format!(
                    "{} {} {} {} {}",
                    lens.at(&["range", "start", "line"]).unwrap(),
                    text(&["command", "title"]),
                    text(&["command", "command"]),
                    folder.file_name().unwrap().to_string_lossy(),
                    arguments[1]
                )
            })
            .collect()
    }
}

#[test]
fn buttons_to_run_and_test() {
    let mut editor = with_buttons();
    let root = areas("buttons");
    let folder = root.file_name().unwrap().to_string_lossy().to_string();
    let main = "import(\"io\") as io;\n\n/// It.\nfunc main() {}\nfunc f() {";

    write_file(
        &root,
        "tests/inner/axol.toml",
        "name = \"i\"\nversion = \"1\"\n",
    );

    let mut buttons = |file: &str, text: &str| {
        let path = root.join(file);

        if !path.exists() {
            write_file(&root, file, text);
        }

        editor.buttons(&uri_of(&path), text)
    };

    // With the code incomplete too.
    assert_eq!(
        buttons("src/main.fire", main),
        [format!("3 ▶ Run axol.run {folder} null")]
    );

    // It is not what runs, so there is nothing to press.
    assert_eq!(buttons("src/shapes/square.fire", main), [""; 0]);
    assert_eq!(buttons("src/main.fire", "func _main() {}"), [""; 0]);
    assert_eq!(
        buttons("src/main.fire", "type T { func main() {} }"),
        [""; 0]
    );

    let tests = "func helper() {}\nfunc test_a() {}\nfunc test_b(x) {}\nfunc test_a() {}\n\
                 func _test_c() {}\ntype T { func test_d() {} }\nconst test_e = 1;\nfunc test_f() { nope";

    assert_eq!(
        buttons("tests/deep/a.fire", tests),
        [
            format!("0 ▶ Test file axol.test {folder} \"tests/deep/a.fire\""),
            format!("1 ▶ Test axol.test {folder} \"tests/deep/a.fire::test_a\""),
            format!("7 ▶ Test axol.test {folder} \"tests/deep/a.fire::test_f\""),
        ]
    );

    assert_eq!(buttons("tests/deep/a.fire", "func main() {}"), [""; 0]);

    // `axol test` does not go there.
    assert_eq!(buttons("tests/.hidden/a.fire", tests), [""; 0]);
    assert_eq!(buttons("src/test.fire", tests), [""; 0]);
    assert_eq!(buttons(".axol/x/src/main.fire", main), [""; 0]);

    // On its own, although it is inside the project.
    assert_eq!(
        buttons("other $(x)/one two.fire", main),
        ["3 ▶ Run axol.run other $(x) \"one two.fire\""]
    );
    assert_eq!(
        buttons("other $(x)/-s.fire", main),
        ["3 ▶ Run axol.run other $(x) \"./-s.fire\""]
    );

    assert_eq!(editor.buttons("untitled:a", main), [""; 0]);
    assert_eq!(
        editor.buttons(&uri_of(&root.join("other/new.fire")), main),
        [""; 0]
    );

    write_file(&root, "axol.toml", "nope");
    assert_eq!(
        editor.buttons(&uri_of(&root.join("src/main.fire")), main),
        [""; 0]
    );
}

#[test]
fn only_who_asks_gets_buttons() {
    let mut editor = Editor::start();
    let root = areas("no-buttons");

    let answer = editor.request("initialize", "{\"capabilities\":{}}");
    let provided = answer.at(&["result", "capabilities"]).unwrap();

    assert!(provided.get("codeLensProvider").is_none());
    assert_eq!(
        editor.buttons(&uri_of(&root.join("src/main.fire")), "func main() {}"),
        [""; 0]
    );
}

#[test]
fn asks_for_the_buttons_again_when_the_manifest_changes() {
    let mut editor = with_buttons();

    for (file, asks) in [("src/a.fire", false), ("axol.toml", true)] {
        editor.notify(
            "workspace/didChangeWatchedFiles",
            &format!("{{\"changes\":[{{\"uri\":\"file:///p/{file}\",\"type\":2}}]}}"),
        );

        if asks {
            assert_eq!(
                editor.receive().get("method"),
                Some(&Json::string("workspace/codeLens/refresh"))
            );
        }
    }

    editor.send_raw("{\"jsonrpc\":\"2.0\",\"id\":\"axol-lenses\",\"result\":null}");
    editor.assert_alive();
}

// Files that move
// ===============

impl Editor {
    /// Renames these files and folders of `root` as an editor does, with what the
    /// server says, and returns the warning, if any.
    fn move_files(&mut self, root: &Path, renamed: &[(&str, &str)]) -> Option<String> {
        let files: Vec<String> = renamed
            .iter()
            .map(|(old, new)| {
                format!(
                    "{{\"oldUri\":{},\"newUri\":{}}}",
                    Json::string(uri_of(&root.join(old))),
                    Json::string(uri_of(&root.join(new)))
                )
            })
            .collect();

        let answer = self.request(
            "workspace/willRenameFiles",
            &format!("{{\"files\":[{}]}}", files.join(",")),
        );

        if let Some(Json::Object(changes)) = answer.at(&["result", "changes"]) {
            for (uri, edits) in changes {
                let path = axol::lsp::uri::file_path(uri).unwrap();
                let text = std::fs::read_to_string(&path).unwrap();

                std::fs::write(&path, apply(&text, edits.as_array().unwrap())).unwrap();
            }
        }

        for (old, new) in renamed {
            let new = root.join(new);

            std::fs::create_dir_all(new.parent().unwrap()).unwrap();
            std::fs::rename(root.join(old), new).unwrap();
        }

        // Nothing but the warning may come before the next answer.
        let id = self.next_id;
        self.next_id += 1;
        self.send_raw(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"$/ping\"}}"
        ));

        let message = self.receive();
        let warning = message.at(&["params", "message"])?.as_str()?.to_string();

        assert_eq!(
            message.get("method"),
            Some(&Json::string("window/showMessage"))
        );
        self.receive();
        Some(warning)
    }
}

/// The imports of a file, in order.
fn imports_in(root: &Path, file: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(file)).unwrap();

    text.split("import(\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_string())
        .collect()
}

/// `areas`, with one more import, and what uses it in many ways.
fn moving(name: &str) -> PathBuf {
    let root = areas(name);

    write_file(
        &root,
        "src/shapes/mod.fire",
        "import(\"/shapes/square\") as _square;\n_square:area as square_area;\n",
    );
    write_file(
        &root,
        "src/user.fire",
        "import(\"/shapes\") as shapes; import(\"io\") as _io;\n// import(\"/shapes\")\n\
         func f() {\n    _io:println(\"/shapes\", import(\"/shapes\"):square_area);\n    \
         return try import(\"/none\") else nil;\n}\n",
    );

    assert_checks(&root);
    root
}

fn assert_checks(root: &Path) {
    let output = run_axol(&["check"], root);

    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn imports_follow_a_file() {
    let mut editor = Editor::initialized();
    let root = moving("moves-file");

    assert_eq!(
        editor.move_files(
            &root,
            &[("src/shapes/square.fire", "src/shapes/a square.fire")]
        ),
        None
    );

    assert_checks(&root);
    assert_eq!(
        imports_in(&root, "src/shapes/mod.fire"),
        ["/shapes/a square"]
    );
    assert_eq!(
        imports_in(&root, "tests/deep/a.fire"),
        ["/shapes/a square", "/shapes/a square"]
    );

    // The names after `as` stay.
    let text = std::fs::read_to_string(root.join("src/shapes/mod.fire")).unwrap();
    assert!(text.starts_with("import(\"/shapes/a square\") as _square;\n"));

    // One that nothing imports, and one that does not exist.
    let before = imports_in(&root, "src/user.fire");
    editor.move_files(&root, &[("tests/deep/a.fire", "tests/b.fire")]);
    assert_eq!(imports_in(&root, "src/user.fire"), before);
    assert_checks(&root);
}

#[test]
fn imports_follow_a_folder() {
    let mut editor = Editor::initialized();
    let root = moving("moves-folder");

    assert_eq!(
        editor.move_files(&root, &[("src/shapes", "src/geo/forms")]),
        None
    );

    assert_checks(&root);
    assert_eq!(imports_in(&root, "src/main.fire"), ["/geo/forms"]);
    assert_eq!(
        imports_in(&root, "src/geo/forms/mod.fire"),
        ["/geo/forms/square"]
    );

    // Comments and strings are not imports, and one that failed is left alone.
    assert_eq!(
        std::fs::read_to_string(root.join("src/user.fire")).unwrap(),
        "import(\"/geo/forms\") as shapes; import(\"io\") as _io;\n// import(\"/shapes\")\n\
         func f() {\n    _io:println(\"/shapes\", import(\"/geo/forms\"):square_area);\n    \
         return try import(\"/none\") else nil;\n}\n"
    );
}

#[test]
fn imports_follow_a_mod_file() {
    let mut editor = Editor::initialized();
    let root = moving("moves-mod");

    // A folder that becomes a file, with another at the same time, and back.
    assert_eq!(
        editor.move_files(
            &root,
            &[
                ("src/shapes/mod.fire", "src/forms.fire"),
                ("src/shapes/square.fire", "src/square.fire"),
            ]
        ),
        None
    );

    assert_checks(&root);
    assert_eq!(imports_in(&root, "src/main.fire"), ["/forms"]);
    assert_eq!(imports_in(&root, "src/forms.fire"), ["/square"]);

    editor.move_files(&root, &[("src/forms.fire", "src/mod.fire")]);
    assert_checks(&root);
    assert_eq!(imports_in(&root, "src/main.fire"), ["/"]);

    editor.move_files(
        &root,
        &[
            ("src/mod.fire", "src/shapes/mod.fire"),
            ("src/square.fire", "src/shapes/square.fire"),
        ],
    );
    assert_checks(&root);
    assert_eq!(imports_in(&root, "src/main.fire"), ["/shapes"]);
}

#[test]
fn imports_follow_to_where_they_are_not_allowed() {
    let mut editor = Editor::initialized();
    let root = moving("moves-private");

    // It will be private to its folder. The error is shown there.
    editor.move_files(
        &root,
        &[("src/shapes/square.fire", "src/other/square.fire")],
    );
    assert_eq!(imports_in(&root, "src/shapes/mod.fire"), ["/other/square"]);

    // Nothing could be written to import these.
    let warning = editor
        .move_files(&root, &[("src/other/square.fire", "square.fire")])
        .unwrap();

    assert!(
        warning
            .starts_with("import(\"/other/square\") was not changed, because nothing can import "),
        "{warning}"
    );
    assert_eq!(
        imports_in(&root, "tests/deep/a.fire"),
        ["/other/square", "/other/square"]
    );
}

#[test]
fn the_entry_moves() {
    let mut editor = Editor::initialized();
    let root = moving("moves-entry");
    let manifest = std::fs::read_to_string(root.join("axol.toml")).unwrap();

    let warning = editor.move_files(&root, &[("src/main.fire", "src/app.fire")]);

    assert_eq!(
        warning.unwrap(),
        "the entry file moves, but axol.toml was not changed: set entry = \"src/app.fire\" in it"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("axol.toml")).unwrap(),
        manifest
    );

    // With the folder where imports start, they stay as they are.
    editor.move_files(&root, &[("src/app.fire", "src/main.fire")]);

    let warning = editor.move_files(&root, &[("src", "source")]).unwrap();
    assert!(warning.ends_with("set entry = \"source/main.fire\" in it"));

    write_file(
        &root,
        "axol.toml",
        &format!("{manifest}entry = \"source/main.fire\"\n"),
    );
    assert_checks(&root);
}

#[test]
fn moves_with_open_files() {
    let mut editor = Editor::with("{\"workspace\":{\"workspaceEdit\":{\"documentChanges\":true}}}");
    let root = moving("moves-open");
    let uri = uri_of(&root.join("src/main.fire"));

    // What is in the editor, and not on the disk, is what changes.
    editor.open(&uri, "\n\nimport(\"/shapes\") as s;\nfunc main() { s; }\n");

    let answer = editor.request(
        "workspace/willRenameFiles",
        &format!(
            "{{\"files\":[{{\"oldUri\":{},\"newUri\":{}}}]}}",
            Json::string(uri_of(&root.join("src/shapes"))),
            Json::string(uri_of(&root.join("src/é")))
        ),
    );

    let changes = answer.at(&["result", "documentChanges"]).unwrap();
    let main = changes
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change.at(&["textDocument", "uri"]) == Some(&Json::string(uri.clone())))
        .unwrap();

    assert_eq!(
        main.at(&["textDocument", "version"]),
        Some(&Json::number(1))
    );

    let edit = &main.get("edits").unwrap().as_array().unwrap()[0];
    assert_eq!(edit.get("newText"), Some(&Json::string("\"/é\"")));
    assert_eq!(edit.at(&["range", "start", "line"]), Some(&Json::number(2)));

    // Outside of a project, there is nothing to do, and nothing breaks.
    for params in [
        "{\"files\":[{\"oldUri\":\"file:///none/a.fire\",\"newUri\":\"file:///none/b.fire\"}]}",
        "{\"files\":[{\"oldUri\":\"untitled:a\"}]}",
        "{}",
    ] {
        let answer = editor.request("workspace/willRenameFiles", params);
        assert_eq!(answer.get("result"), Some(&Json::Null));
    }
}

#[cfg(unix)]
#[test]
fn imports_follow_a_link() {
    let mut editor = Editor::initialized();
    let root = moving("moves-link");

    std::os::unix::fs::symlink(root.join("src/shapes"), root.join("src/link")).unwrap();
    write_file(&root, "src/by.fire", "import(\"/link\") as l;\n");

    editor.move_files(&root, &[("src/link", "src/link2")]);
    assert_eq!(imports_in(&root, "src/by.fire"), ["/link2"]);
    assert_eq!(imports_in(&root, "src/main.fire"), ["/shapes"]);
    assert_checks(&root);
}

// What is inferred: see `lsp::infer`.

/// The types and functions that the code of these tests uses.
const TYPES: &str = "import(\"fs\") as fs;
type Point {
    var x: int;
    var y: int;
    func __new(x, y) { return Point:{x = x, y = y}; }
    func __add(self, other) { return \"sum\"; }
    func __less(self, other) { return 1.5; }
    func __not(self) { return 1b; }
    func __negate(self) { return Other:{}; }
    func __concat(self, other) { return 1; }
    func __and(self, other) { return 2u; }
    func len(self) { return self.x; }
    func me(self) { return self; }
}
type Child: Point {}
type Other { var o = 1; }
func integer() -> int { return 1; }
func text() { return \"a\"; }
func maybe() { if fs:exists(\"a\") { return Point(1, 2); } }
func anything() -> any { return 1; }
func open_it(p) { return p; }
func __unused() {}
";

impl Editor {
    /// The code that the hover shows at the `‸`, which is after `TYPES` in a function.
    fn inferred_in(&mut self, code: &str) -> String {
        self.inferred(&format!("{TYPES}func main() {{ {code} }}\n"))
    }

    fn inferred(&mut self, marked: &str) -> String {
        let shown = self.hover("untitled:inferred", marked);

        code_of(&shown)
    }
}

/// The code of a hover, without the documentation.
fn code_of(shown: &str) -> String {
    let code = shown.strip_prefix("```fire\n").unwrap_or(shown);

    code.split("\n```").next().unwrap().to_string()
}

/// Asserts the type of `v` in each `var v = ...;`. An empty one is not known.
fn assert_types(cases: &[(&str, &str)]) {
    let mut editor = Editor::initialized();

    for (value, expected) in cases {
        let found = editor.inferred_in(&format!("var ‸v = {value};"));

        let expected = match *expected {
            "" => "var v".to_string(),
            expected => format!("var v: {expected}"),
        };

        assert_eq!(found, expected, "{value}");
    }
}

/// Asserts what the hover shows at the `‸` of each code.
fn assert_inferred(cases: &[(&str, &str)]) {
    let mut editor = Editor::initialized();

    for (code, expected) in cases {
        assert_eq!(editor.inferred_in(code), *expected, "{code}");
    }
}

#[test]
fn inferred_literals() {
    assert_types(&[
        ("1", "int"),
        ("1u", "uint"),
        ("1b", "byte"),
        ("1.5", "f32"),
        ("1.5f64", "f64"),
        ("\"a\"", "string"),
        ("true", "bool"),
        ("false", "bool"),
        ("nil", "nil"),
        ("(func(a) { return a; })", "func"),
        ("int", "type"),
        ("type Point", "type"),
        ("(1)", "int"),
        ("-1", "int"),
        ("[1, 2]", "vec[int]"),
        ("[1, \"a\"]", "vec[int|string]"),
        ("[nil, 1]", "vec[int|nil]"),
        ("[[1], [\"a\"]]", "vec[vec[int]|vec[string]]"),
        ("[]", "vec"),
        ("[1, nope]", "vec"),
        ("{\"a\" = 1}", "map[string -> int]"),
        ("{1 = \"a\", \"b\" = nil}", "map[int|string -> string|nil]"),
        ("{}", "map"),
        ("{\"a\" = nope}", "map"),
        ("[Point(1, 2)]", "vec[Point]"),
    ]);
}

#[test]
fn inferred_constructions() {
    assert_types(&[
        ("Point(1, 2)", "Point"),
        ("Point:{x = 1, y = 2}", "Point"),
        ("Child:{x = 1, y = 2}", "Child"),
        // The `__new` that it inherits makes the other one.
        ("Child(1, 2)", "Point"),
        ("Other()", ""),
    ]);
}

#[test]
fn inferred_operators() {
    assert_types(&[
        ("7 / 2", "int"),
        ("1u * 2u", "uint"),
        ("1b % 2b", "byte"),
        ("1.5 - 1.0", "f32"),
        ("2 ** 3", "int"),
        // Only the left decides.
        ("1 + nope", "int"),
        ("1 + nope(2)[3].x * -4", "int"),
        ("nope + 1", ""),
        ("\"a\" .. nope", "string"),
        ("\"a\" .. \"b\" .. \"c\"", "string"),
        ("1 .. \"a\"", ""),
        ("nil + 1", ""),
        // An object gives what its method returns.
        ("Point(1, 2) + 1", "string"),
        ("Point(1, 2) < 1", "f32"),
        ("Point(1, 2) .. 1", "int"),
        ("Point(1, 2) & 1", "uint"),
        ("!Point(1, 2)", "byte"),
        ("-Point(1, 2)", "Other"),
        ("Point(1, 2) - 1", ""),
        ("Point(1, 2) > 1", ""),
        ("Point(1, 2) < 1 < 2", ""),
        // Comparisons.
        ("nope == 1", "bool"),
        ("Point(1, 2) != 1", "bool"),
        ("1 < nope", "bool"),
        ("1 < 2 <= 3", "bool"),
        ("nope < 1", ""),
        ("nope >= 1", ""),
        ("!true", "bool"),
        ("!nope", ""),
        // They may give the value on the right.
        ("true && false", "bool"),
        ("1 < 2 || 3 == 4", "bool"),
        ("true && 1", ""),
        ("false || nope", ""),
        ("true & false", "bool"),
        ("true | false", "bool"),
        ("nope & true", ""),
        // Operations between two values.
        ("nope is Point", "bool"),
        ("nope impls Point", "bool"),
        ("nope as uint", "uint"),
        ("nope as vec", "vec"),
        ("nope as Point", "Point"),
        ("nope as any", ""),
        // The precedence.
        ("1 + 1.5 as int", "int"),
        ("1.5 + 1 as f32", "f32"),
        ("(1 + 1) as f64", "f64"),
        ("1 as f64 + 1.0f64", "f64"),
        ("-1 as uint", "uint"),
        ("-2.0 ** 2 as f32", "f32"),
        ("1 + 2 == 3", "bool"),
        ("\"a\" .. 1 is string", "bool"),
        ("1 + 1 is int && true", "bool"),
        ("2 * 3 + 4 .. \"a\" == nope", "bool"),
    ]);

    let mut editor = Editor::initialized();

    for (code, expected) in [
        (
            "oper plus(a, b) { return 1.5; } func f() { var ‸v = nope plus 1; }",
            "var v: f32",
        ),
        (
            "oper plus(a, b) -> uint { return 1.5; } func f() { var ‸v = nope plus 1 + 2; }",
            "var v: uint",
        ),
        (
            "mod m { oper plus(a, b) { return \"\"; } } func f() { var ‸v = 1 m:plus 1; }",
            "var v: string",
        ),
        ("func f() { var ‸v = 1 nope 1; }", "var v"),
        // One that the file declares.
        (
            "oper is(a, b) { return 1; } func f() { var ‸v = 1 is int; }",
            "var v: int",
        ),
    ] {
        assert_eq!(editor.inferred(code), expected, "{code}");
    }
}

#[test]
fn inferred_try() {
    assert_types(&[
        ("try integer()", "int|nil"),
        ("try integer() else 1.5", "int|f32"),
        ("try integer() else 1", "int"),
        ("try integer() else -1", "int"),
        ("try integer() else nil", "int|nil"),
        ("try integer() else 0 == 0", "bool"),
        ("try anything()", ""),
        ("try integer() else nope", ""),
        ("try throw(\"a\") else 5", "int"),
        ("try 1 is int else 5", "bool|int"),
        ("try fs:open(\"a\", \"read\")", "fs:File|nil"),
    ]);
}

#[test]
fn inferred_indices_and_calls() {
    assert_types(&[
        ("\"abc\"[1]", "string"),
        ("[1, 2][0]", "int"),
        ("[1, \"a\"][0]", "int|string"),
        ("{\"a\" = 1.5}[\"a\"]", "f32"),
        ("[][0]", ""),
        ("nope[0]", ""),
        ("Point(1, 2)[0]", ""),
        ("integer()", "int"),
        ("text()", "string"),
        ("text().len()", "int"),
        ("\"x\".len()", "int"),
        ("\"a,b\".split(\",\")", "vec[string]"),
        ("\"a,b\".split(\",\")[0].len()", "int"),
        ("Point(1, 2).x", "int"),
        ("Point(1, 2).len()", "int"),
        ("Point(1, 2).me().me()", "Point"),
        ("maybe()", "Point|nil"),
        // Of `T|nil`, only `T` has members.
        ("maybe().x", "int"),
        ("fs:open(\"a\", \"read\")", "fs:File"),
        ("fs", ""),
        // `any`, in the std and in the file.
        ("[1].pop()", ""),
        ("{\"a\" = 1}.get(\"a\")", ""),
        ("anything()", ""),
        ("open_it(1)", ""),
        ("nope()", ""),
        ("nope.x", ""),
        ("1.x", ""),
    ]);
}

#[test]
fn inferred_from_all_the_values() {
    assert_inferred(&[
        ("var ‸a = 10; a = \"x\";", "var a: int|string"),
        // The same in all the uses.
        ("var a = 10; a = \"x\"; f(‸a);", "var a: int|string"),
        ("var a = 10; ‸a = \"x\";", "var a: int|string"),
        ("var a = 10; if a == nil { ‸a; }", "var a: int"),
        ("var ‸p = nil; p = Point(1, 2);", "var p: Point|nil"),
        ("var ‸a; ", "var a: nil"),
        ("var ‸a; a = 1;", "var a: int|nil"),
        ("var ‸a = 1; a = nope;", "var a"),
        ("var ‸a = nope; a = 1;", "var a"),
        (
            "var ‸a = 1; if true { loop { a = 1.5; } }",
            "var a: int|f32",
        ),
        ("var ‸a = Point(1, 2); a += 1;", "var a: Point|string"),
        ("var ‸a = 1.5; a += nope;", "var a: f32"),
        ("var ‸a = 1; a++; a--;", "var a: int"),
        ("var ‸a = nil; a += 1;", "var a: nil"),
        ("var ‸a = nope; a += 1;", "var a"),
        ("var ‸a, b = 1, \"x\"; a, b = 1.5, 2;", "var a: int|f32"),
        ("var a, ‸b = 1, \"x\"; a, b = 1.5, 2;", "var b: string|int"),
        ("var a, ‸b = 1; ", "var b: nil"),
        (
            "var v = [1]; var ‸a = 2; v[0], a = 1, \"x\";",
            "var a: int|string",
        ),
        ("const a, ‸b = 1, \"x\";", "const b: string = \"x\""),
        ("1 + 1 as ‸a;", "var a: int"),
        ("integer() as ‸a, b;", "var a: int"),
        ("integer() as a, ‸b;", "var b: nil"),
        ("func() { return 1; }() as ‸a;", "var a"),
        ("for (var ‸i = 0; i < 3; i++) {}", "var i: int"),
        ("for (var ‸i = 0; i < 3; i = i as f64) {}", "var i: int|f64"),
        // The hint always wins, even if the value is something else.
        ("var ‸b: uint = \"a\"; b = 1;", "var b: uint"),
        ("var b: Point|nil = nope; const ‸c = b.x;", "const c: int"),
        ("var b: any = 1; const ‸c = (b);", "const c"),
        ("var b: vec[int] = nope; const ‸c = b[0];", "const c: int"),
        (
            "var b: map[int -> Point] = nope; const ‸c = b[0];",
            "const c: Point",
        ),
        // What is pushed is not seen.
        ("var ‸v = [1]; v.push(\"x\");", "var v: vec[int]"),
        (
            "var v = [1]; v.push(\"x\"); v[0] = \"x\"; const ‸x = v;",
            "const x: vec[int] = v\nvar v: vec[int]",
        ),
        // A `vec` of anything has the others in it.
        ("var ‸v = []; v = [1];", "var v: vec"),
        ("var ‸v = [1]; v = [\"a\"];", "var v: vec[int]|vec[string]"),
        // Another one with the same name.
        (
            "var ‸a = 1; if true { var a = \"x\"; a = 2.5; }",
            "var a: int",
        ),
        (
            "var a = 1; if true { var ‸a = \"x\"; a = 2.5; } a = nil;",
            "var a: string|f32",
        ),
        (
            "var a = 1; const f = func() { var ‸a = \"x\"; };",
            "var a: string",
        ),
        (
            "var ‸a = 1; const f = func(a) { a = \"x\"; };",
            "var a: int",
        ),
        (
            "var a = 1; const b = a; var a = \"x\"; const ‸c = b;",
            "const c: int = b\nvar a: int",
        ),
    ]);
}

#[test]
fn inferred_for_each() {
    assert_inferred(&[
        ("for each ‸v in [1, \"a\"] {}", "v: int|string"),
        ("for each v in [1] { ‸v; }", "v: int"),
        ("for each ‸i, v in [\"a\"] {}", "i: int"),
        ("for each i, ‸v in [\"a\"] {}", "v: string"),
        ("for each ‸k, v in {\"a\" = 1} {}", "k: string"),
        ("for each k, ‸v in {\"a\" = 1} {}", "v: int"),
        ("for each ‸v in {\"a\" = 1} {}", "v: int"),
        ("for each ‸i, v in nope.lines() {}", "i"),
        ("for each ‸i, v in [] {}", "i: int"),
        ("for each i, ‸v in [] {}", "v"),
        ("for each ‸v in nope {}", "v"),
        ("for each ‸v in Point(1, 2) {}", "v"),
        (
            "for each p in [Point(1, 2)] { const ‸x = p.x; }",
            "const x: int",
        ),
    ]);
}

#[test]
fn inferred_members() {
    let mut editor = Editor::initialized();

    for (code, expected) in [
        ("type T { var ‸a = 1; }", "var a: int"),
        // All the values that the file gives to a member with the name.
        (
            "type T { var ‸a = 1; } func f(t) { t.a = \"x\"; }",
            "var a: int|string",
        ),
        (
            "type T { var ‸a; } func f() { T:{a = 1.5}; }",
            "var a: f32|nil",
        ),
        (
            "type T { var a; } func f(t: T) { T:{b = [1, 2], a = 1.5}; t.‸a; }",
            "var a: f32|nil",
        ),
        ("type T { var ‸a = 1; } func f(t) { t.a = nope; }", "var a"),
        ("type T { var ‸a = 1; } func f() { T:{a = nope}; }", "var a"),
        ("type T { var ‸a = 1; } func f(t) { t.a++; }", "var a: int"),
        // Another file gives it something.
        ("type T { var ‸a; }", "var a"),
        ("type T { var ‸a = nil; }", "var a"),
        (
            "type T { var ‸a: int; } func f(t) { t.a = 1.5; }",
            "var a: int",
        ),
        (
            "type T { const ‸a = 1; } func f(t) { t.a = 1.5; }",
            "const a: int = 1",
        ),
        // The members of a `mod`.
        ("mod m { const ‸a = 1.5; }", "const a: f32 = 1.5"),
        (
            "mod m { var ‸a = 1; } func f() { m:a = \"x\"; }",
            "var a: int|string",
        ),
        (
            "mod m { func g() { return 1; } } func f() { var ‸v = m:g(); }",
            "var v: int",
        ),
        // Parameters.
        ("func f(‸a) { a = 1; }", "a"),
        ("func f(a) { var ‸b = a; }", "var b"),
        ("func f(a: string) { var ‸b = a; }", "var b: string"),
        ("func f(a...: int) { var ‸b = a; }", "var b: vec[int]"),
        ("func f(‸a...) { }", "a..."),
        ("type T { func f(‸self) {} }", "self: T"),
        (
            "type T { var a = 1; func f(self) { var ‸b = self.a; } }",
            "var b: int",
        ),
        ("type T { func f(a, ‸self) {} }", "self"),
        ("func f(‸self) {}", "self"),
        // One that an object may have changed.
        (
            "type T { func f(self) { return 1; } } func g(t: T) { t.f = nope; var ‸a = t.f(); }",
            "var a",
        ),
        // The top of the file.
        ("var ‸a = 1; func f() { a = \"x\"; }", "var a: int|string"),
        ("var ‸a = 1; var a = \"x\";", "var a"),
        // A local with the same name.
        (
            "var ‸a = 1; func f() { var a = 2; a = \"x\"; }",
            "var a: int",
        ),
    ] {
        assert_eq!(editor.inferred(code), expected, "{code}");
    }
}

#[test]
fn inferred_returns() {
    let mut editor = Editor::initialized();

    for (code, expected) in [
        (
            "func ‸soma(a: int, b: int) { return a + b; }",
            "func soma(a: int, b: int) -> int",
        ),
        ("func ‸f() -> uint { return 1; }", "func f() -> uint"),
        // The same in a use.
        (
            "func f() { return 1; } func g() { ‸f(); }",
            "func f() -> int",
        ),
        (
            "func ‸f(a) { if a { return 1; } return \"a\"; }",
            "func f(a) -> int|string",
        ),
        // The end can be reached.
        ("func ‸f(a) { if a { return 1; } }", "func f(a) -> int|nil"),
        ("func ‸f(a) { loop { return 1; } }", "func f(a) -> int|nil"),
        (
            "func ‸f(a) { if a { return; } return 1; }",
            "func f(a) -> int|nil",
        ),
        ("func ‸f(a) { return 1; f(); }", "func f(a) -> int|nil"),
        // It can't.
        (
            "func ‸f(a) { if a { return 1; } throw(\"b\"); }",
            "func f(a) -> int",
        ),
        (
            "func ‸f(a) { if a { return 1; } else if !a { return 2.5; } else { throw(\"b\"); } }",
            "func f(a) -> int|f32",
        ),
        (
            "func ‸f(a) { if a { return 1; } else if !a { return 2.5; } }",
            "func f(a) -> int|f32|nil",
        ),
        (
            "func ‸f(a) { if a { return 1; } else { g(); } }",
            "func f(a) -> int|nil",
        ),
        (
            "func ‸f(a) { if a { if a { return 1; } else { return 2; } } else { return 3; } }",
            "func f(a) -> int",
        ),
        // Another `throw` may do anything.
        (
            "func throw(a) {} func ‸f(a) { if a { return 1; } throw(\"b\"); }",
            "func f(a) -> int|nil",
        ),
        (
            "func ‸f(a) { if a { return 1; } throw(\"b\").c; }",
            "func f(a) -> int|nil",
        ),
        // Only `nil`, or not known.
        ("func ‸f() {}", "func f()"),
        ("func ‸f() { return; }", "func f()"),
        ("func ‸f(a) { return a; }", "func f(a)"),
        ("func ‸f(a) { if a { return 1; } return a; }", "func f(a)"),
        // Those of the functions inside it are not its.
        (
            "func ‸f() { const g = func() { return 1; }; return \"a\"; }",
            "func f() -> string",
        ),
        ("func ‸f() { func g() { return 1; } }", "func f()"),
        // Itself.
        (
            "func ‸f(n) { if n == 0 { return 1; } return n * f(n - 1); }",
            "func f(n)",
        ),
        (
            "func ‸f(n) { if n == 0 { return 1; } return f(n - 1) * n; }",
            "func f(n) -> int",
        ),
        ("func ‸f(n) { return f(n - 1); }", "func f(n)"),
        (
            "func ‸f(n) { if n { return 1; } return g(n); } func g(n) { if n { return \"a\"; } return f(n); }",
            "func f(n) -> int|string",
        ),
        // Other ways to declare one.
        (
            "const ‸f = func(x) { return 1; };",
            "const f = func(x) -> int",
        ),
        (
            "const f = func(x) { return 1; }; const ‸a = f(1);",
            "const a: int",
        ),
        ("oper ‸plus(a, b) { return 1; }", "oper plus(a, b) -> int"),
        (
            "type T { func ‸f(self) { return self; } }",
            "func f(self) -> T",
        ),
        // Another name of one.
        (
            "func f(a) { return 1; }\nf as g;\nfunc h() { ‸g(1); }",
            "f as g\nfunc f(a) -> int",
        ),
        (
            "func f(a) { return 1; }\nf as g;\nfunc h() { var ‸b = g(1); }",
            "var b: int",
        ),
    ] {
        assert_eq!(editor.inferred(code), expected, "{code}");
    }
}

#[test]
fn inferred_in_circles() {
    assert_inferred(&[
        ("var ‸x = 1; x = x * 2;", "var x: int"),
        ("var ‸x = 1; x = -x; x = (x);", "var x: int"),
        (
            "var ‸a = 1; var b = \"x\"; a = b; b = a;",
            "var a: int|string",
        ),
        (
            "var a = 1; var ‸b = \"x\"; a = b; b = a;",
            "var b: string|int",
        ),
        (
            "var ‸a = 1; var b = a; var c = b; a = c; c = 1.5;",
            "var a: int|f32",
        ),
        ("var ‸a = nil; a = a + 1; a = 5;", "var a: int|nil"),
        // It would never end.
        ("var ‸x = 1; x = [x];", "var x"),
        ("var ‸x = nil; x = {\"a\" = x};", "var x"),
    ]);

    let mut editor = Editor::initialized();

    for (code, expected) in [
        ("const ‸a = b; const b = a;", "const a = b\nconst b = a"),
        ("var ‸a = b + 1; var b = a + 1;", "var a"),
        (
            "func ‸f() { return g(); } func g() { return f(); }",
            "func f()",
        ),
        (
            "type T { var ‸a = 1; func f(self) { self.a = self.a + 1; } }",
            "var a: int",
        ),
    ] {
        let found = editor.inferred(code);

        assert!(expected.starts_with(&found), "{code}: {found}");
    }

    // Between files.
    let root = write_project(
        "lsp-inferred-circle",
        &[
            ("src/main.fire", MAIN),
            (
                "src/a.fire",
                "import(\"/b\") as b;\nfunc even(n) {\n    if n == 0 { return true; }\n    return b:odd(n - 1);\n}\n",
            ),
            (
                "src/b.fire",
                "import(\"/a\") as a;\nfunc odd(n) {\n    if n == 0 { return 1; }\n    return a:even(n - 1);\n}\n",
            ),
        ],
    );
    let uri = uri_of(&root.join("src/main.fire"));
    let marked = "import(\"/a\") as a;\nfunc main() { var ‸x = a:even(1); }";

    assert_eq!(code_of(&editor.hover(&uri, marked)), "var x: bool|int");
}

#[test]
fn inferred_in_other_files() {
    let mut editor = Editor::initialized();

    let root = write_project(
        "lsp-inferred-files",
        &[
            ("src/main.fire", MAIN),
            (
                "src/geo/mod.fire",
                "/// How many.\nvar total = 10;\n\
                 type Point { var x = 1.5; func __new() { return Point:{}; } }\n\
                 type _Hidden { var h = 1; }\n\
                 mod inner { type Deep { var d = 1; } var changes = 1; const fixed = 1; }\n\
                 func make() { return Point(); }\n\
                 func hidden() { return _Hidden:{}; }\n\
                 func both() { if total > 1 { return Point(); } return [inner:Deep:{}]; }\n",
            ),
        ],
    );
    let geo = root.join("src/geo/mod.fire");
    let main = uri_of(&root.join("src/main.fire"));

    let mut ask = |code: &str| {
        let start = "import(\"/geo\") as g;\nimport(\"/geo\"):Point as Dot;\n";

        code_of(&editor.hover(&main, &format!("{start}{code}")))
    };

    for (code, expected) in [
        ("func f() { g:‸total; }", "var total: int"),
        ("func f() { g:‸make(); }", "func make() -> Dot"),
        ("func f() { var ‸p = g:make(); }", "var p: Dot"),
        ("func f() { g:make().‸x; }", "var x: f32"),
        // No name leads to it.
        ("func f() { var ‸p = g:hidden(); }", "var p: _Hidden"),
        (
            "func f() { var ‸p = g:both(); }",
            "var p: Dot|vec[g:inner:Deep]",
        ),
        // The name it has is of something else there.
        (
            "func f() { var Dot = 1; var ‸p = g:make(); }",
            "var p: g:Point",
        ),
        // Any file can change it.
        ("func f() { g:inner:‸changes; }", "var changes"),
        ("func f() { g:inner:‸fixed; }", "const fixed: int = 1"),
    ] {
        assert_eq!(ask(code), expected, "{code}");
    }

    // What is in the editor, and not saved, is what counts.
    let uri = uri_of(&geo);
    editor.open(
        &uri,
        "var total = \"new\";\nfunc make() { return [total]; }\n",
    );

    let marked = "import(\"/geo\") as g;\nfunc main() { var ‸a = g:make(); }";
    assert_eq!(code_of(&editor.hover(&main, marked)), "var a: vec[string]");

    editor.close(&uri);
    assert!(editor.hover(&main, marked).contains("var a: g:Point\n"));

    // A library.
    let game = uri_of(&examples_dir().join("libraries/game/src/main.fire"));
    let marked = "import(\"@vec2\") as vec2;\nfunc main() { var ‸a = vec2:Vec2(1.0, 2.0); }";

    assert_eq!(code_of(&editor.hover(&game, marked)), "var a: vec2:Vec2");
}

#[test]
fn inferred_only_where_nothing_was_shown() {
    let mut editor = Editor::initialized();

    for (code, expected) in [
        ("import(\"io\") as ‸io;", "import(\"io\") as io"),
        ("const ‸io = import(\"io\");", "const io = import(\"io\")"),
        ("var ‸io = import(\"io\");", "var io = import(\"io\")"),
        ("type T {} const ‸U = T;", "const U = T\ntype T"),
        ("const ‸T = type { var x = 1; };", "const T = type"),
        ("func f(a) {} var ‸g = f;", "var g\nfunc f(a)"),
        // The documentation stays below.
        ("/// D.\nvar ‸x = 1;", "var x: int"),
    ] {
        assert_eq!(editor.inferred(code), expected, "{code}");
    }

    assert_eq!(
        editor.hover("untitled:docs", "/// D.\nvar ‸x = 1;"),
        shown("var x: int", "D.")
    );
}

#[test]
fn inferred_in_incomplete_files() {
    let mut editor = Editor::initialized();

    for (code, expected) in [
        ("func f() { var ‸a = ; }", "var a"),
        ("func f() { var ‸a = 1 + ; }", "var a"),
        ("func f() { var ‸a = 1; a = ; }", "var a"),
        ("func f() { var ‸a = 1; a = \n}", "var a"),
        ("func f() { var ‸a = 1; a += ; }", "var a"),
        ("func f() { var ‸a = [1, ; }", "var a"),
        ("func f() { var ‸a = g(; }", "var a"),
        ("func f() { var ‸a = 1; if a { ", "var a: int"),
        ("func f() { var ‸a = 1\n", "var a: int"),
        ("func f() { var b = 1; b. \n var ‸a = 1.5; }", "var a: f32"),
        ("func ‸f() { return 1; ", "func f()"),
        ("func ‸f() { return 1; } func g( {", "func f() -> int"),
        ("func f() { for each ‸v in  {} }", "v"),
        ("type T { var ‸a = 1; } func f() { T:{a = }; }", "var a"),
    ] {
        assert_eq!(editor.inferred(code), expected, "{code}");
    }

    editor.assert_alive();
}

#[test]
fn inferred_types_have_members() {
    let mut editor = Editor::with_label_offsets();

    // The hover and the definition of `x.name`.
    for (code, owner) in [
        ("var p = maybe(); p.‸len();", "Point"),
        ("var p = nil; p = Point(1, 2); p.‸len();", "Point"),
        ("for each p in [Point(1, 2)] { p.‸len(); }", "Point"),
        (
            "const f = try fs:open(\"a\", \"read\"); f.‸close();",
            "File",
        ),
        ("var s = text(); s = \"b\"; s.‸len();", "string"),
        // More than one, or none.
        ("var p = Point(1, 2); p = \"a\"; p.‸len();", ""),
        ("var p = 1; p.‸len();", ""),
        ("var p = Point(1, 2); p = nope; p.‸len();", ""),
    ] {
        let shown = editor.hover(
            "untitled:members",
            &format!("{TYPES}func main() {{ {code} }}"),
        );

        let found = shown
            .split_once("Method of `")
            .map_or("", |(_, rest)| rest.split('`').next().unwrap());

        assert_eq!(found, owner, "{code}: {shown}");
    }

    let marked = format!("{TYPES}func main() {{ var p = maybe(); p.‸len(); }}");
    let (uri, _) = editor.definition("untitled:members", &marked).unwrap();
    assert_eq!(uri, "untitled:members");

    // What comes after the `.`, and the arguments. A line is incomplete while it is
    // written, and what is below it still counts.
    for (code, expected) in [
        ("var p = maybe(); p.‸", "me"),
        ("var p = nil; p = Point(1, 2); p.‸", "me"),
        ("for each p in [Point(1, 2)] { p.‸ }", "me"),
        ("var f = try fs:open(\"a\", \"read\"); f.‸", "read_line"),
        ("var v = [1]; v = [\"a\", 1]; v.‸", "push"),
        ("var p = Point(1, 2); p = \"a\"; p.‸", ""),
        ("var p = 1; p.‸", ""),
    ] {
        let labels = editor.labels(
            "untitled:members",
            &format!("{TYPES}func main() {{ {code}\n}}\n"),
        );

        // When it is not known, all the methods there are.
        let is_known = !has(&labels, "cancel") && !labels.is_empty();

        assert_eq!(is_known, !expected.is_empty(), "{code}: {labels:?}");
        assert!(expected.is_empty() || has(&labels, expected), "{code}");
    }

    for (code, expected) in [
        ("var p = maybe(); p.__add(‸", "(other)"),
        ("var f = try fs:open(\"a\", \"read\"); f.write(‸", "text"),
        ("var p = Point(1, 2); p = \"a\"; p.__add(‸", ""),
    ] {
        let found = editor.arguments(
            "untitled:members",
            &format!("{TYPES}func main() {{ {code}); }}\n"),
        );

        let found = found.replace(['«', '»'], "");

        assert_eq!(found.is_empty(), expected.is_empty(), "{code}: {found}");
        assert!(found.contains(expected), "{code}: {found}");
    }

    // What renaming needs is certain, and this is not.
    let (text, at) = cursor(&marked);
    editor.open("untitled:rename", &text);

    let params = format!("{{\"textDocument\":{{\"uri\":\"untitled:rename\"}},\"position\":{at}}}");
    let answer = editor.request("textDocument/prepareRename", &params);

    assert!(!answer.to_string().contains("placeholder"), "{answer}");
}

#[test]
fn hard_code_to_infer() {
    let mut editor = Editor::initialized();

    let many = |line: &dyn Fn(usize) -> String, count: usize| -> String {
        (0..count).map(line).collect::<Vec<_>>().join("\n")
    };

    let assigned = many(&|n| format!("a = a + {n};"), 1000);
    let sum = many(&|n| format!("{n} +"), 10_000);
    let concat = many(&|n| format!("{n} == 1 &&"), 10_000);
    let chain = many(&|n| format!("func f{n}() {{ return f{}(); }}", n + 1), 3000);
    let vars = many(&|n| format!("var v{n} = v{};", n + 1), 3000);
    let circle = many(
        &|n| format!("func g{n}() {{ return g{}(); }}", (n + 1) % 500),
        500,
    );
    let nested = "(".repeat(5000);
    let closed = ")".repeat(5000);
    let nots = "!".repeat(5000);
    let lists = "[".repeat(5000);
    let ends = "]".repeat(5000);

    for (code, expected) in [
        (
            format!("func f() {{ var ‸a = 1; {assigned} }}"),
            "var a: int",
        ),
        (format!("var ‸a = {sum} 1;"), "var a: int"),
        (format!("var ‸a = {concat} true;"), "var a: bool"),
        // Too far away.
        (
            format!("{chain} func f3000() {{ return 1; }} var ‸a = f0();"),
            "var a",
        ),
        (
            format!("{chain} func f3000() {{ return 1; }} var ‸a = f2990();"),
            "var a: int",
        ),
        (format!("{vars} var v3000 = 1; var ‸a = v0 + 1;"), "var a"),
        (format!("{circle} var ‸a = g0();"), "var a"),
        (format!("var ‸a = {nested}1{closed};"), "var a"),
        (format!("var ‸a = {nots}true;"), "var a"),
        (
            format!("var ‸a = {lists}1{ends};"),
            "var a: vec[vec[vec[vec]]]",
        ),
    ] {
        let start = std::time::Instant::now();
        let found = editor.inferred(&code);
        let shown: String = code.chars().take(80).collect();

        assert_eq!(found, expected, "{shown}");
        assert!(start.elapsed().as_secs() < 10, "{shown}");
    }

    editor.assert_alive();
}

#[test]
fn nothing_appears_inside_the_code() {
    let mut editor = Editor::start();
    let answer = editor.request("initialize", "{\"capabilities\":{}}");

    assert!(!answer.to_string().contains("inlayHint"), "{answer}");

    let uri = "{\"textDocument\":{\"uri\":\"untitled:a\"}}";
    let answer = editor.request("textDocument/inlayHint", uri);

    assert_eq!(error_code(&answer), "-32601");
}
