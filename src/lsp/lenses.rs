//! The buttons over what can be run: the program and each test.

use std::path::Path;
use std::sync::Arc;

use super::index::{AxolScope, AxolSymbolKind};
use super::position::AxolLspRange;
use super::resolve::AxolWorkspace;
use super::uri::file_path;
use crate::project::{AxolFileSearch, AxolPackage};
use crate::testing::{TEST_PREFIX, shown_name};

/// What a button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolAction {
    /// `axol run` in the folder, with this file if it is not a project.
    Run(Option<String>),

    /// `axol test --exact` in the folder, with this name: `file::function`, or a
    /// whole file.
    Test(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolLens {
    /// Where the button goes: over the start of it.
    pub range: AxolLspRange,
    pub title: &'static str,
    pub action: AxolAction,

    /// Where it runs: the folder of the project, or that of the file.
    pub folder: String,
}

/// The buttons of the open file `uri`.
pub fn lenses(documents: &[(String, Arc<String>)], uri: &str) -> Vec<AxolLens> {
    let Some(workspace) = AxolWorkspace::new(documents, uri) else {
        return Vec::new();
    };

    let file = &workspace.file;

    // One that was never saved can't be run, and nothing can in a project whose
    // `axol.toml` is invalid.
    let Some(opened) = file_path(uri).filter(|path| path.is_file()) else {
        return Vec::new();
    };

    if workspace.problem.is_some()
        || file.is_std
        || file.is_outline
        || super::analyze::is_downloaded(&file.path)
    {
        return Vec::new();
    }

    let place = match &file.package {
        Some(package) if file.path == package.entry || is_entry_link(&file.path, package) => {
            text_of(&package.dir).map(|folder| (folder, None))
        }

        Some(package) => return tests(&workspace, package),
        None => alone(&opened),
    };

    let Some((folder, name)) = place else {
        return Vec::new();
    };

    functions(&workspace)
        .filter(|(name, _)| *name == "main")
        .last()
        .map(|(_, function)| AxolLens {
            range: file.places()[file.index.symbols[function].token].range,
            title: "▶ Run",
            action: AxolAction::Run(name),
            folder,
        })
        .into_iter()
        .collect()
}

/// Whether `path` is the entry by the name it has in `axol.toml`, which may be a
/// link: `find_home` keeps that name.
fn is_entry_link(path: &Path, package: &AxolPackage) -> bool {
    crate::project::canonicalize(path).is_ok_and(|path| path == package.entry)
}

/// The folder and the name of a file that is not in a project.
fn alone(path: &Path) -> Option<(String, Option<String>)> {
    let folder = text_of(path.parent()?)?;
    let name = path.file_name()?.to_str()?;

    // `axol run` takes no other, and one that starts with `-` for a flag.
    let name = match name {
        _ if !name.ends_with(".fire") => return None,
        _ if name.starts_with('-') => format!("./{name}"),
        _ => name.to_string(),
    };

    Some((folder, Some(name)))
}

/// The buttons of a file of `tests/`: one for each function that `axol test` would
/// call, and one for all of them.
fn tests(workspace: &AxolWorkspace, package: &AxolPackage) -> Vec<AxolLens> {
    let file = &workspace.file;
    let index = &file.index;

    if !file.path.starts_with(&package.tests) {
        return Vec::new();
    }

    let mut search = AxolFileSearch::new(package);
    search.add_tests();

    if !search.finish().0.contains(&file.path) {
        return Vec::new();
    }

    let Some(folder) = text_of(&package.dir) else {
        return Vec::new();
    };

    let shown = shown_name(package, &file.path);
    let mut names: Vec<&str> = Vec::new();
    let mut found = Vec::new();

    for (name, function) in functions(workspace) {
        // The others are errors: a test has no parameters, and a name of its own.
        if !name.starts_with(TEST_PREFIX)
            || index.params(function).next().is_some()
            || names.contains(&name)
        {
            continue;
        }

        names.push(name);

        found.push(AxolLens {
            range: file.places()[index.symbols[function].token].range,
            title: "▶ Test",
            action: AxolAction::Test(format!("{shown}::{name}")),
            folder: folder.clone(),
        });
    }

    if !found.is_empty() {
        found.insert(
            0,
            AxolLens {
                range: AxolLspRange::default(),
                title: "▶ Test file",
                action: AxolAction::Test(shown),
                folder,
            },
        );
    }

    found
}

/// The functions at the top of the file, declared with `func`.
fn functions(workspace: &AxolWorkspace) -> impl Iterator<Item = (&str, usize)> {
    let symbols = workspace.file.index.symbols.iter().enumerate();

    symbols
        .filter(|(_, symbol)| {
            symbol.kind == AxolSymbolKind::Func && symbol.scope == AxolScope::File
        })
        .map(|(at, symbol)| (symbol.name.as_str(), at))
}

/// A path as text. One that is not UTF-8 can't be given to the editor.
fn text_of(path: &Path) -> Option<String> {
    path.to_str().map(String::from)
}
