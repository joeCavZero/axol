//! The server: one thread reads stdin, and this one answers and checks.
//!
//! Checks wait until the user stops typing, and only the last version of
//! each file is checked. Messages always go before the checks that are
//! waiting.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::analyze::{AxolLspDiagnostic, AxolSeverity, analyze, log};
use super::json::Json;
use super::position::AxolLspPosition;
use super::transport::{read_message, write_message};

/// How long without changes before checking.
const QUIET: Duration = Duration::from_millis(150);

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const NOT_INITIALIZED: i64 = -32002;

/// Speaks LSP on stdin and stdout until the editor leaves. Returns the exit
/// code: 0 if it asked for `shutdown` first, else 1.
pub fn serve() -> i32 {
    let (sender, messages) = channel();

    let reader = thread::Builder::new()
        .name("stdin".to_string())
        .spawn(move || {
            let mut input = io::stdin().lock();

            loop {
                match read_message(&mut input) {
                    Ok(Some(message)) => {
                        if sender.send(message).is_err() {
                            return;
                        }
                    }

                    Ok(None) => return,
                    Err(e) => return log(&format!("failed to read stdin: {e}")),
                }
            }
        });

    if let Err(e) = reader {
        log(&format!("failed to start reading stdin: {e}"));
        return 1;
    }

    let mut server = AxolServer::new(io::stdout().lock());

    match server.run(&messages) {
        Ok(()) if server.state == State::ShuttingDown => 0,
        Ok(()) => 1,

        Err(e) => {
            log(&format!("failed to write to stdout: {e}"));
            1
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Before `initialize`.
    Starting,
    Running,

    /// After `shutdown`: only `exit` is left.
    ShuttingDown,
}

/// Whether to keep reading messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Continue,
    Exit,
}

/// An open file, as it is in the editor.
struct Document {
    text: Arc<String>,
    version: Json,
}

struct AxolServer<W: Write> {
    output: W,
    state: State,

    /// Whether the editor can be asked to tell when files change on disk.
    can_watch: bool,

    /// By URI, exactly as the editor writes it.
    documents: BTreeMap<String, Document>,

    /// The URIs to check, each one once, and when to start.
    waiting: Vec<String>,
    start_at: Instant,
}

impl<W: Write> AxolServer<W> {
    fn new(output: W) -> Self {
        Self {
            output,
            state: State::Starting,
            can_watch: false,
            documents: BTreeMap::new(),
            waiting: Vec::new(),
            start_at: Instant::now(),
        }
    }

    /// Runs until `exit` or the end of the messages. Fails only if the output
    /// was closed.
    fn run(&mut self, messages: &Receiver<Vec<u8>>) -> io::Result<()> {
        loop {
            let message = if self.waiting.is_empty() {
                messages.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                messages.recv_timeout(self.start_at.saturating_duration_since(Instant::now()))
            };

            let done = match message {
                Ok(message) => self.receive(&message),
                Err(RecvTimeoutError::Timeout) => self.check_next().map(|()| Next::Continue),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };

            match done {
                Ok(Next::Continue) => {}
                Ok(Next::Exit) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }

    fn receive(&mut self, message: &[u8]) -> io::Result<Next> {
        let message = match std::str::from_utf8(message) {
            Ok(text) => Json::parse(text),
            Err(e) => Err(e.to_string()),
        };

        let message = match message {
            Ok(message) => message,

            Err(e) => {
                log(&format!("invalid JSON: {e}"));

                return self
                    .refuse(Json::Null, PARSE_ERROR, "invalid JSON")
                    .map(|()| Next::Continue);
            }
        };

        let method = message.get("method").and_then(Json::as_str);
        let params = message.get("params").unwrap_or(&Json::Null);

        match (method, message.get("id")) {
            (Some(method), Some(id)) => self
                .request(method, id.clone(), params)
                .map(|()| Next::Continue),

            (Some("exit"), None) => Ok(Next::Exit),
            (Some(method), None) => self.notification(method, params).map(|()| Next::Continue),

            // An answer to `watch_files`.
            (None, Some(_)) if message.get("result").is_some() => Ok(Next::Continue),

            (None, Some(_)) if message.get("error").is_some() => {
                log(&format!("the editor refused a request: {message}"));
                Ok(Next::Continue)
            }

            (None, id) => self
                .refuse(
                    id.cloned().unwrap_or(Json::Null),
                    INVALID_REQUEST,
                    "a message needs a method",
                )
                .map(|()| Next::Continue),
        }
    }

    fn request(&mut self, method: &str, id: Json, params: &Json) -> io::Result<()> {
        match (self.state, method) {
            (State::Starting, "initialize") => {
                self.state = State::Running;
                self.can_watch = params.at(&[
                    "capabilities",
                    "workspace",
                    "didChangeWatchedFiles",
                    "dynamicRegistration",
                ]) == Some(&Json::Bool(true));

                self.answer(id, capabilities())
            }

            (State::Starting, _) => {
                self.refuse(id, NOT_INITIALIZED, "the server was not initialized")
            }

            (State::ShuttingDown, _) => {
                self.refuse(id, INVALID_REQUEST, "the server is shutting down")
            }

            (State::Running, "initialize") => {
                self.refuse(id, INVALID_REQUEST, "the server was already initialized")
            }

            (State::Running, "shutdown") => {
                self.state = State::ShuttingDown;
                self.waiting.clear();
                self.answer(id, Json::Null)
            }

            (State::Running, _) => {
                self.refuse(id, METHOD_NOT_FOUND, &format!("unknown method '{method}'"))
            }
        }
    }

    fn notification(&mut self, method: &str, params: &Json) -> io::Result<()> {
        if self.state != State::Running {
            return Ok(());
        }

        let uri = params.at(&["textDocument", "uri"]).and_then(Json::as_str);

        match (method, uri) {
            ("initialized", _) if self.can_watch => return self.watch_files(),

            ("textDocument/didOpen", Some(uri)) => {
                match params.at(&["textDocument", "text"]).and_then(Json::as_str) {
                    Some(text) => self.set_text(uri, text, params),
                    None => log("didOpen without a text"),
                }
            }

            ("textDocument/didChange", Some(uri)) => {
                // The whole text each time, so only the last one matters.
                let change = params
                    .get("contentChanges")
                    .and_then(Json::as_array)
                    .and_then(<[Json]>::last)
                    .filter(|change| change.get("range").is_none());

                match change.and_then(|change| change.get("text")?.as_str()) {
                    Some(_) if !self.documents.contains_key(uri) => {
                        log(&format!("didChange of a file that is not open: {uri}"));
                    }

                    Some(text) => self.set_text(uri, text, params),
                    None => log("didChange without the whole text"),
                }
            }

            ("textDocument/didClose", Some(uri)) => {
                self.waiting.retain(|waiting| waiting != uri);

                if self.documents.remove(uri).is_some() {
                    return self.publish(uri, None, &[]);
                }
            }

            ("textDocument/didSave" | "workspace/didChangeWatchedFiles", _) => {
                let uris: Vec<String> = self.documents.keys().cloned().collect();

                for uri in uris {
                    self.check_later(uri);
                }
            }

            _ => {}
        }

        Ok(())
    }

    fn set_text(&mut self, uri: &str, text: &str, params: &Json) {
        let version = params.at(&["textDocument", "version"]);

        self.documents.insert(
            uri.to_string(),
            Document {
                text: Arc::new(text.to_string()),
                version: version.cloned().unwrap_or(Json::Null),
            },
        );

        self.check_later(uri.to_string());
    }

    /// Checks `uri` once nothing changes for a while.
    fn check_later(&mut self, uri: String) {
        if !self.waiting.contains(&uri) {
            self.waiting.push(uri);
        }

        self.start_at = Instant::now() + QUIET;
    }

    /// Checks one of the files that are waiting.
    fn check_next(&mut self) -> io::Result<()> {
        if self.waiting.is_empty() {
            return Ok(());
        }

        let uri = self.waiting.remove(0);

        let (text, version) = match self.documents.get(&uri) {
            Some(document) => (document.text.clone(), document.version.clone()),
            None => return Ok(()),
        };

        let diagnostics = analyze(&uri, &text);

        self.publish(&uri, Some(version), &diagnostics)
    }

    /// Replaces what the editor shows for `uri`.
    fn publish(
        &mut self,
        uri: &str,
        version: Option<Json>,
        diagnostics: &[AxolLspDiagnostic],
    ) -> io::Result<()> {
        let mut params = vec![("uri".to_string(), Json::string(uri))];

        // It is a number or nothing, never null.
        if let Some(version @ Json::Number(_)) = version {
            params.push(("version".to_string(), version));
        }

        params.push((
            "diagnostics".to_string(),
            Json::Array(diagnostics.iter().map(diagnostic_json).collect()),
        ));

        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("method", Json::string("textDocument/publishDiagnostics")),
            ("params", Json::Object(params)),
        ]))
    }

    /// Asks the editor to tell when a file that changes what imports find is
    /// created, changed or deleted: a server can't say so in `initialize`.
    fn watch_files(&mut self) -> io::Result<()> {
        let watchers = ["**/*.fire", "**/axol.toml", "**/axol.lock"]
            .map(|pattern| Json::object([("globPattern", Json::string(pattern))]));

        let registration = Json::object([
            ("id", Json::string("axol-files")),
            ("method", Json::string("workspace/didChangeWatchedFiles")),
            (
                "registerOptions",
                Json::object([("watchers", Json::Array(watchers.to_vec()))]),
            ),
        ]);

        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::string("axol-files")),
            ("method", Json::string("client/registerCapability")),
            (
                "params",
                Json::object([("registrations", Json::Array(vec![registration]))]),
            ),
        ]))
    }

    fn answer(&mut self, id: Json, result: Json) -> io::Result<()> {
        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", id),
            ("result", result),
        ]))
    }

    fn refuse(&mut self, id: Json, code: i64, message: &str) -> io::Result<()> {
        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", id),
            (
                "error",
                Json::object([
                    ("code", Json::number(code)),
                    ("message", Json::string(message)),
                ]),
            ),
        ]))
    }

    fn send(&mut self, message: Json) -> io::Result<()> {
        write_message(&mut self.output, &message)
    }
}

fn capabilities() -> Json {
    Json::object([
        (
            "capabilities",
            Json::object([
                ("positionEncoding", Json::string("utf-16")),
                (
                    "textDocumentSync",
                    Json::object([
                        ("openClose", Json::Bool(true)),
                        // The whole text, not only what changed.
                        ("change", Json::number(1)),
                        ("save", Json::Bool(true)),
                    ]),
                ),
            ]),
        ),
        (
            "serverInfo",
            Json::object([
                ("name", Json::string("axol")),
                ("version", Json::string(env!("CARGO_PKG_VERSION"))),
            ]),
        ),
    ])
}

fn diagnostic_json(diagnostic: &AxolLspDiagnostic) -> Json {
    let position = |position: AxolLspPosition| {
        Json::object([
            ("line", Json::number(position.line as i64)),
            ("character", Json::number(position.character as i64)),
        ])
    };

    let severity = match diagnostic.severity {
        AxolSeverity::Error => 1,
        AxolSeverity::Warning => 2,
    };

    Json::object([
        (
            "range",
            Json::object([
                ("start", position(diagnostic.range.start)),
                ("end", position(diagnostic.range.end)),
            ]),
        ),
        ("severity", Json::number(severity)),
        ("source", Json::string("axol")),
        ("message", Json::string(diagnostic.message.clone())),
    ])
}
