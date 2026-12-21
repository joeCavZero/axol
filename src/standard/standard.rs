use std::collections::HashMap;

use fire::prelude::*;

use crate::standard::*;

/// Native std modules, by the name `import` resolves them with.
pub type AxolStandardRegistry = HashMap<String, FireUnit>;

/// Builds the std modules. `_unit` is the core unit every loaded file uses:
/// native globals other than `import` (which `import::setup` registers) will
/// be added to it here.
pub fn setup(fire: &mut FireEnv, _unit: &mut FireUnit) -> Result<AxolStandardRegistry, FireError> {
    let mut registry = HashMap::new();

    match io::setup(fire) {
        Ok(io_unit) => {
            registry.insert("io".to_string(), io_unit);
        }

        Err(e) => {
            return Err(e);
        }
    }

    Ok(registry)
}
