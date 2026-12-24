//! `axol lsp`: talks to the real process, as an editor does. No wait is
//! forever: a server that stops answering fails the test.

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use axol::lsp::json::Json;
use common::*;

/// Far more than any answer takes, even for the deepest code in debug.
const LIMIT: Duration = Duration::from_secs(60);

const MAIN: &str = "func main() {}\n";

struct Editor {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<Json>,
    next_id: i64,
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Editor {
    /// Starts a server, not initialized yet, in a folder with no project.
    fn start() -> Self {
        let mut child = Command::new(axol_bin())
            .arg("lsp")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("failed to run axol lsp");

        let stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().expect("child has no stdout"));
        let (sender, messages) = channel();

        // Strict: anything else in stdout breaks the test.
        thread::spawn(move || {
            loop {
                let mut header = String::new();

                if stdout.read_line(&mut header).expect("invalid header") == 0 {
                    return;
                }

                let length = header
                    .strip_prefix("Content-Length: ")
                    .and_then(|length| length.trim_end().parse::<usize>().ok())
                    .unwrap_or_else(|| panic!("not a header: {header:?}"));

                let mut body = vec![0; length + 2];
                stdout.read_exact(&mut body).expect("message cut short");
                let body = String::from_utf8(body).expect("message is not UTF-8");
                let body = body.strip_prefix("\r\n").expect("no line after the header");

                if sender.send(Json::parse(body).unwrap()).is_err() {
                    return;
                }
            }
        });

        Self {
            child,
            stdin,
            messages,
            next_id: 1,
        }
    }

    fn initialized() -> Self {
        let mut editor = Self::start();

        editor.request("initialize", "{\"capabilities\":{}}");
        editor.notify("initialized", "{}");
        editor
    }

    fn send_raw(&mut self, body: &str) {
        let stdin = self.stdin.as_mut().expect("stdin is closed");

        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())
            .and_then(|()| stdin.flush())
            .expect("the server closed its stdin");
    }

    fn notify(&mut self, method: &str, params: &str) {
        self.send_raw(&format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}"
        ));
    }

    fn receive(&self) -> Json {
        self.messages
            .recv_timeout(LIMIT)
            .expect("no message from the server")
    }

    /// Sends a request and returns its answer, skipping notifications.
    fn request(&mut self, method: &str, params: &str) -> Json {
        let id = self.next_id;
        self.next_id += 1;

        self.send_raw(&format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}"
        ));

        loop {
            let message = self.receive();

            if message.get("id") == Some(&Json::number(id)) {
                return message;
            }
        }
    }

    fn assert_alive(&mut self) {
        assert_eq!(error_code(&self.request("$/ping", "null")), "-32601");
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"languageId\":\"fire\",\"version\":1,\"text\":{}}}}}",
                Json::string(uri),
                Json::string(text)
            ),
        );
    }

    fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify(
            "textDocument/didChange",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"version\":{version}}},\"contentChanges\":[{{\"text\":{}}}]}}",
                Json::string(uri),
                Json::string(text)
            ),
        );
    }

    fn close(&mut self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            &format!("{{\"textDocument\":{{\"uri\":{}}}}}", Json::string(uri)),
        );
    }

    /// The next diagnostics, which must be of `uri`.
    fn published(&self, uri: &str) -> Published {
        let published = self.next_published();

        assert_eq!(published.uri, uri);
        published
    }

    fn next_published(&self) -> Published {
        let message = self.receive();

        assert_eq!(
            message.get("method").and_then(Json::as_str),
            Some("textDocument/publishDiagnostics"),
            "{message}"
        );

        let params = message.get("params").unwrap();

        Published {
            uri: params.get("uri").unwrap().as_str().unwrap().to_string(),
            version: params.get("version").map(Json::to_string),
            diagnostics: params
                .get("diagnostics")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(Diagnostic::read)
                .collect(),
        }
    }

    /// Opens `uri` and returns its errors.
    fn check(&mut self, uri: &str, text: &str) -> Vec<Diagnostic> {
        self.open(uri, text);
        self.published(uri).diagnostics
    }

    /// Waits for the server to end by itself.
    fn exit_code(&mut self) -> Option<i32> {
        let deadline = Instant::now() + LIMIT;

        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }

            thread::sleep(Duration::from_millis(10));
        }

        panic!("the server did not end");
    }
}

#[derive(Debug)]
struct Published {
    uri: String,
    version: Option<String>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, PartialEq)]
struct Diagnostic {
    message: String,
    severity: String,

    /// Start and end, as `line:character`.
    range: (String, String),
}

impl Diagnostic {
    fn read(json: &Json) -> Self {
        let position = |name: &str| {
            let part = |part: &str| json.at(&["range", name, part]).unwrap().to_string();

            format!("{}:{}", part("line"), part("character"))
        };

        assert_eq!(json.get("source"), Some(&Json::string("axol")));

        Self {
            message: json.get("message").unwrap().as_str().unwrap().to_string(),
            severity: json.get("severity").unwrap().to_string(),
            range: (position("start"), position("end")),
        }
    }

    fn at(&self) -> (&str, &str) {
        (&self.range.0, &self.range.1)
    }
}

fn error_code(answer: &Json) -> String {
    answer
        .at(&["error", "code"])
        .unwrap_or_else(|| panic!("not an error: {answer}"))
        .to_string()
}

/// The URI an editor sends for `path`.
fn uri_of(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });

    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }

    uri
}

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
        error_code(&editor.request("textDocument/hover", "{}")),
        "-32601"
    );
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
