use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::prelude::*;

use crate::debug::error::{FireErrorSources, format_fire_error_with_env, format_message};
use crate::project::{AxolProject, MANIFEST, MODULE_FILE};
use crate::standard::import::{self, AxolImportCache, AxolImportScope, cache_unit};
use crate::standard::standard;

/// What `axol run` runs. Either way the entry file only holds declarations:
/// its init runs first and then its global `main` function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolTarget {
    /// A project: the entry is `<entry>/mod.fire`, and local imports work.
    Project(AxolProject),

    /// A single `.fire` file, which can only import the std.
    File(PathBuf),
}

/// What a run passes on to the program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolRunOptions {
    /// The program's arguments (`axol run a.fire x y` or `axol run -- x y`
    /// give `x`, `y`), read with `os:args()`.
    pub args: Vec<String>,
}

/// Loads and runs a project or a single file. Every error comes back
/// already formatted, ready to be printed to stderr.
pub fn execute(target: &AxolTarget, options: &AxolRunOptions) -> Result<(), String> {
    execute_with_env(FireEnv::new(), target, options)
}

/// `execute` on a given environment, for example one with another garbage
/// collector interval.
pub fn execute_with_env(
    mut fire: FireEnv,
    target: &AxolTarget,
    options: &AxolRunOptions,
) -> Result<(), String> {
    let (entry_path, scope) = match target {
        AxolTarget::Project(project) => match project_entry(project) {
            Ok(found) => found,
            Err(e) => return Err(format_message(&e)),
        },

        AxolTarget::File(file) => match single_file_entry(file) {
            Ok(entry_path) => (entry_path, AxolImportScope::SingleFile),
            Err(e) => return Err(format_message(&e)),
        },
    };

    // Paths in errors are relative to the project root, or to the current
    // folder for a single file.
    let base = match target {
        AxolTarget::Project(project) => fs::canonicalize(&project.root).ok(),
        AxolTarget::File(_) => match std::env::current_dir() {
            Ok(cwd) => fs::canonicalize(cwd).ok(),
            Err(_) => None,
        },
    };

    let is_project = matches!(scope, AxolImportScope::Project { .. });

    let mut core = FireUnit::library();
    let error_sources = FireErrorSources::new();
    error_sources.insert_path(0, &entry_path);

    if let Some(base) = &base {
        error_sources.set_base(base);
    }

    let std_registry = match standard::setup(&mut fire, &mut core, options) {
        Ok(std_registry) => std_registry,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    let import_cache: AxolImportCache = Rc::new(RefCell::new(HashMap::new()));

    match import::setup(
        &mut fire,
        &mut core,
        std_registry,
        import_cache.clone(),
        error_sources.clone(),
        entry_path.clone(),
        scope,
    ) {
        Ok(()) => {}

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    }

    let source = match fs::read_to_string(&entry_path) {
        Ok(source) => source,

        Err(e) => {
            return Err(format_message(&format!(
                "failed to read '{}': {e}",
                error_sources.display_path(0)
            )));
        }
    };

    let unit = match fire.load_program_from_source_using(&source, &core, 0) {
        Ok(unit) => unit,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    let init = match unit.require_init() {
        Ok(init) => init,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    // In a project the entry is a module like any other: `import("/")` or
    // a cycle back to it gets this unit instead of a second copy.
    if is_project {
        cache_unit(&import_cache, &entry_path, &unit, false);
    }

    match fire.run(init, &unit) {
        Ok(_) => {}

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    }

    if is_project {
        cache_unit(&import_cache, &entry_path, &unit, true);
    }

    if !declares_main(&fire, &unit) {
        return Err(format_message(&format!(
            "'{}' must declare func main",
            error_sources.display_path(0)
        )));
    }

    match fire.run_global_function("main", &unit, Vec::new()) {
        Ok(_) => Ok(()),

        Err(e) => Err(format_fire_error_with_env(e, &error_sources, &fire)),
    }
}

/// Whether the entry declares a global `main`.
fn declares_main(fire: &FireEnv, unit: &FireUnit) -> bool {
    unit.globals()
        .iter()
        .any(|(name, _)| fire.get_pooled_name(*name).map(String::as_str) == Some("main"))
}

/// The canonical entry file of a project and its import scope.
fn project_entry(project: &AxolProject) -> Result<(PathBuf, AxolImportScope), String> {
    let entry_dir = project.entry_dir();

    let root = match fs::canonicalize(&entry_dir) {
        Ok(root) if root.is_dir() => root,

        Ok(_) | Err(_) => {
            return Err(format!(
                "project '{}': the entry folder '{}' does not exist (set 'entry' in {MANIFEST})",
                project.manifest.name,
                entry_dir.to_string_lossy(),
            ));
        }
    };

    let entry_path = root.join(MODULE_FILE);

    if !entry_path.is_file() {
        return Err(format!(
            "project '{}': missing '{}': the entry folder needs a {MODULE_FILE} declaring func main",
            project.manifest.name,
            entry_path.to_string_lossy(),
        ));
    }

    Ok((entry_path, AxolImportScope::Project { root }))
}

/// The canonical path of a single `.fire` file to run.
fn single_file_entry(file: &Path) -> Result<PathBuf, String> {
    let shown = file.to_string_lossy();

    let entry_path = match fs::canonicalize(file) {
        Ok(entry_path) => entry_path,

        Err(e) => {
            return Err(format!("failed to open '{shown}': {e}"));
        }
    };

    if !entry_path.is_file() {
        return Err(format!("'{shown}' is not a file"));
    }

    Ok(entry_path)
}
