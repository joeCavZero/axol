//! An open `.axol`: the packages, modules and files that a run finds there
//! instead of on disk.
//!
//! Its paths are virtual. The ones of the program start with the name of the
//! `.axol` (`game.axol/src/main.fire`) and the ones of a library with its own
//! (`@vec2/src/mod.fire`). They must never be used on disk, where they could
//! find some file of the current folder.
//!
//! The ones of a `.axol` that is a library start with its whole path, as if the
//! file were a folder: `/p/libs/vec2.axol/src/mod.fire`, and
//! `/p/libs/vec2.axol/@util/src/mod.fire` for a library that it uses. They live
//! with real paths, and never are one: nothing can be inside a file.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use fire::prelude::*;

use super::code::decode_unit;
use super::extract::{AxolExtraction, copy_with_crc};
use super::index::{
    AxolBundleKind, AxolBundledFile, AxolBundledModule, AxolBundledPackage, AxolIndex,
    AxolModuleOutline, damaged, read_header,
};
use crate::project::AxolPackage;
use crate::standard::import::{AxolImporter, AxolImports, prelude_for};
use crate::standard::utils::fail;

/// How many links a path may go through, as in most systems.
const MAX_LINKS: usize = 40;

#[derive(Debug)]
pub struct AxolBundle {
    /// The file, as errors call it.
    shown: String,

    /// It stays open: another one may take its place while this one runs.
    file: RefCell<File>,

    index: Arc<AxolIndex>,

    /// What tells this index from any other.
    crc: u32,

    /// In the order of the index.
    packages: Vec<Bundled>,

    /// The path of the entry; the one of the folder, in a library.
    start: PathBuf,

    /// By path, the numbers of the package and of the module in it.
    modules: HashMap<PathBuf, (usize, usize)>,
    links: HashMap<PathBuf, PathBuf>,

    /// The entries, which may not be modules.
    entries: HashSet<PathBuf>,

    /// The files given by `package:path`, after the first call.
    extraction: RefCell<Option<AxolExtraction>>,
}

#[derive(Debug)]
struct Bundled {
    package: Rc<AxolPackage>,

    /// Each file and where its bytes start.
    files: Vec<(AxolBundledFile, u64)>,
}

/// An index that was read, and where the bytes of the files start.
type Indexed = (Arc<AxolIndex>, u64);

/// The header of a file and its size: another content has another.
type Stamp = (Vec<u8>, u64);

/// The libraries that this process read, by path, with the stamp that each file
/// had. The editor asks many things about the same library, each
/// one from the start, and each test of `axol test` loads it again.
static LIBRARIES: Mutex<Option<HashMap<PathBuf, (Stamp, Indexed)>>> = Mutex::new(None);

/// `AxolIndex::read` of a library. The header has the CRC32 of the index: while
/// it is the same, so is the index.
fn read_library(path: &Path, file: &mut File, shown: &str) -> Result<Indexed, String> {
    let unreadable = |e: std::io::Error| format!("failed to read '{shown}': {e}");

    let header = read_header(file).map_err(unreadable)?;
    let size = file.metadata().map_err(unreadable)?.len();
    let stamp = (header, size);

    let mut libraries = LIBRARIES.lock().unwrap_or_else(PoisonError::into_inner);
    let libraries = libraries.get_or_insert_default();

    if let Some((known, read)) = libraries.get(path)
        && *known == stamp
    {
        return Ok(read.clone());
    }

    let (index, offset) = AxolIndex::read(file, shown, AxolBundleKind::Library)?;
    let read = (Arc::new(index), offset);

    libraries.insert(path.to_path_buf(), (stamp, read.clone()));

    Ok(read)
}

impl AxolBundle {
    /// Opens a program.
    pub fn open(path: &Path) -> Result<Rc<Self>, String> {
        let name = path.file_name().unwrap_or(path.as_os_str());

        Self::open_as(path, Path::new(name), AxolBundleKind::Program)
    }

    /// Opens a library, whose `path` is canonical.
    pub fn open_library(path: &Path) -> Result<Rc<Self>, String> {
        let shown = path.to_string_lossy().into_owned();
        let mut file = open_file(path, &shown)?;
        let read = read_library(path, &mut file, &shown)?;

        Self::with_index(shown, file, read, path)
    }

    /// `open`, with another name for the folder of the program or library.
    pub fn open_as(path: &Path, name: &Path, kind: AxolBundleKind) -> Result<Rc<Self>, String> {
        let shown = path.to_string_lossy().into_owned();
        let mut file = open_file(path, &shown)?;
        let (index, offset) = AxolIndex::read(&mut file, &shown, kind)?;

        Self::with_index(shown, file, (Arc::new(index), offset), name)
    }

    fn with_index(
        shown: String,
        mut file: File,
        (index, mut offset): Indexed,
        name: &Path,
    ) -> Result<Rc<Self>, String> {
        let crc = match read_header(&mut file) {
            Ok(header) => header
                .last_chunk()
                .map_or(0, |crc| u32::from_le_bytes(*crc)),
            Err(e) => return Err(format!("failed to read '{shown}': {e}")),
        };

        let dirs = package_dirs(&index, name);

        let mut bundle = Self {
            shown,
            file: RefCell::new(file),
            index: index.clone(),
            crc,
            packages: Vec::new(),
            start: inside(&dirs[0], &index.start),
            modules: HashMap::new(),
            links: HashMap::new(),
            entries: HashSet::new(),
            extraction: RefCell::new(None),
        };

        for (number, (package, dir)) in index.packages.iter().zip(dirs).enumerate() {
            let entry = inside(&dir, &package.entry);

            if package.has_entry {
                bundle.entries.insert(entry.clone());
            }

            for (link, target) in &package.links {
                bundle
                    .links
                    .insert(inside(&dir, link), inside(&dir, target));
            }

            for (at, module) in package.modules.iter().enumerate() {
                bundle
                    .modules
                    .insert(inside(&dir, &module.path), (number, at));
            }

            let mut files = Vec::new();

            for file in &package.files {
                files.push((file.clone(), offset));
                offset += file.size;
            }

            bundle.packages.push(Bundled {
                package: Rc::new(AxolPackage {
                    root: inside(&dir, &package.root),
                    tests: inside(&dir, &package.tests),
                    entry,
                    // By number, in the index.
                    dependencies: Vec::new(),
                    dir,
                }),
                files,
            });
        }

        Ok(Rc::new(bundle))
    }

    /// The file where the program starts, and its package.
    pub fn entry(&self) -> AxolImporter {
        AxolImporter {
            file: self.start.clone(),
            package: Some(self.package(0)),
        }
    }

    pub fn package(&self, number: usize) -> Rc<AxolPackage> {
        self.packages[number].package.clone()
    }

    fn number_of(&self, package: &AxolPackage) -> Option<usize> {
        self.packages
            .iter()
            .position(|bundled| bundled.package.dir == package.dir)
    }

    /// What the index says of `package`, if it is of this file.
    pub fn described(&self, package: &AxolPackage) -> Option<&AxolBundledPackage> {
        self.number_of(package)
            .map(|number| &self.index.packages[number])
    }

    /// The files of `package`, each one with where its bytes start.
    pub fn files(&self, package: &AxolPackage) -> &[(AxolBundledFile, u64)] {
        self.number_of(package)
            .map_or(&[], |number| &self.packages[number].files)
    }

    /// Copies one of `files` to `out`.
    pub fn copy(
        &self,
        (file, offset): &(AxolBundledFile, u64),
        out: &mut impl Write,
    ) -> Result<(), String> {
        let bundle = &mut *self.file.borrow_mut();

        let copied = bundle
            .seek(SeekFrom::Start(*offset))
            .and_then(|_| copy_with_crc(&mut bundle.take(file.size), out))
            .map_err(|e| format!("failed to copy '{}' of '{}': {e}", file.path, self.shown))?;

        if copied == (file.size, file.crc) {
            Ok(())
        } else {
            Err(damaged(&self.shown, &format!("'{}' changed", file.path)))
        }
    }

    /// The libraries that `importer` uses, by the names it gives them.
    pub fn dependencies(&self, importer: &AxolPackage) -> Vec<(String, Rc<AxolPackage>)> {
        let described = self.described(importer);

        described
            .iter()
            .flat_map(|package| &package.dependencies)
            .map(|(name, number)| (name.clone(), self.package(*number)))
            .collect()
    }

    /// The library that `importer` calls `name`.
    pub fn library(&self, name: &str, importer: &AxolPackage) -> Option<Rc<AxolPackage>> {
        self.described(importer)?
            .dependencies
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, number)| self.package(*number))
    }

    /// The package that `path` is of. The folder of a library may be inside the
    /// one of who uses it.
    pub fn owner(&self, path: &Path) -> Option<Rc<AxolPackage>> {
        self.packages
            .iter()
            .map(|bundled| &bundled.package)
            .filter(|package| path.starts_with(&package.dir))
            .max_by_key(|package| package.dir.components().count())
            .cloned()
    }

    fn module(&self, path: &Path) -> Option<&AxolBundledModule> {
        let (package, module) = self.modules.get(path)?;

        Some(&self.index.packages[*package].modules[*module])
    }

    /// The outline of a module of a library.
    pub fn outline(&self, path: &Path) -> Option<&AxolModuleOutline> {
        self.module(path).map(|module| &module.outline)
    }

    /// The CRC32 of the index.
    pub fn crc(&self) -> u32 {
        self.crc
    }

    /// `path` without its links.
    pub fn canonical(&self, path: &Path) -> PathBuf {
        let mut path = path.to_path_buf();

        for _ in 0..MAX_LINKS {
            let next = path.ancestors().find_map(|link| {
                let target = self.links.get(link)?;
                let rest = path.strip_prefix(link).ok()?;

                // Joining nothing would add a `/`.
                Some(if rest.as_os_str().is_empty() {
                    target.clone()
                } else {
                    target.join(rest)
                })
            });

            match next {
                Some(next) => path = next,
                None => break,
            }
        }

        path
    }

    /// Whether there is a `.fire` in `path`, even if only its name is here.
    pub fn is_file(&self, path: &Path) -> bool {
        let path = self.canonical(path);

        self.modules.contains_key(&path) || self.entries.contains(&path)
    }

    /// Loads the module `importer`, without running its init.
    pub fn load(
        &self,
        fire: &mut FireEnv,
        imports: &Rc<AxolImports>,
        importer: AxolImporter,
    ) -> Result<FireUnit, FireError> {
        let sources = &imports.error_sources;
        let id = sources.get_or_insert_path(&importer.file);

        let Some(module) = self.module(&importer.file) else {
            return Err(fail(format!(
                "'{}' has no '{}'",
                self.shown,
                sources.display_path(id)
            )));
        };

        sources.insert_functions(id, module.functions.clone());

        let prelude = match prelude_for(fire, imports, importer) {
            Ok(prelude) => prelude,
            Err(e) => return Err(e),
        };

        decode_unit(fire, &module.code, &prelude, id)
            .map_err(|problem| fail(damaged(&self.shown, &problem)))
    }

    /// The folder with the files of `package`, on disk. They are extracted
    /// the first time.
    pub fn folder(&self, package: &AxolPackage) -> Result<PathBuf, String> {
        let Some(number) = self.number_of(package) else {
            return Err(format!("'{}' has no such package", self.shown));
        };

        let mut extraction = self.extraction.borrow_mut();

        let extraction = match &mut *extraction {
            Some(extraction) => extraction,

            slot => match AxolExtraction::new() {
                Ok(created) => slot.insert(created),
                Err(problem) => return Err(problem),
            },
        };

        extraction.folder(
            number,
            &self.packages[number].files,
            &mut self.file.borrow_mut(),
            &self.shown,
        )
    }

    /// Deletes what `folder` extracted. On Windows, a file in use stays, such as
    /// a library opened by `ffi`, and so does the folder.
    pub fn remove_extracted(&self) {
        // Its `Drop` does it.
        drop(self.extraction.take());
    }
}

/// `path`, written with `/`, inside `dir`.
fn inside(dir: &Path, path: &str) -> PathBuf {
    path.split('/')
        .filter(|part| !part.is_empty())
        .fold(dir.to_path_buf(), |dir, part| dir.join(part))
}

fn open_file(path: &Path, shown: &str) -> Result<File, String> {
    File::open(path).map_err(|e| format!("failed to open '{shown}': {e}"))
}

/// The virtual folder of each package: `name` for the one that was built, and
/// `@lib` for a library it uses, by the first name that something calls it;
/// `@lib-2` if there is another. If the one built is a library too, they are
/// inside `name`.
fn package_dirs(index: &AxolIndex, name: &Path) -> Vec<PathBuf> {
    let mut used = HashSet::new();
    let mut dirs = vec![name.to_path_buf()];

    let around = match index.kind {
        AxolBundleKind::Program => PathBuf::new(),

        AxolBundleKind::Library => {
            // What it has there itself keeps its place. The editor puts them on
            // the disk, where `@A` may be `@a`.
            used.extend(index.packages.iter().take(1).flat_map(names_at_the_top));
            name.to_path_buf()
        }
    };

    for number in 1..index.packages.len() {
        let library = index
            .packages
            .iter()
            .flat_map(|package| &package.dependencies)
            .find(|(_, dependency)| *dependency == number)
            .map_or("unknown", |(library, _)| library);

        let label = std::iter::once(format!("@{library}"))
            .chain((2..).map(|count| format!("@{library}-{count}")))
            .find(|label| !used.contains(&label.to_lowercase()))
            .unwrap_or_default();

        used.insert(label.to_lowercase());
        dirs.push(around.join(label));
    }

    dirs
}

/// The first part of every path that `package` has, in lowercase.
fn names_at_the_top(package: &AxolBundledPackage) -> impl Iterator<Item = String> {
    let modules = package.modules.iter().map(|module| &module.path);
    let files = package.files.iter().map(|file| &file.path);
    let links = package.links.iter().flat_map(|(link, to)| [link, to]);

    modules
        .chain(files)
        .chain(links)
        .chain([&package.root, &package.entry, &package.tests])
        .filter_map(|path| path.split('/').next())
        .map(str::to_lowercase)
}
