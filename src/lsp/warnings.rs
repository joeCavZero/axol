//! What the compiler accepts and is surely wrong, or not needed: members that a
//! module does not have, and names that nothing uses.
//!
//! One that is wrong teaches to ignore them all, so when there is any doubt there is
//! no warning.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use fire::lexer::FireToken;

use super::analyze::{canonical, parses};
use super::index::{AxolIndex, AxolScope, AxolSymbolKind, AxolTokens};
use super::references::named;
use super::resolve::{AxolFile, AxolMeaning, AxolWorkspace, Value};

/// How many letters may be different in a name for it to be the one that was meant,
/// and how many of those are shown.
const MAX_DISTANCE: usize = 2;
const MAX_SIMILAR: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolWarningKind {
    /// A module does not have the member. It has these, of similar names.
    MissingMember(Vec<String>),
    UnusedImport,
    UnusedLocal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolWarning {
    pub kind: AxolWarningKind,
    pub message: String,

    /// What it is about.
    pub tokens: AxolTokens,
}

/// What finds the warnings of the files of a project.
pub struct AxolWarnings<'a> {
    workspace: &'a AxolWorkspace,

    /// Whether each imported file has no syntax errors. With one, what it has
    /// can't be told for sure.
    sound: RefCell<HashMap<PathBuf, bool>>,
}

impl<'a> AxolWarnings<'a> {
    pub fn new(workspace: &'a AxolWorkspace) -> Self {
        Self {
            workspace,
            sound: RefCell::default(),
        }
    }

    /// The warnings of `file`, which has no syntax errors, in order.
    pub fn of(&self, file: &Rc<AxolFile>) -> Vec<AxolWarning> {
        let mut found = self.missing_members(file);

        found.extend(self.unused(file));
        found.sort_by_key(|warning| warning.tokens);
        found
    }

    fn missing_members(&self, file: &Rc<AxolFile>) -> Vec<AxolWarning> {
        let index = &file.index;

        (1..index.tokens.len())
            .filter(|at| index.is_path_colon(at - 1))
            .filter_map(|at| self.missing_member(file, at))
            .collect()
    }

    /// The warning for the name after a `:` in the token `at`.
    fn missing_member(&self, file: &Rc<AxolFile>, at: usize) -> Option<AxolWarning> {
        let workspace = self.workspace;
        let index = &file.index;
        let name = index.name(at)?;
        let colon = at - 1;
        let start = index.chain_start(colon)?;

        if is_tried(index, start) {
            return None;
        }

        let module = workspace.for_token(|| workspace.evaluate(file, (start, colon)))?;

        let owner = match &module {
            Value::File(owner) | Value::Mod(owner, _) => owner,
            _ => return None,
        };

        if workspace
            .for_token(|| workspace.meaning(file, at))
            .is_some()
        {
            return None;
        }

        // The file itself was already seen to be fine.
        let is_known = owner.path == file.path || owner.is_std || owner.is_outline;

        if !is_known && !self.is_sound(owner) {
            return None;
        }

        if self.is_added(owner, name) || self.is_added(file, name) {
            return None;
        }

        let source = match index.import_at(start) {
            Some(path) if start + 4 == colon => path,
            _ => file.source((start, colon)),
        };

        let source = source.split_whitespace().collect::<Vec<_>>().join(" ");

        let is_private = matches!(module, Value::File(_))
            && name.starts_with('_')
            && owner
                .index
                .globals()
                .any(|symbol| owner.index.symbols[symbol].name == name);

        let (message, similar) = if is_private {
            (format!("'{name}' is private to its file"), Vec::new())
        } else {
            let members = workspace.exports_before(file, colon).unwrap_or_default();
            let similar = similar(name, members.iter().filter_map(AxolMeaning::name));

            let mut message = format!("'{source}' has no '{name}'");

            if let Some(best) = similar.first() {
                message.push_str(&format!("; did you mean '{best}'?"));
            }

            (message, similar)
        };

        Some(AxolWarning {
            kind: AxolWarningKind::MissingMember(similar),
            message,
            tokens: (at, at + 1),
        })
    }

    fn is_sound(&self, file: &AxolFile) -> bool {
        if let Some(known) = self.sound.borrow().get(&file.path) {
            return *known;
        }

        let is_sound = parses(&file.text);

        self.sound.borrow_mut().insert(file.path.clone(), is_sound);
        is_sound
    }

    /// Whether some `m:name = 1`, of any module, may have made the member: a
    /// module gets the ones that it did not have.
    fn is_added(&self, file: &Rc<AxolFile>, name: &str) -> bool {
        let is_added_in = |file: &AxolFile| {
            let index = &file.index;

            named(index, name).any(|at| {
                index.is_assigned(at)
                    && at.checked_sub(1).is_some_and(|before| {
                        matches!(index.token(before), Some(FireToken::Colon | FireToken::Dot))
                    })
            })
        };

        let files = self
            .workspace
            .project_files_with(&self.workspace.project_files(), &[name]);

        is_added_in(file) || files.iter().any(|file| is_added_in(file))
    }

    fn unused(&self, file: &Rc<AxolFile>) -> Vec<AxolWarning> {
        let index = &file.index;
        let used = used(index);
        let is_seen = is_seen_from_outside(file);
        let mut found = Vec::new();

        for (symbol, declared) in index.symbols.iter().enumerate() {
            let name = &declared.name;
            let is_hidden = name.starts_with('_');

            if used.contains(&symbol) {
                continue;
            }

            let is_warned = match declared.scope {
                AxolScope::File => {
                    // The value of one that is declared twice depends on when it
                    // is asked for.
                    let is_only = index
                        .globals()
                        .all(|other| other == symbol || index.symbols[other].name != *name);

                    is_import(index, symbol) && is_only && (is_hidden || !is_seen)
                }

                AxolScope::Tokens { .. } => {
                    !is_hidden
                        && index.is_in_function(symbol)
                        && matches!(
                            declared.kind,
                            AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Func
                        )
                }

                AxolScope::Member => false,
            };

            if !is_warned {
                continue;
            }

            let is_import = is_import(index, symbol);

            // One that leads nowhere is already an error.
            if is_import && !self.is_found(file, symbol) {
                continue;
            }

            found.push(if is_import {
                AxolWarning {
                    kind: AxolWarningKind::UnusedImport,
                    message: format!("'{name}' is imported but never used"),
                    tokens: declared.tokens,
                }
            } else {
                AxolWarning {
                    kind: AxolWarningKind::UnusedLocal,
                    message: format!("'{name}' is never used"),
                    tokens: (declared.token, declared.token + 1),
                }
            });
        }

        found
    }

    /// Whether the `import` of a name leads to a file.
    fn is_found(&self, file: &Rc<AxolFile>, symbol: usize) -> bool {
        let path = file.index.symbols[symbol].value.map(|value| value.0 + 2);

        path.is_some_and(|path| {
            self.workspace
                .for_token(|| self.workspace.meaning(file, path))
                .is_some()
        })
    }
}

/// Whether what starts at the token `start` is what a `try` tries: the program is
/// ready for it to fail.
fn is_tried(index: &AxolIndex, start: usize) -> bool {
    let mut before = start.checked_sub(1);

    while let Some(at) = before {
        match index.token(at) {
            Some(FireToken::LeftParenthesis) => before = at.checked_sub(1),
            Some(FireToken::Try) => return true,
            _ => return false,
        }
    }

    false
}

/// Whether the value of a name is an `import`, or something in it.
pub fn is_import(index: &AxolIndex, symbol: usize) -> bool {
    index.symbols[symbol]
        .value
        .is_some_and(|value| index.import_at(value.0).is_some() && index.is_path(value))
}

/// The symbols that something in the file uses, written alone.
fn used(index: &AxolIndex) -> HashSet<usize> {
    let declared: HashSet<usize> = index.symbols.iter().map(|symbol| symbol.token).collect();

    (0..index.tokens.len())
        .filter(|at| {
            let is_member = at.checked_sub(1).is_some_and(|before| {
                index.is_path_colon(before) || matches!(index.token(before), Some(FireToken::Dot))
            });

            !is_member && !declared.contains(at) && index.construction_of(*at).is_none()
        })
        .filter_map(|at| index.find(index.name(at)?, at))
        .collect()
}

/// Whether another file may use what this one declares at the top.
fn is_seen_from_outside(file: &AxolFile) -> bool {
    let Some(package) = &file.package else {
        return false;
    };

    let path = canonical(&file.path);

    // When `tests/` is in the folder where imports start, one test may import
    // another.
    let is_test = package.is_test(&path) && !package.tests.starts_with(&package.root);

    path != package.entry && !is_test
}

/// The names that `name` may be a mistake for, the most similar first.
pub fn similar<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let length = name.chars().count();

    let mut found: Vec<(usize, &str)> = names
        .filter(|other| *other != name && !other.starts_with("__"))
        .map(|other| (distance(name, other), other))
        // Of a name of two letters, any other would be.
        .filter(|(distance, _)| *distance <= MAX_DISTANCE && *distance < length)
        .collect();

    found.sort_unstable();
    found.dedup();

    found
        .into_iter()
        .take(MAX_SIMILAR)
        .map(|(_, name)| name.to_string())
        .collect()
}

/// How many letters have to be added, removed or changed to go from one to the
/// other. If they are too many, how many does not matter.
fn distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();

    if left.len().abs_diff(right.len()) > MAX_DISTANCE {
        return usize::MAX;
    }

    let mut row: Vec<usize> = (0..=right.len()).collect();

    for (i, a) in left.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;

        for (j, b) in right.iter().enumerate() {
            let changed = diagonal + usize::from(a != b);

            diagonal = row[j + 1];
            row[j + 1] = changed.min(diagonal + 1).min(row[j] + 1);
        }
    }

    row[right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_names() {
        let names = ["println", "print", "read", "io", "_x", "__new"];
        let find = |name: &str| similar(name, names.into_iter());

        assert_eq!(find("prinln"), ["println", "print"]);
        assert_eq!(find("pritnln"), ["println"]);
        assert_eq!(find("prnt"), ["print"]);
        assert_eq!(find("println"), ["print"]);
        assert_eq!(find("_xy"), ["_x"]);
        assert_eq!(find("a"), [""; 0]);
        assert_eq!(find("written"), [""; 0]);
        assert_eq!(find("__nev"), [""; 0]);
    }

    #[test]
    fn distances() {
        for (left, right, expected) in [
            ("", "", 0),
            ("", "ab", 2),
            ("é", "e", 1),
            ("abc", "acb", 2),
            ("abc", "bc", 1),
            ("abc", "abcdef", usize::MAX),
        ] {
            assert_eq!(distance(left, right), expected, "{left} {right}");
            assert_eq!(distance(right, left), expected, "{right} {left}");
        }
    }
}
