use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::prelude::*;

use crate::debug::error::{FireErrorSources, format_fire_error_with_env, format_message};
use crate::project::{AxolPackage, AxolPackages, AxolProject, MODULE_FILE};
use crate::standard::import::{AxolImporter, AxolImports, load_file};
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

    /// Whether this is a test of `axol test`, where `process:exit` fails.
    pub in_test: bool,
}

/// What files need to be loaded: the std, the libraries and `import`.
pub struct AxolEnvironment {
    pub fire: FireEnv,
    pub imports: Rc<AxolImports>,

    /// The project; `None` for a single file.
    pub package: Option<Rc<AxolPackage>>,
}

/// Prepares `fire` to load the files of a project (`package`) or a single
/// file. An error comes back already formatted.
pub fn prepare(
    mut fire: FireEnv,
    package: Option<AxolPackage>,
    options: &AxolRunOptions,
) -> Result<AxolEnvironment, String> {
    // Paths in errors are relative to the project root, or to the current
    // folder for a single file.
    let base = match &package {
        Some(package) => Some(package.dir.clone()),
        None => match std::env::current_dir() {
            Ok(cwd) => crate::project::canonicalize(cwd).ok(),
            Err(_) => None,
        },
    };

    let mut base_unit = FireUnit::library();
    let error_sources = FireErrorSources::new();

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

    let package = package.map(|package| packages.insert(package));

    let imports = Rc::new(AxolImports {
        base: base_unit,
        std_registry,
        cache: RefCell::new(HashMap::new()),
        error_sources,
        packages,
    });

    Ok(AxolEnvironment {
        fire,
        imports,
        package,
    })
}

/// Loads and runs a project or a single file. Every error comes back
/// already formatted, ready to be printed to stderr.
pub fn execute(target: &AxolTarget, options: &AxolRunOptions) -> Result<(), String> {
    execute_with_env(FireEnv::new(), target, options)
}

/// `execute` on a given environment, for example one with another garbage
/// collector interval.
pub fn execute_with_env(
    fire: FireEnv,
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

    let AxolEnvironment {
        mut fire,
        imports,
        package,
    } = match prepare(fire, package, options) {
        Ok(environment) => environment,
        Err(e) => return Err(e),
    };

    let error_sources = &imports.error_sources;
    let entry_id = error_sources.get_or_insert_path(&entry_path);

    let source = match fs::read_to_string(&entry_path) {
        Ok(source) => source,

        Err(e) => {
            return Err(format_message(&format!(
                "failed to read '{}': {e}",
                error_sources.display_path(entry_id)
            )));
        }
    };

    let entry = AxolImporter {
        file: entry_path,
        package,
    };

    let unit = match load_and_init(&mut fire, &imports, entry, &source) {
        Ok(unit) => unit,

        Err(e) => {
            return Err(format_fire_error_with_env(e, error_sources, &fire));
        }
    };

    if !declares_main(&fire, &unit) {
        return Err(format_message(&format!(
            "'{}' must declare func main",
            error_sources.display_path(entry_id)
        )));
    }

    match fire.run_global_function("main", &unit, Vec::new()) {
        Ok(_) => Ok(()),

        Err(e) => Err(format_fire_error_with_env(e, error_sources, &fire)),
    }
}

/// Loads the source of the file `importer` and runs its init: after it, its
/// functions can be called.
pub fn load_and_init(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
    source: &str,
) -> Result<FireUnit, FireError> {
    let unit = match load_file(fire, imports, importer, source) {
        Ok(unit) => unit,
        Err(e) => return Err(e),
    };

    let init = match unit.require_init() {
        Ok(init) => init,
        Err(e) => return Err(e),
    };

    match fire.run(init, &unit) {
        Ok(_) => Ok(unit),
        Err(e) => Err(e),
    }
}

/// Whether the entry declares a global `main`.
pub fn declares_main(fire: &FireEnv, unit: &FireUnit) -> bool {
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

        return Err(missing_entry(project));
    }

    match AxolPackage::new(project) {
        Ok(package) => Ok((package.root.join(file_name), package)),
        Err(e) => Err(e),
    }
}

/// The error of a project without its entry file.
pub fn missing_entry(project: &AxolProject) -> String {
    format!(
        "project '{}': entry file not found: '{}'",
        project.manifest.name,
        project.entry_file().to_string_lossy()
    )
}

/// The canonical path of a single `.fire` file to run.
pub fn single_file_entry(file: &Path) -> Result<PathBuf, String> {
    let shown = file.to_string_lossy();

    let entry_path = match crate::project::canonicalize(file) {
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
