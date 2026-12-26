//! What can be written at the cursor.
//!
//! While someone types, the file is broken right where the cursor is: `io:`
//! alone in a line takes what is in the next one. So the word at the cursor,
//! even when there is none yet, is replaced with a name of its own before the
//! file is read. Then what is around that name says what can be there. If the
//! name is not in the tokens, the cursor is in a string or a comment.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use fire::lexer::{FirePositionedToken, FireToken};

use super::features::{
    AxolOutlineKind, documentation, function_signature, outline_kind, signature,
};
use super::fixes::{AxolTextEdit, declares, import_change, position_at};
use super::index::{AxolIndex, AxolScope, AxolSymbolKind};
use super::position::{
    AxolLspPosition, AxolLspRange, closed_string, fire_position, offset_at, start_of,
};
use super::resolve::{AxolFile, AxolMeaning, AxolMembers, AxolTypeUse, AxolWorkspace};
use super::std_files;

/// What the word at the cursor becomes.
const CURSOR: &str = "axol__cursor";

/// The types that are words of the language.
const TYPES: [&str; 16] = [
    "any", "bool", "byte", "f32", "f64", "func", "int", "map", "mod", "nil", "oper", "string",
    "thread", "type", "uint", "vec",
];

/// The rest of the reserved words. `each` and `in` are not: they only mean
/// something in a `for each`.
const WORDS: [&str; 15] = [
    "as", "break", "const", "continue", "else", "false", "for", "if", "loop", "match", "return",
    "true", "try", "var", "while",
];

/// What the body of a type has.
const TYPE_ITEMS: [&str; 3] = ["const", "func", "var"];

/// The numbers are the ones of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolCompletionKind {
    Method = 2,
    Function = 3,
    Field = 5,
    Variable = 6,
    Class = 7,
    Module = 9,
    Keyword = 14,
    File = 17,
    Folder = 19,
    Constant = 21,
    Operator = 24,
}

/// The order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AxolCompletionGroup {
    /// The names that are only visible there, or what is asked about.
    Near = 0,
    File = 1,

    /// The names of Axol, and the methods that all the values of a kind have.
    Axol = 2,
    Word = 3,

    /// `__new` and the others that Axol calls: rarely written.
    Special = 4,

    /// The modules that would have to be imported.
    Module = 5,
}

/// Where the documentation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolCompletionDocs {
    None,

    /// Markdown.
    Text(String),

    /// At the top of this file, which was not read.
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolCompletion {
    /// What is written.
    pub label: String,
    pub kind: AxolCompletionKind,
    pub group: AxolCompletionGroup,

    /// The declaration.
    pub detail: String,

    /// The parameters and the return of a function, to go right after its name.
    pub arguments: String,

    /// The types that have the method, when it is not known which one it is.
    pub owners: String,
    pub docs: AxolCompletionDocs,

    /// What else has to change, away from the cursor: the import.
    pub import: Option<AxolTextEdit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolCompletions {
    /// What is replaced: the whole word at the cursor.
    pub range: AxolLspRange,
    pub items: Vec<AxolCompletion>,
}

/// What can be written at `position` of the open file `uri`. `trigger` is the
/// character that made the editor ask, if it was one of those that the server
/// chose: it may mean something else there.
pub fn complete(
    documents: &[(String, Arc<String>)],
    uri: &str,
    position: AxolLspPosition,
    trigger: Option<char>,
) -> Option<AxolCompletions> {
    let (_, text) = documents.iter().find(|(open, _)| open == uri)?;
    let offset = offset_at(text, position)?;
    let mut word = word_at(text, offset);

    if text[word.clone()].starts_with(|ch: char| ch.is_numeric()) {
        return None;
    }

    let workspace = with_cursor(documents, uri, word.clone())?;
    let file = &workspace.file;

    let at =
        file.index.tokens.iter().position(
            |token| matches!(&token.value, FireToken::Identifier(name) if name == CURSOR),
        );

    let items = match at {
        Some(at) => {
            let mut items = names(&workspace, at, trigger)?;

            // Where any name can go.
            if items
                .iter()
                .any(|item| item.group == AxolCompletionGroup::Axol)
                && is_alone(&file.index, at)
            {
                items.extend(modules(documents, uri, &word));
            }

            items
        }

        // In a string or a comment.
        None => {
            let (token, inside) = string_at(&file.text, &file.index.tokens, word.start)?;

            // The same part of the text without the name.
            word = inside.start..inside.end + word.len() - CURSOR.len();
            imports(&workspace, token)?
        }
    };

    let line = text[..offset].rfind(['\r', '\n']).map_or(0, |end| end + 1);

    let at = |offset: usize| AxolLspPosition {
        line: position.line,
        character: text[line..offset].chars().map(char::len_utf16).sum(),
    };

    Some(AxolCompletions {
        range: AxolLspRange {
            start: at(word.start),
            end: at(word.end),
        },
        items,
    })
}

/// The text at the top of a file, read from the disk.
pub fn file_docs(path: &PathBuf) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| AxolIndex::new(&text).docs)
}

/// The string around the cursor: its token, and the part of it to replace.
fn string_at(
    text: &str,
    tokens: &[FirePositionedToken],
    offset: usize,
) -> Option<(usize, Range<usize>)> {
    let cursor = fire_position(text, offset);

    let next = tokens.partition_point(|token| {
        (token.position.line, token.position.column.unwrap_or(1)) < cursor
    });

    let token = next.checked_sub(1)?;

    if !matches!(tokens[token].value, FireToken::StringLiteral(_)) {
        return None;
    }

    let start = start_of(text, &tokens[token].position);
    let limit = tokens
        .get(next)
        .map_or(text.len(), |next| start_of(text, &next.position));

    let quote = if text[start..].starts_with('#') { 2 } else { 1 };

    // One that is not closed takes the quote of the next one, unless Fire's
    // scan found something before it.
    let closed = closed_string(&text[start..])
        .map(|length| start + length)
        .filter(|end| *end <= limit);

    if let Some(end) = closed {
        let inside = start + quote..end - quote;

        return (inside.start <= offset && offset <= inside.end).then_some((token, inside));
    }

    // Up to the end of the line. What is after the cursor may be code.
    let is_path = |ch: char| ch.is_alphanumeric() || "/@_-.".contains(ch);
    let line = text[start..offset].contains('\n');

    (!line && start + quote <= offset).then(|| (token, around(text, offset, is_path)))
}

/// The name around the cursor, which may be empty.
fn word_at(text: &str, offset: usize) -> Range<usize> {
    around(text, offset, |ch| ch == '_' || ch.is_alphanumeric())
}

fn around(text: &str, offset: usize, is_part: impl Fn(char) -> bool) -> Range<usize> {
    let before = text[..offset].trim_end_matches(&is_part).len();
    let after = &text[offset..];

    before..offset + after.len() - after.trim_start_matches(&is_part).len()
}

/// Whether the token `at` is a name on its own, where a value goes.
fn is_alone(index: &AxolIndex, at: usize) -> bool {
    let is_after = at.checked_sub(1).is_some_and(|before| {
        matches!(
            index.token(before),
            Some(FireToken::Dot | FireToken::Colon | FireToken::As)
        )
    });

    !is_after && !index.is_type_place(at)
}

/// The modules of the std that the file does not have, each with its import.
fn modules(
    documents: &[(String, Arc<String>)],
    uri: &str,
    word: &Range<usize>,
) -> Vec<AxolCompletion> {
    // As it is in the editor, for that is what the import goes in.
    let Some(workspace) = AxolWorkspace::new(documents, uri) else {
        return Vec::new();
    };

    let file = &workspace.file;

    if file.index.own_import {
        return Vec::new();
    }

    std_files::modules()
        .filter(|name| !declares(&file.index, name))
        .filter_map(|name| {
            let (range, text) = import_change(
                file,
                Some(word.start),
                &format!("import(\"{name}\") as {name};"),
            );

            // An editor can't make two changes in the same place.
            if word.start <= range.start && range.start <= word.end {
                return None;
            }

            let docs = std_files::text(name).and_then(|text| AxolIndex::new(text).docs);
            let position = position_at(&file.text, range.start);

            Some(AxolCompletion {
                label: name.to_string(),
                kind: AxolCompletionKind::Module,
                group: AxolCompletionGroup::Module,
                detail: format!("import(\"{name}\")"),
                arguments: String::new(),
                owners: format!("import(\"{name}\")"),
                docs: docs.map_or(AxolCompletionDocs::None, AxolCompletionDocs::Text),
                import: Some(AxolTextEdit {
                    range: AxolLspRange {
                        start: position,
                        end: position,
                    },
                    text,
                }),
            })
        })
        .collect()
}

// Imports.

/// What the `import` whose string is the token `at` can bring. `None` if the
/// string is not of an `import`.
fn imports(workspace: &AxolWorkspace, at: usize) -> Option<Vec<AxolCompletion>> {
    let file = &workspace.file;

    if !file.index.is_import(at.checked_sub(2)?) {
        return None;
    }

    let item = |label: String, kind, group, docs| AxolCompletion {
        detail: format!("import(\"{label}\")"),
        label,
        kind,
        group,
        arguments: String::new(),
        owners: String::new(),
        docs,
        import: None,
    };

    let std = std_files::modules().map(|name| {
        let docs = std_files::text(name).and_then(|text| AxolIndex::new(text).docs);

        item(
            name.to_string(),
            AxolCompletionKind::Module,
            AxolCompletionGroup::Axol,
            docs.map_or(AxolCompletionDocs::None, AxolCompletionDocs::Text),
        )
    });

    let local = workspace.importable(file).into_iter().map(|(label, path)| {
        let kind = if label.starts_with('@') {
            AxolCompletionKind::Module
        } else if path.ends_with("mod.fire") {
            AxolCompletionKind::Folder
        } else {
            AxolCompletionKind::File
        };

        // What the editor has wins, as in everything else.
        let outline = workspace.packages().outline(&path);

        let text = match &outline {
            Some(outline) => Some(outline.text.as_str()),
            None => workspace.open_text(&path),
        };

        let docs = match text {
            Some(text) => AxolIndex::new(text)
                .docs
                .map_or(AxolCompletionDocs::None, AxolCompletionDocs::Text),

            None => AxolCompletionDocs::File(path),
        };

        item(label, kind, AxolCompletionGroup::File, docs)
    });

    Some(std.chain(local).collect())
}

// Names.

/// What can take the place of the name `CURSOR`, the token `at`.
fn names(
    workspace: &AxolWorkspace,
    at: usize,
    trigger: Option<char>,
) -> Option<Vec<AxolCompletion>> {
    let file = &workspace.file;
    let index = &file.index;

    workspace.start_list();

    let before = at.checked_sub(1);
    let previous = before.and_then(|before| index.token(before));
    let is_type = index.is_type_place(at);

    // `a..b`, `1 / 2`: not what the character was chosen for.
    let is_expected = match trigger {
        Some('.') => matches!(previous, Some(FireToken::Dot)),
        Some(':') => matches!(previous, Some(FireToken::Colon)),
        Some(_) => false,
        None => true,
    };

    if !is_expected {
        return None;
    }

    if let Some(FireToken::For) = previous {
        return Some(vec![word_item("each")]);
    }

    // A new name.
    if index.declared_at(at).is_some() || is_after_declaring(index, at) {
        return None;
    }

    if index.is_before_in(at) {
        return Some(vec![word_item("in")]);
    }

    match (previous, before) {
        (Some(FireToken::Dot), Some(dot)) => return members(workspace, dot),

        (Some(FireToken::Colon), Some(colon)) if index.is_path_colon(colon) => {
            let mut names = workspace.exports_before(file, colon)?;

            if is_type {
                names.retain(|name| {
                    workspace.for_item(|| workspace.type_use(name)) != AxolTypeUse::None
                });
            }

            return Some(items(workspace, names, AxolCompletionGroup::Near));
        }

        _ => {}
    }

    if is_type || matches!(previous, Some(FireToken::As)) {
        return Some(types(workspace, at, is_type && index.is_super(at)));
    }

    // `Point:{x = 1, `
    if matches!(previous, Some(FireToken::LeftCurlyBrace | FireToken::Comma))
        && let Some(open) = index.construction_around(at)
    {
        let fields = workspace.fields_before(file, open)?;

        return Some(items(workspace, fields, AxolCompletionGroup::Near));
    }

    // After a `:`, it could only be one of those.
    if trigger.is_some() {
        return None;
    }

    if index.is_type_item(at) {
        return Some(TYPE_ITEMS.map(word_item).to_vec());
    }

    let mut found = visible(workspace, at);

    found.extend(TYPES.iter().chain(&WORDS).map(|word| word_item(word)));
    Some(found)
}

/// The files, with the name `CURSOR` in the place of `word`.
fn with_cursor(
    documents: &[(String, Arc<String>)],
    uri: &str,
    word: Range<usize>,
) -> Option<AxolWorkspace> {
    let mut documents = documents.to_vec();
    let (_, text) = documents.iter_mut().find(|(open, _)| open == uri)?;

    let mut changed = text.to_string();
    changed.replace_range(word, CURSOR);
    *text = Arc::new(changed);

    AxolWorkspace::new(&documents, uri)
}

/// Whether the word before, in the same line, is one that a new name follows.
/// It may not be a declaration yet: `var x = type `.
fn is_after_declaring(index: &AxolIndex, at: usize) -> bool {
    let Some(before) = at.checked_sub(1) else {
        return false;
    };

    matches!(
        index.token(before),
        Some(
            FireToken::Var
                | FireToken::Const
                | FireToken::Func
                | FireToken::Oper
                | FireToken::Type
                | FireToken::Mod
        )
    ) && index.tokens[before].position.line == index.tokens[at].position.line
}

/// Everything that can be written alone in the token `at`, but the reserved
/// words.
fn visible(workspace: &AxolWorkspace, at: usize) -> Vec<AxolCompletion> {
    let file = &workspace.file;
    let index = &file.index;
    let mut names = HashSet::new();
    let mut found = Vec::new();

    for (symbol, is_local) in index.visible(at) {
        let group = if is_local {
            AxolCompletionGroup::Near
        } else {
            AxolCompletionGroup::File
        };

        names.insert(index.symbols[symbol].name.as_str());
        found.extend(item(
            workspace,
            &AxolMeaning::Symbol(file.clone(), symbol),
            group,
        ));
    }

    let mut globals = workspace.globals();
    globals.retain(|global| global.name().is_some_and(|name| !names.contains(name)));

    found.extend(items(workspace, globals, AxolCompletionGroup::Axol));
    found
}

/// What can be written where a type goes. What a type extends can't be one of
/// the language.
fn types(workspace: &AxolWorkspace, at: usize, is_super: bool) -> Vec<AxolCompletion> {
    let file = &workspace.file;
    let mut found = Vec::new();

    for (symbol, is_local) in file.index.visible(at) {
        let meaning = AxolMeaning::Symbol(file.clone(), symbol);

        let header = file.index.symbols[symbol].header;

        // A type does not extend itself.
        if is_super && header.is_some_and(|(from, to)| (from..to).contains(&at)) {
            continue;
        }

        if workspace.for_item(|| workspace.type_use(&meaning)) == AxolTypeUse::None {
            continue;
        }

        let group = if is_local {
            AxolCompletionGroup::Near
        } else {
            AxolCompletionGroup::File
        };

        found.extend(item(workspace, &meaning, group));
    }

    if !is_super {
        found.extend(TYPES.map(word_item));
    }

    found
}

/// What can come after the `.` in the token `dot`.
fn members(workspace: &AxolWorkspace, dot: usize) -> Option<Vec<AxolCompletion>> {
    match workspace.members_before(&workspace.file, dot)? {
        AxolMembers::Known(own, shared) => {
            let mut found = items(workspace, own, AxolCompletionGroup::Near);

            found.extend(items(workspace, shared, AxolCompletionGroup::Axol));
            Some(found)
        }

        AxolMembers::Unknown => Some(any_members(workspace)),
    }
}

/// The members of the types of the file, and the methods of all the kinds of
/// values, each name once.
fn any_members(workspace: &AxolWorkspace) -> Vec<AxolCompletion> {
    let file = &workspace.file;
    let index = &file.index;

    let mut found: BTreeMap<String, Vec<(String, AxolCompletion)>> = BTreeMap::new();

    let own = index.symbols.iter().enumerate().filter(|(_, symbol)| {
        symbol.scope == AxolScope::Member
            && matches!(symbol.kind, AxolSymbolKind::Field | AxolSymbolKind::Method)
    });

    let mut add = |meaning: AxolMeaning, owner: &str, group| {
        if let Some(item) = item(workspace, &meaning, group) {
            found
                .entry(item.label.clone())
                .or_default()
                .push((owner.to_string(), item));
        }
    };

    for (symbol, declared) in own {
        let owner = declared
            .parent
            .map(|owner| index.symbols[owner].name.as_str());

        add(
            AxolMeaning::Symbol(file.clone(), symbol),
            owner.unwrap_or_default(),
            AxolCompletionGroup::File,
        );
    }

    for (name, kind) in std_files::BUILTINS {
        for method in workspace.builtin_members(name) {
            add(method, kind, AxolCompletionGroup::Axol);
        }
    }

    found.into_values().filter_map(merged).collect()
}

/// One item for what several types have. Their declarations may not be the
/// same, so each one goes in the documentation.
fn merged(mut all: Vec<(String, AxolCompletion)>) -> Option<AxolCompletion> {
    let mut owners: Vec<String> = all.iter().map(|(owner, _)| owner.clone()).collect();
    owners.dedup();

    let owners = owners.join(", ");

    if all.len() > 1 {
        let texts: Vec<String> = all
            .iter()
            .map(|(_, item)| match &item.docs {
                AxolCompletionDocs::Text(text) => format!("`{}`\n\n{text}", item.detail),
                _ => format!("`{}`", item.detail),
            })
            .collect();

        all[0].1.docs = AxolCompletionDocs::Text(texts.join("\n\n---\n\n"));

        if all
            .iter()
            .any(|(_, item)| item.arguments != all[0].1.arguments)
        {
            all[0].1.arguments = String::new();
            all[0].1.detail = owners.clone();
        }
    }

    let (_, mut item) = all.swap_remove(0);
    item.owners = owners;

    Some(item)
}

fn word_item(word: &str) -> AxolCompletion {
    AxolCompletion {
        label: word.to_string(),
        kind: AxolCompletionKind::Keyword,
        group: AxolCompletionGroup::Word,
        detail: String::new(),
        arguments: String::new(),
        owners: String::new(),
        docs: AxolCompletionDocs::None,
        import: None,
    }
}

fn items(
    workspace: &AxolWorkspace,
    names: Vec<AxolMeaning>,
    group: AxolCompletionGroup,
) -> Vec<AxolCompletion> {
    names
        .iter()
        .filter_map(|name| item(workspace, name, group))
        .collect()
}

/// A name, with what it is in the end: `area as size;` is a function.
fn item(
    workspace: &AxolWorkspace,
    meaning: &AxolMeaning,
    group: AxolCompletionGroup,
) -> Option<AxolCompletion> {
    let label = meaning.name()?.to_string();
    let originals = workspace.for_item(|| workspace.originals(meaning.clone()));

    let docs = documentation(&originals);

    let (kind, detail, arguments) = match originals.last()? {
        AxolMeaning::Module(_) => (
            AxolCompletionKind::Module,
            own_signature(meaning),
            String::new(),
        ),

        AxolMeaning::Symbol(file, symbol) => (
            kind_of(file, *symbol),
            signature(file, *symbol),
            function_signature(file, *symbol, true)
                .map(|function| function.text())
                .unwrap_or_default(),
        ),
    };

    let group = if label.starts_with("__") && meaning.is_member() {
        AxolCompletionGroup::Special
    } else {
        group
    };

    Some(AxolCompletion {
        label,
        kind,
        group,
        detail,
        arguments,
        owners: String::new(),
        docs: docs.map_or(AxolCompletionDocs::None, AxolCompletionDocs::Text),
        import: None,
    })
}

fn own_signature(meaning: &AxolMeaning) -> String {
    match meaning {
        AxolMeaning::Symbol(file, symbol) => signature(file, *symbol),
        AxolMeaning::Module(_) => String::new(),
    }
}

fn kind_of(file: &Rc<AxolFile>, symbol: usize) -> AxolCompletionKind {
    match outline_kind(file, &file.index.symbols[symbol]) {
        AxolOutlineKind::Module => AxolCompletionKind::Module,
        AxolOutlineKind::Class => AxolCompletionKind::Class,
        AxolOutlineKind::Method => AxolCompletionKind::Method,
        AxolOutlineKind::Field => AxolCompletionKind::Field,
        AxolOutlineKind::Function => AxolCompletionKind::Function,
        AxolOutlineKind::Variable => AxolCompletionKind::Variable,
        AxolOutlineKind::Constant => AxolCompletionKind::Constant,
        AxolOutlineKind::Operator => AxolCompletionKind::Operator,
    }
}

#[cfg(test)]
mod tests {
    use fire::lexer::scan_source;

    use super::*;

    #[test]
    fn the_words_are_reserved() {
        for word in TYPES.iter().chain(&WORDS).chain(&TYPE_ITEMS) {
            let token = FireToken::from_string(word.to_string()).unwrap();

            assert!(!matches!(token, FireToken::Identifier(_)), "{word}");
        }
    }

    /// The string at the `‸`, as the part of it that is replaced.
    fn string(marked: &str) -> Option<&str> {
        let offset = marked.find('‸').unwrap();
        let text = marked.replacen('‸', "", 1);
        let scan = scan_source(&text, 0);
        let (_, range) = string_at(&text, &scan.tokens, offset)?;

        // The same bytes of `marked`, which has the mark in the middle.
        Some(&marked[range.start..range.end + '‸'.len_utf8()])
    }

    #[test]
    fn strings_around_the_cursor() {
        for (marked, expected) in [
            ("f(\"a‸b\");", Some("a‸b")),
            ("f(\"‸\");", Some("‸")),
            ("f(\"ab‸\");", Some("ab‸")),
            ("f(#\"a\"‸b\"#);", Some("a\"‸b")),
            ("f(‸\"ab\");", None),
            ("f(\"ab\"‸);", None),
            ("\"é\" + \"a\nb‸c\" + d;", Some("a\nb‸c")),
            // Not closed: what is after the cursor may be code.
            ("f(\"‸);\nvar b = 1;", Some("‸")),
            ("f(\"/a‸b) as c;\nvar b = \"x\";", Some("/a‸b")),
            ("f(\"/a);\nvar ‸b = \"x\";", None),
            ("f(\"/a);\nvar b = ‸;", None),
            ("\"‸", Some("‸")),
        ] {
            assert_eq!(string(marked), expected, "{marked}");
        }
    }
}
