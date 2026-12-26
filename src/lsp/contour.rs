//! The contour of a module: Fire code with what the module declares for others
//! and nothing of how it does it, as the files of `std/` are for the std. A
//! library in a `.axol` has one for each module, since its code is not there.
//!
//! It has
//!
//! - the imports, and the other names of what they bring, even those that start
//!   with `_`: what is exported may lead there;
//! - the exported types and `mod`s with their members, and the exported functions,
//!   all with nothing in their bodies. A type or `mod` that starts with `_` is
//!   there only if something else in the contour names it;
//! - the exported variables, with their types. The value is there only if it is a
//!   short literal;
//! - the documentation of these names, and of the file.
//!
//! No other comment is there, nor any other name of the file.
//!
//! Without the bodies, what a function returns and what a variable has could no
//! longer be inferred, so the types that the author did not write are written
//! here. `AxolInferredHint` says which ones: they are shown as inferred ones are,
//! and are as uncertain. One that this file can't write is left out.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::rc::Rc;

use fire::lexer::{FireToken, scan_source};

use super::features::is_short_literal;
use super::index::{AxolIndex, AxolSymbolKind, AxolTokens};
use super::infer::{AxolType, returned_type, variable_type, written_type};
use super::position::token_places;
use super::resolve::{AxolFile, AxolWorkspace, Value, last_of_each};
use crate::bundle::index::{AxolInferredHint, AxolModuleOutline};

const INDENTATION: &str = "    ";

/// How many `type` and `mod` may be one inside the other.
const MAX_LEVELS: usize = 32;

/// The contour of `file`, which has no errors and exports `exported`: the names
/// that a program which imports it finds.
pub fn contour(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    exported: &BTreeSet<String>,
) -> Result<AxolModuleOutline, String> {
    let outliner = Outliner { workspace, file };
    let written = outliner.write();
    let outline = finish(written);

    let known = Names::of(&file.index);
    let found = Names::of(&AxolIndex::new(&outline.text));

    let problem = if found.exported != *exported {
        found
            .exported
            .symmetric_difference(exported)
            .next()
            .cloned()
    } else {
        known.members.difference(&found.members).next().cloned()
    };

    match problem {
        None => Ok(outline),

        Some(name) => Err(format!(
            "'{name}' can't be described for the editors of who uses the library: declare it in a simpler way"
        )),
    }
}

/// The names that a file exports, and the members of each one, as `Type.member`.
struct Names {
    exported: BTreeSet<String>,
    members: BTreeSet<String>,
}

impl Names {
    fn of(index: &AxolIndex) -> Self {
        let mut names = Self {
            exported: BTreeSet::new(),
            members: BTreeSet::new(),
        };

        for symbol in last_of_each(index, index.globals()) {
            let name = &index.symbols[symbol].name;

            if !name.starts_with('_') {
                names.exported.insert(name.clone());

                let is_whole = index.symbols[symbol].value.is_none() || index.is_literal(symbol);

                if is_whole {
                    names.add_members(index, symbol, name, 0);
                }
            }
        }

        names
    }

    fn add_members(&mut self, index: &AxolIndex, parent: usize, path: &str, level: usize) {
        if level >= MAX_LEVELS {
            return;
        }

        for member in index.members(parent) {
            let path = format!("{path}.{}", index.symbols[member].name);

            self.add_members(index, member, &path, level + 1);
            self.members.insert(path);
        }
    }
}

/// Text, and where the types that the author did not write start in it.
#[derive(Default)]
struct Written {
    text: String,
    inferred: Vec<(usize, bool)>,
}

impl Written {
    fn add(&mut self, other: Self) {
        let start = self.text.len();

        self.text.push_str(&other.text);
        self.inferred.extend(
            other
                .inferred
                .into_iter()
                .map(|(at, is_certain)| (start + at, is_certain)),
        );
    }

    /// Adds a type after what announces it: `: ` or ` -> `.
    fn add_type(&mut self, before: &str, hint: &Hint) {
        self.text.push_str(before);

        if let Some(is_certain) = hint.inferred {
            self.inferred.push((self.text.len(), is_certain));
        }

        self.text.push_str(&hint.text);
    }
}

struct Hint {
    text: String,

    /// Whether it is certain, if the author did not write it.
    inferred: Option<bool>,
}

/// With the number of the token of each inferred type, instead of its place.
fn finish(written: Written) -> AxolModuleOutline {
    let scan = scan_source(&written.text, 0);
    let places = token_places(&written.text, &scan.tokens);

    let inferred = written
        .inferred
        .iter()
        .map(|(start, is_certain)| AxolInferredHint {
            token: places.partition_point(|place| place.start < *start),
            is_certain: *is_certain,
        })
        .collect();

    AxolModuleOutline {
        text: written.text,
        inferred,
    }
}

struct Outliner<'a> {
    workspace: &'a AxolWorkspace,
    file: &'a Rc<AxolFile>,
}

impl Outliner<'_> {
    fn write(&self) -> Written {
        let index = &self.file.index;

        let mut pending: Vec<usize> = last_of_each(index, index.globals())
            .into_iter()
            .filter(|symbol| {
                !index.symbols[*symbol].name.starts_with('_') || self.is_of_import(*symbol)
            })
            .collect();

        let mut written = BTreeMap::new();

        while let Some(symbol) = pending.pop() {
            if written.contains_key(&symbol) {
                continue;
            }

            let declaration = self.declaration(symbol, None, 0);

            pending.extend(self.named_in(&declaration.text));
            written.insert(symbol, declaration);
        }

        let mut all = Written::default();

        if let Some(docs) = &index.docs {
            all.text.push_str(&comment("//!", docs, ""));
        }

        let mut was_long = !all.text.is_empty();

        for declaration in written.into_values() {
            let is_long = declaration.text.lines().nth(1).is_some();

            if !all.text.is_empty() && (was_long || is_long) {
                all.text.push('\n');
            }

            all.add(declaration);
            was_long = is_long;
        }

        all
    }

    /// What `text`, a declaration of the contour, needs to be in it too: the names
    /// alone in it that are private types and modules, or lead to one.
    fn named_in(&self, text: &str) -> Vec<usize> {
        let names = AxolIndex::new(text);

        (0..names.tokens.len())
            .filter(|at| {
                let is_member = at.checked_sub(1).is_some_and(|before| {
                    names.is_path_colon(before)
                        || matches!(names.token(before), Some(FireToken::Dot))
                });

                !is_member
            })
            .filter_map(|at| self.global(names.name(at)?))
            .filter(|symbol| {
                self.file.index.symbols[*symbol].name.starts_with('_') && self.can_be_there(*symbol)
            })
            .collect()
    }

    /// The declaration of a name of the whole file.
    fn global(&self, name: &str) -> Option<usize> {
        let index = &self.file.index;

        index
            .globals()
            .filter(|symbol| index.symbols[*symbol].name == name)
            .last()
    }

    /// The names that `symbol` is another name of in this file, itself first, up
    /// to one that is not another name.
    fn chain(&self, symbol: usize) -> Vec<usize> {
        let index = &self.file.index;
        let mut chain = vec![symbol];

        loop {
            let last = chain[chain.len() - 1];

            let next = index.symbols[last]
                .value
                .filter(|value| self.is_alias(last) && value.1 == value.0 + 1)
                .and_then(|value| self.global(index.name(value.0)?));

            match next {
                Some(next) if !chain.contains(&next) => chain.push(next),
                _ => return chain,
            }
        }
    }

    /// Whether the value of `symbol` is only a path, and it never gets another.
    fn is_alias(&self, symbol: usize) -> bool {
        let index = &self.file.index;
        let declared = &index.symbols[symbol];

        declared.value.is_some_and(|value| index.is_path(value))
            && (declared.constant
                || declared.kind != AxolSymbolKind::Field && !index.is_reassigned(symbol))
    }

    /// The first name in the path that `symbol` is another name of. `None` if the
    /// path starts with an `import`, or there is none.
    fn start_of_path(&self, symbol: usize) -> Option<usize> {
        let index = &self.file.index;
        let (start, _) = index.symbols[symbol].value?;

        if !self.is_alias(symbol) || index.import_at(start).is_some() {
            return None;
        }

        self.global(index.name(start)?)
    }

    /// Whether `symbol` is an import, or another name for something in one.
    fn is_of_import(&self, symbol: usize) -> bool {
        let index = &self.file.index;
        let mut at = symbol;
        let mut seen = HashSet::new();

        while seen.insert(at) {
            let is_import = self.is_alias(at)
                && index.symbols[at]
                    .value
                    .is_some_and(|value| index.import_at(value.0).is_some());

            if is_import {
                return true;
            }

            match self.start_of_path(at) {
                Some(next) => at = next,
                None => return false,
            }
        }

        false
    }

    /// Whether the contour can have `symbol` with its own name: not if it is a
    /// private function or variable.
    fn can_be_there(&self, symbol: usize) -> bool {
        let index = &self.file.index;
        let mut at = symbol;
        let mut seen = HashSet::new();

        while seen.insert(at) {
            let declared = &index.symbols[at];

            if !declared.name.starts_with('_') || self.is_of_import(at) || is_container(index, at) {
                return true;
            }

            match self.start_of_path(at) {
                Some(next) => at = next,
                None => return false,
            }
        }

        false
    }

    /// The declaration of `symbol`, with its documentation, in lines of their
    /// own. `alias` is the exported name of a private one.
    fn declaration(&self, symbol: usize, alias: Option<usize>, level: usize) -> Written {
        let index = &self.file.index;
        let declared = &index.symbols[symbol];

        // `_area as area;`, of a private function: it is `func area`.
        if alias.is_none()
            && level == 0
            && let Some(start) = self.start_of_path(symbol)
            && !self.can_be_there(start)
        {
            let chain = self.chain(symbol);

            return self.declaration(chain[chain.len() - 1], Some(symbol), level);
        }

        let name = &index.symbols[alias.unwrap_or(symbol)].name;
        let indentation = INDENTATION.repeat(level);
        let mut out = Written::default();

        let docs = alias
            .and_then(|alias| index.symbols[alias].docs.as_ref())
            .or(declared.docs.as_ref());

        if let Some(docs) = docs {
            out.text.push_str(&comment("///", docs, &indentation));
        }

        out.text.push_str(&indentation);

        let is_variable = matches!(
            declared.kind,
            AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Field
        );

        if !is_variable {
            self.add_body(&mut out, symbol, Some(name), level);
            out.text.push('\n');
            return out;
        }

        let word = if declared.constant { "const" } else { "var" };
        let is_fixed = declared.constant || !index.is_reassigned(symbol);

        // The path stays, and what it leads to says the rest.
        if self.is_alias(symbol)
            && let Some(value) = declared.value
            && (alias.is_none() || self.can_be_there(symbol))
        {
            let hint = declared.hint.map(|hint| self.clean(hint, level));
            let hint = hint.map_or(String::new(), |hint| format!(": {hint}"));
            let value = self.clean(value, level);

            out.text
                .push_str(&match (declared.from_as, declared.constant) {
                    (true, true) => format!("{value} as const {name}{hint};\n"),
                    (true, false) => format!("{value} as {name}{hint};\n"),
                    (false, _) => format!("{word} {name}{hint} = {value};\n"),
                });

            return out;
        }

        out.text.push_str(&format!("{word} {name}"));

        if index.is_literal(symbol) && is_fixed {
            if let Some(hint) = declared.hint {
                out.text.push_str(&format!(": {}", self.clean(hint, level)));
            }

            out.text.push_str(" = ");
            self.add_body(&mut out, symbol, None, level);
            out.text.push_str(";\n");
            return out;
        }

        let hint = match declared.hint {
            Some(hint) => Some(Hint {
                text: self.clean(hint, level),
                inferred: None,
            }),

            None => variable_type(self.workspace, self.file, symbol).and_then(|found| {
                let is_certain = self
                    .workspace
                    .for_token(|| self.workspace.value_of(self.file, symbol))
                    .is_some();

                self.hint(symbol, &found, is_certain)
            }),
        };

        if let Some(hint) = hint {
            out.add_type(": ", &hint);

            // The one of a private variable is as private as its name.
            if alias.is_none()
                && let Some(value) = declared.value
                && is_short_literal(self.file, value)
            {
                out.text
                    .push_str(&format!(" = {}", self.file.source(value)));
            }
        }

        out.text.push_str(";\n");
        out
    }

    /// Adds the header of a function, `type` or `mod`, and its body: empty, or with
    /// its members. `name` takes the place of its own.
    fn add_body(&self, out: &mut Written, symbol: usize, name: Option<&str>, level: usize) {
        let index = &self.file.index;
        let declared = &index.symbols[symbol];
        let header = declared.header.unwrap_or(declared.tokens);

        match name {
            Some(name) if *name != declared.name => {
                let before = self.clean((header.0, declared.token), level);
                let after = self.clean((declared.token + 1, header.1), level);

                // `func a(b)`, but `type A: B`.
                out.text.push_str(&format!("{before} {name}{after}"));
            }

            _ => out.text.push_str(&self.clean(header, level)),
        }

        if !is_container(index, symbol) {
            let returns = match declared.returns {
                Some(_) => None,
                None => returned_type(self.workspace, self.file, symbol)
                    .and_then(|found| self.hint(symbol, &found, false)),
            };

            if let Some(returns) = returns {
                out.add_type(" -> ", &returns);
            }

            out.text.push_str(" {}");
            return;
        }

        let mut members = Vec::new();

        if level < MAX_LEVELS {
            for member in last_of_each(index, index.members(symbol)) {
                members.push(self.declaration(member, None, level + 1));
            }

            for name in self.added_to(symbol) {
                members.push(Written {
                    text: format!("{}var {name};\n", INDENTATION.repeat(level + 1)),
                    inferred: Vec::new(),
                });
            }
        }

        if members.is_empty() {
            out.text.push_str(" {}");
            return;
        }

        out.text.push_str(" {\n");

        let mut was_long = false;

        for (at, member) in members.into_iter().enumerate() {
            let is_long = member.text.lines().nth(1).is_some();

            if at > 0 && (was_long || is_long) {
                out.text.push('\n');
            }

            out.add(member);
            was_long = is_long;
        }

        out.text.push_str(&INDENTATION.repeat(level));
        out.text.push('}');
    }

    /// The names that the `mod` `symbol` only gets when something gives them a
    /// value: `geo:extra = 1;`.
    fn added_to(&self, symbol: usize) -> BTreeSet<String> {
        let index = &self.file.index;

        let is_there: HashSet<&str> = index
            .members(symbol)
            .map(|member| index.symbols[member].name.as_str())
            .collect();

        index
            .assigned_members()
            .filter_map(|at| {
                let name = index.name(at).filter(|name| !is_there.contains(name))?;
                let mark = at.checked_sub(1)?;
                let start = index.chain_start(mark)?;

                let owner = self
                    .workspace
                    .for_token(|| self.workspace.evaluate(self.file, (start, mark)))?;

                match owner {
                    Value::Mod(file, owner) if file.path == self.file.path && owner == symbol => {
                        Some(name.to_string())
                    }

                    _ => None,
                }
            })
            .collect()
    }

    /// `found` as the contour would write it, if it can.
    fn hint(&self, symbol: usize, found: &AxolType, is_certain: bool) -> Option<Hint> {
        let at = self.file.index.symbols[symbol].token;
        let text = written_type(self.workspace, self.file, at, found)?;
        let names = AxolIndex::new(&text);

        let is_there = (0..names.tokens.len())
            .filter(|at| {
                !at.checked_sub(1)
                    .is_some_and(|before| matches!(names.token(before), Some(FireToken::Colon)))
            })
            .filter_map(|at| match names.token(at) {
                Some(FireToken::Identifier(name)) => Some(name),
                _ => None,
            })
            .all(|name| {
                self.global(name)
                    .is_some_and(|symbol| self.can_be_there(symbol))
            });

        is_there.then_some(Hint {
            text,
            inferred: Some(is_certain),
        })
    }

    /// The text of these tokens without the comments between them, and with the
    /// lines after the first one as far in as `level` says.
    fn clean(&self, (start, end): AxolTokens, level: usize) -> String {
        let places = &self.file.places()[start..end];
        let text = self.file.text.as_str();
        let mut out = String::new();
        let mut last: Option<Range<usize>> = None;

        for place in places {
            if let Some(last) = last {
                let between = &text[last.end..place.start];

                // After a comment, the line goes on where the next one starts.
                let blank = match between.rfind('\n') {
                    _ if between.trim().is_empty() => between,
                    Some(end) if between[end..].trim().is_empty() => &between[end..],
                    _ => " ",
                };

                out.push_str(blank);
            }

            out.push_str(&text[place.start..place.end]);
            last = Some(place.start..place.end);
        }

        let indentation = places.first().map_or("", |place| {
            let line = text[..place.start].rfind('\n').map_or(0, |end| end + 1);
            let line = &text[line..];

            &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
        });

        out.lines()
            .map(|line| line.strip_prefix(indentation).unwrap_or(line))
            .collect::<Vec<_>>()
            .join(&format!("\n{}", INDENTATION.repeat(level)))
    }
}

/// Whether `symbol` is a `type` or a `mod`, and not another name of one.
fn is_container(index: &AxolIndex, symbol: usize) -> bool {
    let declared = &index.symbols[symbol];

    matches!(declared.kind, AxolSymbolKind::Type | AxolSymbolKind::Mod)
        || index.is_literal(symbol)
            && declared.value.is_some_and(|value| {
                matches!(index.token(value.0), Some(FireToken::Type | FireToken::Mod))
            })
}

/// `text` as documentation comments, one for each line.
fn comment(mark: &str, text: &str, indentation: &str) -> String {
    text.split('\n')
        .map(|line| match line.trim_end_matches('\r') {
            "" => format!("{indentation}{mark}\n"),
            line => format!("{indentation}{mark} {line}\n"),
        })
        .collect()
}
