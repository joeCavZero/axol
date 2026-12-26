//! An editor that talks to a real `axol lsp`. No wait is forever: a server that
//! stops answering fails the test.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use axol::lsp::json::Json;
use axol::lsp::position::{AxolLspPosition, offset_at};

use super::axol_bin;

/// Far more than any answer takes, even for the deepest code in debug.
pub const LIMIT: Duration = Duration::from_secs(60);

/// What says where programs keep what they can make again.
pub const CACHE: &str = if cfg!(windows) {
    "LOCALAPPDATA"
} else if cfg!(target_os = "macos") {
    "HOME"
} else {
    "XDG_CACHE_HOME"
};

pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("axol_lsp_cache_{}", std::process::id()))
}

pub struct Editor {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub messages: Receiver<Json>,
    pub next_id: i64,
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Editor {
    /// Starts a server, not initialized yet, in a folder with no project.
    pub fn start() -> Self {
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

    pub fn initialized() -> Self {
        Self::with("{}")
    }

    /// Of an editor that can do what `capabilities` says.
    pub fn with(capabilities: &str) -> Self {
        let mut editor = Self::start();

        editor.request(
            "initialize",
            &format!("{{\"capabilities\":{capabilities}}}"),
        );
        editor.notify("initialized", "{}");
        editor
    }

    pub fn send_raw(&mut self, body: &str) {
        let stdin = self.stdin.as_mut().expect("stdin is closed");

        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())
            .and_then(|()| stdin.flush())
            .expect("the server closed its stdin");
    }

    pub fn notify(&mut self, method: &str, params: &str) {
        self.send_raw(&format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}"
        ));
    }

    pub fn receive(&self) -> Json {
        self.messages
            .recv_timeout(LIMIT)
            .expect("no message from the server")
    }

    /// Sends a request and returns its answer, skipping notifications.
    pub fn request(&mut self, method: &str, params: &str) -> Json {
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

    pub fn assert_alive(&mut self) {
        assert_eq!(error_code(&self.request("$/ping", "null")), "-32601");
    }

    pub fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"languageId\":\"fire\",\"version\":1,\"text\":{}}}}}",
                Json::string(uri),
                Json::string(text)
            ),
        );
    }

    pub fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify(
            "textDocument/didChange",
            &format!(
                "{{\"textDocument\":{{\"uri\":{},\"version\":{version}}},\"contentChanges\":[{{\"text\":{}}}]}}",
                Json::string(uri),
                Json::string(text)
            ),
        );
    }

    pub fn close(&mut self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            &format!("{{\"textDocument\":{{\"uri\":{}}}}}", Json::string(uri)),
        );
    }

    /// The next diagnostics, which must be of `uri`.
    pub fn published(&self, uri: &str) -> Published {
        let published = self.next_published();

        assert_eq!(published.uri, uri);
        published
    }

    pub fn next_published(&self) -> Published {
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

    /// Opens `uri` and returns its errors, without what is only not used.
    pub fn check(&mut self, uri: &str, text: &str) -> Vec<Diagnostic> {
        let mut found = self.check_all(uri, text);

        found.retain(|diagnostic| !diagnostic.is_unused);
        found
    }

    /// Opens `uri` and returns its errors and warnings.
    pub fn check_all(&mut self, uri: &str, text: &str) -> Vec<Diagnostic> {
        self.open(uri, text);
        self.published(uri).diagnostics
    }

    /// Waits for the server to end by itself.
    pub fn exit_code(&mut self) -> Option<i32> {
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
pub struct Published {
    pub uri: String,
    pub version: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, PartialEq)]
pub struct Diagnostic {
    pub message: String,
    pub severity: String,

    /// Start and end, as `line:character`.
    pub range: (String, String),

    /// Whether the editor fades it.
    pub is_unused: bool,
}

impl Diagnostic {
    pub fn read(json: &Json) -> Self {
        let position = |name: &str| {
            let part = |part: &str| json.at(&["range", name, part]).unwrap().to_string();

            format!("{}:{}", part("line"), part("character"))
        };

        assert_eq!(json.get("source"), Some(&Json::string("axol")));

        Self {
            message: json.get("message").unwrap().as_str().unwrap().to_string(),
            severity: json.get("severity").unwrap().to_string(),
            range: (position("start"), position("end")),
            is_unused: json.get("tags") == Some(&Json::Array(vec![Json::number(1)])),
        }
    }

    pub fn at(&self) -> (&str, &str) {
        (&self.range.0, &self.range.1)
    }
}

pub fn error_code(answer: &Json) -> String {
    answer
        .at(&["error", "code"])
        .unwrap_or_else(|| panic!("not an error: {answer}"))
        .to_string()
}

/// The URI an editor sends for `path`.
pub fn uri_of(path: &Path) -> String {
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

/// `text` after an editor makes these `TextEdit`s, which must not touch each
/// other.
pub fn apply(text: &str, edits: &[Json]) -> String {
    let mut ranges: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|edit| {
            let at = |end: &str| {
                let part = |part: &str| {
                    let number = edit.at(&["range", end, part]).unwrap().to_string();

                    number.parse::<usize>().unwrap()
                };

                let position = AxolLspPosition {
                    line: part("line"),
                    character: part("character"),
                };

                offset_at(text, position).expect("a position outside the text")
            };

            let new = edit.get("newText").unwrap().as_str().unwrap();

            (at("start"), at("end"), new)
        })
        .collect();

    ranges.sort();

    for pair in ranges.windows(2) {
        assert!(pair[0].1 <= pair[1].0, "edits touch each other: {pair:?}");
        assert_ne!(pair[0].0, pair[1].0, "two edits in one place: {pair:?}");
    }

    let mut out = text.to_string();

    for (start, end, new) in ranges.into_iter().rev() {
        out.replace_range(start..end, new);
    }

    out
}
