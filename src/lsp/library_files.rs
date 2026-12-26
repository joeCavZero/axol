//! The contours of the libraries that are a `.axol`, as files that an editor can
//! open: *go to definition* leads to them. They are put with the ones of the std,
//! in a folder for each content that a library had:
//!
//! ```text
//! libraries/vec2-1a2b3c4d/     the CRC32 of the index of vec2.axol
//!     .library                 the path of vec2.axol
//!     src/mod.fire
//!     @util/src/mod.fire       of a library that it uses
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::analyze::canonical;
use super::std_files::{cache_folder, write};
use crate::bundle::AxolBundle;
use crate::project::{AxolPackage, AxolPackages, AxolStorage, is_dependency_name};

/// Says which library a folder is of, for the names in it to be found after the
/// editor starts again.
const LIBRARY: &str = ".library";

fn root() -> Option<PathBuf> {
    cache_folder().map(|cache| cache.join("axol").join("libraries"))
}

/// Whether `path`, canonical, is one of these files, opened by the editor.
pub fn is_library_file(path: &Path) -> bool {
    root().is_some_and(|root| path.starts_with(canonical(&root)))
}

fn folder(bundle: &AxolBundle) -> Option<PathBuf> {
    let package = bundle.package(0);

    // It goes in a path, and anyone can have written it.
    let name = bundle
        .described(&package)
        .map(|described| described.name.as_str())
        .filter(|name| is_dependency_name(name) && name.len() <= 64)
        .unwrap_or("library");

    root().map(|root| root.join(format!("{name}-{:08x}", bundle.crc())))
}

/// Puts the contour `text` of the module `path` of `bundle` on the disk. Returns
/// where it is.
pub fn put(bundle: &AxolBundle, path: &Path, text: &str) -> Option<PathBuf> {
    let library = &bundle.package(0).dir;
    let folder = folder(bundle)?;
    let file = folder.join(path.strip_prefix(library).ok()?);

    if !write(&file, text) {
        return None;
    }

    // Without it, only the names of the file itself are found.
    if let Some(library) = library.to_str() {
        write(&folder.join(LIBRARY), library);
    }

    Some(canonical(&file))
}

/// Where one of these files, opened by the editor, is in its library, and the
/// package it is of. `None` if the library is no longer there, or is another.
pub fn origin(path: &Path) -> Option<(PathBuf, Rc<AxolPackage>, AxolPackages)> {
    let root = canonical(&root()?);
    let inside = path.strip_prefix(&root).ok()?;
    let folder_of_it = root.join(inside.iter().next()?);
    let library = fs::read_to_string(folder_of_it.join(LIBRARY)).ok()?;

    let packages = AxolPackages::default();
    let package = packages.open_file("", PathBuf::from(library)).ok()?;

    let AxolStorage::Bundle(bundle) = packages.storage_of(&package) else {
        return None;
    };

    if canonical(&folder(&bundle)?) != folder_of_it {
        return None;
    }

    let module = package.dir.join(path.strip_prefix(&folder_of_it).ok()?);

    bundle.outline(&module)?;

    let owner = bundle.owner(&module)?;

    Some((module, owner, packages))
}
