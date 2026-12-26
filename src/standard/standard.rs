use std::collections::HashMap;

use fire::prelude::*;

use crate::execute::AxolRunOptions;
use crate::standard::*;

/// Native std modules, by the name `import` resolves them with.
pub type AxolStandardRegistry = HashMap<String, FireUnit>;

type AxolModuleSetup = fn(&mut FireEnv) -> Result<FireUnit, FireError>;

/// Builds the std modules and registers the ecosystem's native globals (the
/// `is` and `impls` operations, `throw`) and hooks (constructors, see `customs`) in
/// `unit`, the base unit every loaded file starts from (`import::prelude_for`
/// adds each file's own `import` to it).
pub fn setup(
    fire: &mut FireEnv,
    unit: &mut FireUnit,
    options: &AxolRunOptions,
) -> Result<AxolStandardRegistry, FireError> {
    let mut registry = HashMap::new();

    let modules: [(&str, AxolModuleSetup); 15] = [
        ("io", io::setup),
        ("threads", thread::setup),
        ("math", math::setup),
        ("strings", strings::setup),
        ("random", random::setup),
        ("time", time::setup),
        ("path", path::setup),
        (package::NAME, package::setup),
        ("fs", fs::setup),
        ("net", net::setup),
        ("ffi", ffi::setup),
        ("collections", collections::setup),
        ("channels", channels::setup),
        ("bytes", bytes::setup),
        ("bits", bits::setup),
    ];

    for (name, module_setup) in modules {
        match module_setup(fire) {
            Ok(module) => {
                pin_globals(fire, &module);
                registry.insert(name.to_string(), module);
            }

            Err(e) => {
                return Err(e);
            }
        }
    }

    match os::setup(fire, options.args.clone()) {
        Ok(module) => {
            pin_globals(fire, &module);
            registry.insert("os".to_string(), module);
        }

        Err(e) => {
            return Err(e);
        }
    }

    match process::setup(fire, options.in_test) {
        Ok(module) => {
            pin_globals(fire, &module);
            registry.insert("process".to_string(), module);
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

    match unit.register_immutable_native_function(fire, "throw", throw::throw) {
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

/// Pins the values of a std module. They are only reachable from the
/// program once the module is imported, so the collector could otherwise
/// free them before that (or free a type a native function still uses).
fn pin_globals(fire: &mut FireEnv, module: &FireUnit) {
    let ptrs: Vec<FireHeapPtr> = module
        .globals()
        .values()
        .map(|value| match value {
            FireBinded::Mutable(ptr) | FireBinded::Immutable(ptr) => *ptr,
        })
        .collect();

    for ptr in ptrs {
        fire.pinned_mut().insert(ptr);
    }
}
