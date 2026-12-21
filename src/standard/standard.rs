use std::collections::HashMap;

use fire::prelude::*;

use crate::standard::*;

/// Native std modules, by the name `import` resolves them with.
pub type AxolStandardRegistry = HashMap<String, FireUnit>;

/// Builds the std modules and registers the ecosystem's native globals (the
/// `is` and `impls` operations) and hooks (constructors, see `customs`) in
/// `unit`, the core unit every loaded file uses. It runs before `import::setup`, so imported modules see them too.
pub fn setup(fire: &mut FireEnv, unit: &mut FireUnit) -> Result<AxolStandardRegistry, FireError> {
    let mut registry = HashMap::new();

    match io::setup(fire) {
        Ok(io_unit) => {
            registry.insert("io".to_string(), io_unit);
        }

        Err(e) => {
            return Err(e);
        }
    }

    match thread::setup(fire) {
        Ok(threads_unit) => {
            registry.insert("threads".to_string(), threads_unit);
        }

        Err(e) => {
            return Err(e);
        }
    }

    match unit.register_immutable_native_operation(fire, "is", operations::is) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    match unit.register_immutable_native_operation(fire, "impls", operations::implements) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    match customs::register_customs(fire, unit) {
        Ok(()) => {}

        Err(e) => {
            return Err(e);
        }
    }

    Ok(registry)
}
