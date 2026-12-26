//! Where the files of a package are: on disk, or in a `.axol`. The rules of the
//! imports are the same for both, and ask here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use super::package::AxolPackage;
use crate::bundle::AxolBundle;

#[derive(Debug, Clone, Default)]
pub enum AxolStorage {
    #[default]
    Disk,

    /// Its paths are virtual, and mean nothing on disk.
    Bundle(Rc<AxolBundle>),
}

impl AxolStorage {
    pub fn is_file(&self, path: &Path) -> bool {
        match self {
            Self::Disk => path.is_file(),
            Self::Bundle(bundle) => bundle.is_file(path),
        }
    }

    /// `path` without symbolic links.
    pub fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        match self {
            Self::Disk => super::canonicalize(path),
            Self::Bundle(bundle) => Ok(bundle.canonical(path)),
        }
    }

    /// Whether `path`, in the folder of `package`, is not in the one of another
    /// package of the same `.axol`. On disk, an `axol.toml` tells it.
    pub fn owns(&self, package: &AxolPackage, path: &Path) -> bool {
        match self {
            Self::Disk => true,
            Self::Bundle(bundle) => bundle
                .owner(path)
                .is_some_and(|owner| owner.dir == package.dir),
        }
    }

    /// When a file changed; `None` if it is not known, or if it can't change.
    pub fn modified(&self, path: &Path) -> Option<SystemTime> {
        match self {
            Self::Disk => match fs::metadata(path) {
                Ok(metadata) => metadata.modified().ok(),
                Err(_) => None,
            },

            Self::Bundle(_) => None,
        }
    }

    /// The folder on disk with the files that come with `package`.
    pub fn folder(&self, package: &AxolPackage) -> Result<PathBuf, String> {
        match self {
            Self::Disk => Ok(package.dir.clone()),
            Self::Bundle(bundle) => bundle.folder(package),
        }
    }
}
