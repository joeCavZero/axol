//! Finds every library a project needs, downloads the missing ones and then
//! changes the project, all or nothing.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::libraries::edit::write_file;
use crate::libraries::git;
use crate::libraries::lock::{AxolLock, LOCK};
use crate::libraries::origin::AxolOrigin;
use crate::libraries::store::{AxolStaged, AxolStore, check_library};
use crate::project::{AxolDependency, AxolDependencySource, MANIFEST, load_project};

pub struct AxolInstaller {
    /// The project's folder, canonical.
    dir: PathBuf,
    store: AxolStore,

    /// The commits of the lock, plus the ones found now.
    known: AxolLock,

    /// Downloaded now, by their folder in `libs/`, where they are not yet.
    staged: BTreeMap<PathBuf, AxolStaged>,

    /// Whether missing libraries are downloaded.
    download: bool,
}

/// What a project needs in the end.
#[derive(Debug, Default)]
pub struct AxolPlan {
    pub lock: AxolLock,

    /// Of `libs/`.
    pub folders: BTreeSet<PathBuf>,
}

/// What `AxolInstaller::apply` did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AxolChanges {
    pub installed: usize,
    pub removed: usize,
}

/// A new text for the project's `axol.toml`.
pub struct AxolManifestEdit {
    pub old: String,
    pub new: String,
}

impl AxolInstaller {
    /// `dir` is the folder of the project's `axol.toml`.
    pub fn new(dir: &Path, download: bool) -> Result<Self, String> {
        let dir = match fs::canonicalize(dir) {
            Ok(dir) => dir,
            Err(e) => return Err(format!("failed to open '{}': {e}", dir.to_string_lossy())),
        };

        match AxolLock::read(&dir) {
            Ok(known) => Ok(Self {
                store: AxolStore::new(&dir),
                known,
                staged: BTreeMap::new(),
                download,
                dir,
            }),

            Err(problem) => Err(problem),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where a library's files are now: in `libs/` or still in `tmp/`.
    pub fn files(&self, folder: &Path) -> PathBuf {
        match self.staged.get(folder) {
            Some(staged) => staged.dir.clone(),
            None => self.store.path(folder),
        }
    }

    /// The commit and folder of a git library, downloaded if needed. `None`
    /// if it is missing and nothing may be downloaded.
    pub fn library(
        &mut self,
        name: &str,
        origin: &AxolOrigin,
    ) -> Result<Option<(String, PathBuf)>, String> {
        let key = origin.key();
        let known = self.known.get(&key).cloned().or_else(|| origin.commit());

        if let Some(commit) = &known {
            let folder = origin.folder(commit);

            if self.staged.contains_key(&folder) || self.store.has(&folder) {
                self.known.insert(key, commit.clone());

                return Ok(Some((commit.clone(), folder)));
            }
        }

        if !self.download {
            return Ok(None);
        }

        println!("Downloading {name} ({key})");

        let staged = match self.store.stage() {
            Ok(staged) => staged,
            Err(problem) => return Err(problem),
        };

        let downloaded = git::download(origin, known.as_deref(), &staged.dir).and_then(|commit| {
            check_library(&staged.dir)
                .and_then(|()| {
                    fs::remove_dir_all(staged.dir.join(".git"))
                        .map_err(|e| format!("failed to delete its .git folder: {e}"))
                })
                .map(|()| commit)
        });

        let commit = match downloaded {
            Ok(commit) => commit,
            Err(problem) => {
                return Err(format!(
                    "failed to install library '{name}' ({key}): {problem}"
                ));
            }
        };

        let folder = origin.folder(&commit);

        // Another origin may have the same commit.
        if !self.staged.contains_key(&folder) && !self.store.has(&folder) {
            self.staged.insert(folder.clone(), staged);
        }

        self.known.insert(key, commit.clone());

        Ok(Some((commit, folder)))
    }

    /// Goes through `dependencies`, the ones of the project, and all of
    /// theirs. `None` if a library is missing and nothing may be downloaded.
    pub fn plan(&mut self, dependencies: &[AxolDependency]) -> Result<Option<AxolPlan>, String> {
        let mut plan = AxolPlan::default();
        let mut seen = HashSet::from([self.dir.clone()]);
        let mut pending = VecDeque::from([(self.dir.clone(), dependencies.to_vec())]);

        while let Some((dir, dependencies)) = pending.pop_front() {
            for AxolDependency { name, source } in dependencies {
                let library = match source {
                    AxolDependencySource::Path(path) => {
                        let path = dir.join(path);
                        let path = fs::canonicalize(&path).unwrap_or(path);

                        if !path.join(MANIFEST).is_file() {
                            return Err(format!(
                                "library '{name}' not found: no {MANIFEST} in '{}'",
                                path.to_string_lossy()
                            ));
                        }

                        path
                    }

                    AxolDependencySource::Git { url, reference } => {
                        let origin = match AxolOrigin::new(&url, &reference) {
                            Ok(origin) => origin,
                            Err(problem) => return Err(format!("library '{name}': {problem}")),
                        };

                        let (commit, folder) = match self.library(&name, &origin) {
                            Ok(Some(found)) => found,
                            Ok(None) => return Ok(None),
                            Err(problem) => return Err(problem),
                        };

                        let files = self.files(&folder);

                        plan.lock.insert(origin.key(), commit);
                        plan.folders.insert(folder);

                        files
                    }
                };

                if !seen.insert(library.clone()) {
                    continue;
                }

                match load_project(&library) {
                    Ok(project) => pending.push_back((library, project.manifest.dependencies)),
                    Err(problem) => return Err(format!("library '{name}': {problem}")),
                }
            }
        }

        Ok(Some(plan))
    }

    /// Makes the project match `plan`: `libs/`, then `axol.lock`, then
    /// `axol.toml`. If one fails, the ones before it go back to how they
    /// were. What is not used anymore is removed at the end.
    pub fn apply(
        self,
        plan: &AxolPlan,
        manifest: Option<&AxolManifestEdit>,
    ) -> Result<AxolChanges, String> {
        let mut added = Vec::new();

        let undo_libraries = |added: &[&PathBuf]| {
            for folder in added {
                let _ = self.store.remove(folder);
            }
        };

        for (folder, staged) in &self.staged {
            match self.store.add(staged, folder) {
                Ok(true) => added.push(folder),
                Ok(false) => {}

                Err(problem) => {
                    undo_libraries(&added);
                    return Err(problem);
                }
            }
        }

        let undo_lock = match write_lock(&self.dir, &plan.lock) {
            Ok(undo) => undo,

            Err(problem) => {
                undo_libraries(&added);
                return Err(problem);
            }
        };

        if let Some(edit) = manifest
            && let Err(problem) = write_manifest(&self.dir, edit)
        {
            undo_lock();
            undo_libraries(&added);
            return Err(problem);
        }

        match self.store.prune(&plan.folders) {
            Ok(removed) => Ok(AxolChanges {
                installed: added.len(),
                removed,
            }),

            Err(problem) => Err(problem),
        }
    }
}

/// Writes `lock` if the file needs it. Returns what puts the old one back.
fn write_lock(dir: &Path, lock: &AxolLock) -> Result<impl FnOnce(), String> {
    let path = dir.join(LOCK);
    let old = fs::read_to_string(&path).ok();
    let new = lock.to_text();

    let same = match &old {
        Some(old) => *old == new,
        None => lock.is_empty(),
    };

    if !same {
        match write_file(&path, &new) {
            Ok(()) => {}
            Err(problem) => return Err(problem),
        }
    }

    Ok(move || {
        if same {
            return;
        }

        let _ = match old {
            Some(old) => write_file(&path, &old),
            None => fs::remove_file(&path).map_err(|e| e.to_string()),
        };
    })
}

/// Writes the new `axol.toml`, unless someone changed it in the meantime (a
/// download may take long).
pub fn write_manifest(dir: &Path, edit: &AxolManifestEdit) -> Result<(), String> {
    let path = dir.join(MANIFEST);

    match fs::read_to_string(&path) {
        Ok(text) if text == edit.old => write_file(&path, &edit.new),

        Ok(_) => Err(format!(
            "'{}' changed while axol was running: try again",
            path.to_string_lossy()
        )),

        Err(e) => Err(format!("failed to read '{}': {e}", path.to_string_lossy())),
    }
}
