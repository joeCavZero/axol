use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::prelude::*;

use crate::debug::error::{FireErrorSources, format_fire_error_with_env, format_message};
use crate::project::{AxolPackage, AxolPackages, AxolProject, MODULE_FILE};
use crate::standard::import::{self, AxolImporter, AxolImports};
use crate::standard::standard;

/// What `axol run` runs. Either way the entry file only holds declarations:
/// its init runs first and then its global `main` function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolTarget {
    /// A project: the entry is the file named in `axol.toml`, and local
    /// imports work.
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
    let (entry_path, package) = match target {
        AxolTarget::Project(project) => match project_entry(project) {
            Ok((entry_path, package)) => (entry_path, Some(package)),
            Err(e) => return Err(format_message(&e)),
        },

        AxolTarget::File(file) => match single_file_entry(file) {
            Ok(entry_path) => (entry_path, None),
            Err(e) => return Err(format_message(&e)),
        },
    };

    // Paths in errors are relative to the project root, or to the current
    // folder for a single file.
    let base = match &package {
        Some(package) => Some(package.dir.clone()),
        None => match std::env::current_dir() {
            Ok(cwd) => fs::canonicalize(cwd).ok(),
            Err(_) => None,
        },
    };

    let mut base_unit = FireUnit::library();
    let error_sources = FireErrorSources::new();
    error_sources.insert_path(0, &entry_path);

    if let Some(base) = &base {
        error_sources.set_base(base);
    }

    let std_registry = match standard::setup(&mut fire, &mut base_unit, options) {
        Ok(std_registry) => std_registry,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    let packages = match &package {
        Some(package) => AxolPackages::new(package),
        None => AxolPackages::default(),
    };

    let entry_importer = AxolImporter {
        file: entry_path.clone(),
        package: package.map(|package| packages.insert(package)),
    };

    let imports = Rc::new(AxolImports {
        base: base_unit,
        std_registry,
        cache: RefCell::new(HashMap::new()),
        error_sources: error_sources.clone(),
        packages,
    });

    let prelude = match import::prelude_for(&mut fire, &imports, entry_importer) {
        Ok(prelude) => prelude,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    let source = match fs::read_to_string(&entry_path) {
        Ok(source) => source,

        Err(e) => {
            return Err(format_message(&format!(
                "failed to read '{}': {e}",
                error_sources.display_path(0)
            )));
        }
    };

    let unit = match fire.load_program_from_source_using(&source, &prelude, 0) {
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

    match fire.run(init, &unit) {
        Ok(_) => {}

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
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

/// The entry file of a project, in its canonical folder, and the project as
/// a package.
fn project_entry(project: &AxolProject) -> Result<(PathBuf, AxolPackage), String> {
    let file = project.entry_file();
    let shown = file.to_string_lossy();

    let (Some(dir), Some(file_name)) = (file.parent(), file.file_name()) else {
        return Err(format!("the entry '{shown}' does not name a file"));
    };

    if !file.is_file() {
        if dir.join(MODULE_FILE).is_file() {
            return Err(format!(
                "this project is a library: nothing to run (missing {})",
                project.manifest.entry
            ));
        }

        return Err(format!(
            "project '{}': entry file not found: '{shown}'",
            project.manifest.name
        ));
    }

    match AxolPackage::new(project) {
        Ok(package) => Ok((package.root.join(file_name), package)),
        Err(e) => Err(e),
    }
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
