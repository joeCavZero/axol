//! Packages: a project as its files see it. Every file of a running program
//! belongs to one package, the program's own project or a library, and its
//! `/...` and `@name` imports are resolved there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::dependency::{AxolDependency, AxolDependencySource};
use crate::bundle::index::AxolModuleOutline;
use crate::bundle::{AXOL_EXTENSION, AxolBundle};
use crate::libraries::{AxolLibraries, AxolOrigin};

use super::project::{AxolProject, MANIFEST, MODULE_FILE, load_project};
use super::storage::AxolStorage;

/// The folder of a project's tests, next to its `axol.toml`.
pub const TESTS_DIR: &str = "tests";

/// A project whose files can be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolPackage {
    /// The folder of the `axol.toml`, canonical.
    pub dir: PathBuf,

    /// Where `/...` imports start: the folder of the entry file. Canonical,
    /// if it exists.
    pub root: PathBuf,

    /// The entry file, which can't be imported. Canonical, if it exists: a
    /// library may have none.
    pub entry: PathBuf,

    /// The folder of the tests. Canonical, if it exists.
    pub tests: PathBuf,

    pub dependencies: Vec<AxolDependency>,
}

impl AxolPackage {
    pub fn new(project: &AxolProject) -> Result<Self, String> {
        let dir = match crate::project::canonicalize(&project.root) {
            Ok(dir) => dir,

            Err(e) => {
                return Err(format!(
                    "failed to open '{}': {e}",
                    project.root.to_string_lossy()
                ));
            }
        };

        let entry = dir.join(&project.manifest.entry);
        let root = entry.parent().unwrap_or(&dir).to_path_buf();
        let tests = dir.join(TESTS_DIR);

        Ok(Self {
            root: crate::project::canonicalize(&root).unwrap_or(root),
            entry: crate::project::canonicalize(&entry).unwrap_or(entry),
            tests: crate::project::canonicalize(&tests).unwrap_or(tests),
            dependencies: project.manifest.dependencies.clone(),
            dir,
        })
    }

    /// The canonical path of a file this package may import: one of its own,
    /// once symbolic links are resolved, and not its entry file.
    pub fn importable(&self, path: &Path, storage: &AxolStorage) -> Result<PathBuf, String> {
        let file = match storage.canonicalize(path) {
            Ok(file) => file,
            Err(e) => return Err(format!("cannot open '{}': {e}", path.to_string_lossy())),
        };

        if file == self.entry {
            return Err("the entry file can't be imported".to_string());
        }

        self.check_owner(&file, storage).map(|()| file)
    }

    /// Whether `file` (canonical) is in `tests/`: it can import the private
    /// files of any folder, to test them. If the whole program is in there,
    /// its files are not tests.
    pub fn is_test(&self, file: &Path) -> bool {
        file.starts_with(&self.tests) && !self.root.starts_with(&self.tests)
    }

    /// Whether `file` (canonical) is one of this package's own.
    pub fn check_owner(&self, file: &Path, storage: &AxolStorage) -> Result<(), String> {
        if !file.starts_with(&self.dir) || !storage.owns(self, file) {
            return Err(format!(
                "'{}' is outside the project folder '{}'",
                file.to_string_lossy(),
                self.dir.to_string_lossy()
            ));
        }

        // A project kept inside this one is still another package: its files
        // must always resolve their imports there, so they are only reached
        // as a library.
        let inner = file
            .ancestors()
            .skip(1)
            .take_while(|dir| *dir != self.dir)
            .find(|dir| storage.is_file(&dir.join(MANIFEST)));

        match inner {
            Some(inner) => Err(format!(
                "'{}' belongs to another project, '{}': add it to [dependencies] and import it with '@name'",
                file.to_string_lossy(),
                inner.to_string_lossy()
            )),

            None => Ok(()),
        }
    }
}

/// The `.axol` file that the `path` of a dependency leads to, canonical, or why
/// there is none. `None` if it is about a folder, whatever its name is.
pub fn library_file(path: &Path) -> Option<Result<PathBuf, String>> {
    let is_named = |path: &Path| path.extension().is_some_and(|e| e == AXOL_EXTENSION);

    match crate::project::canonicalize(path) {
        Ok(file) if file.is_file() && (is_named(path) || is_named(&file)) => Some(Ok(file)),
        Ok(_) => None,

        Err(e) => {
            is_named(path).then(|| Err(format!("failed to open '{}': {e}", path.to_string_lossy())))
        }
    }
}

/// The packages of a run, by canonical folder: a library reached by two
/// paths is one package.
#[derive(Debug, Default)]
pub struct AxolPackages {
    loaded: RefCell<HashMap<PathBuf, Rc<AxolPackage>>>,

    /// The git libraries of the main project, which every package uses.
    installed: Option<AxolLibraries>,

    /// The libraries that are a `.axol`, by the canonical path of the file,
    /// which is also the folder of its package. Each one is opened once.
    bundles: RefCell<HashMap<PathBuf, Rc<AxolBundle>>>,

    /// Where the packages that are not in `bundles` are: all on disk, or all in
    /// the `.axol` that is running.
    storage: AxolStorage,
}

impl AxolPackages {
    /// The packages of a run of the project `main`.
    pub fn new(main: &AxolPackage) -> Self {
        Self::installed_in(&main.dir)
    }

    /// The same, when only the folder of the main project is known.
    pub fn installed_in(dir: &Path) -> Self {
        Self {
            loaded: RefCell::default(),
            installed: Some(AxolLibraries::new(dir)),
            ..Self::default()
        }
    }

    /// The packages of a `.axol`, which has all of them.
    pub fn bundled(bundle: Rc<AxolBundle>) -> Self {
        Self {
            storage: AxolStorage::Bundle(bundle),
            ..Self::default()
        }
    }

    /// Where the files of `package` are.
    pub fn storage_of(&self, package: &AxolPackage) -> AxolStorage {
        let bundles = self.bundles.borrow();

        package
            .dir
            .ancestors()
            .filter(|_| !bundles.is_empty())
            .find_map(|dir| bundles.get(dir))
            .map_or_else(
                || self.storage.clone(),
                |bundle| AxolStorage::Bundle(bundle.clone()),
            )
    }

    /// The libraries of `package`, each one by the name it gives it.
    pub fn libraries(
        &self,
        package: &AxolPackage,
    ) -> Result<Vec<(String, Rc<AxolPackage>)>, String> {
        if let AxolStorage::Bundle(bundle) = self.storage_of(package) {
            return Ok(bundle.dependencies(package));
        }

        let mut found = Vec::new();

        for dependency in &package.dependencies {
            match self.library(&dependency.name, package) {
                Ok((library, _)) => found.push((dependency.name.clone(), library)),
                Err(problem) => return Err(problem),
            }
        }

        Ok(found)
    }

    /// The outline of the module in `path`, if it is of a library that is a
    /// `.axol` and was already opened.
    pub fn outline(&self, path: &Path) -> Option<AxolModuleOutline> {
        let bundles = self.bundles.borrow();

        path.ancestors()
            .filter(|_| !bundles.is_empty())
            .find_map(|dir| bundles.get(dir))
            .and_then(|bundle| bundle.outline(path))
            .cloned()
    }

    /// Deletes the files that `package:path` took out of the libraries.
    pub fn remove_extracted(&self) {
        for bundle in self.bundles.borrow().values() {
            bundle.remove_extracted();
        }
    }

    pub fn insert(&self, package: AxolPackage) -> Rc<AxolPackage> {
        let package = Rc::new(package);

        self.loaded
            .borrow_mut()
            .insert(package.dir.clone(), package.clone());

        package
    }

    /// The library that `importer` calls `name`, and its canonical
    /// `mod.fire`.
    pub fn library(
        &self,
        name: &str,
        importer: &AxolPackage,
    ) -> Result<(Rc<AxolPackage>, PathBuf), String> {
        let found = match self.storage_of(importer) {
            AxolStorage::Disk => importer
                .dependencies
                .iter()
                .find(|dependency| dependency.name == name)
                .map(|dependency| self.find(dependency, importer)),

            AxolStorage::Bundle(bundle) => bundle.library(name, importer).map(Ok),
        };

        let package = match found {
            Some(Ok(package)) => package,
            Some(Err(problem)) => return Err(problem),

            None => {
                return Err(format!(
                    "library '{name}' is not in the [dependencies] of '{}'",
                    importer.dir.join(MANIFEST).to_string_lossy()
                ));
            }
        };

        let module = package.root.join(MODULE_FILE);
        let storage = self.storage_of(&package);

        if !storage.is_file(&module) {
            return Err(format!(
                "library '{name}' exports nothing: no {MODULE_FILE} in '{}'",
                package.root.to_string_lossy()
            ));
        }

        match package.importable(&module, &storage) {
            Ok(module) => Ok((package, module)),
            Err(problem) => Err(format!("library '{name}': {problem}")),
        }
    }

    /// The package of a dependency of `importer`, on disk.
    fn find(
        &self,
        dependency: &AxolDependency,
        importer: &AxolPackage,
    ) -> Result<Rc<AxolPackage>, String> {
        let name = &dependency.name;

        match &dependency.source {
            AxolDependencySource::Git { url, reference } => {
                let found =
                    AxolOrigin::new(url, reference).and_then(|origin| match &self.installed {
                        Some(installed) => installed.find(&origin),
                        None => Ok(None),
                    });

                let dir = match found {
                    Ok(Some(dir)) => dir,

                    Ok(None) => {
                        return Err(format!(
                            "library '{name}' is not installed: run 'axol install'"
                        ));
                    }

                    Err(problem) => return Err(format!("library '{name}': {problem}")),
                };

                self.open(name, &dir)
            }

            AxolDependencySource::Path(path) => {
                let path = importer.dir.join(path);

                match library_file(&path) {
                    Some(Ok(file)) => self.open_file(name, file),
                    Some(Err(problem)) => Err(format!("library '{name}' not found: {problem}")),
                    None => self.open(name, &path),
                }
            }
        }
    }

    /// The package that the `.axol` in `file` (canonical) is, opened once.
    pub fn open_file(&self, name: &str, file: PathBuf) -> Result<Rc<AxolPackage>, String> {
        if let Some(bundle) = self.bundles.borrow().get(&file) {
            return Ok(bundle.package(0));
        }

        match AxolBundle::open_library(&file) {
            Ok(bundle) => {
                let package = bundle.package(0);

                self.bundles.borrow_mut().insert(file, bundle);
                Ok(package)
            }

            Err(problem) => Err(format!("library '{name}': {problem}")),
        }
    }

    /// The package whose `axol.toml` is in `dir`, read once.
    fn open(&self, name: &str, dir: &Path) -> Result<Rc<AxolPackage>, String> {
        let dir = crate::project::canonicalize(dir).unwrap_or(dir.to_path_buf());

        if let Some(package) = self.loaded.borrow().get(&dir) {
            return Ok(package.clone());
        }

        if !dir.join(MANIFEST).is_file() {
            return Err(format!(
                "library '{name}' not found: no {MANIFEST} in '{}'",
                dir.to_string_lossy()
            ));
        }

        match load_project(&dir).and_then(|project| AxolPackage::new(&project)) {
            Ok(package) => Ok(self.insert(package)),
            Err(problem) => Err(format!("library '{name}': {problem}")),
        }
    }
}
