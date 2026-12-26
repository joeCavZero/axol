//! Finds the `.fire` files of a project, imported or not. Folders whose name
//! starts with `.` and other projects inside this one are skipped.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::package::AxolPackage;
use super::project::MANIFEST;
use super::storage::AxolStorage;

/// A file or folder that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolFileProblem {
    pub path: PathBuf,
    pub message: String,
}

/// Finds the `.fire` files of a package.
pub struct AxolFileSearch<'a> {
    package: &'a AxolPackage,

    /// Files and folders already visited, by canonical path: links may lead
    /// to the same one twice, or back up.
    seen: HashSet<PathBuf>,
    files: Vec<PathBuf>,

    /// Links found on the way, and the canonical path each one leads to.
    links: Vec<(PathBuf, PathBuf)>,
    problems: Vec<AxolFileProblem>,
}

impl<'a> AxolFileSearch<'a> {
    pub fn new(package: &'a AxolPackage) -> Self {
        Self {
            package,
            seen: HashSet::new(),
            files: Vec::new(),
            links: Vec::new(),
            problems: Vec::new(),
        }
    }

    /// Adds the package's entry file, by the path it is run with.
    pub fn add_entry(&mut self, entry: &Path) {
        self.seen.insert(self.package.entry.clone());
        self.files.push(entry.to_path_buf());
    }

    /// Leaves the package's entry file out, wherever it is.
    pub fn skip_entry(&mut self) {
        self.seen.insert(self.package.entry.clone());
    }

    /// Adds what is in the folder where `/...` imports start.
    pub fn add_modules(&mut self) {
        if self.package.root.is_dir() {
            self.add_dir(&self.package.root);
        }
    }

    /// Adds what is in `tests/`, unless it is another project.
    pub fn add_tests(&mut self) {
        let tests = &self.package.tests;

        if tests.is_dir() && !tests.join(MANIFEST).is_file() {
            self.add_dir(tests);
        }
    }

    /// The symbolic links in the folders visited, and the canonical path of
    /// where each one leads, inside the package.
    pub fn links(&self) -> &[(PathBuf, PathBuf)] {
        &self.links
    }

    /// The files, sorted by path, and what could not be read.
    pub fn finish(mut self) -> (Vec<PathBuf>, Vec<AxolFileProblem>) {
        self.files.sort();

        (self.files, self.problems)
    }

    fn add_dir(&mut self, dir: &Path) {
        let dir = match crate::project::canonicalize(dir) {
            Ok(dir) => dir,
            Err(e) => return self.unreadable(dir, &e),
        };

        // What a link shows from outside can't be imported.
        if !dir.starts_with(&self.package.dir) || !self.seen.insert(dir.clone()) {
            return;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => return self.unreadable(&dir, &e),
        };

        for entry in entries.flatten() {
            let path = entry.path();

            if entry.file_type().is_ok_and(|kind| kind.is_symlink())
                && let Ok(target) = crate::project::canonicalize(&path)
                && target.starts_with(&self.package.dir)
            {
                self.links.push((path.clone(), target));
            }

            // `is_dir` and `is_file` follow links.
            if path.is_dir() {
                let hidden = entry.file_name().to_string_lossy().starts_with('.');

                if !hidden && !path.join(MANIFEST).is_file() {
                    self.add_dir(&path);
                }
            } else if path.is_file() && path.extension().is_some_and(|e| e == "fire") {
                self.add_file(&path);
            }
        }
    }

    fn add_file(&mut self, file: &Path) {
        let file = match crate::project::canonicalize(file) {
            Ok(file) => file,
            Err(e) => return self.unreadable(file, &e),
        };

        if self.package.check_owner(&file, &AxolStorage::Disk).is_ok()
            && self.seen.insert(file.clone())
        {
            self.files.push(file);
        }
    }

    fn unreadable(&mut self, path: &Path, problem: &std::io::Error) {
        self.problems.push(AxolFileProblem {
            path: path.to_path_buf(),
            message: format!("failed to read '{}': {problem}", path.to_string_lossy()),
        });
    }
}
