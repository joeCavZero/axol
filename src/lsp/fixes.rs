//! What can be done about a problem: the light bulb of the editor.
//!
//! A fix for an error of the compiler is tried first. If the error stays, or
//! another one takes its place, it is not offered.

use std::ops::Range;
use std::sync::Arc;

use fire::lexer::FireToken;

use super::analyze::{AxolIssue, AxolLspDiagnostic, AxolSeverity, analyze, errors};
use super::index::{AxolIndex, AxolScope};
use super::position::{AxolLspPosition, AxolLspRange, AxolTokenPlace, offset_at};
use super::resolve::{AxolFile, AxolMeaning, AxolWorkspace};
use super::std_files;
use super::warnings::{AxolWarningKind, is_import, similar};

/// The kinds of the protocol.
pub const QUICK_FIX: &str = "quickfix";
pub const ORGANIZE_IMPORTS: &str = "source.organizeImports";

/// Some text in the place of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolTextEdit {
    pub range: AxolLspRange,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolFix {
    pub title: String,
    pub kind: &'static str,
    pub edits: Vec<AxolTextEdit>,

    /// The problem that it solves.
    pub problem: Option<AxolLspDiagnostic>,
}

/// A change in a text, by bytes.
type Change = (Range<usize>, String);

/// What can be done about the problems in `range` of the open file `uri`. `is_wanted`
/// says which kinds the editor asked for.
pub fn fixes(
    documents: &[(String, Arc<String>)],
    uri: &str,
    range: AxolLspRange,
    is_wanted: impl Fn(&str) -> bool,
) -> Vec<AxolFix> {
    let Some((_, text)) = documents.iter().find(|(open, _)| open == uri) else {
        return Vec::new();
    };

    let problems = analyze(documents, uri);

    let Some(workspace) = AxolWorkspace::new(documents, uri) else {
        return Vec::new();
    };

    let fixer = Fixer {
        uri,
        text,
        workspace: &workspace,
        errors: problems
            .iter()
            .filter(|problem| problem.severity == AxolSeverity::Error)
            .cloned()
            .collect(),
    };

    let mut found = Vec::new();

    if is_wanted(QUICK_FIX) {
        for problem in &problems {
            let is_there = problem.range.start <= range.end && range.start <= problem.range.end;

            if is_there {
                found.extend(fixer.fix(problem));
            }
        }
    }

    if is_wanted(ORGANIZE_IMPORTS) {
        found.extend(fixer.organize(&problems));
    }

    found
}

struct Fixer<'a> {
    uri: &'a str,
    text: &'a str,
    workspace: &'a AxolWorkspace,

    /// Those of the compiler, before any change.
    errors: Vec<AxolLspDiagnostic>,
}

impl Fixer<'_> {
    fn fix(&self, problem: &AxolLspDiagnostic) -> Vec<AxolFix> {
        let fix = |title: String, change: Change| AxolFix {
            title,
            kind: QUICK_FIX,
            edits: vec![self.edit(change)],
            problem: Some(problem.clone()),
        };

        let Some(at) = self.bytes(problem.range) else {
            return Vec::new();
        };

        let replace = |name: String| {
            let change = (at.clone(), name.clone());

            (format!("Change to '{name}'"), change)
        };

        match &problem.issue {
            AxolIssue::UnknownName { name, is_target } => {
                let mut found = Vec::new();

                // A module can't be assigned to.
                if !is_target {
                    found.extend(self.imports_of(name, at.start));
                }

                found.extend(self.names_like(name, at.start).into_iter().map(replace));
                found.retain(|(_, change)| self.solves(problem, change));

                found
                    .into_iter()
                    .map(|(title, change)| fix(title, change))
                    .collect()
            }

            // It goes after the last token of the statement, where the error is.
            AxolIssue::MissingSemicolon => {
                let change = (at.end..at.end, ";".to_string());

                if self.solves(problem, &change) {
                    vec![fix("Add the missing ';'".to_string(), change)]
                } else {
                    Vec::new()
                }
            }

            AxolIssue::Warning(AxolWarningKind::MissingMember(similar), _) => similar
                .iter()
                .cloned()
                .map(replace)
                .map(|(title, change)| fix(title, change))
                .collect(),

            AxolIssue::Warning(AxolWarningKind::UnusedImport, start) => self
                .removal(*start)
                .map(|range| {
                    let title = "Remove the unused import".to_string();

                    fix(title, (range, String::new()))
                })
                .into_iter()
                .collect(),

            AxolIssue::Warning(AxolWarningKind::UnusedLocal, _) | AxolIssue::Other => Vec::new(),
        }
    }

    /// Removes all the imports that nothing uses. The others stay in their order: an
    /// import runs the file.
    fn organize(&self, problems: &[AxolLspDiagnostic]) -> Option<AxolFix> {
        let mut ranges: Vec<Range<usize>> = problems
            .iter()
            .filter_map(|problem| match &problem.issue {
                AxolIssue::Warning(AxolWarningKind::UnusedImport, start) => self.removal(*start),
                _ => None,
            })
            .collect();

        ranges.sort_by_key(|range| (range.start, range.end));

        // Two in the same line share the space between them.
        let mut merged: Vec<Range<usize>> = Vec::new();

        for range in ranges {
            match merged.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => merged.push(range),
            }
        }

        (!merged.is_empty()).then(|| AxolFix {
            title: "Remove all the unused imports".to_string(),
            kind: ORGANIZE_IMPORTS,
            edits: merged
                .into_iter()
                .map(|range| self.edit((range, String::new())))
                .collect(),
            problem: None,
        })
    }

    /// Whether, after `change`, the error `problem` is not there and what was done
    /// causes no other. The compiler stops at the first error, so one that was
    /// hidden may show up.
    fn solves(&self, problem: &AxolLspDiagnostic, change: &Change) -> bool {
        let (range, new) = change;
        let mut text = self.text.to_string();
        text.replace_range(range.clone(), new);

        let Some(at) = self.bytes(problem.range) else {
            return false;
        };

        // Where the name is now, or what was before the `;`.
        let place = if range.start <= at.start && range.is_empty() {
            at.start + new.len()..at.end + new.len()
        } else {
            at.start..at.start + new.len().max(at.len())
        };

        errors(self.uri, &Arc::new(text.clone()))
            .iter()
            .filter(|error| {
                let is_old = error.message != problem.message
                    && self.errors.iter().any(|old| old.message == error.message);

                !is_old
            })
            .all(|error| {
                let bytes = |position| offset_at(&text, position).unwrap_or(0);
                let start = bytes(error.range.start);
                let end = bytes(error.range.end);

                match problem.issue {
                    // Everything before it was already read.
                    AxolIssue::MissingSemicolon => start > place.end,
                    _ => end <= place.start || place.end <= start,
                }
            })
    }

    /// The imports that would bring a module called `name`.
    fn imports_of(&self, name: &str, offset: usize) -> Vec<(String, Change)> {
        let file = &self.workspace.file;

        // `import` is a function of the program.
        if file.index.own_import {
            return Vec::new();
        }

        let std = std_files::modules().map(String::from);

        let local = self
            .workspace
            .importable(file)
            .into_iter()
            .map(|(path, _)| path);

        std.chain(local)
            .filter(|path| path.rsplit(['/', '@']).next() == Some(name))
            .map(|path| {
                let line = format!("import(\"{path}\") as {name};");
                let change = import_change(file, Some(offset), &line);

                (format!("Add {line}"), change)
            })
            .collect()
    }

    /// The names that could be in the place of `name`, at `offset`.
    fn names_like(&self, name: &str, offset: usize) -> Vec<String> {
        let file = &self.workspace.file;

        let Some(at) = file.places().iter().position(|place| place.start == offset) else {
            return Vec::new();
        };

        let visible = file.index.visible(at);

        let own = visible
            .iter()
            .map(|(symbol, _)| file.index.symbols[*symbol].name.as_str());

        let globals = self.workspace.globals();

        similar(
            name,
            own.chain(globals.iter().filter_map(AxolMeaning::name)),
        )
    }

    /// The text of the import statement that starts at the token `start`, with its
    /// documentation and its line, if there is nothing else in it. `None` if
    /// something that it declares is used.
    fn removal(&self, start: usize) -> Option<Range<usize>> {
        let file = &self.workspace.file;
        let index = &file.index;
        let places = file.places();

        let declared: Vec<usize> = (0..index.symbols.len())
            .filter(|symbol| index.symbols[*symbol].tokens.0 == start)
            .collect();

        // `const a, b = import("a"), 1;`
        let [symbol] = declared[..] else {
            return None;
        };

        if !is_import(index, symbol) {
            return None;
        }

        let end = index.symbols[symbol].tokens.1;

        Some(statement_lines(
            &file.text,
            places,
            (start, end),
            index.symbols[symbol].docs.is_some(),
        ))
    }

    fn edit(&self, (range, text): Change) -> AxolTextEdit {
        AxolTextEdit {
            range: AxolLspRange {
                start: position_at(self.text, range.start),
                end: position_at(self.text, range.end),
            },
            text,
        }
    }

    fn bytes(&self, range: AxolLspRange) -> Option<Range<usize>> {
        Some(offset_at(self.text, range.start)?..offset_at(self.text, range.end)?)
    }
}

/// The bytes to remove for a statement to disappear.
fn statement_lines(
    text: &str,
    places: &[AxolTokenPlace],
    (first, last): (usize, usize),
    has_docs: bool,
) -> Range<usize> {
    let start = places[first].start;
    let end = places[last - 1].end;

    let line = text[..start].rfind('\n').map_or(0, |end| end + 1);
    let line_end = text[end..]
        .find('\n')
        .map_or(text.len(), |length| end + length + 1);

    let rest = text[end..line_end].trim();
    let is_first = text[line..start].trim().is_empty();
    let is_last = rest.is_empty() || rest.starts_with("//");

    if is_first && is_last {
        let mut from = line;

        while has_docs && from > 0 {
            let above = text[..from - 1].rfind('\n').map_or(0, |end| end + 1);

            if !text[above..from].trim_start().starts_with("///") {
                break;
            }

            from = above;
        }

        return from..line_end;
    }

    // Something else is in the line, so only the statement goes.
    if is_last {
        let before = text[..start].trim_end_matches([' ', '\t']).len();

        return before..end;
    }

    let after = &text[end..];

    start..end + after.len() - after.trim_start_matches([' ', '\t']).len()
}

/// Where to put `line`, an import, in `file`: after the last one at the top. With
/// `offset`, it is for the name that is there.
pub fn import_change(file: &AxolFile, offset: Option<usize>, line: &str) -> Change {
    let index = &file.index;
    let places = file.places();
    let text = file.text.as_str();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };

    // Globals get their values in order, so there the import has to come before.
    let limit = offset
        .and_then(|offset| places.iter().position(|place| place.start == offset))
        .filter(|at| !index.is_inside_function(*at))
        .unwrap_or(usize::MAX);

    let last = index
        .symbols
        .iter()
        .enumerate()
        .filter(|(symbol, declared)| {
            declared.scope == AxolScope::File
                && declared.tokens.1 <= limit
                && is_import(index, *symbol)
        })
        .map(|(_, declared)| declared.tokens.1)
        .max();

    if let Some(last) = last {
        let end = places[last - 1].end;
        let line_end = text[end..]
            .find(['\r', '\n'])
            .map_or(text.len(), |length| end + length);

        // After what is said about it, but before other code.
        let at = if text[end..line_end].trim_start().starts_with("//") {
            line_end
        } else {
            end
        };

        // Without its `;`, it would go on in the new line.
        let is_ended = matches!(index.token(last - 1), Some(FireToken::Semicolon));
        let semicolon = if is_ended { "" } else { ";" };

        return (at..at, format!("{semicolon}{newline}{line}"));
    }

    // At the top, after what is said about the file.
    let mut at = 0;

    while text[at..]
        .trim_start_matches([' ', '\t'])
        .starts_with("//!")
    {
        match text[at..].find('\n') {
            Some(length) => at += length + 1,
            None => {
                return (
                    text.len()..text.len(),
                    format!("{newline}{newline}{line}{newline}"),
                );
            }
        }
    }

    let before = if at > 0 { newline } else { "" };
    let next = text[at..].lines().next().unwrap_or_default().trim();
    let after = if next.is_empty() { "" } else { newline };

    (at..at, format!("{before}{line}{newline}{after}"))
}

/// The position of the editor at a byte of `text`.
pub fn position_at(text: &str, offset: usize) -> AxolLspPosition {
    let mut line = 0;
    let mut start = 0;
    let bytes = text.as_bytes();

    for (index, byte) in bytes[..offset].iter().enumerate() {
        let is_break = *byte == b'\n' || *byte == b'\r' && bytes.get(index + 1) != Some(&b'\n');

        if is_break {
            line += 1;
            start = index + 1;
        }
    }

    AxolLspPosition {
        line,
        character: text[start..offset].chars().map(char::len_utf16).sum(),
    }
}

/// Whether some name of the file is `name`, wherever it is declared.
pub fn declares(index: &AxolIndex, name: &str) -> bool {
    index.symbols.iter().any(|symbol| symbol.name == name)
}
