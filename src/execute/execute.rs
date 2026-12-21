use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::rc::Rc;

use fire::prelude::*;

use crate::debug::error::{FireErrorSources, format_fire_error_with_env};
use crate::standard::*;

/// How the entry file is loaded.
///
/// - `Program`: the file only holds declarations; its init runs first and
///   then its global `main` function.
/// - `Script`: the file's statements are the init itself; there is no `main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolRunMode {
    Program,
    Script,
}

/// What a run passes on to the program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolRunOptions {
    /// The arguments after the file (`axol run a.fire x y` gives `x`, `y`),
    /// read with `os:args()`.
    pub args: Vec<String>,
}

/// Loads and runs a `.fire` file. Every error comes back already formatted,
/// ready to be printed to stderr.
pub fn execute_file(
    entry: &str,
    mode: AxolRunMode,
    options: &AxolRunOptions,
) -> Result<(), String> {
    execute_file_with_env(FireEnv::new(), entry, mode, options)
}

/// `execute_file` on a given environment, for example one with another
/// garbage collector interval.
pub fn execute_file_with_env(
    mut fire: FireEnv,
    entry: &str,
    mode: AxolRunMode,
    options: &AxolRunOptions,
) -> Result<(), String> {
    let entry_path = match fs::canonicalize(entry) {
        Ok(entry_path) => entry_path,

        Err(e) => {
            return Err(format!("failed to open '{entry}': {e}"));
        }
    };

    if !entry_path.is_file() {
        return Err(format!("'{entry}' is not a file"));
    }

    let mut core = FireUnit::library();
    let error_sources = FireErrorSources::new();
    error_sources.insert_path(0, &entry_path);

    let std_registry = match standard::setup(&mut fire, &mut core, options) {
        Ok(std_registry) => std_registry,

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    };

    let import_cache = Rc::new(RefCell::new(HashMap::new()));

    match import::setup(
        &mut fire,
        &mut core,
        std_registry,
        import_cache,
        error_sources.clone(),
        entry_path.clone(),
    ) {
        Ok(()) => {}

        Err(e) => {
            return Err(format_fire_error_with_env(e, &error_sources, &fire));
        }
    }

    let source = match fs::read_to_string(&entry_path) {
        Ok(source) => source,

        Err(e) => {
            return Err(format!(
                "failed to read '{}': {e}",
                entry_path.to_string_lossy()
            ));
        }
    };

    let loaded = match mode {
        AxolRunMode::Program => fire.load_program_from_source_using(&source, &core, 0),
        AxolRunMode::Script => fire.load_script_from_source_using(&source, &core, 0),
    };

    let unit = match loaded {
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

    if mode == AxolRunMode::Script {
        return Ok(());
    }

    match fire.run_global_function("main", &unit, Vec::new()) {
        Ok(_) => Ok(()),

        Err(e) => Err(format_fire_error_with_env(e, &error_sources, &fire)),
    }
}
