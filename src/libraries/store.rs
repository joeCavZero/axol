//! The `.axol/` folder of a project:
//!
//! ```text
//! .axol/
//!     .gitignore      "*"
//!     libs/github.com/joecavzero/vec2/3f9c2ab81d04/
//!     tmp/
//! ```
//!
//! A library is prepared in a folder of its own in `tmp/` and then moved, so
//! what is in `libs/` is always complete, and never changes.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::libraries::origin::is_commit_folder;
use crate::project::{
    AxolDependencySource, AxolPackage, AxolStorage, MANIFEST, MODULE_FILE, load_project,
};

/// The folder's name.
pub const AXOL_DIR: &str = ".axol";

/// How old a folder of `tmp/` must be to be a download that was interrupted,
/// not one that another process is doing.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct AxolStore {
    dir: PathBuf,
}

/// A folder in `tmp/`, deleted with this value if it was not moved.
#[derive(Debug)]
pub struct AxolStaged {
    pub dir: PathBuf,
}

impl Drop for AxolStaged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl AxolStore {
    /// The store of the project whose `axol.toml` is in `project_dir`.
    /// Nothing is created yet.
    pub fn new(project_dir: &Path) -> Self {
        Self {
            dir: project_dir.join(AXOL_DIR),
        }
    }

    /// The full path of a library's folder (`AxolOrigin::folder`).
    pub fn path(&self, folder: &Path) -> PathBuf {
        self.dir.join("libs").join(folder)
    }

    /// Whether the library is there.
    pub fn has(&self, folder: &Path) -> bool {
        self.path(folder).join(MANIFEST).is_file()
    }

    /// Creates an empty folder in `tmp/`.
    pub fn stage(&self) -> Result<AxolStaged, String> {
        let tmp = self.dir.join("tmp");
        let ignore = self.dir.join(".gitignore");

        let created = fs::create_dir_all(&tmp).and_then(|()| {
            if ignore.exists() {
                Ok(())
            } else {
                fs::write(&ignore, "*\n")
            }
        });

        let dir = tmp.join(unique_name());

        match created.and_then(|()| fs::create_dir(&dir)) {
            Ok(()) => Ok(AxolStaged { dir }),
            Err(e) => Err(format!("failed to create '{}': {e}", dir.to_string_lossy())),
        }
    }

    /// Deletes what interrupted downloads left in `tmp/`. A folder that can't
    /// be deleted is not a problem: the next command tries again.
    pub fn clean_tmp(&self) {
        let entries = match fs::read_dir(self.dir.join("tmp")) {
            Ok(entries) => entries,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            // Not through a link, whose metadata is its own here.
            let abandoned = entry.metadata().is_ok_and(|metadata| {
                metadata.is_dir()
                    && metadata
                        .modified()
                        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > ABANDONED_AFTER))
            });

            if abandoned {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Moves a prepared library to `libs/`. Returns whether it did: if
    /// another process was faster, its folder is the one used.
    pub fn add(&self, staged: &AxolStaged, folder: &Path) -> Result<bool, String> {
        let target = self.path(folder);

        if self.has(folder) {
            return Ok(false);
        }

        let moved = match target.parent() {
            Some(parent) => {
                fs::create_dir_all(parent).and_then(|()| fs::rename(&staged.dir, &target))
            }
            None => Ok(()),
        };

        match moved {
            Ok(()) => Ok(true),
            Err(_) if self.has(folder) => Ok(false),
            Err(e) => Err(format!(
                "failed to create '{}': {e}",
                target.to_string_lossy()
            )),
        }
    }

    /// Removes a library, and the folders it leaves empty.
    pub fn remove(&self, folder: &Path) -> Result<(), String> {
        let path = self.path(folder);

        // Moved out first, so nobody sees half of it.
        let staged = match self.stage() {
            Ok(staged) => staged,
            Err(problem) => return Err(problem),
        };

        match fs::rename(&path, staged.dir.join("removed")) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "failed to remove '{}': {e}",
                    path.to_string_lossy()
                ));
            }
        }

        // `remove_dir` fails, as it should, on a folder still in use.
        for parent in folder.ancestors().skip(1) {
            if fs::remove_dir(self.path(parent)).is_err() {
                break;
            }
        }

        Ok(())
    }

    /// Removes the libraries whose folders are not in `used`. Returns how
    /// many.
    pub fn prune(&self, used: &BTreeSet<PathBuf>) -> Result<usize, String> {
        let mut found = Vec::new();
        self.find_libraries(Path::new(""), &mut found);

        found.retain(|folder| !used.contains(folder));

        for folder in &found {
            match self.remove(folder) {
                Ok(()) => {}
                Err(problem) => return Err(problem),
            }
        }

        Ok(found.len())
    }

    fn find_libraries(&self, folder: &Path, found: &mut Vec<PathBuf>) {
        let entries = match fs::read_dir(self.path(folder)) {
            Ok(entries) => entries,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            // Links are not followed: axol creates none here.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }

            let inner = folder.join(entry.file_name());

            if is_commit_folder(&entry.file_name().to_string_lossy()) {
                found.push(inner);
            } else {
                self.find_libraries(&inner, found);
            }
        }
    }
}

/// A name no other process, or earlier run, uses.
pub fn unique_name() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_nanos(),
        Err(_) => 0,
    };

    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Checks a downloaded library, still with its `.git`, without running any
/// of its code.
pub fn check_library(dir: &Path) -> Result<(), String> {
    let dir = match crate::project::canonicalize(dir) {
        Ok(dir) => dir,
        Err(e) => return Err(format!("failed to open '{}': {e}", dir.to_string_lossy())),
    };

    // Paths are shown from the library's folder: this one is temporary.
    let shown = |problem: String| {
        problem.replace(
            &format!("{}{}", dir.to_string_lossy(), std::path::MAIN_SEPARATOR),
            "",
        )
    };

    // Before anything is read through a link.
    match check_links(&dir, &dir) {
        Ok(()) => {}
        Err(problem) => return Err(shown(problem)),
    }

    if !dir.join(MANIFEST).is_file() {
        return Err(format!("the repository has no {MANIFEST}"));
    }

    let package = match load_project(&dir).and_then(|project| AxolPackage::new(&project)) {
        Ok(package) => package,
        Err(problem) => return Err(shown(problem)),
    };

    for dependency in &package.dependencies {
        if let AxolDependencySource::Path(_) = dependency.source {
            return Err(format!(
                "a downloaded library can't use path dependencies ('{}')",
                dependency.name
            ));
        }
    }

    let module = package.root.join(MODULE_FILE);

    if !module.is_file() {
        return Err(shown(format!(
            "the library exports nothing: no '{}'",
            module.to_string_lossy()
        )));
    }

    match package.importable(&module, &AxolStorage::Disk) {
        Ok(_) => Ok(()),
        Err(problem) => Err(shown(problem)),
    }
}

/// Checks that every symbolic link under `dir` leads to something inside
/// the library's folder, `root` (both canonical).
fn check_links(root: &Path, dir: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("failed to read '{}': {e}", dir.to_string_lossy());

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return Err(failed(e)),
    };

    for entry in entries {
        let (path, kind) = match entry.and_then(|entry| Ok((entry.path(), entry.file_type()?))) {
            Ok(found) => found,
            Err(e) => return Err(failed(e)),
        };

        if path == root.join(".git") {
            continue;
        }

        if kind.is_dir() {
            match check_links(root, &path) {
                Ok(()) => {}
                Err(problem) => return Err(problem),
            }
        }

        if !kind.is_symlink() {
            continue;
        }

        let target = match fs::read_link(&path) {
            Ok(target) => target,
            Err(e) => return Err(failed(e)),
        };

        let shown = path.to_string_lossy();

        // As written, too: a link that leaves the folder and comes back would
        // break when the folder is moved.
        if leaves(root, dir, &target) {
            return Err(format!("symbolic link '{shown}' leads out of the library"));
        }

        match crate::project::canonicalize(&path) {
            Ok(real) if real.starts_with(root) && !real.starts_with(root.join(".git")) => {}
            Ok(_) => return Err(format!("symbolic link '{shown}' leads out of the library")),
            // Where it would lead can't be checked.
            Err(_) => return Err(format!("symbolic link '{shown}' is broken")),
        }
    }

    Ok(())
}

/// Whether the text of a link in `dir` goes above `root` at some point.
fn leaves(root: &Path, dir: &Path, target: &Path) -> bool {
    let mut depth = match dir.strip_prefix(root) {
        Ok(inside) => inside.components().count(),
        Err(_) => return true,
    };

    for component in target.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return true,
        }
    }

    false
}
