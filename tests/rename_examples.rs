//! Renames, one at a time, everything that can be renamed in `examples/`, and
//! compares what `axol check`, `axol run` and `axol test` say before and after.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use axol::lsp::index::AxolIndex;
use axol::lsp::json::Json;
use axol::lsp::position::token_places;
use common::editor::*;
use common::*;

/// What these show depends on the time or on the network.
const SKIPPED: [&str; 5] = [
    "net_echo.fire",
    "threads.fire",
    "threads_yield.fire",
    "time.fire",
    "udp.fire",
];

/// Members that are used in some `x.name` where the type of `x` is not known: the
/// editor asks about those uses, and here the answer is always yes.
const UNCERTAIN: [&str; 11] = [
    // `other.x`, in `__add(self, other)` and `__equal(self, other)`.
    "libraries/vec2/src/mod.fire:20 x",
    "libraries/vec2/src/mod.fire:23 y",
    "operators.fire:29 major",
    "operators.fire:30 minor",
    "operators.fire:4 x",
    "operators.fire:5 y",
    "tour.fire:6 x",
    "tour.fire:7 y",
    // The result of a C function.
    "ffi.fire:21 quot",
    "ffi.fire:21 rem",
    // The value of a `try`.
    "throw.fire:16 balance",
];

/// Fields of a type that `impls` compares with another one, by name. The other type
/// has nothing to do with this one, so its field stays, and the answer changes.
const COMPARED: [&str; 4] = [
    // `u impls Person`, between `Person` and `User`.
    "is_impls.fire:5 name",
    "is_impls.fire:6 age",
    "is_impls.fire:15 name",
    "is_impls.fire:16 age",
];

/// Fields that `ffi:struct` gets in a string, which a rename does not change.
const IN_STRINGS: [&str; 4] = [
    "ffi.fire:20 id",
    "ffi.fire:20 value",
    "ffi.fire:21 quot",
    "ffi.fire:21 rem",
];

/// What the three commands say about the program that a file is of.
fn behavior(root: &Path, file: &str) -> Vec<String> {
    let commands: Vec<(Vec<&str>, PathBuf)> = match project_of(file) {
        Some(project) => [&["check"][..], &["run"], &["test"]]
            .map(|args| (args.to_vec(), root.join(project)))
            .to_vec(),

        None => vec![
            (vec!["check", file], root.to_path_buf()),
            (vec!["run", file], root.to_path_buf()),
        ],
    };

    commands
        .into_iter()
        .map(|(args, folder)| {
            let output = run_axol(&args, &folder);

            format!(
                "{args:?}: {}\n{}\n{}",
                output.status,
                stdout(&output),
                stderr(&output)
            )
        })
        .collect()
}

/// The folder of the project of an example; `None` for a file on its own.
fn project_of(file: &str) -> Option<&str> {
    file.find("/src/")
        .or(file.find("/tests/"))
        .map(|end| &file[..end])
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();

    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());

        if path.is_dir() {
            copy(&path, &to);
        } else {
            fs::copy(&path, &to).unwrap();
        }
    }
}

/// The edits of an answer, by URI, with whether some of them need to be
/// confirmed.
fn edits(answer: &Json) -> (BTreeMap<String, Vec<Json>>, bool) {
    let mut found = BTreeMap::new();
    let mut asks = false;

    for change in answer.get("documentChanges").unwrap().as_array().unwrap() {
        let uri = change.at(&["textDocument", "uri"]).unwrap();
        let edits = change.get("edits").unwrap().as_array().unwrap();

        asks |= edits.iter().any(|edit| edit.get("annotationId").is_some());
        found.insert(uri.as_str().unwrap().to_string(), edits.to_vec());
    }

    (found, asks)
}

#[test]
fn renaming_what_the_examples_declare_changes_nothing() {
    let examples = examples_dir();

    // Each name, as its file, the number of its token, its line and the name.
    let mut names: Vec<(String, usize, usize, String)> = Vec::new();

    for path in fire_files(&examples) {
        let file = path.strip_prefix(&examples).unwrap();
        let file = file.to_string_lossy().replace('\\', "/");

        if SKIPPED.contains(&file.as_str()) {
            continue;
        }

        let index = AxolIndex::new(&fs::read_to_string(&path).unwrap());

        for symbol in &index.symbols {
            let line = index.tokens[symbol.token].position.line;

            names.push((file.clone(), symbol.token, line, symbol.name.clone()));
        }
    }

    let next = AtomicUsize::new(0);
    let renamed = AtomicUsize::new(0);
    let uncertain = Mutex::new(BTreeSet::new());
    let changed = Mutex::new(BTreeSet::new());
    let workers = thread::available_parallelism().map_or(4, |count| count.get().min(8));

    thread::scope(|scope| {
        for worker in 0..workers {
            let (names, next, renamed) = (&names, &next, &renamed);
            let (uncertain, changed, examples) = (&uncertain, &changed, &examples);

            scope.spawn(move || {
                let root = temp_dir(&format!("rename-examples-{worker}"));
                copy(examples, &root);

                let root = axol::project::canonicalize(&root).unwrap();
                let mut editor = Editor::with(
                    "{\"workspace\":{\"workspaceEdit\":{\"documentChanges\":true,\
                     \"changeAnnotationSupport\":{}}}}",
                );
                let mut before: BTreeMap<String, Vec<String>> = BTreeMap::new();

                while let Some((file, token, line, name)) =
                    names.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let path = root.join(file);
                    let uri = uri_of(&path);
                    let text = fs::read_to_string(&path).unwrap();
                    let places = token_places(&text, &AxolIndex::new(&text).tokens);
                    let start = places[*token].range.start;
                    let new = format!("{name}_renamed");

                    editor.open(&uri, &text);

                    let answer = editor.request(
                        "textDocument/rename",
                        &format!(
                            "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{},\
                             \"character\":{}}},\"newName\":\"{new}\"}}",
                            Json::string(uri.as_str()),
                            start.line,
                            start.character
                        ),
                    );

                    editor.close(&uri);

                    let Some(answer) = answer.get("result") else {
                        let is_refused = name == "main" || name == "self" || name.starts_with("__");

                        assert!(is_refused, "{file}:{line} {name}: {answer}");
                        continue;
                    };

                    let shown = format!("{file}:{line} {name}");
                    let program = project_of(file).unwrap_or(file).to_string();

                    let before = before
                        .entry(program)
                        .or_insert_with(|| behavior(&root, file));

                    let (edits, asks) = edits(answer);
                    let mut originals = Vec::new();

                    for (uri, edits) in &edits {
                        let path = axol::lsp::uri::file_path(uri).unwrap();
                        let text = fs::read_to_string(&path).unwrap();

                        fs::write(&path, apply(&text, edits)).unwrap();
                        originals.push((path, text));
                    }

                    // Values are shown with the names of their fields.
                    let after: Vec<String> = behavior(&root, file)
                        .iter()
                        .map(|text| text.replace(&new, name))
                        .collect();

                    for (path, text) in originals {
                        fs::write(path, text).unwrap();
                    }

                    renamed.fetch_add(1, Ordering::Relaxed);

                    if asks {
                        uncertain.lock().unwrap().insert(shown.clone());
                    }

                    if after != *before {
                        changed.lock().unwrap().insert(shown);
                    }
                }

                fs::remove_dir_all(&root).unwrap();
            });
        }
    });

    let expected = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();

    println!("{} names", renamed.load(Ordering::Relaxed));
    assert_eq!(uncertain.into_inner().unwrap(), expected(&UNCERTAIN));
    assert_eq!(
        changed.into_inner().unwrap(),
        expected(&[&COMPARED[..], &IN_STRINGS].concat())
    );
    assert!(renamed.into_inner() > 150);
}
