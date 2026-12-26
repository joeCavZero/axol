//! Finds every library a project needs, downloads the missing ones and then
//! changes the project, all or nothing.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::bundle::AxolBundle;
use crate::libraries::edit::write_file;
use crate::libraries::git;
use crate::libraries::lock::{AxolLock, LOCK};
use crate::libraries::origin::{AxolOrigin, short_commit};
use crate::libraries::store::{AxolStaged, AxolStore, check_library};
use crate::libraries::update::AxolUpdate;
use crate::project::{
    AxolDependency, AxolDependencySource, AxolManifest, MANIFEST, library_file, load_project,
};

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

    /// Every git dependency found, from the project's own on.
    uses: Vec<AxolUse>,
}

/// A git dependency of the project or of a library.
#[derive(Debug)]
struct AxolUse {
    origin: AxolOrigin,
    commit: String,
    /// The name of who has it.
    user: String,
}

impl AxolPlan {
    /// A warning for each repository used at more than one commit.
    pub fn warnings(&self) -> Vec<String> {
        // In the order they were found: the project's come first.
        let mut repositories: Vec<Vec<&AxolUse>> = Vec::new();

        for found in &self.uses {
            let same = repositories
                .iter_mut()
                .find(|uses| uses[0].origin.same_repository(&found.origin));

            match same {
                Some(uses) => uses.push(found),
                None => repositories.push(vec![found]),
            }
        }

        repositories
            .iter()
            .filter_map(|uses| versions_warning(uses))
            .collect()
    }
}

/// The warning for the uses of one repository, if they have different
/// commits.
fn versions_warning(uses: &[&AxolUse]) -> Option<String> {
    // Commit, what it is called and who uses it.
    let mut versions: Vec<(&str, String, Vec<&str>)> = Vec::new();

    for found in uses {
        match versions.iter_mut().find(|v| v.0 == found.commit) {
            Some((_, _, users)) if users.contains(&found.user.as_str()) => {}
            Some((_, _, users)) => users.push(&found.user),
            None => versions.push((&found.commit, found.origin.label(), vec![&found.user])),
        }
    }

    if versions.len() < 2 {
        return None;
    }

    let labels: HashSet<&String> = versions.iter().map(|(_, label, _)| label).collect();
    let clear = labels.len() == versions.len();

    let shown: Vec<String> = versions
        .iter()
        .map(|(commit, label, users)| {
            let users = users.join(", ");

            if clear {
                format!("{label} (by {users})")
            } else {
                format!("{label} at {} (by {users})", short_commit(commit))
            }
        })
        .collect();

    Some(format!(
        "{} is used in {} versions: {}. Their types are different types and their globals are not shared.",
        uses[0].origin.repository(),
        versions.len(),
        shown.join(", ")
    ))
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
    /// `dir` is the folder of the project's `axol.toml`. Also deletes what
    /// interrupted downloads left there.
    pub fn new(dir: &Path, download: bool) -> Result<Self, String> {
        let dir = match crate::project::canonicalize(dir) {
            Ok(dir) => dir,
            Err(e) => return Err(format!("failed to open '{}': {e}", dir.to_string_lossy())),
        };

        let store = AxolStore::new(&dir);
        store.clean_tmp();

        match AxolLock::read(&dir) {
            Ok(known) => Ok(Self {
                store,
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

    /// Looks for new commits of `dependencies`, some of the project's, and of
    /// theirs. The next `plan` uses them.
    pub fn update(&mut self, dependencies: &[AxolDependency]) -> Result<AxolUpdate, String> {
        let mut update = AxolUpdate::default();

        // The project's name is not used: this plan is discarded.
        match self.walk("", dependencies, Some(&mut update)) {
            Ok(_) => Ok(update),
            Err(problem) => Err(problem),
        }
    }

    /// Goes through the dependencies of the project, and all of theirs.
    /// `None` if a library is missing and nothing may be downloaded.
    pub fn plan(&mut self, project: &AxolManifest) -> Result<Option<AxolPlan>, String> {
        self.walk(&project.name, &project.dependencies, None)
    }

    /// Goes through `dependencies`, the ones of the project, and all of
    /// theirs. `None` if a library is missing and nothing may be downloaded.
    /// With `update`, looks for the new commit of each one first.
    fn walk(
        &mut self,
        project: &str,
        dependencies: &[AxolDependency],
        mut update: Option<&mut AxolUpdate>,
    ) -> Result<Option<AxolPlan>, String> {
        let mut plan = AxolPlan::default();
        let mut seen = HashSet::from([self.dir.clone()]);
        let mut pending =
            VecDeque::from([(self.dir.clone(), project.to_string(), dependencies.to_vec())]);

        while let Some((dir, user, dependencies)) = pending.pop_front() {
            for AxolDependency { name, source } in dependencies {
                let library = match source {
                    AxolDependencySource::Path(path) => {
                        let path = dir.join(path);

                        // It has all that it needs: nothing to follow.
                        match library_file(&path) {
                            Some(Ok(file)) => match AxolBundle::open_library(&file) {
                                Ok(_) => continue,
                                Err(problem) => {
                                    return Err(format!("library '{name}': {problem}"));
                                }
                            },

                            Some(Err(problem)) => {
                                return Err(format!("library '{name}' not found: {problem}"));
                            }

                            None => {}
                        }

                        let path = crate::project::canonicalize(&path).unwrap_or(path);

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

                        if let Some(update) = update.as_deref_mut() {
                            let key = origin.key();
                            let locked = self.known.get(&key).map(String::as_str);
                            let user = (dir != self.dir).then_some(user.as_str());

                            match update.commit(&name, &origin, locked, user, &self.dir) {
                                Ok(Some(commit)) => self.known.insert(key, commit),
                                Ok(None) => {}
                                Err(problem) => return Err(problem),
                            }
                        }

                        let (commit, folder) = match self.library(&name, &origin) {
                            Ok(Some(found)) => found,
                            Ok(None) => return Ok(None),
                            Err(problem) => return Err(problem),
                        };

                        let files = self.files(&folder);

                        plan.lock.insert(origin.key(), commit.clone());
                        plan.uses.push(AxolUse {
                            origin,
                            commit,
                            user: user.clone(),
                        });
                        plan.folders.insert(folder);

                        files
                    }
                };

                if !seen.insert(library.clone()) {
                    continue;
                }

                match load_project(&library) {
                    Ok(project) => {
                        pending.push_back((library, name, project.manifest.dependencies));
                    }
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
