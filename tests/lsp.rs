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

/// What says where programs keep what they can make again.
const CACHE: &str = if cfg!(windows) {
    "LOCALAPPDATA"
} else if cfg!(target_os = "macos") {
    "HOME"
} else {
    "XDG_CACHE_HOME"
};

fn cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("axol_lsp_cache_{}", std::process::id()))
}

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
            // Where the files of the std go, instead of the user's.
            .env(CACHE, cache_dir())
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
        error_code(&editor.request("textDocument/rename", "{}")),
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
        ("/// A.\nconst ‸x = 12;", "const x = 12", "A."),
        ("const ‸x: int = -1;", "const x: int = -1", ""),
        ("const ‸x = \"```\";", "", ""),
        ("const ‸x = 1 + 2;", "const x", ""),
        ("const ‸x = f(1);", "const x", ""),
        ("/// A.\nvar ‸x = 12;", "var x", "A."),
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
        ("func f() { for each i, v in [1] { ‸v; } }", "v", ""),
        (
            "func f() {\n    /// L.\n    var l = 1;\n    ‸l;\n}",
            "var l",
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
        ("/// A.\n\nvar ‸x = 1;", "var x", ""),
        ("//// A.\nvar ‸x = 1;", "var x", ""),
        ("/** A. */\nvar ‸x = 1;", "var x", ""),
        ("// A.\nvar ‸x = 1;", "var x", ""),
        ("var y; /// A.\nvar ‸x = 1;", "var x", ""),
        ("/// Y.\nvar y; var ‸x = 1;", "var x", ""),
        ("/// A.\n// B.\nvar ‸x = 1;", "var x", ""),
        ("///\nvar ‸x = 1;", "var x", ""),
        ("/// A.\n//\n/// B.\nvar ‸x = 1;", "var x", "B."),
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
            "````fire\nconst x = \"```\"\n````".to_string()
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
        ("const f = try fs:open(\"a\", \"read\"); f.‸close();", ""),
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
        shown("b:y as y\nvar y", "Y.")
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
        "func g() { v.transform(func(x) -> ‸",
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
