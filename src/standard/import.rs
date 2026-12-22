//! The global `import(path)` function.
//!
//! - `"io"` (no slash): a std module.
//! - `"./x"`: `x.fire` or the folder `x/mod.fire`, next to the importing
//!   file. If both exist, the import is ambiguous.
//! - `"/a/b"`: from the project root (the folder of the entry file):
//!   `a/b.fire` or `a/b/mod.fire`.
//! - `"/"`: the project root's own `mod.fire`, if there is one.
//!
//! The entry file is where the program starts, not a module: no path can
//! import it.
//!
//! A path never ends in `.fire` and never contains `..`. A file that is not
//! a `mod.fire` can only be imported by files of its own folder: other
//! folders import the folder. Local imports need a project: a single file
//! run with `axol run file.fire` can only import the std.
//!
//! A module exports every top-level name of its file except those starting
//! with `_` (`import(...) as _x` included), so `m:_name` fails like any
//! missing member. The importer can't assign to a member (`m:x = 1`), even
//! to a `var`: only the module's own functions change its globals.
//!
//! Each file is loaded once (cached while it is unchanged on disk); a cyclic
//! import gets the module as it is while its init still runs.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use fire::prelude::*;

use crate::debug::error::FireErrorSources;
use crate::project::MODULE_FILE;
use crate::standard::standard::*;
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

pub type AxolImportCache = Rc<RefCell<HashMap<PathBuf, AxolImportCacheEntry>>>;

/// The files whose init is running, innermost last: local imports are
/// relative to the last one.
pub type AxolImportStack = Rc<RefCell<Vec<PathBuf>>>;

/// What local imports may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolImportScope {
    /// `axol run file.fire`: only the std.
    SingleFile,

    /// A project: `/...` paths start at `root`, the folder of the entry
    /// file. `entry` is that file, which can't be imported. Both are
    /// canonical.
    Project { root: PathBuf, entry: PathBuf },
}

const NEEDS_PROJECT: &str = "local imports need a project: create one with axol new";

/// What an import path names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolImportTarget {
    Std(String),
    /// A canonical `.fire` file.
    Local(PathBuf),
}

/// Registers the global `import(path)` function in `unit`. `entry_path` is
/// the canonical path of the file the program starts from.
pub fn setup(
    fire: &mut FireEnv,
    unit: &mut FireUnit,
    std_registry: AxolStandardRegistry,
    import_cache: AxolImportCache,
    error_sources: FireErrorSources,
    entry_path: PathBuf,
    scope: AxolImportScope,
) -> Result<(), FireError> {
    // Imported modules are loaded using this unit. It is replaced below with
    // the unit that already holds `import`, so they can import too.
    let prelude_for_import = Rc::new(RefCell::new(unit.clone()));

    let prelude_for_import_ref = prelude_for_import.clone();

    let import_stack: AxolImportStack = Rc::new(RefCell::new(vec![entry_path]));

    match unit.register_immutable_native_function(fire, "import", move |ctx| {
        if ctx.args_len() != 1 {
            return Err(fail("import() takes exactly one argument"));
        }

        let path = match string_of(ctx, &arg(ctx, 0)) {
            Some(path) => path,
            None => return Err(fail("import() expected a string path")),
        };

        let importer = match import_stack.borrow().last() {
            Some(importer) => importer.clone(),
            None => return Err(fail("import() has no importing file")),
        };

        let target = match resolve_import(&path, &importer, &scope) {
            Ok(target) => target,
            Err(problem) => return Err(fail(format!("import(\"{path}\") failed: {problem}"))),
        };

        match target {
            AxolImportTarget::Std(name) => match std_registry.get(&name) {
                Some(std_unit) => {
                    let module_ptr = std_unit.create_module_heap(ctx.env_mut());

                    Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
                }

                None => Err(fail(format!("module '{name}' not found"))),
            },

            AxolImportTarget::Local(file) => import_local_module(
                ctx,
                &file,
                &prelude_for_import_ref,
                &import_cache,
                &import_stack,
                &error_sources,
            ),
        }
    }) {
        Ok(()) => {
            *prelude_for_import.borrow_mut() = unit.clone();

            Ok(())
        }

        Err(e) => Err(e),
    }
}

/// Resolves an import path written in the file `importer` (canonical).
pub fn resolve_import(
    path: &str,
    importer: &Path,
    scope: &AxolImportScope,
) -> Result<AxolImportTarget, String> {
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

    let (base_kind, rest) = if let Some(rest) = path.strip_prefix("./") {
        ("./", rest)
    } else if let Some(rest) = path.strip_prefix('/') {
        ("/", rest)
    } else if path.contains('/') {
        return Err(
            "a local import path must start with './' (this folder) or '/' (the project root)"
                .to_string(),
        );
    } else if path == "." || path.is_empty() {
        return Err("not a module name".to_string());
    } else {
        return Ok(AxolImportTarget::Std(path.to_string()));
    };

    let (root, entry) = match scope {
        AxolImportScope::SingleFile => return Err(NEEDS_PROJECT.to_string()),
        AxolImportScope::Project { root, entry } => (root, entry),
    };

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

    let importer_dir = match importer.parent() {
        Some(dir) => dir.to_path_buf(),
        None => return Err("the importing file has no folder".to_string()),
    };

    let base = if base_kind == "./" {
        importer_dir.clone()
    } else {
        root.clone()
    };

    // `/` alone is the root folder itself; `./` alone would be the
    // importing folder, which a file reaches by its full path instead.
    let Some((last, parents)) = parts.split_last() else {
        if base_kind == "./" {
            return Err("'./' names no module".to_string());
        }

        let module = root.join(MODULE_FILE);

        return if module.is_file() {
            importable(&module, entry).map(AxolImportTarget::Local)
        } else {
            Err(format!(
                "the project exports nothing: no {MODULE_FILE} in '{}'",
                root.to_string_lossy()
            ))
        };
    };

    let mut dir = base;

    for parent in parents {
        dir.push(parent);
    }

    let as_file = dir.join(format!("{last}.fire"));
    let as_folder = dir.join(last).join(MODULE_FILE);

    let target = match (as_file.is_file(), as_folder.is_file()) {
        (true, true) => {
            return Err(format!(
                "ambiguous: both {last}.fire and {last}/{MODULE_FILE} exist in '{}'",
                dir.to_string_lossy()
            ));
        }

        (true, false) => {
            let file = match importable(&as_file, entry) {
                Ok(file) => file,
                Err(problem) => return Err(problem),
            };

            // A file other than mod.fire belongs to its folder.
            let file_dir = file.parent().map(Path::to_path_buf);

            if file_dir.as_deref() != Some(importer_dir.as_path())
                && file.file_name().is_some_and(|name| name != MODULE_FILE)
            {
                return Err(format!(
                    "{last}.fire is private to its folder '{}': only files in that folder can import it; import the folder instead",
                    dir.to_string_lossy()
                ));
            }

            return Ok(AxolImportTarget::Local(file));
        }

        (false, true) => as_folder,

        (false, false) => {
            return Err(format!(
                "module not found: no {last}.fire or {last}/{MODULE_FILE} in '{}'",
                dir.to_string_lossy()
            ));
        }
    };

    importable(&target, entry).map(AxolImportTarget::Local)
}

/// The canonical path of a module file, which must not be the entry file
/// (reached through a symbolic link included).
fn importable(path: &Path, entry: &Path) -> Result<PathBuf, String> {
    match fs::canonicalize(path) {
        Ok(path) if path == entry => Err("the entry file can't be imported".to_string()),
        Ok(path) => Ok(path),
        Err(e) => Err(format!("cannot open '{}': {e}", path.to_string_lossy())),
    }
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

fn modified_time(path: &Path) -> Option<SystemTime> {
    match fs::metadata(path) {
        Ok(metadata) => metadata.modified().ok(),
        Err(_) => None,
    }
}

/// Records a file whose init is about to run (`loaded: false`) or has run.
fn cache_unit(cache: &AxolImportCache, path: &Path, unit: &FireUnit, loaded: bool) {
    let modified = modified_time(path);
    let unit = unit.clone();

    let entry = if loaded {
        AxolImportCacheEntry::Loaded { unit, modified }
    } else {
        AxolImportCacheEntry::Loading { unit, modified }
    };

    cache.borrow_mut().insert(path.to_path_buf(), entry);
}

/// Loads a local module (`path` is canonical), runs its init once and
/// returns its exported names as a module. Later imports of the same file
/// reuse the cached unit while the file is unchanged.
fn import_local_module(
    ctx: &mut FireNativeFunctionCallContext,
    path: &Path,
    prelude_for_import_ref: &Rc<RefCell<FireUnit>>,
    import_cache: &AxolImportCache,
    import_stack: &AxolImportStack,
    error_sources: &FireErrorSources,
) -> Result<FireBindedCell, FireError> {
    let modified = modified_time(path);

    let cached_unit = match import_cache.borrow().get(path) {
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

    let prelude = prelude_for_import_ref.borrow().clone();

    let source = match fs::read_to_string(path) {
        Ok(source) => source,

        Err(e) => {
            return Err(fail(format!(
                "failed to read module '{}': {e}",
                path.to_string_lossy()
            )));
        }
    };

    let source_id = error_sources.get_or_insert_path(path);

    let imported_unit = match ctx
        .env_mut()
        .load_program_from_source_using(&source, &prelude, source_id)
    {
        Ok(unit) => unit,
        Err(e) => return Err(e),
    };

    let init = match imported_unit.require_init() {
        Ok(init) => init,
        Err(e) => return Err(e),
    };

    cache_unit(import_cache, path, &imported_unit, false);

    import_stack.borrow_mut().push(path.to_path_buf());

    let init_result = ctx.env_mut().run_isolated(init, &imported_unit);

    import_stack.borrow_mut().pop();

    match init_result {
        Ok(_) => {}

        Err(e) => {
            import_cache.borrow_mut().remove(path);

            return Err(e);
        }
    }

    cache_unit(import_cache, path, &imported_unit, true);

    let module_ptr = exported_module(ctx.env_mut(), &imported_unit);

    Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, files: &[&str]) -> (PathBuf, AxolImportScope) {
        let root =
            std::env::temp_dir().join(format!("axol-import-unit-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);

        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }

        let root = fs::canonicalize(&root).unwrap();

        let entry = root.join("main.fire");

        (root.clone(), AxolImportScope::Project { root, entry })
    }

    fn resolve(path: &str, importer: &Path, scope: &AxolImportScope) -> Result<PathBuf, String> {
        match resolve_import(path, importer, scope) {
            Ok(AxolImportTarget::Local(file)) => Ok(file),
            Ok(other) => Err(format!("{other:?}")),
            Err(problem) => Err(problem),
        }
    }

    #[test]
    fn std_names_have_no_slash() {
        let importer = Path::new("/p/mod.fire");

        assert_eq!(
            resolve_import("io", importer, &AxolImportScope::SingleFile),
            Ok(AxolImportTarget::Std("io".into()))
        );
        assert!(resolve_import("a/b", importer, &AxolImportScope::SingleFile).is_err());
    }

    #[test]
    fn single_files_have_no_local_imports() {
        let importer = Path::new("/p/main.fire");

        for path in ["./x", "/x"] {
            assert_eq!(
                resolve_import(path, importer, &AxolImportScope::SingleFile),
                Err(NEEDS_PROJECT.to_string())
            );
        }
    }

    #[test]
    fn files_and_folders() {
        let (root, scope) = project(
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
            resolve("./util", &entry, &scope),
            Ok(root.join("util.fire"))
        );
        assert_eq!(
            resolve("./shapes", &entry, &scope),
            Ok(root.join("shapes/mod.fire"))
        );
        assert_eq!(
            resolve("/shapes", &entry, &scope),
            Ok(root.join("shapes/mod.fire"))
        );
        assert_eq!(resolve("/", &entry, &scope), Ok(root.join("mod.fire")));

        // From inside the folder, its files are reachable.
        let shapes = root.join("shapes/mod.fire");
        assert_eq!(
            resolve("./circle", &shapes, &scope),
            Ok(root.join("shapes/circle.fire"))
        );
        assert_eq!(
            resolve("/shapes/circle", &shapes, &scope),
            Ok(root.join("shapes/circle.fire"))
        );

        // Root files belong to the root folder only.
        let error = resolve("/util", &shapes, &scope).unwrap_err();
        assert!(
            error.contains("util.fire is private to its folder"),
            "{error}"
        );

        // From another folder, they are not.
        let error = resolve("./shapes/circle", &entry, &scope).unwrap_err();
        assert!(
            error.contains("circle.fire is private to its folder"),
            "{error}"
        );
    }

    #[test]
    fn rejected_paths() {
        let (root, scope) = project("rejected", &["main.fire", "x.fire", "x/mod.fire"]);
        let entry = root.join("main.fire");

        let cases = [
            ("./x.fire", "never end in .fire"),
            ("../x", "'..' is not allowed"),
            ("./a/../x", "'..' is not allowed"),
            ("./x", "ambiguous: both x.fire and x/mod.fire"),
            ("./missing", "no missing.fire or missing/mod.fire"),
            ("./", "names no module"),
            ("./a//b", "empty or '.' part"),
            ("./main", "the entry file can't be imported"),
            ("/main", "the entry file can't be imported"),
            ("/", "the project exports nothing: no mod.fire in"),
        ];

        for (path, expected) in cases {
            let error = resolve(path, &entry, &scope).unwrap_err();
            assert!(error.contains(expected), "{path}: {error}");
        }
    }
}
