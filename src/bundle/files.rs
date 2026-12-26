//! Finds the files of a package that go in a `.axol` as they are: everything
//! in its folder that is not code, not Axol's own and not hidden.

use std::fs;
use std::path::{Path, PathBuf};

use super::index::{AXOL_EXTENSION, is_safe_path};
use crate::libraries::LOCK;
use crate::project::{AxolPackage, MANIFEST, shown_path};

/// A file, by its path in the package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AxolDataFile {
    /// With `/` in every system.
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Default)]
pub struct AxolDataFiles {
    /// Sorted by name.
    pub files: Vec<AxolDataFile>,

    /// The names of links to folders, which are not followed.
    pub skipped_links: Vec<String>,
}

/// The files that go with the code of `package`.
pub fn find_data_files(package: &AxolPackage) -> Result<AxolDataFiles, String> {
    let mut found = AxolDataFiles::default();

    match add_dir(package, &package.dir, &mut found) {
        Ok(()) => {}
        Err(problem) => return Err(problem),
    }

    found.files.sort();
    found.skipped_links.sort();

    Ok(found)
}

/// `path`, inside the package, as a `.axol` calls it.
pub fn name_in(package: &AxolPackage, path: &Path) -> Result<String, String> {
    let Ok(inside) = path.strip_prefix(&package.dir) else {
        return Err(format!(
            "'{}' is outside the project folder '{}'",
            path.to_string_lossy(),
            package.dir.to_string_lossy()
        ));
    };

    let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();

    match parts.map(|parts| parts.join("/")) {
        Some(name) if name.is_empty() || is_safe_path(&name) => Ok(name),

        _ => Err(format!(
            "'{}' can't go in a .axol: not every system accepts its name",
            path.to_string_lossy()
        )),
    }
}

/// Whether `path`, in the package, stays out. Its folder does not.
fn is_left_out(package: &AxolPackage, path: &Path, is_dir: bool) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();

    if name.starts_with('.') {
        return true;
    }

    if is_dir {
        // `is_test` knows a whole program that lives in `tests/`.
        return package.is_test(path) || path.join(MANIFEST).is_file();
    }

    let is_ours = path.parent() == Some(&package.dir) && (name == MANIFEST || name == LOCK);

    is_ours
        || path
            .extension()
            .is_some_and(|extension| extension == "fire" || extension == AXOL_EXTENSION)
}

/// `dir` is canonical: no link was followed to get there.
fn add_dir(package: &AxolPackage, dir: &Path, found: &mut AxolDataFiles) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| {
        format!("failed to read '{}': {e}", path.to_string_lossy())
    };

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return Err(failed(dir, e)),
    };

    for entry in entries {
        let (path, kind) = match entry.and_then(|entry| Ok((entry.path(), entry.file_type()?))) {
            Ok(entry) => entry,
            Err(e) => return Err(failed(dir, e)),
        };

        if is_left_out(package, &path, kind.is_dir()) {
            continue;
        }

        let name = match name_in(package, &path) {
            Ok(name) => name,
            Err(problem) => return Err(problem),
        };

        if kind.is_dir() {
            match add_dir(package, &path, found) {
                Ok(()) => {}
                Err(problem) => return Err(problem),
            }

            continue;
        }

        if kind.is_symlink() {
            match check_link(package, &path) {
                Ok(true) => {}

                Ok(false) => {
                    found.skipped_links.push(name);
                    continue;
                }

                Err(problem) => return Err(problem),
            }
        } else if !kind.is_file() {
            // Reading a pipe could wait forever.
            return Err(format!(
                "'{}' can't go in a .axol: it is not a file or a folder",
                path.to_string_lossy()
            ));
        }

        found.files.push(AxolDataFile { name, path });
    }

    Ok(())
}

/// Whether a symbolic link leads to a file, not to a folder. One that leaves
/// the package, or leads to what must stay out, such as `.env`, is an error.
fn check_link(package: &AxolPackage, link: &Path) -> Result<bool, String> {
    let shown = shown_path(link);

    let target = match crate::project::canonicalize(link) {
        Ok(target) => target,
        Err(e) => return Err(format!("symbolic link '{shown}' is broken: {e}")),
    };

    if !target.starts_with(&package.dir) {
        return Err(format!(
            "symbolic link '{shown}' leads out of its project, to '{}'",
            target.to_string_lossy()
        ));
    }

    if target.is_dir() {
        return Ok(false);
    }

    let left_out = is_left_out(package, &target, false)
        || target
            .ancestors()
            .skip(1)
            .take_while(|dir| *dir != package.dir)
            .any(|dir| is_left_out(package, dir, true));

    if left_out || !target.is_file() {
        return Err(format!(
            "symbolic link '{shown}' leads to '{}', which does not go in a .axol",
            target.to_string_lossy()
        ));
    }

    Ok(true)
}
