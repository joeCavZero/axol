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

use super::analyze::{
    AxolIssue, AxolLspDiagnostic, AxolSeverity, MIN_STACK, analyze, isolated, log,
};
use super::arguments::{AxolArguments, arguments};
use super::complete::{AxolCompletion, AxolCompletionDocs, complete, file_docs};
use super::features::{AxolHover, AxolLocation, AxolOutline, definition, hover, outline};
use super::fixes::{AxolFix, ORGANIZE_IMPORTS, QUICK_FIX, fixes};
use super::json::Json;
use super::lenses::{AxolAction, AxolLens, lenses};
use super::moves::moves;
use super::position::{AxolLspPosition, AxolLspRange};
use super::references::{AxolProjectSymbol, highlights, references, symbols};
use super::rename::{AxolRenamedFile, prepare_rename, rename};
use super::resolve::AxolWorkspace;
use super::transport::{read_message, write_message};
use super::warnings::AxolWarningKind;
use crate::project::MANIFEST;

/// How long without changes before checking.
const QUIET: Duration = Duration::from_millis(150);

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const NOT_INITIALIZED: i64 = -32002;

/// The request is right, but can't be done: the editor shows the message.
const REQUEST_FAILED: i64 = -32803;

/// The group of the uses that a person has to confirm.
const UNCERTAIN: &str = "uncertain";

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

/// What the editor can do, as it said in `initialize`.
#[derive(Debug, Default, Clone, Copy)]
struct Editor {
    /// Whether it can be asked to tell when files change on disk.
    can_watch: bool,

    /// Whether it takes a parameter as a part of the signature, and not only as a
    /// text to look for in it.
    has_label_offsets: bool,

    /// Whether it takes changes with the version of each file.
    has_document_changes: bool,

    /// Whether it can ask before some of the changes.
    has_annotations: bool,

    /// Whether it has the commands of the buttons, which are not in the protocol.
    has_commands: bool,

    /// Whether it can be told to ask for the buttons again.
    can_refresh: bool,
}

impl Editor {
    fn new(params: &Json) -> Self {
        let has = |names: &[&str]| {
            params.get("capabilities").and_then(|all| all.at(names)) == Some(&Json::Bool(true))
        };

        let edit = params.at(&["capabilities", "workspace", "workspaceEdit"]);
        let has_document_changes = has(&["workspace", "workspaceEdit", "documentChanges"]);

        Self {
            can_watch: has(&["workspace", "didChangeWatchedFiles", "dynamicRegistration"]),

            has_label_offsets: has(&[
                "textDocument",
                "signatureHelp",
                "signatureInformation",
                "parameterInformation",
                "labelOffsetSupport",
            ]),

            has_document_changes,

            // Only `documentChanges` can have them.
            has_annotations: has_document_changes
                && matches!(
                    edit.and_then(|edit| edit.get("changeAnnotationSupport")),
                    Some(Json::Object(_))
                ),

            has_commands: params.at(&["initializationOptions", "runButtons"])
                == Some(&Json::Bool(true)),

            can_refresh: has(&["workspace", "codeLens", "refreshSupport"]),
        }
    }
}

/// The folders that the editor opened: one, or many in new editors.
fn read_folders(params: &Json) -> Vec<String> {
    match params.get("workspaceFolders").and_then(Json::as_array) {
        Some(folders) => folders
            .iter()
            .filter_map(|folder| folder.get("uri")?.as_str())
            .map(String::from)
            .collect(),

        None => params
            .get("rootUri")
            .and_then(Json::as_str)
            .map(String::from)
            .into_iter()
            .collect(),
    }
}

struct AxolServer<W: Write> {
    output: W,
    state: State,

    editor: Editor,

    /// The URIs of the folders that the editor opened.
    folders: Vec<String>,

    /// The documentation of the last list of what can be written, which the
    /// editor asks for one by one, and the number of that list.
    docs: Vec<AxolCompletionDocs>,
    list: i64,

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
            editor: Editor::default(),
            folders: Vec::new(),
            docs: Vec::new(),
            list: 0,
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
                self.editor = Editor::new(params);
                self.folders = read_folders(params);
                self.answer(id, capabilities(self.editor.has_commands))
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

            (State::Running, "textDocument/hover") => {
                let answer = self.look_at(params, |workspace, position| {
                    hover(workspace, position?).map(|hover| hover_json(&hover))
                });

                self.answer(id, answer.unwrap_or(Json::Null))
            }

            (State::Running, "textDocument/definition") => {
                let answer = self.look_at(params, |workspace, position| {
                    definition(workspace, position?).map(|location| location_json(&location))
                });

                self.answer(id, answer.unwrap_or(Json::Null))
            }

            (State::Running, "textDocument/documentSymbol") => {
                let answer = self.look_at(params, |workspace, _| {
                    Some(outline_json(&outline(&workspace.file)))
                });

                self.answer(id, answer.unwrap_or(Json::Array(Vec::new())))
            }

            (State::Running, "textDocument/completion") => {
                let trigger = params
                    .at(&["context", "triggerCharacter"])
                    .and_then(Json::as_str)
                    .and_then(|trigger| trigger.chars().next());

                let found = self.look(params, move |documents, uri, position| {
                    complete(documents, uri, position?, trigger)
                });

                let Some(found) = found else {
                    self.docs = Vec::new();
                    return self.answer(id, Json::Null);
                };

                self.list += 1;

                let items = found.items.iter().enumerate();

                let answer = items
                    .map(|(index, item)| completion_json(item, found.range, self.list, index))
                    .collect();

                self.docs = found.items.into_iter().map(|item| item.docs).collect();
                self.answer(id, Json::Array(answer))
            }

            (State::Running, "completionItem/resolve") => {
                let answer = self.with_docs(params);

                self.answer(id, answer)
            }

            (State::Running, "textDocument/signatureHelp") => {
                let found = self.look(params, |documents, uri, position| {
                    arguments(documents, uri, position?)
                });

                let answer =
                    found.map(|found| arguments_json(&found, self.editor.has_label_offsets));

                self.answer(id, answer.unwrap_or(Json::Null))
            }

            (State::Running, "textDocument/references") => {
                let with_declaration =
                    params.at(&["context", "includeDeclaration"]) == Some(&Json::Bool(true));

                let found = self.look(params, move |documents, uri, position| {
                    references(
                        &AxolWorkspace::new(documents, uri)?,
                        position?,
                        with_declaration,
                    )
                });

                let answer =
                    found.map(|found| Json::Array(found.iter().map(location_json).collect()));

                self.answer(id, answer.unwrap_or(Json::Null))
            }

            (State::Running, "textDocument/documentHighlight") => {
                let answer = self.look_at(params, |workspace, position| {
                    highlights(workspace, position?).map(|found| highlights_json(&found))
                });

                self.answer(id, answer.unwrap_or(Json::Null))
            }

            (State::Running, "workspace/symbol") => {
                let query = params.get("query").and_then(Json::as_str).unwrap_or("");
                let query = query.to_string();
                let folders = self.folders.clone();
                let documents = self.texts();

                let found = isolated(MIN_STACK, move || symbols(&documents, &folders, &query));

                let found = found.unwrap_or_default();

                self.answer(id, Json::Array(found.iter().map(symbol_json).collect()))
            }

            (State::Running, "textDocument/prepareRename") => {
                let found = self.look(params, |documents, uri, position| {
                    Some(prepare_rename(
                        &AxolWorkspace::new(documents, uri)?,
                        position?,
                    ))
                });

                match found {
                    Some(Ok(range)) => self.answer(id, range_json(range)),
                    Some(Err(problem)) => self.refuse(id, REQUEST_FAILED, &problem),
                    None => self.answer(id, Json::Null),
                }
            }

            (State::Running, "textDocument/codeAction") => {
                let only: Option<Vec<String>> = params
                    .at(&["context", "only"])
                    .and_then(Json::as_array)
                    .map(|kinds| {
                        kinds
                            .iter()
                            .filter_map(Json::as_str)
                            .map(String::from)
                            .collect()
                    });

                // `source` asks for all those that start with it.
                let is_wanted = move |kind: &str| {
                    only.as_ref().is_none_or(|only| {
                        only.iter().any(|wanted| {
                            wanted.is_empty()
                                || kind
                                    .strip_prefix(wanted.as_str())
                                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                        })
                    })
                };

                let range = read_range(params);

                let found = self.look(params, move |documents, uri, _| {
                    Some(fixes(documents, uri, range?, is_wanted))
                });

                let answer = found.unwrap_or_default();
                let answer = answer
                    .into_iter()
                    .map(|fix| self.fix_json(uri_of(params), fix));

                self.answer(id, Json::Array(answer.collect()))
            }

            (State::Running, "textDocument/codeLens") => {
                let found = if self.editor.has_commands {
                    self.look(params, |documents, uri, _| Some(lenses(documents, uri)))
                } else {
                    None
                };

                let found = found.unwrap_or_default();

                self.answer(id, Json::Array(found.iter().map(lens_json).collect()))
            }

            (State::Running, "workspace/willRenameFiles") => {
                let renamed = read_renamed(params);
                let documents = self.texts();

                let found = isolated(MIN_STACK, move || moves(&documents, &renamed));
                let found = found.unwrap_or_default();

                let files: Vec<(String, Vec<Json>)> = found
                    .files
                    .into_iter()
                    .map(|(uri, edits)| {
                        let edits = edits.iter().map(|edit| edit_json(edit.range, &edit.text));

                        (uri, edits.collect())
                    })
                    .collect();

                let answer = if files.is_empty() {
                    Json::Null
                } else {
                    self.workspace_edit(files)
                };

                self.answer(id, answer)?;

                if found.warnings.is_empty() {
                    return Ok(());
                }

                self.show_warning(&found.warnings.join("\n"))
            }

            (State::Running, "textDocument/rename") => {
                let new = params.get("newName").and_then(Json::as_str).unwrap_or("");
                let new = new.to_string();
                let text = new.clone();

                let found = self.look(params, move |documents, uri, position| {
                    Some(rename(documents, uri, position?, &text))
                });

                match found {
                    Some(Ok(files)) => self.answer_rename(id, &files, &new),
                    Some(Err(problem)) => self.refuse(id, REQUEST_FAILED, &problem),
                    None => self.refuse(id, REQUEST_FAILED, "nothing can be renamed here"),
                }
            }

            (State::Running, _) => {
                self.refuse(id, METHOD_NOT_FOUND, &format!("unknown method '{method}'"))
            }
        }
    }

    /// An item of the last list, as the editor sent it, with its documentation.
    fn with_docs(&self, item: &Json) -> Json {
        let number = |name: &str| match item.at(&["data", name]) {
            Some(Json::Number(number)) => number.parse::<i64>().ok(),
            _ => None,
        };

        let docs = number("index")
            .filter(|_| number("list") == Some(self.list))
            .and_then(|index| self.docs.get(usize::try_from(index).ok()?));

        let docs = match docs {
            Some(AxolCompletionDocs::Text(text)) => Some(text.clone()),

            Some(AxolCompletionDocs::File(path)) => {
                let path = path.clone();

                isolated(MIN_STACK, move || file_docs(&path)).flatten()
            }

            Some(AxolCompletionDocs::None) | None => None,
        };

        match (item, docs) {
            (Json::Object(fields), Some(docs)) => {
                let mut fields = fields.clone();

                fields.push(("documentation".to_string(), markdown(docs)));
                Json::Object(fields)
            }

            _ => item.clone(),
        }
    }

    /// Answers with what to change for a name to be `new`. What is not certain is
    /// left for the person to confirm, or else out, and they are told.
    fn answer_rename(&mut self, id: Json, files: &[AxolRenamedFile], new: &str) -> io::Result<()> {
        let uncertain = || {
            let changes = files.iter().flat_map(|file| &file.changes);

            changes.filter(|change| !change.certain)
        };

        let asks = self.editor.has_annotations && uncertain().next().is_some();
        let mut changed = Vec::new();

        for file in files {
            let edits: Vec<Json> = file
                .changes
                .iter()
                .filter(|change| change.certain || asks)
                .map(|change| {
                    let mut edit = edit_json(change.range, new);

                    if let Json::Object(fields) = &mut edit
                        && !change.certain
                    {
                        fields.push(("annotationId".to_string(), Json::string(UNCERTAIN)));
                    }

                    edit
                })
                .collect();

            if !edits.is_empty() {
                changed.push((file.uri.clone(), edits));
            }
        }

        let mut edit = self.workspace_edit(changed);

        if let Json::Object(fields) = &mut edit
            && asks
        {
            let annotation = Json::object([
                ("label", Json::string("The type of the value is not known")),
                ("needsConfirmation", Json::Bool(true)),
            ]);

            fields.push((
                "changeAnnotations".to_string(),
                Json::object([(UNCERTAIN, annotation)]),
            ));
        }

        self.answer(id, edit)?;

        match uncertain().next() {
            Some(first) if !asks => {
                let count = uncertain().count();

                let uses = if count == 1 {
                    "1 use was".to_string()
                } else {
                    format!("{count} uses were")
                };

                self.show_warning(&format!(
                    "{uses} not renamed, because the type of the value is not known: see {}",
                    first.place
                ))
            }

            _ => Ok(()),
        }
    }

    fn fix_json(&self, uri: &str, fix: AxolFix) -> Json {
        let edits = fix
            .edits
            .iter()
            .map(|edit| edit_json(edit.range, &edit.text))
            .collect();

        let mut fields = vec![
            ("title".to_string(), Json::string(fix.title)),
            ("kind".to_string(), Json::string(fix.kind)),
            (
                "edit".to_string(),
                self.workspace_edit(vec![(uri.to_string(), edits)]),
            ),
        ];

        if let Some(problem) = &fix.problem {
            fields.push((
                "diagnostics".to_string(),
                Json::Array(vec![diagnostic_json(problem)]),
            ));
        }

        Json::Object(fields)
    }

    /// Changes for the editor to make, with the version of the files that are
    /// open: if one changed since then, it makes none.
    fn workspace_edit(&self, files: Vec<(String, Vec<Json>)>) -> Json {
        if !self.editor.has_document_changes {
            let changes = files
                .into_iter()
                .map(|(uri, edits)| (uri, Json::Array(edits)))
                .collect();

            return Json::object([("changes", Json::Object(changes))]);
        }

        let changes = files.into_iter().map(|(uri, edits)| {
            let version = match self.documents.get(&uri) {
                Some(document) => document.version.clone(),
                None => Json::Null,
            };

            Json::object([
                (
                    "textDocument",
                    Json::object([("uri", Json::string(uri)), ("version", version)]),
                ),
                ("edits", Json::Array(edits)),
            ])
        });

        Json::object([("documentChanges", Json::Array(changes.collect()))])
    }

    fn show_warning(&mut self, message: &str) -> io::Result<()> {
        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("method", Json::string("window/showMessage")),
            (
                "params",
                Json::object([
                    ("type", Json::number(2)),
                    ("message", Json::string(message)),
                ]),
            ),
        ]))
    }

    /// The open files, by URI.
    fn texts(&self) -> Vec<(String, Arc<String>)> {
        self.documents
            .iter()
            .map(|(uri, document)| (uri.clone(), document.text.clone()))
            .collect()
    }

    /// `look`, with the files that the open one reaches.
    fn look_at(
        &self,
        params: &Json,
        answer: fn(&AxolWorkspace, Option<AxolLspPosition>) -> Option<Json>,
    ) -> Option<Json> {
        self.look(params, move |documents, uri, position| {
            answer(&AxolWorkspace::new(documents, uri)?, position)
        })
    }

    /// Answers a question about an open file, in a thread of its own. `None`
    /// if there is nothing to say.
    fn look<T: Send + 'static>(
        &self,
        params: &Json,
        answer: impl FnOnce(&[(String, Arc<String>)], &str, Option<AxolLspPosition>) -> Option<T>
        + Send
        + 'static,
    ) -> Option<T> {
        let uri = params.at(&["textDocument", "uri"])?.as_str()?.to_string();
        let position = read_position(params);

        if !self.documents.contains_key(&uri) {
            return None;
        }

        let documents = self.texts();

        isolated(MIN_STACK, move || answer(&documents, &uri, position)).flatten()
    }

    fn notification(&mut self, method: &str, params: &Json) -> io::Result<()> {
        if self.state != State::Running {
            return Ok(());
        }

        let uri = params.at(&["textDocument", "uri"]).and_then(Json::as_str);

        match (method, uri) {
            ("initialized", _) if self.editor.can_watch => return self.watch_files(),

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

                // It says which file is the entry.
                if self.editor.has_commands && self.editor.can_refresh && has_manifest(params) {
                    return self.refresh_lenses();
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

        let version = match self.documents.get(&uri) {
            Some(document) => document.version.clone(),
            None => return Ok(()),
        };

        let diagnostics = analyze(&self.texts(), &uri);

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
        let watchers = ["**/*.fire", "**/*.axol", "**/axol.toml", "**/axol.lock"]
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

    fn refresh_lenses(&mut self) -> io::Result<()> {
        self.send(Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::string("axol-lenses")),
            ("method", Json::string("workspace/codeLens/refresh")),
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

/// What this server does. The buttons are only for who `has_commands`.
fn capabilities(has_commands: bool) -> Json {
    let filter = |glob: &str, matches: &str| {
        let pattern = Json::object([
            ("glob", Json::string(glob)),
            ("matches", Json::string(matches)),
        ]);

        Json::object([("scheme", Json::string("file")), ("pattern", pattern)])
    };

    // A folder may have files inside.
    let renamed = Json::Array(vec![filter("**/*.fire", "file"), filter("**", "folder")]);

    let mut provided = Json::object([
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
        ("hoverProvider", Json::Bool(true)),
        ("definitionProvider", Json::Bool(true)),
        ("documentSymbolProvider", Json::Bool(true)),
        ("referencesProvider", Json::Bool(true)),
        ("documentHighlightProvider", Json::Bool(true)),
        ("workspaceSymbolProvider", Json::Bool(true)),
        (
            "codeActionProvider",
            Json::object([("codeActionKinds", strings(&[QUICK_FIX, ORGANIZE_IMPORTS]))]),
        ),
        (
            "renameProvider",
            Json::object([("prepareProvider", Json::Bool(true))]),
        ),
        (
            "workspace",
            Json::object([(
                "fileOperations",
                Json::object([("willRename", Json::object([("filters", renamed)]))]),
            )]),
        ),
        (
            "completionProvider",
            Json::object([
                ("triggerCharacters", strings(&[":", ".", "\"", "/", "@"])),
                ("resolveProvider", Json::Bool(true)),
            ]),
        ),
        (
            "signatureHelpProvider",
            Json::object([("triggerCharacters", strings(&["(", ","]))]),
        ),
    ]);

    if has_commands && let Json::Object(fields) = &mut provided {
        let options = Json::object([("resolveProvider", Json::Bool(false))]);

        fields.push(("codeLensProvider".to_string(), options));
    }

    Json::object([
        ("capabilities", provided),
        (
            "serverInfo",
            Json::object([
                ("name", Json::string("axol")),
                ("version", Json::string(env!("CARGO_PKG_VERSION"))),
            ]),
        ),
    ])
}

fn strings(texts: &[&str]) -> Json {
    Json::Array(texts.iter().map(|text| Json::string(*text)).collect())
}

/// The file that a request is about.
fn uri_of(params: &Json) -> &str {
    params
        .at(&["textDocument", "uri"])
        .and_then(Json::as_str)
        .unwrap_or_default()
}

/// The old and the new URI of each file of a `willRenameFiles`.
fn read_renamed(params: &Json) -> Vec<(String, String)> {
    let files = params.get("files").and_then(Json::as_array);

    files
        .unwrap_or_default()
        .iter()
        .filter_map(|file| {
            let uri = |name: &str| Some(file.get(name)?.as_str()?.to_string());

            Some((uri("oldUri")?, uri("newUri")?))
        })
        .collect()
}

/// Whether an `axol.toml` is among the files that changed on disk.
fn has_manifest(params: &Json) -> bool {
    let changes = params.get("changes").and_then(Json::as_array);

    changes.unwrap_or_default().iter().any(|change| {
        let uri = change.get("uri").and_then(Json::as_str);

        uri.is_some_and(|uri| uri.ends_with(MANIFEST))
    })
}

/// A button. Its command gets the folder and what to run there, and it is the editor
/// that makes the call: nothing here is a line for a shell.
fn lens_json(lens: &AxolLens) -> Json {
    let (command, what) = match &lens.action {
        AxolAction::Run(None) => ("axol.run", Json::Null),
        AxolAction::Run(Some(file)) => ("axol.run", Json::string(file.clone())),
        AxolAction::Test(name) => ("axol.test", Json::string(name.clone())),
    };

    let arguments = vec![Json::string(lens.folder.clone()), what];

    Json::object([
        ("range", range_json(lens.range)),
        (
            "command",
            Json::object([
                ("title", Json::string(lens.title)),
                ("command", Json::string(command)),
                ("arguments", Json::Array(arguments)),
            ]),
        ),
    ])
}

/// The `position` of a request; `None` if it makes no sense.
fn read_position(params: &Json) -> Option<AxolLspPosition> {
    position_of(params.get("position")?)
}

/// The `range` of a request.
fn read_range(params: &Json) -> Option<AxolLspRange> {
    let end = |name: &str| position_of(params.at(&["range", name])?);

    Some(AxolLspRange {
        start: end("start")?,
        end: end("end")?,
    })
}

fn position_of(json: &Json) -> Option<AxolLspPosition> {
    let part = |name: &str| match json.get(name) {
        Some(Json::Number(number)) => number.parse().ok(),
        _ => None,
    };

    Some(AxolLspPosition {
        line: part("line")?,
        character: part("character")?,
    })
}

fn range_json(range: AxolLspRange) -> Json {
    let position = |position: AxolLspPosition| {
        Json::object([
            ("line", Json::number(position.line as i64)),
            ("character", Json::number(position.character as i64)),
        ])
    };

    Json::object([
        ("start", position(range.start)),
        ("end", position(range.end)),
    ])
}

fn hover_json(hover: &AxolHover) -> Json {
    Json::object([
        ("contents", markdown(hover.text.clone())),
        ("range", range_json(hover.range)),
    ])
}

fn markdown(text: String) -> Json {
    Json::object([
        ("kind", Json::string("markdown")),
        ("value", Json::string(text)),
    ])
}

/// The item `index` of the list `list`, which replaces what is in `range`. Its
/// documentation is not there: see `AxolServer::with_docs`.
fn completion_json(item: &AxolCompletion, range: AxolLspRange, list: i64, index: usize) -> Json {
    let mut fields = vec![
        ("label", Json::string(item.label.clone())),
        ("kind", Json::number(item.kind as i64)),
        (
            "sortText",
            Json::string(format!("{}{}", item.group as i64, item.label)),
        ),
        (
            "textEdit",
            Json::object([
                ("range", range_json(range)),
                ("newText", Json::string(item.label.clone())),
            ]),
        ),
        (
            "data",
            Json::object([
                ("list", Json::number(list)),
                ("index", Json::number(index as i64)),
            ]),
        ),
    ];

    if !item.detail.is_empty() {
        fields.push(("detail", Json::string(item.detail.clone())));
    }

    if let Some(import) = &item.import {
        fields.push((
            "additionalTextEdits",
            Json::Array(vec![edit_json(import.range, &import.text)]),
        ));
    }

    // Next to the name, in the editors that have it.
    if !(item.arguments.is_empty() && item.owners.is_empty()) {
        fields.push((
            "labelDetails",
            Json::object([
                ("detail", Json::string(item.arguments.clone())),
                ("description", Json::string(item.owners.clone())),
            ]),
        ));
    }

    Json::Object(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

fn arguments_json(found: &AxolArguments, has_label_offsets: bool) -> Json {
    let units = |text: &str| text.encode_utf16().count() as i64;

    // Where each parameter is in `name(a: int, b...)`.
    let mut start = units(&found.name) + 1;

    let params = found.signature.params.iter().map(|param| {
        let end = start + units(param);

        let label = if has_label_offsets {
            Json::Array(vec![Json::number(start), Json::number(end)])
        } else {
            Json::string(param.clone())
        };

        start = end + 2;
        Json::object([("label", label)])
    });

    let params = Json::Array(params.collect());
    let label = format!("{}{}", found.name, found.signature.text());

    let mut signature = vec![
        ("label".to_string(), Json::string(label)),
        ("parameters".to_string(), params),
    ];

    if let Some(docs) = &found.docs {
        signature.push(("documentation".to_string(), markdown(docs.clone())));
    }

    Json::object([
        ("signatures", Json::Array(vec![Json::Object(signature)])),
        ("activeSignature", Json::number(0)),
        ("activeParameter", Json::number(found.active as i64)),
    ])
}

fn location_json(location: &AxolLocation) -> Json {
    Json::object([
        ("uri", Json::string(location.uri.clone())),
        ("range", range_json(location.range)),
    ])
}

fn edit_json(range: AxolLspRange, text: &str) -> Json {
    Json::object([
        ("range", range_json(range)),
        ("newText", Json::string(text)),
    ])
}

/// Each use, and whether it gives a value to the name.
fn highlights_json(uses: &[(AxolLspRange, bool)]) -> Json {
    let uses = uses.iter().map(|(range, is_write)| {
        Json::object([
            ("range", range_json(*range)),
            ("kind", Json::number(if *is_write { 3 } else { 2 })),
        ])
    });

    Json::Array(uses.collect())
}

fn symbol_json(symbol: &AxolProjectSymbol) -> Json {
    let mut fields = vec![
        ("name".to_string(), Json::string(symbol.name.clone())),
        ("kind".to_string(), Json::number(symbol.kind as i64)),
        ("location".to_string(), location_json(&symbol.location)),
    ];

    if let Some(owner) = &symbol.owner {
        fields.push(("containerName".to_string(), Json::string(owner.clone())));
    }

    Json::Object(fields)
}

/// The tree has a limit of levels, so this may be recursive.
fn outline_json(symbols: &[AxolOutline]) -> Json {
    let symbols = symbols.iter().map(|symbol| {
        Json::object([
            ("name", Json::string(symbol.name.clone())),
            ("kind", Json::number(symbol.kind as i64)),
            ("range", range_json(symbol.range)),
            ("selectionRange", range_json(symbol.name_range)),
            ("children", outline_json(&symbol.children)),
        ])
    });

    Json::Array(symbols.collect())
}

fn diagnostic_json(diagnostic: &AxolLspDiagnostic) -> Json {
    let severity = match diagnostic.severity {
        AxolSeverity::Error => 1,
        AxolSeverity::Warning => 2,
    };

    let mut fields = vec![
        ("range".to_string(), range_json(diagnostic.range)),
        ("severity".to_string(), Json::number(severity)),
        ("source".to_string(), Json::string("axol")),
        (
            "message".to_string(),
            Json::string(diagnostic.message.clone()),
        ),
    ];

    let is_unused = matches!(
        diagnostic.issue,
        AxolIssue::Warning(
            AxolWarningKind::UnusedImport | AxolWarningKind::UnusedLocal,
            _
        )
    );

    // `DiagnosticTag.Unnecessary`: the editor fades it.
    if is_unused {
        fields.push(("tags".to_string(), Json::Array(vec![Json::number(1)])));
    }

    Json::Object(fields)
}
