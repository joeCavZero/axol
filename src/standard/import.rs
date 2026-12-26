//! The `import(path)` function. Each file gets its own, which knows the file
//! it was written in: a call resolves the same way during the file's init
//! and later, inside a function that another file calls.
//!
//! - `"io"` (no slash): a std module.
//! - `"/a/b"`: from the project root (the folder of the entry file):
//!   `a/b.fire` or `a/b/mod.fire`. If both exist, the import is ambiguous.
//! - `"/"`: the project root's own `mod.fire`, if there is one.
//! - `"@name"`: the library `name` of the `[dependencies]` in `axol.toml`,
//!   as a whole: the `mod.fire` of its root.
//!
//! A library is a project too. Its files see their own project: `/...`
//! starts at the library's root and `@name` looks in its dependencies.
//!
//! The entry file is where the program starts, not a module: no path can
//! import it.
//!
//! There are no relative paths: `./` and `..` are errors, and a path never
//! ends in `.fire`. A file that is not a `mod.fire` can only be imported by
//! files of its own folder: other folders import the folder. The files in the
//! project's `tests/` are the exception: they can import any of them. Local
//! imports need a project: a single file run with `axol run file.fire` can only
//! import the std.
//!
//! A module exports every top-level name of its file except those starting
//! with `_` (`import(...) as _x` included), so `m:_name` fails like any
//! missing member. The importer can't assign to a member (`m:x = 1`), even
//! to a `var`: only the module's own functions change its globals.
//!
//! Each file is loaded once (cached while it is unchanged on disk); a cyclic
//! import gets the module as it is while its init still runs.
//!
//! In a `.axol`, a program or a library that a project uses, the rules are the
//! same, but the files are looked for there: see `AxolStorage`.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use fire::prelude::*;

use crate::debug::error::FireErrorSources;
use crate::project::{AxolPackage, AxolPackages, AxolStorage, MODULE_FILE};
use crate::standard::package;
use crate::standard::standard::*;
use crate::standard::thread::run_module_init;
use crate::standard::utils::*;

#[derive(Clone)]
pub enum AxolImportCacheEntry {
    /// The module's init is running: a cyclic import gets the unit as it is,
    /// instead of loading it again.
    Loading {
        unit: FireUnit,
        modified: Option<SystemTime>,
    },

    Loaded {
        unit: FireUnit,
        modified: Option<SystemTime>,
    },
}

/// Loaded files, by canonical path.
pub type AxolImportCache = RefCell<HashMap<PathBuf, AxolImportCacheEntry>>;

/// The file an `import` is written in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolImporter {
    /// Canonical.
    pub file: PathBuf,

    /// The project the file belongs to, where its imports are resolved.
    /// `None` for `axol run file.fire`, which only imports the std.
    pub package: Option<Rc<AxolPackage>>,
}

const NEEDS_PROJECT: &str = "local imports need a project: create one with axol new";

/// What the `import` functions of every file share.
pub struct AxolImports {
    /// The unit every file starts from: the ecosystem's native globals and
    /// hooks, without `import`.
    pub base: FireUnit,
    pub std_registry: AxolStandardRegistry,
    pub cache: AxolImportCache,
    pub error_sources: FireErrorSources,
    pub packages: AxolPackages,
}

/// What an import path names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolImportTarget {
    Std(String),

    /// A `.fire` file (canonical) and the project it belongs to.
    Local {
        file: PathBuf,
        package: Rc<AxolPackage>,
    },
}

/// The unit to load the file `importer` with: the base unit plus
/// an `import(path)` function that belongs to that file.
pub fn prelude_for(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
) -> Result<FireUnit, FireError> {
    let mut prelude = imports.base.clone();
    let imports = imports.clone();

    match prelude.register_immutable_native_function(fire, "import", move |ctx| {
        import(ctx, &imports, &importer)
    }) {
        Ok(()) => Ok(prelude),
        Err(e) => Err(e),
    }
}

/// Runs an `import(path)` call written in `importer`.
fn import(
    ctx: &mut FireNativeFunctionCallContext,
    imports: &Rc<AxolImports>,
    importer: &AxolImporter,
) -> Result<FireBindedCell, FireError> {
    if ctx.args_len() != 1 {
        return Err(fail("import() takes exactly one argument"));
    }

    let path = match string_of(ctx, &arg(ctx, 0)) {
        Some(path) => path,
        None => return Err(fail("import() expected a string path")),
    };

    match find_import(&path, importer, imports) {
        // Each package has its own, instead of the one of the registry.
        Ok(AxolImportTarget::Std(name)) if name == package::NAME && importer.package.is_some() => {
            let files = importer
                .package
                .clone()
                .map(|package| (package.clone(), imports.packages.storage_of(&package)));

            let unit = package::unit_for(ctx.env_mut(), files);
            let module_ptr = unit.create_module_heap(ctx.env_mut());

            Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
        }

        Ok(AxolImportTarget::Std(name)) => match imports.std_registry.get(&name) {
            Some(std_unit) => {
                let module_ptr = std_unit.create_module_heap(ctx.env_mut());

                Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
            }

            None => Err(std_module_not_found(&name)),
        },

        Ok(AxolImportTarget::Local { file, package }) => {
            import_local_module(ctx, &file, package, imports)
        }

        Err(e) => Err(e),
    }
}

/// What `import(path)` written in `importer` would load, or its error.
/// Nothing is loaded.
pub fn find_import(
    path: &str,
    importer: &AxolImporter,
    imports: &AxolImports,
) -> Result<AxolImportTarget, FireError> {
    match resolve_import(path, importer, &imports.packages) {
        Ok(AxolImportTarget::Std(name)) if !imports.std_registry.contains_key(&name) => {
            Err(std_module_not_found(&name))
        }

        Ok(target) => Ok(target),
        Err(problem) => Err(fail(format!("import(\"{path}\") failed: {problem}"))),
    }
}

fn std_module_not_found(name: &str) -> FireError {
    fail(format!("module '{name}' not found"))
}

/// Loads the source of the file `importer`, with its own `import`, without
/// running its init.
pub fn load_file(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
    source: &str,
) -> Result<FireUnit, FireError> {
    compile_file(fire, imports, importer, source).map(|(unit, _)| unit)
}

/// `load_file`, with the prelude it used.
pub fn compile_file(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
    source: &str,
) -> Result<(FireUnit, FireUnit), FireError> {
    let source_id = imports.error_sources.get_or_insert_path(&importer.file);

    let prelude = match prelude_for(fire, imports, importer) {
        Ok(prelude) => prelude,
        Err(e) => return Err(e),
    };

    match fire.load_program_from_source_using(source, &prelude, source_id) {
        Ok(unit) => Ok((unit, prelude)),
        Err(e) => Err(e),
    }
}

/// Loads the module `importer` from wherever the program is, without running
/// its init.
fn load_module(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
) -> Result<FireUnit, FireError> {
    if let Some(package) = &importer.package
        && let AxolStorage::Bundle(bundle) = imports.packages.storage_of(package)
    {
        return bundle.load(fire, imports, importer);
    }

    match std::fs::read_to_string(&importer.file) {
        Ok(source) => load_file(fire, imports, importer, &source),

        Err(e) => Err(fail(format!(
            "failed to read module '{}': {e}",
            importer.file.to_string_lossy()
        ))),
    }
}

/// Resolves an import path written in `importer`.
pub fn resolve_import(
    path: &str,
    importer: &AxolImporter,
    packages: &AxolPackages,
) -> Result<AxolImportTarget, String> {
    if path.starts_with("./") {
        return Err(
            "'./' is not allowed in import paths: import from the project root with '/...'"
                .to_string(),
        );
    }

    // Before the other rules, whose advice does not fit a library.
    if let Some((library, _)) = path.strip_prefix('@').and_then(|rest| rest.split_once('/')) {
        let library = if library.is_empty() { "name" } else { library };

        return Err(format!("a library is imported whole: write \"@{library}\""));
    }

    if path.ends_with(".fire") {
        return Err(format!(
            "import paths never end in .fire: write \"{}\"",
            path.trim_end_matches(".fire")
        ));
    }

    if path.split('/').any(|part| part == "..") {
        return Err(
            "'..' is not allowed in import paths: import from the project root with '/...'"
                .to_string(),
        );
    }

    let is_library = path.starts_with('@');

    let rest = if let Some(rest) = path.strip_prefix(['/', '@']) {
        rest
    } else if path.contains('/') {
        return Err("a local import path must start with '/' (the project root)".to_string());
    } else if path == "." || path.is_empty() {
        return Err("not a module name".to_string());
    } else {
        return Ok(AxolImportTarget::Std(path.to_string()));
    };

    let package = match &importer.package {
        Some(package) => package,
        None => return Err(NEEDS_PROJECT.to_string()),
    };

    if is_library {
        if rest.is_empty() {
            return Err("'@' needs the name of a library: write \"@name\"".to_string());
        }

        return match packages.library(rest, package) {
            Ok((package, file)) => Ok(AxolImportTarget::Local { file, package }),
            Err(problem) => Err(problem),
        };
    }

    match resolve_file(rest, &importer.file, package, &packages.storage_of(package)) {
        Ok(file) => Ok(AxolImportTarget::Local {
            file,
            package: package.clone(),
        }),
        Err(problem) => Err(problem),
    }
}

/// The canonical file that `/{rest}` names in `package`, for the file
/// `importer` of that package.
fn resolve_file(
    rest: &str,
    importer: &Path,
    package: &AxolPackage,
    storage: &AxolStorage,
) -> Result<PathBuf, String> {
    let root = &package.root;

    let parts: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('/').collect()
    };

    for part in &parts {
        match *part {
            "" | "." => return Err("the path has an empty or '.' part".to_string()),

            _ => {}
        }
    }

    // `/` alone is the root folder itself.
    let Some((last, parents)) = parts.split_last() else {
        let module = root.join(MODULE_FILE);

        return if storage.is_file(&module) {
            package.importable(&module, storage)
        } else {
            Err(format!(
                "the project exports nothing: no {MODULE_FILE} in '{}'",
                root.to_string_lossy()
            ))
        };
    };

    let mut dir = root.clone();

    for parent in parents {
        dir.push(parent);
    }

    let as_file = dir.join(format!("{last}.fire"));
    let as_folder = dir.join(last).join(MODULE_FILE);

    let target = match (storage.is_file(&as_file), storage.is_file(&as_folder)) {
        (true, true) => {
            return Err(format!(
                "ambiguous: both {last}.fire and {last}/{MODULE_FILE} exist in '{}'",
                dir.to_string_lossy()
            ));
        }

        (true, false) => {
            let file = match package.importable(&as_file, storage) {
                Ok(file) => file,
                Err(problem) => return Err(problem),
            };

            // A file other than mod.fire belongs to its folder; tests can
            // still reach it.
            if !package.is_test(importer)
                && file.parent() != importer.parent()
                && file.file_name().is_some_and(|name| name != MODULE_FILE)
            {
                return Err(format!(
                    "{last}.fire is private to its folder '{}': only files in that folder can import it; import the folder instead",
                    dir.to_string_lossy()
                ));
            }

            return Ok(file);
        }

        (false, true) => as_folder,

        (false, false) => {
            return Err(format!(
                "module not found: no {last}.fire or {last}/{MODULE_FILE} in '{}'",
                dir.to_string_lossy()
            ));
        }
    };

    package.importable(&target, storage)
}

/// The module value of a loaded unit: its globals, without the names that
/// start with `_`.
///
/// Each importer gets its own module value, whose members refer to the
/// library's globals: reading one gives its current value, but assigning one
/// would only change the importer's copy. So every member is const for the
/// importer, `var` globals included. What a member holds can still change.
pub fn exported_module(env: &mut FireEnv, unit: &FireUnit) -> FireHeapPtr {
    let mut module = FireModule::new_empty();

    for (name, value) in unit.globals() {
        let private = match env.get_pooled_name(*name) {
            Some(text) => text.starts_with('_'),
            None => false,
        };

        if private {
            continue;
        }

        module.members.insert(
            *name,
            FireBinded::Immutable(FireCell::Reference(*value.value())),
        );
    }

    env.create_heap_value(FireValue::Box(FireBox::Module(module)))
}

/// Records a file whose init is about to run (`loaded: false`) or has run.
fn cache_unit(
    imports: &AxolImports,
    path: &Path,
    modified: Option<SystemTime>,
    unit: &FireUnit,
    loaded: bool,
) {
    let unit = unit.clone();

    let entry = if loaded {
        AxolImportCacheEntry::Loaded { unit, modified }
    } else {
        AxolImportCacheEntry::Loading { unit, modified }
    };

    imports.cache.borrow_mut().insert(path.to_path_buf(), entry);
}

/// Loads a local module (`path` is canonical) of `package`, runs its init once and
/// returns its exported names as a module. Later imports of the same file
/// reuse the cached unit while the file is unchanged.
fn import_local_module(
    ctx: &mut FireNativeFunctionCallContext,
    path: &Path,
    package: Rc<AxolPackage>,
    imports: &Rc<AxolImports>,
) -> Result<FireBindedCell, FireError> {
    let storage = imports.packages.storage_of(&package);
    let modified = storage.modified(path);

    let cached_unit = match imports.cache.borrow().get(path) {
        Some(AxolImportCacheEntry::Loaded {
            unit,
            modified: cached_modified,
        }) if *cached_modified == modified => Some(unit.clone()),

        Some(AxolImportCacheEntry::Loading { unit, .. }) => Some(unit.clone()),

        _ => None,
    };

    if let Some(cached_unit) = cached_unit {
        let module_ptr = exported_module(ctx.env_mut(), &cached_unit);

        return Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)));
    }

    let importer = AxolImporter {
        file: path.to_path_buf(),
        package: Some(package),
    };

    let imported_unit = match load_module(ctx.env_mut(), imports, importer) {
        Ok(unit) => unit,
        Err(e) => return Err(e),
    };

    let init = match imported_unit.require_init() {
        Ok(init) => init,
        Err(e) => return Err(e),
    };

    cache_unit(imports, path, storage.modified(path), &imported_unit, false);

    let init_result = run_module_init(ctx.env_mut(), init, &imported_unit);

    match init_result {
        Ok(_) => {}

        Err(e) => {
            imports.cache.borrow_mut().remove(path);

            return Err(e);
        }
    }

    cache_unit(imports, path, storage.modified(path), &imported_unit, true);

    let module_ptr = exported_module(ctx.env_mut(), &imported_unit);

    Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn project(name: &str, files: &[&str]) -> (PathBuf, Rc<AxolPackage>) {
        let root =
            std::env::temp_dir().join(format!("axol-import-unit-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);

        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }

        let root = crate::project::canonicalize(&root).unwrap();

        let entry = root.join("main.fire");

        let package = AxolPackage {
            dir: root.clone(),
            root: root.clone(),
            tests: root.join("tests"),
            entry,
            dependencies: Vec::new(),
        };

        (root, Rc::new(package))
    }

    fn resolve(path: &str, file: &Path, package: &Rc<AxolPackage>) -> Result<PathBuf, String> {
        let importer = AxolImporter {
            file: file.to_path_buf(),
            package: Some(package.clone()),
        };

        match resolve_import(path, &importer, &AxolPackages::default()) {
            Ok(AxolImportTarget::Local { file, .. }) => Ok(file),
            Ok(other) => Err(format!("{other:?}")),
            Err(problem) => Err(problem),
        }
    }

    fn resolve_in_single_file(path: &str) -> Result<AxolImportTarget, String> {
        let importer = AxolImporter {
            file: PathBuf::from("/p/main.fire"),
            package: None,
        };

        resolve_import(path, &importer, &AxolPackages::default())
    }

    #[test]
    fn std_names_have_no_slash() {
        assert_eq!(
            resolve_in_single_file("io"),
            Ok(AxolImportTarget::Std("io".into()))
        );
        assert!(resolve_in_single_file("a/b").is_err());
    }

    #[test]
    fn single_files_have_no_local_imports() {
        for path in ["/x", "/x/y", "/", "@x"] {
            assert_eq!(resolve_in_single_file(path), Err(NEEDS_PROJECT.to_string()));
        }
    }

    #[test]
    fn files_and_folders() {
        let (root, package) = project(
            "files",
            &[
                "main.fire",
                "mod.fire",
                "util.fire",
                "shapes/mod.fire",
                "shapes/circle.fire",
            ],
        );
        let entry = root.join("main.fire");

        assert_eq!(
            resolve("/util", &entry, &package),
            Ok(root.join("util.fire"))
        );
        assert_eq!(
            resolve("/shapes", &entry, &package),
            Ok(root.join("shapes/mod.fire"))
        );
        assert_eq!(resolve("/", &entry, &package), Ok(root.join("mod.fire")));

        // From inside the folder, its files are reachable.
        let shapes = root.join("shapes/mod.fire");
        assert_eq!(
            resolve("/shapes/circle", &shapes, &package),
            Ok(root.join("shapes/circle.fire"))
        );

        // Root files belong to the root folder only.
        let error = resolve("/util", &shapes, &package).unwrap_err();
        assert!(
            error.contains("util.fire is private to its folder"),
            "{error}"
        );

        // From another folder, they are not.
        let error = resolve("/shapes/circle", &entry, &package).unwrap_err();
        assert!(
            error.contains("circle.fire is private to its folder"),
            "{error}"
        );
    }

    #[test]
    fn tests_import_private_files() {
        let (root, package) = project(
            "tests",
            &[
                "main.fire",
                "util.fire",
                "shapes/mod.fire",
                "shapes/circle.fire",
                "shapes/tests/a.fire",
                "tests/deep/a.fire",
            ],
        );
        let test = root.join("tests/deep/a.fire");

        for (path, file) in [
            ("/shapes/circle", "shapes/circle.fire"),
            ("/util", "util.fire"),
        ] {
            assert_eq!(resolve(path, &test, &package), Ok(root.join(file)));
        }

        let error = resolve("/main", &test, &package).unwrap_err();
        assert!(
            error.contains("the entry file can't be imported"),
            "{error}"
        );

        // Only the folder next to axol.toml.
        let other = root.join("shapes/tests/a.fire");
        let error = resolve("/shapes/circle", &other, &package).unwrap_err();
        assert!(error.contains("private to its folder"), "{error}");
    }

    #[test]
    fn rejected_paths() {
        let (root, package) = project("rejected", &["main.fire", "x.fire", "x/mod.fire"]);
        let entry = root.join("main.fire");

        let cases = [
            ("./x", "'./' is not allowed"),
            ("./x.fire", "'./' is not allowed"),
            ("./", "'./' is not allowed"),
            ("/x.fire", "never end in .fire"),
            ("../x", "'..' is not allowed"),
            ("/a/../x", "'..' is not allowed"),
            ("/x", "ambiguous: both x.fire and x/mod.fire"),
            ("/missing", "no missing.fire or missing/mod.fire"),
            ("/a//b", "empty or '.' part"),
            ("/./x", "empty or '.' part"),
            ("x/y", "must start with '/'"),
            ("/main", "the entry file can't be imported"),
            ("@", "needs the name of a library"),
            ("@/x", "imported whole: write \"@name\""),
            ("@lib/x", "a library is imported whole: write \"@lib\""),
            ("@lib/../x.fire", "imported whole: write \"@lib\""),
            ("@lib.fire", "never end in .fire: write \"@lib\""),
            ("@lib", "library 'lib' is not in the [dependencies] of"),
            ("/", "the project exports nothing: no mod.fire in"),
        ];

        for (path, expected) in cases {
            let error = resolve(path, &entry, &package).unwrap_err();
            assert!(error.contains(expected), "{path}: {error}");
        }
    }
}
