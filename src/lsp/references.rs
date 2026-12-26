//! Every use of a name in the project.
//!
//! A use is a token whose `AxolWorkspace::meaning` is the declaration. Another name
//! for it (`_square:area as square_area;`) is a declaration of its own.
//!
//! The text of a token is compared first: only then is it worth to find out
//! what it means.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use fire::lexer::FireToken;

use super::analyze::canonical;
use super::features::{AxolLocation, AxolOutlineKind, meaning_at, outline_kind};
use super::index::{AxolIndex, AxolScope, AxolSymbolKind};
use super::position::{AxolLspPosition, AxolLspRange};
use super::resolve::{AxolFile, AxolMeaning, AxolWorkspace, Member, Value};
use super::uri::{file_path, file_uri};
use crate::project::{AxolFileSearch, AxolPackage, search_project};

/// How many names `symbols` gives.
const MAX_SYMBOLS: usize = 200;

/// A declaration, by its place in `AxolIndex::symbols`.
pub type AxolDeclared = (Rc<AxolFile>, usize);

/// A token.
pub type AxolUse = (Rc<AxolFile>, usize);

/// Where a name is in the project.
pub struct AxolUses {
    /// What was declared with it: more than one if a type and what it extends
    /// have a member with the same name, which is one for who uses it.
    pub declared: Vec<AxolDeclared>,

    /// The declarations that are in the project, and all that surely leads to
    /// one of them.
    pub certain: Vec<AxolUse>,

    /// The `x.name` where it is not known what `x` is.
    pub uncertain: Vec<AxolUse>,

    /// Whether some use may be missing, because it takes too much to know what
    /// some name is.
    pub incomplete: bool,
}

/// A name in the list of the whole project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolProjectSymbol {
    pub name: String,
    pub kind: AxolOutlineKind,
    pub location: AxolLocation,

    /// The type or `mod` it is in.
    pub owner: Option<String>,
}

/// Which declaration it is, whatever the workspace that found it.
pub(super) type Key = (PathBuf, usize);

pub(super) fn key(file: &AxolFile, symbol: usize) -> Key {
    (file.path.clone(), symbol)
}

impl AxolWorkspace {
    /// The files of the project that the file of the request is in: the ones
    /// `axol check` looks at. Only that one, if it is on its own.
    pub fn project_files(&self) -> Vec<PathBuf> {
        let own = &self.file.path;

        let mut files = match &self.file.package {
            Some(package) => files_of(package),
            None => Vec::new(),
        };

        if !files.contains(own) {
            // The entry, when it is a link.
            let real = canonical(own);

            files.retain(|file| *file != real);
            files.push(own.clone());
        }

        files
    }

    /// The files at `paths`, some of the `project_files`, that have one of `words`
    /// in their text. The others are not even read as code. Without words, all
    /// of them.
    pub fn project_files_with(&self, paths: &[PathBuf], words: &[&str]) -> Vec<Rc<AxolFile>> {
        let is_wanted =
            |text: &str| words.is_empty() || words.iter().any(|word| text.contains(word));

        if let Some(package) = &self.file.package {
            self.load_all(paths, package, is_wanted);
        }

        paths
            .iter()
            .filter_map(|path| self.loaded(path))
            .filter(|file| is_wanted(&file.text))
            .collect()
    }

    /// All the uses in the project of what is declared in `symbol` of `file`.
    pub fn uses(&self, file: &Rc<AxolFile>, symbol: usize) -> AxolUses {
        let declared = &file.index.symbols[symbol];

        // Nothing outside its function sees it.
        let paths = match declared.scope {
            AxolScope::Tokens { .. } => vec![self.file.path.clone()],
            _ => self.project_files(),
        };

        self.uses_in(&paths, file, symbol)
    }

    /// `uses`, only in some files of the project.
    pub fn uses_in(&self, paths: &[PathBuf], file: &Rc<AxolFile>, symbol: usize) -> AxolUses {
        let name = file.index.symbols[symbol].name.as_str();
        let declared = self.family(file, symbol);
        let keys: HashSet<Key> = declared.iter().map(|(file, at)| key(file, *at)).collect();

        let mut certain = Vec::new();
        let mut uncertain = Vec::new();

        for found in self.project_files_with(paths, &[name]) {
            for at in named(&found.index, name) {
                match self.for_token(|| self.meaning(&found, at)) {
                    Some(AxolMeaning::Symbol(owner, of)) => {
                        if keys.contains(&key(&owner, of)) {
                            certain.push((found.clone(), at));
                        }
                    }

                    Some(AxolMeaning::Module(_)) => {}

                    None => {
                        if self.for_token(|| self.may_be(&found, at, file, symbol)) {
                            uncertain.push((found.clone(), at));
                        }
                    }
                }
            }
        }

        AxolUses {
            declared,
            certain,
            uncertain,
            incomplete: self.gave_up(),
        }
    }

    /// Whether the token `at`, which has the name of `symbol` and no known
    /// meaning, may still be it: it comes after a value that is not known.
    fn may_be(&self, file: &Rc<AxolFile>, at: usize, owner: &AxolFile, symbol: usize) -> bool {
        let declared = &owner.index.symbols[symbol];

        let is_of_type = matches!(
            declared.kind,
            AxolSymbolKind::Field | AxolSymbolKind::Method
        );

        // The names of functions, and those that no other file sees.
        if matches!(declared.scope, AxolScope::Tokens { .. })
            || declared.scope == AxolScope::File && declared.name.starts_with('_')
        {
            return false;
        }

        self.is_after_unknown(file, at, is_of_type)
    }

    /// Whether the name in the token `at` is a member of something that is not
    /// known: of an object, or else of a module.
    pub(super) fn is_after_unknown(&self, file: &Rc<AxolFile>, at: usize, of_type: bool) -> bool {
        let index = &file.index;

        let end = match index.construction_of(at) {
            Some(open) => open.checked_sub(1).filter(|_| of_type),

            None => at.checked_sub(1).filter(|before| {
                if of_type {
                    matches!(index.token(*before), Some(FireToken::Dot))
                } else {
                    index.is_path_colon(*before)
                }
            }),
        };

        let (Some(end), Some(name)) = (end, index.name(at)) else {
            return false;
        };

        let Some(start) = index.chain_start(end) else {
            return true;
        };

        match self.evaluate(file, (start, end)) {
            None => true,

            Some(Value::Type(owner, symbol)) => {
                matches!(self.find_member(&owner, symbol, name), Member::Unknown)
            }

            // A type hint is not checked: what is there may be of a type that
            // extends it.
            Some(Value::Object(owner, _)) => !owner.is_methods,

            Some(_) => false,
        }
    }

    /// The declarations that are one for who uses them: those with the same name
    /// in a type and in what it extends, whatever one is asked about.
    fn family(&self, file: &Rc<AxolFile>, symbol: usize) -> Vec<AxolDeclared> {
        let declared = &file.index.symbols[symbol];
        let own = (file.clone(), symbol);

        let is_of_type = matches!(
            declared.kind,
            AxolSymbolKind::Field | AxolSymbolKind::Method
        );

        let Some(parent) = declared.parent.filter(|_| is_of_type) else {
            return vec![own];
        };

        let mut groups: Vec<Vec<AxolDeclared>> = self
            .lineages(file, parent)
            .iter()
            .map(|types| members_named(types, &declared.name))
            .collect();

        let mut family = vec![own];
        let mut known = HashSet::from([key(file, symbol)]);
        let mut next = 0;

        // From each one, to all that some type has together with it.
        while let Some((file, symbol)) = family.get(next).cloned() {
            let wanted = key(&file, symbol);

            groups.retain(|group| {
                let is_there = group.iter().any(|(file, at)| key(file, *at) == wanted);

                if is_there {
                    for (file, at) in group {
                        if known.insert(key(file, *at)) {
                            family.push((file.clone(), *at));
                        }
                    }
                }

                !is_there
            });

            next += 1;
        }

        family
    }

    /// For each type of the project, and for `symbol`: the type and all that
    /// it extends.
    pub(super) fn lineages(&self, file: &Rc<AxolFile>, symbol: usize) -> Vec<Vec<AxolDeclared>> {
        let mut found = vec![self.lineage(file, symbol)];

        for file in self.project_files_with(&self.project_files(), &[]) {
            for symbol in 0..file.index.symbols.len() {
                if file.index.is_type(symbol) {
                    found.push(self.lineage(&file, symbol));
                }
            }
        }

        found
    }

    fn lineage(&self, file: &Rc<AxolFile>, symbol: usize) -> Vec<AxolDeclared> {
        let mut found = vec![(file.clone(), symbol)];
        let mut known = HashSet::from([key(file, symbol)]);
        let mut next = 0;

        while let Some((file, symbol)) = found.get(next).cloned() {
            for tokens in &file.index.symbols[symbol].supers {
                if let Some(Value::Type(owner, parent)) =
                    self.for_token(|| self.evaluate(&file, *tokens))
                    && known.insert(key(&owner, parent))
                {
                    found.push((owner, parent));
                }
            }

            next += 1;
        }

        found
    }
}

/// The members of `types` called `name`.
pub(super) fn members_named(types: &[AxolDeclared], name: &str) -> Vec<AxolDeclared> {
    types
        .iter()
        .flat_map(|(file, symbol)| {
            file.index
                .members(*symbol)
                .filter(|member| file.index.symbols[*member].name == name)
                .map(|member| (file.clone(), member))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The tokens that are this name.
pub(super) fn named<'a>(index: &'a AxolIndex, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    (0..index.tokens.len()).filter(move |at| index.name(*at) == Some(name))
}

/// The files of a project: the ones `axol check` looks at.
fn files_of(package: &AxolPackage) -> Vec<PathBuf> {
    let mut search = AxolFileSearch::new(package);

    if package.entry.is_file() {
        search.add_entry(&package.entry);
    }

    search.add_modules();
    search.add_tests();
    search.finish().0
}

/// Where the name at `position` is used. The uses that are not certain are not
/// there.
pub fn references(
    workspace: &AxolWorkspace,
    position: AxolLspPosition,
    with_declaration: bool,
) -> Option<Vec<AxolLocation>> {
    let (_, AxolMeaning::Symbol(file, symbol)) = meaning_at(workspace, position)? else {
        return None;
    };

    let uses = workspace.uses(&file, symbol);
    let mut tokens = uses.certain;

    let names: Vec<(PathBuf, usize)> = uses
        .declared
        .iter()
        .map(|(file, symbol)| (file.path.clone(), file.index.symbols[*symbol].token))
        .collect();

    tokens.retain(|(file, at)| !names.contains(&(file.path.clone(), *at)));

    if with_declaration {
        let declared = uses.declared.into_iter().map(|(file, symbol)| {
            let token = file.index.symbols[symbol].token;

            (file, token)
        });

        tokens.splice(0..0, declared);
    }

    let locations = tokens.iter().filter_map(|(file, at)| {
        Some(AxolLocation {
            uri: workspace.uri_of(file)?,
            range: file.places()[*at].range,
        })
    });

    Some(locations.collect())
}

/// The uses, in the file, of the name at `position`, and whether each one gives
/// it a value.
pub fn highlights(
    workspace: &AxolWorkspace,
    position: AxolLspPosition,
) -> Option<Vec<(AxolLspRange, bool)>> {
    let (_, AxolMeaning::Symbol(file, symbol)) = meaning_at(workspace, position)? else {
        return None;
    };

    let own = [workspace.file.path.clone()];

    let uses = workspace.uses_in(&own, &file, symbol).certain;

    let found = uses.iter().map(|(file, at)| {
        let index = &file.index;

        let is_write = index.declared_at(*at).is_some()
            || index.is_assigned(*at)
            || index.construction_of(*at).is_some();

        (file.places()[*at].range, is_write)
    });

    Some(found.collect())
}

/// The names at the top of the files, and the members of their types and `mod`s,
/// with `query` in them. The files are those of the projects of the open
/// `documents` and of `folders`, and the documents that are in no project.
pub fn symbols(
    documents: &[(String, Arc<String>)],
    folders: &[String],
    query: &str,
) -> Vec<AxolProjectSymbol> {
    let mut documents = documents.to_vec();
    let mut uris: Vec<String> = documents.iter().map(|(uri, _)| uri.clone()).collect();

    // A project with no open file is seen from one of its files.
    for folder in folders {
        if let Some((uri, text)) = first_file(folder)
            && !uris.contains(&uri)
        {
            uris.push(uri.clone());
            documents.push((uri, Arc::new(text)));
        }
    }

    let query = query.to_lowercase();
    let mut seen = HashSet::new();
    let mut found = Vec::new();

    for uri in uris {
        // Each project once.
        if file_path(&uri).is_some_and(|path| seen.contains(&canonical(&path))) {
            continue;
        }

        let Some(workspace) = AxolWorkspace::new(&documents, &uri) else {
            continue;
        };

        let mut paths = workspace.project_files();
        paths.retain(|path| seen.insert(path.clone()));

        for file in workspace.project_files_with(&paths, &[]) {
            add_symbols(&workspace, &file, &query, &mut found);
        }
    }

    // What is most like the query first.
    found.sort_by_cached_key(|symbol| {
        let name = symbol.name.to_lowercase();

        (name != query, !name.starts_with(&query), name)
    });

    found.truncate(MAX_SYMBOLS);
    found
}

fn add_symbols(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    query: &str,
    found: &mut Vec<AxolProjectSymbol>,
) {
    let index = &file.index;
    let mut uri = None;

    for symbol in &index.symbols {
        if matches!(symbol.scope, AxolScope::Tokens { .. })
            || !symbol.name.to_lowercase().contains(query)
        {
            continue;
        }

        let Some(uri) = uri.get_or_insert_with(|| workspace.uri_of(file)) else {
            return;
        };

        let owner = symbol.parent.map(|parent| &index.symbols[parent].name);

        found.push(AxolProjectSymbol {
            name: symbol.name.clone(),
            kind: outline_kind(file, symbol),
            location: AxolLocation {
                uri: uri.clone(),
                range: file.places()[symbol.token].range,
            },
            owner: owner.cloned(),
        });
    }
}

/// One of the files of the project that the folder `uri` is in, as it is seen
/// from there, and its text.
pub(super) fn first_file(uri: &str) -> Option<(String, String)> {
    let folder = file_path(uri)?;
    let project = search_project(&folder).ok()??;
    let package = AxolPackage::new(&project).ok()?;

    files_of(&package).into_iter().find_map(|file| {
        let text = fs::read_to_string(&file).ok()?;

        // If the folder is a link, by the link.
        let shown = file
            .strip_prefix(&package.dir)
            .map(|inside| project.root.join(inside))
            .unwrap_or(file.clone());

        Some((file_uri(&shown), text))
    })
}
