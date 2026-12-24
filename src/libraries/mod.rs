//! Libraries that come from git repositories: `axol install`, `axol add`,
//! `axol update` and `axol remove` keep them in `.axol/`, next to the
//! `axol.toml` of the main project, and pin their commits in `axol.lock`.
//!
//! Only these commands use the network or write there. `axol run` just reads
//! what they left, through [`AxolLibraries`], and so does `axol libs`.

pub mod commands;
pub mod edit;
pub mod git;
pub mod install;
pub mod lock;
pub mod origin;
pub mod store;
pub mod tree;
pub mod update;

pub use commands::*;
pub use lock::*;
pub use origin::*;
pub use store::*;
pub use tree::*;

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// The installed libraries of a project, as `axol run` sees them.
#[derive(Debug)]
pub struct AxolLibraries {
    dir: PathBuf,
    store: AxolStore,

    /// Read when the first git library is imported.
    lock: OnceCell<Result<AxolLock, String>>,
}

impl AxolLibraries {
    /// The libraries of the main project, whose `axol.toml` is in `dir`.
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            store: AxolStore::new(dir),
            lock: OnceCell::new(),
        }
    }

    /// The folder of an installed library; `None` if it is not installed.
    pub fn find(&self, origin: &AxolOrigin) -> Result<Option<PathBuf>, String> {
        let lock = match self.lock.get_or_init(|| AxolLock::read(&self.dir)) {
            Ok(lock) => lock,
            Err(problem) => return Err(problem.clone()),
        };

        Ok(lock
            .get(&origin.key())
            .map(|commit| origin.folder(commit))
            .filter(|folder| self.store.has(folder))
            .map(|folder| self.store.path(&folder)))
    }
}
