//! An open `.axol`: the packages, modules and files that a run finds there
//! instead of on disk.
//!
//! Its paths are virtual. The ones of the program start with the name of the
//! `.axol` (`game.axol/src/main.fire`) and the ones of a library with its own
//! (`@vec2/src/mod.fire`). They must never be used on disk, where they could
//! find some file of the current folder.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::prelude::*;

use super::code::decode_unit;
use super::extract::AxolExtraction;
use super::index::{AxolBundledFile, AxolBundledModule, AxolIndex, damaged};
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

    packages: Vec<Bundled>,

    /// The path of the entry.
    start: PathBuf,

    /// By path.
    modules: HashMap<PathBuf, AxolBundledModule>,
    links: HashMap<PathBuf, PathBuf>,

    /// The entries, which may not be modules.
    entries: HashSet<PathBuf>,

    /// The files given by `package:path`, after the first call.
    extraction: RefCell<Option<AxolExtraction>>,
}

#[derive(Debug)]
struct Bundled {
    package: Rc<AxolPackage>,
    dependencies: Vec<(String, usize)>,

    /// Each file and where its bytes start.
    files: Vec<(AxolBundledFile, u64)>,
}

impl AxolBundle {
    pub fn open(path: &Path) -> Result<Rc<Self>, String> {
        let name = path.file_name().unwrap_or(path.as_os_str());

        Self::open_as(path, Path::new(name))
    }

    /// `open`, with another name for the folder of the program.
    pub fn open_as(path: &Path, name: &Path) -> Result<Rc<Self>, String> {
        let shown = path.to_string_lossy().into_owned();

        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(e) => return Err(format!("failed to open '{shown}': {e}")),
        };

        let (index, mut offset) = AxolIndex::read(&mut file, &shown)?;
        let dirs = package_dirs(&index, name);

        let mut bundle = Self {
            shown,
            file: RefCell::new(file),
            packages: Vec::new(),
            start: inside(&dirs[0], &index.start),
            modules: HashMap::new(),
            links: HashMap::new(),
            entries: HashSet::new(),
            extraction: RefCell::new(None),
        };

        for (package, dir) in index.packages.into_iter().zip(dirs) {
            let entry = inside(&dir, &package.entry);

            if package.has_entry {
                bundle.entries.insert(entry.clone());
            }

            for (link, target) in &package.links {
                bundle
                    .links
                    .insert(inside(&dir, link), inside(&dir, target));
            }

            for module in package.modules {
                bundle.modules.insert(inside(&dir, &module.path), module);
            }

            let mut files = Vec::new();

            for file in package.files {
                let size = file.size;

                files.push((file, offset));
                offset += size;
            }

            bundle.packages.push(Bundled {
                package: Rc::new(AxolPackage {
                    root: inside(&dir, &package.root),
                    tests: inside(&dir, &package.tests),
                    entry,
                    // By number, in `Bundled`.
                    dependencies: Vec::new(),
                    dir,
                }),
                dependencies: package.dependencies,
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

    /// The library that `importer` calls `name`.
    pub fn library(&self, name: &str, importer: &AxolPackage) -> Option<Rc<AxolPackage>> {
        let importer = &self.packages[self.number_of(importer)?];

        importer
            .dependencies
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, number)| self.package(*number))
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

        let Some(module) = self.modules.get(&importer.file) else {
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

/// The virtual folder of each package: `name` for the program, and `@lib` for
/// a library, by the first name that something calls it; `@lib-2` if there is
/// another.
fn package_dirs(index: &AxolIndex, name: &Path) -> Vec<PathBuf> {
    let mut used = HashSet::new();
    let mut dirs = vec![name.to_path_buf()];

    for number in 1..index.packages.len() {
        let library = index
            .packages
            .iter()
            .flat_map(|package| &package.dependencies)
            .find(|(_, dependency)| *dependency == number)
            .map_or("unknown", |(library, _)| library);

        let label = std::iter::once(format!("@{library}"))
            .chain((2..).map(|count| format!("@{library}-{count}")))
            .find(|label| !used.contains(label))
            .unwrap_or_default();

        used.insert(label.clone());
        dirs.push(PathBuf::from(label));
    }

    dirs
}
