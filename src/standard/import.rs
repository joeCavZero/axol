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

/// Directories local imports are relative to: the top is the directory of
/// the module whose init is running.
pub type AxolImportBaseStack = Rc<RefCell<Vec<PathBuf>>>;

/// Registers the global `import(path)` function in `unit`.
///
/// `path` is resolved, in order, as a std module name (`"io"`) or as a local
/// `.fire` file (`"./x.fire"`, `"../x.fire"`, `"/abs/x.fire"`, `"x.fire"`),
/// relative to the directory of the importing file.
pub fn setup(
    fire: &mut FireEnv,
    unit: &mut FireUnit,
    std_registry: AxolStandardRegistry,
    import_cache: AxolImportCache,
    error_sources: FireErrorSources,
    entry_path: PathBuf,
) -> Result<(), FireError> {
    // Imported modules are loaded using this unit. It is replaced below with
    // the unit that already holds `import`, so they can import too.
    let prelude_for_import = Rc::new(RefCell::new(unit.clone()));

    let prelude_for_import_ref = prelude_for_import.clone();

    let entry_base = match entry_path.parent() {
        Some(parent) => parent.to_path_buf(),

        None => {
            return Err(FireError::CannotCallValue(
                "entry file has no parent directory".into(),
            ));
        }
    };

    let import_base_stack: AxolImportBaseStack = Rc::new(RefCell::new(vec![entry_base]));

    match unit.register_immutable_native_function(fire, "import", move |ctx| {
        if ctx.args_len() > 1 {
            return Err(FireError::CannotCallValue(
                "import() takes exactly one argument".into(),
            ));
        }

        let path = match ctx.get_arg_cell(0) {
            Some(cell) => match cell_to_string(ctx, cell) {
                Ok(path) => path,

                Err(_) => {
                    return Err(FireError::CannotCallValue(
                        "import() expected a string path".into(),
                    ));
                }
            },

            None => {
                return Err(FireError::CannotCallValue(
                    "import() expected a string path".into(),
                ));
            }
        };

        if let Some(std_unit) = std_registry.get(&path) {
            let module_ptr = std_unit.create_module_heap(ctx.env_mut());

            return Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)));
        }

        if !is_local_import(&path) {
            return Err(FireError::CannotCallValue(format!(
                "module '{}' not found",
                path
            )));
        }

        let local_path = {
            let stack = import_base_stack.borrow();

            match stack.last() {
                Some(base) => resolve_local_path(&path, base),

                None => {
                    return Err(FireError::CannotCallValue(
                        "import() has no base directory".into(),
                    ));
                }
            }
        };

        import_local_module(
            ctx,
            &local_path,
            &prelude_for_import_ref,
            &import_cache,
            &import_base_stack,
            &error_sources,
        )
    }) {
        Ok(()) => {
            *prelude_for_import.borrow_mut() = unit.clone();

            Ok(())
        }

        Err(e) => Err(e),
    }
}

/// Whether `path` names a local file rather than a std module.
fn is_local_import(path: &str) -> bool {
    path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with('/')
        || path.ends_with(".fire")
}

/// `path` as is when absolute, otherwise joined to `base`.
fn resolve_local_path(path: &str, base: &Path) -> PathBuf {
    let requested_path = PathBuf::from(path);

    if requested_path.is_absolute() {
        requested_path
    } else {
        base.join(requested_path)
    }
}

/// Loads a local module (always in program mode), runs its init once and
/// returns its declarations as a module. Later imports of the same file reuse
/// the cached unit while the file is unchanged.
fn import_local_module(
    ctx: &mut FireNativeFunctionCallContext,
    path: &Path,
    prelude_for_import_ref: &Rc<RefCell<FireUnit>>,
    import_cache: &AxolImportCache,
    import_base_stack: &AxolImportBaseStack,
    error_sources: &FireErrorSources,
) -> Result<FireBindedCell, FireError> {
    let canonical_path = match fs::canonicalize(path) {
        Ok(path) => path,

        Err(_) => {
            return Err(FireError::CannotCallValue(format!(
                "local module '{}' not found",
                path.to_string_lossy()
            )));
        }
    };

    if !canonical_path.is_file() {
        return Err(FireError::CannotCallValue(format!(
            "local module '{}' is not a file",
            canonical_path.to_string_lossy()
        )));
    }

    let modified = match fs::metadata(&canonical_path) {
        Ok(metadata) => match metadata.modified() {
            Ok(time) => Some(time),
            Err(_) => None,
        },

        Err(_) => None,
    };

    let cached_unit = {
        let cache = import_cache.borrow();

        match cache.get(&canonical_path) {
            Some(AxolImportCacheEntry::Loaded {
                unit,
                modified: cached_modified,
            }) => {
                if *cached_modified == modified {
                    Some(unit.clone())
                } else {
                    None
                }
            }

            Some(AxolImportCacheEntry::Loading { unit, .. }) => Some(unit.clone()),

            None => None,
        }
    };

    if let Some(cached_unit) = cached_unit {
        let module_ptr = cached_unit.create_module_heap(ctx.env_mut());

        return Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)));
    }

    let prelude = prelude_for_import_ref.borrow().clone();

    let source = match fs::read_to_string(&canonical_path) {
        Ok(source) => source,

        Err(e) => {
            return Err(FireError::CannotCallValue(format!(
                "failed to read source module '{}': {}",
                canonical_path.to_string_lossy(),
                e
            )));
        }
    };

    let source_id = error_sources.get_or_insert_path(&canonical_path);

    let imported_unit = match ctx
        .env_mut()
        .load_program_from_source_using(&source, &prelude, source_id)
    {
        Ok(unit) => unit,

        Err(e) => {
            return Err(e);
        }
    };

    let init = match imported_unit.require_init() {
        Ok(init) => init,

        Err(e) => {
            return Err(e);
        }
    };

    let module_base = match canonical_path.parent() {
        Some(parent) => parent.to_path_buf(),

        None => {
            return Err(FireError::CannotCallValue(
                "imported module has no parent directory".into(),
            ));
        }
    };

    {
        let mut cache = import_cache.borrow_mut();

        cache.insert(
            canonical_path.clone(),
            AxolImportCacheEntry::Loading {
                unit: imported_unit.clone(),
                modified,
            },
        );
    }

    import_base_stack.borrow_mut().push(module_base);

    let init_result = ctx.env_mut().run_isolated(init, &imported_unit);

    import_base_stack.borrow_mut().pop();

    match init_result {
        Ok(_) => {}

        Err(e) => {
            let mut cache = import_cache.borrow_mut();

            cache.remove(&canonical_path);

            return Err(e);
        }
    }

    {
        let mut cache = import_cache.borrow_mut();

        cache.insert(
            canonical_path.clone(),
            AxolImportCacheEntry::Loaded {
                unit: imported_unit.clone(),
                modified,
            },
        );
    }

    let module_ptr = imported_unit.create_module_heap(ctx.env_mut());

    Ok(FireBinded::Immutable(FireCell::Reference(module_ptr)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_imports_are_paths_or_fire_files() {
        assert!(is_local_import("./a.fire"));
        assert!(is_local_import("../a"));
        assert!(is_local_import("/tmp/a.fire"));
        assert!(is_local_import("a.fire"));
        assert!(!is_local_import("io"));
        assert!(!is_local_import("some_package"));
    }

    #[test]
    fn local_paths_are_relative_to_the_base() {
        let base = Path::new("/project/src");

        assert_eq!(
            resolve_local_path("./a.fire", base),
            PathBuf::from("/project/src/./a.fire")
        );
        assert_eq!(
            resolve_local_path("../lib/b.fire", base),
            PathBuf::from("/project/src/../lib/b.fire")
        );
        assert_eq!(
            resolve_local_path("c.fire", base),
            PathBuf::from("/project/src/c.fire")
        );
        assert_eq!(
            resolve_local_path("/abs/d.fire", base),
            PathBuf::from("/abs/d.fire")
        );
    }
}
