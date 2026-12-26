//! Another name for a declaration, in the whole project.
//!
//! What would change is tried in memory first, and all the names involved are
//! looked at again. If one of them stops being what it was, nothing changes.
//! That is instead of a rule for each way that two names can clash.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use fire::lexer::{FireToken, scan_source};

use super::analyze::{canonical, is_downloaded};
use super::features::touching;
use super::index::{AxolIndex, AxolScope, AxolSymbolKind};
use super::position::{AxolLspPosition, AxolLspRange, fire_position, is_inside};
use super::references::{AxolDeclared, AxolUse, AxolUses, Key, key, members_named};
use super::resolve::{AxolFile, AxolMeaning, AxolWorkspace};
use super::std_files::is_std_file;
use crate::bundle::AXOL_EXTENSION;

/// Names that mean something by themselves, without being reserved words.
const SPECIAL: [&str; 3] = ["each", "in", "import"];

/// What changes in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolRenamedFile {
    pub uri: String,
    pub changes: Vec<AxolRenamedUse>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolRenamedUse {
    pub range: AxolLspRange,

    /// Whether it surely is the declaration that was renamed.
    pub certain: bool,

    /// Where it is, for a person: `src/main.fire:12`.
    pub place: String,
}

/// The name at `position`, if it can be changed. The error says why it can't.
pub fn prepare_rename(
    workspace: &AxolWorkspace,
    position: AxolLspPosition,
) -> Result<AxolLspRange, String> {
    let (token, _) = renamed_at(workspace, position)?;

    Ok(workspace.file.places()[token].range)
}

/// What to change for the name at `position` of the file `uri`, one of the open
/// `documents`, to be `new`.
pub fn rename(
    documents: &[(String, Arc<String>)],
    uri: &str,
    position: AxolLspPosition,
    new: &str,
) -> Result<Vec<AxolRenamedFile>, String> {
    let Some(workspace) = AxolWorkspace::new(documents, uri) else {
        return Err("this is not a Fire file".to_string());
    };

    let (_, (file, symbol)) = renamed_at(&workspace, position)?;
    let old = file.index.symbols[symbol].name.clone();

    check_name(new)?;

    if old == new {
        return Ok(Vec::new());
    }

    let uses = workspace.uses(&file, symbol);

    if uses.incomplete {
        return Err(format!(
            "there may be uses of '{old}' that can't be found: too much depends on each other"
        ));
    }

    // Of these, the ones in the project are also in `uses.certain`.
    for (owner, at) in &uses.declared {
        check_owner(&workspace, owner, *at)?;
    }

    check_places(&workspace, &uses, new)?;
    check_meanings(&workspace, documents, uri, &uses, &old, new)?;

    changes(&workspace, &uses)
}

/// The name at `position` and what it stands for, if it can have another name.
fn renamed_at(
    workspace: &AxolWorkspace,
    position: AxolLspPosition,
) -> Result<(usize, AxolDeclared), String> {
    const NO_NAME: &str = "there is no name here";

    let file = &workspace.file;
    let index = &file.index;

    if !is_inside(&file.text, position) {
        return Err(NO_NAME.to_string());
    }

    let tokens: Vec<usize> = touching(file.places(), position)
        .into_iter()
        .flatten()
        .collect();

    let name = tokens
        .iter()
        .find_map(|token| Some((*token, index.name(*token)?)));

    let Some((token, name)) = name else {
        return Err(tokens
            .iter()
            .find_map(|token| why_not_a_name(file, *token))
            .unwrap_or(NO_NAME.to_string()));
    };

    if let Some(problem) = &workspace.problem {
        return Err(problem.clone());
    }

    match workspace.for_token(|| workspace.meaning(file, token)) {
        Some(AxolMeaning::Symbol(owner, symbol)) => {
            check_owner(workspace, &owner, symbol)?;

            Ok((token, (owner, symbol)))
        }

        Some(AxolMeaning::Module(_)) => Err(NO_NAME.to_string()),

        None => {
            let is_unknown = [true, false]
                .into_iter()
                .any(|of_type| workspace.is_after_unknown(file, token, of_type));

            Err(if is_unknown {
                format!(
                    "the type of the value is not known, so it can't be told which '{name}' this is: rename it where it is declared"
                )
            } else {
                format!("it is not known where '{name}' is declared")
            })
        }
    }
}

/// Why a token that is not a name can't be changed, if there is more to say.
fn why_not_a_name(file: &AxolFile, token: usize) -> Option<String> {
    let index = &file.index;

    if let Some(FireToken::StringLiteral(_)) = index.token(token) {
        return token
            .checked_sub(2)
            .and_then(|import| index.import_at(import))
            .map(|_| "this is the name of a file or module, not of a declaration".to_string());
    }

    let text = file.source((token, token + 1));

    text.starts_with(char::is_alphabetic)
        .then(|| format!("'{text}' is a word of the language"))
}

/// Whether a declaration can have another name.
fn check_owner(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    symbol: usize,
) -> Result<(), String> {
    let declared = &file.index.symbols[symbol];
    let name = &declared.name;

    if file.is_std || is_std_file(&file.path) {
        return Err(format!("'{name}' is part of Axol"));
    }

    if file.is_outline {
        let library = file
            .path
            .ancestors()
            .find(|path| path.extension().is_some_and(|e| e == AXOL_EXTENSION))
            .and_then(Path::file_name)
            .map_or("a library".to_string(), |name| {
                format!("the library '{}'", name.to_string_lossy())
            });

        return Err(format!(
            "'{name}' is declared in {library}, whose code is not here"
        ));
    }

    if is_downloaded(&file.path) {
        return Err(format!(
            "'{name}' is declared in a library that was downloaded"
        ));
    }

    let package = |file: &AxolFile| file.package.as_ref().map(|package| package.dir.clone());

    if package(file) != package(&workspace.file) {
        return Err(format!(
            "'{name}' is declared outside the project, in '{}'",
            file.path.to_string_lossy()
        ));
    }

    if name == "self" {
        return Err("'self' is the name that the object of a method always has".to_string());
    }

    if name.starts_with("__") {
        return Err(format!("'{name}' has a meaning for Fire, with this name"));
    }

    // A file on its own is the program.
    let is_entry = file
        .package
        .as_ref()
        .is_none_or(|package| package.entry == canonical(&file.path));

    if name == "main" && declared.scope == AxolScope::File && is_entry {
        return Err("'main' is where the program starts".to_string());
    }

    Ok(())
}

/// Whether `name` can be the name of a declaration.
fn check_name(name: &str) -> Result<(), String> {
    let scan = scan_source(name, 0);

    let is_name = match scan.tokens.as_slice() {
        [token] => matches!(&token.value, FireToken::Identifier(found) if found == name),
        _ => false,
    };

    if !is_name {
        return Err(match scan.tokens.as_slice() {
            [token]
                if !matches!(token.value, FireToken::Identifier(_))
                    && name.chars().all(char::is_alphanumeric)
                    && name.starts_with(char::is_alphabetic) =>
            {
                format!("'{name}' is a word of the language")
            }

            _ => format!("'{name}' is not a valid name"),
        });
    }

    if name.starts_with("__") {
        return Err(format!(
            "'{name}' can't be used: names that start with '__' are the ones Fire calls"
        ));
    }

    if SPECIAL.contains(&name) {
        return Err(format!("'{name}' already has a meaning in the language"));
    }

    Ok(())
}

/// Whether `new` is free where each declaration is, even if nothing uses it.
fn check_places(workspace: &AxolWorkspace, uses: &AxolUses, new: &str) -> Result<(), String> {
    for (file, symbol) in &uses.declared {
        let index = &file.index;

        let other = (0..index.symbols.len())
            .find(|other| index.symbols[*other].name == new && index.are_together(*symbol, *other));

        if let Some(other) = other {
            return Err(exists(workspace, new, file, index.symbols[other].token));
        }
    }

    // A type that has the member and extends, or is extended by, one that has
    // the other name.
    let keys: HashSet<Key> = keys_of(&uses.declared);

    let Some((file, symbol)) = uses.declared.first() else {
        return Ok(());
    };

    let declared = &file.index.symbols[*symbol];

    let is_of_type = matches!(
        declared.kind,
        AxolSymbolKind::Field | AxolSymbolKind::Method
    );

    let Some(parent) = declared.parent.filter(|_| is_of_type) else {
        return Ok(());
    };

    for types in workspace.lineages(file, parent) {
        let has_it = members_named(&types, &declared.name)
            .iter()
            .any(|(file, symbol)| keys.contains(&key(file, *symbol)));

        if !has_it {
            continue;
        }

        if let Some((file, other)) = members_named(&types, new).first() {
            let token = file.index.symbols[*other].token;

            return Err(exists(workspace, new, file, token));
        }
    }

    Ok(())
}

fn keys_of(declared: &[AxolDeclared]) -> HashSet<Key> {
    declared.iter().map(|(file, at)| key(file, *at)).collect()
}

/// Changes the names in memory, and compares what each one is before and after.
/// Only the tokens with one of the two names can change.
fn check_meanings(
    workspace: &AxolWorkspace,
    documents: &[(String, Arc<String>)],
    uri: &str,
    uses: &AxolUses,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let failed = || format!("'{old}' can't be renamed: it was not possible to check the result");

    let mut changed = documents.to_vec();
    let mut renamed: HashMap<PathBuf, HashSet<usize>> = HashMap::new();

    for (file, tokens) in by_file(&uses.certain) {
        let mut text = file.text.to_string();
        let places = file.places();

        for token in tokens.iter().rev() {
            text.replace_range(places[*token].start..places[*token].end, new);
        }

        let text = Arc::new(text);
        let file_uri = workspace.uri_of(&file).ok_or_else(failed)?;

        match changed.iter_mut().find(|(open, _)| *open == file_uri) {
            Some((_, open)) => *open = text,
            None => changed.push((file_uri, text)),
        }

        renamed.insert(file.path.clone(), tokens.into_iter().collect());
    }

    let after = AxolWorkspace::new(&changed, uri).ok_or_else(failed)?;
    let keys = keys_of(&uses.declared);

    // What is only seen in a function changes nothing in the other files.
    let is_local = uses.declared.iter().all(|(file, symbol)| {
        matches!(file.index.symbols[*symbol].scope, AxolScope::Tokens { .. })
    });

    let paths = if is_local {
        vec![workspace.file.path.clone()]
    } else {
        workspace.project_files()
    };

    let files = workspace.project_files_with(&paths, &[old, new]);
    after.project_files_with(&paths, &[old, new]);

    for file in files {
        let now = after.loaded(&file.path).ok_or_else(failed)?;

        if now.index.tokens.len() != file.index.tokens.len()
            || now.index.symbols.len() != file.index.symbols.len()
        {
            return Err(failed());
        }

        for at in involved(&file.index, old, new) {
            let was = workspace.for_token(|| workspace.meaning(&file, at));
            let is = after.for_token(|| after.meaning(&now, at));

            if meaning_key(&was) == meaning_key(&is) {
                continue;
            }

            let is_renamed = renamed
                .get(&file.path)
                .is_some_and(|tokens| tokens.contains(&at));

            return Err(match (is_renamed, &is, &was) {
                (true, None, _) => format!(
                    "'{new}' would not be seen here ({})",
                    place(workspace, &file, at)
                ),

                // The other declaration, or else what now leads to this one.
                (true, Some(AxolMeaning::Symbol(other, symbol)), _)
                | (false, _, Some(AxolMeaning::Symbol(other, symbol)))
                    if !other.is_std
                        && !other.is_outline
                        && !keys.contains(&key(other, *symbol)) =>
                {
                    exists(workspace, new, other, other.index.symbols[*symbol].token)
                }

                _ => exists(workspace, new, &file, at),
            });
        }
    }

    if after.gave_up() {
        return Err(failed());
    }

    Ok(())
}

/// The tokens that may mean something else after `old` becomes `new`.
fn involved(index: &AxolIndex, old: &str, new: &str) -> Vec<usize> {
    // Without a function of the program with this name, `import` is Axol's.
    let imports = old == "import";

    (0..index.tokens.len())
        .filter(|at| match index.token(*at) {
            Some(FireToken::Identifier(name)) => name == old || name == new,
            Some(FireToken::StringLiteral(_)) => imports,
            _ => false,
        })
        .collect()
}

fn meaning_key(meaning: &Option<AxolMeaning>) -> Option<(PathBuf, Option<usize>)> {
    match meaning {
        Some(AxolMeaning::Symbol(file, symbol)) => Some((file.path.clone(), Some(*symbol))),
        Some(AxolMeaning::Module(file)) => Some((file.path.clone(), None)),
        None => None,
    }
}

fn exists(workspace: &AxolWorkspace, name: &str, file: &AxolFile, token: usize) -> String {
    format!(
        "'{name}' already exists here ({})",
        place(workspace, file, token)
    )
}

/// `src/main.fire:12`.
fn place(workspace: &AxolWorkspace, file: &AxolFile, token: usize) -> String {
    let inside = workspace
        .file
        .package
        .as_ref()
        .and_then(|package| file.path.strip_prefix(&package.dir).ok());

    // Outside a project, there is only one file.
    let path = match (inside, file.path.file_name()) {
        (Some(inside), _) => crate::project::shown_path(inside),
        (None, Some(name)) => name.to_string_lossy().into_owned(),
        (None, None) => file.path.to_string_lossy().into_owned(),
    };

    let (line, _) = fire_position(&file.text, file.places()[token].start);

    format!("{path}:{line}")
}

/// The tokens of each file, in order.
fn by_file(uses: &[AxolUse]) -> Vec<(Rc<AxolFile>, Vec<usize>)> {
    let mut found: Vec<(Rc<AxolFile>, Vec<usize>)> = Vec::new();

    for (file, token) in uses {
        match found.iter_mut().find(|(known, _)| known.path == file.path) {
            Some((_, tokens)) => tokens.push(*token),
            None => found.push((file.clone(), vec![*token])),
        }
    }

    for (_, tokens) in &mut found {
        tokens.sort_unstable();
    }

    found
}

fn changes(workspace: &AxolWorkspace, uses: &AxolUses) -> Result<Vec<AxolRenamedFile>, String> {
    let certain: HashSet<(PathBuf, usize)> = uses
        .certain
        .iter()
        .map(|(file, at)| (file.path.clone(), *at))
        .collect();

    let all: Vec<AxolUse> = uses
        .certain
        .iter()
        .chain(&uses.uncertain)
        .cloned()
        .collect();

    by_file(&all)
        .into_iter()
        .map(|(file, tokens)| {
            let uri = workspace.uri_of(&file).ok_or("a file can't be opened")?;

            let changes = tokens.into_iter().map(|token| AxolRenamedUse {
                range: file.places()[token].range,
                certain: certain.contains(&(file.path.clone(), token)),
                place: place(workspace, &file, token),
            });

            Ok(AxolRenamedFile {
                uri,
                changes: changes.collect(),
            })
        })
        .collect()
}
