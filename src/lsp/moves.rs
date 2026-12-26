//! What to change in the imports when files or folders get another name.
//!
//! The editor asks before it moves them, so the disk still has the old names, and
//! an import is known by the file it leads to, not by its text.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::analyze::{canonical, canonical_folder, is_downloaded};
use super::fixes::AxolTextEdit;
use super::references::first_file;
use super::resolve::{AxolFile, AxolWorkspace};
use super::uri::{file_path, file_uri};
use crate::project::{AxolPackage, MANIFEST, MODULE_FILE, shown_path};
use crate::standard::import::{AxolImportTarget, AxolImporter, resolve_import};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct AxolMoves {
    /// What to change in each file, by URI, before anything is moved.
    pub files: Vec<(String, Vec<AxolTextEdit>)>,

    /// What the person has to do by hand.
    pub warnings: Vec<String>,
}

/// A file or folder, and where it goes. The folders of both are canonical.
struct Move {
    old: PathBuf,
    new: PathBuf,
}

/// What to change for each of the URIs `renamed`, given as the old and the new one.
pub fn moves(documents: &[(String, Arc<String>)], renamed: &[(String, String)]) -> AxolMoves {
    let mut moves = Vec::new();
    let mut folders: Vec<PathBuf> = Vec::new();

    for (old, new) in renamed {
        let (Some(old), Some(new)) = (file_path(old), file_path(new)) else {
            continue;
        };

        if is_downloaded(&old) {
            continue;
        }

        if let Some(folder) = old.parent()
            && !folders.iter().any(|known| known == folder)
        {
            folders.push(folder.to_path_buf());
        }

        // Not where the link leads, if it is one: that stays there.
        moves.push(Move {
            old: canonical_folder(&old),
            new: canonical_folder(&new),
        });
    }

    let mut found = AxolMoves::default();
    let mut seen = HashSet::new();

    for folder in folders {
        // The project is seen from one of its files.
        let Some((uri, text)) = first_file(&file_uri(&folder)) else {
            continue;
        };

        let mut documents = documents.to_vec();

        // It may be open with the URI written in another way.
        let path = file_path(&uri).map(|path| canonical(&path));
        let open = documents
            .iter()
            .find(|(open, _)| file_path(open).map(|path| canonical(&path)) == path)
            .map(|(open, _)| open.clone());

        let uri = open.unwrap_or_else(|| {
            documents.push((uri.clone(), Arc::new(text)));
            uri
        });

        let Some(workspace) = AxolWorkspace::new(&documents, &uri) else {
            continue;
        };

        let Some(package) = workspace.file.package.clone() else {
            continue;
        };

        if seen.insert(package.dir.clone()) {
            move_in(&workspace, &package, &moves, &mut found);
        }
    }

    found
}

/// Adds what to change in the project `package`.
fn move_in(
    workspace: &AxolWorkspace,
    package: &AxolPackage,
    moves: &[Move],
    found: &mut AxolMoves,
) {
    // The folder where imports start moves with the program.
    let root = moved(&package.root, moves).unwrap_or(package.root.clone());

    if let Some(entry) = moved(&package.entry, moves) {
        found.warnings.push(entry_warning(package, &entry));
    }

    let paths = workspace.project_files();

    for file in workspace.project_files_with(&paths, &["import"]) {
        let mut edits = Vec::new();

        for at in 0..file.index.tokens.len() {
            let Some(path) = file.index.import_at(at) else {
                continue;
            };

            let Some(target) = new_target(workspace, package, &file, path, moves) else {
                continue;
            };

            let place = &file.places()[at + 2];

            match import_path(&target, &root) {
                Some(new) if new == path => {}

                Some(new) => edits.push(AxolTextEdit {
                    range: place.range,
                    text: format!("\"{new}\""),
                }),

                None => found.warnings.push(format!(
                    "import(\"{path}\") was not changed, because nothing can import {} ({}:{})",
                    target.to_string_lossy(),
                    shown_path(file.path.strip_prefix(&package.dir).unwrap_or(&file.path)),
                    place.range.start.line + 1
                )),
            }
        }

        if !edits.is_empty()
            && let Some(uri) = workspace.uri_of(&file)
        {
            found.files.push((uri, edits));
        }
    }
}

/// Where the file that `import(path)` loads goes, if it moves.
fn new_target(
    workspace: &AxolWorkspace,
    package: &AxolPackage,
    file: &AxolFile,
    path: &str,
    moves: &[Move],
) -> Option<PathBuf> {
    // The std and the libraries are not in the project.
    let rest = path.strip_prefix('/')?;

    let importer = AxolImporter {
        file: file.path.clone(),
        package: file.package.clone(),
    };

    let target = match resolve_import(path, &importer, workspace.packages()) {
        Ok(AxolImportTarget::Local { file, .. }) => file,
        _ => return None,
    };

    // The import may go through a link, and that is what moves.
    let as_folder = || package.root.join(rest).join(MODULE_FILE);
    let as_file = || Some(package.root.join(format!("{rest}.fire"))).filter(|path| path.is_file());

    moved(&target, moves).or_else(|| moved(&as_file().unwrap_or_else(as_folder), moves))
}

/// Where `path` goes, if it or a folder around it moves.
fn moved(path: &Path, moves: &[Move]) -> Option<PathBuf> {
    moves
        .iter()
        .filter_map(|change| Some((change, path.strip_prefix(&change.old).ok()?)))
        // The change that is closest to it.
        .min_by_key(|(_, rest)| rest.components().count())
        .map(|(change, rest)| {
            if rest.as_os_str().is_empty() {
                change.new.clone()
            } else {
                change.new.join(rest)
            }
        })
}

/// What an import has to say to load `file`, where imports start at `root`. `None` if
/// nothing can.
fn import_path(file: &Path, root: &Path) -> Option<String> {
    let inside = file.strip_prefix(root).ok()?;

    let inside = if inside.file_name()? == MODULE_FILE {
        inside.parent()?.to_path_buf()
    } else if inside.extension()? == "fire" {
        inside.with_extension("")
    } else {
        return None;
    };

    let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();
    let path = format!("/{}", parts?.join("/"));

    // A string would need escapes for these, and an import never ends in `.fire`.
    let is_plain = !path.contains(['"', '\\']) && !path.chars().any(char::is_control);

    (is_plain && !path.ends_with(".fire")).then_some(path)
}

fn entry_warning(package: &AxolPackage, entry: &Path) -> String {
    let start = format!("the entry file moves, but {MANIFEST} was not changed");

    match entry.strip_prefix(&package.dir) {
        Ok(entry) => format!("{start}: set entry = \"{}\" in it", shown_path(entry)),
        Err(_) => start,
    }
}
