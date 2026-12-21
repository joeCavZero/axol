//! The `os` module: the platform, the environment, the current directory
//! and the program's arguments.
//!
//! Process ids, exiting and running programs are in `process`; paths in
//! `path`.

use std::env;
use std::ffi::OsString;

use fire::prelude::*;

use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv, args: Vec<String>) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 12] = [
        ("name", name),
        ("family", family),
        ("arch", arch),
        ("env", env_var),
        ("set_env", set_env),
        ("remove_env", remove_env),
        ("envs", envs),
        ("current_dir", current_dir),
        ("set_current_dir", set_current_dir),
        ("home_dir", home_dir),
        ("temp_dir", temp_dir),
        ("cpu_count", cpu_count),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module.register_immutable_native_function(fire, "args", move |ctx| {
        match expect_no_args(ctx, "os:args") {
            Ok(()) => Ok(string_vec_cell(ctx, args.clone())),
            Err(e) => Err(e),
        }
    }) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

fn constant_string(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    value: &str,
) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, name) {
        Ok(()) => Ok(string_cell(ctx, value.to_string())),
        Err(e) => Err(e),
    }
}

/// `os:name()`: `"linux"`, `"macos"`, `"windows"`, ...
fn name(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    constant_string(ctx, "os:name", env::consts::OS)
}

/// `os:family()`: `"unix"` or `"windows"`.
fn family(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    constant_string(ctx, "os:family", env::consts::FAMILY)
}

/// `os:arch()`: `"x86_64"`, `"aarch64"`, ...
fn arch(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    constant_string(ctx, "os:arch", env::consts::ARCH)
}

// ======================
// Environment
// ======================

/// A variable name `set_var` accepts: not empty, no `=` and no NUL.
fn check_env_name(name: &str, var: &str) -> Result<(), FireError> {
    if var.is_empty() || var.contains('=') || var.contains('\0') {
        Err(fail(format!(
            "{name}() got an invalid variable name {var:?}: it must not be empty or contain '=' or NUL"
        )))
    } else {
        Ok(())
    }
}

fn os_string_to_string(name: &str, what: &str, value: OsString) -> Result<String, FireError> {
    match value.into_string() {
        Ok(value) => Ok(value),

        Err(value) => Err(fail(format!(
            "{name}() {what} is not valid UTF-8: {}",
            value.to_string_lossy()
        ))),
    }
}

/// `os:env(name)`: the variable's value, or `nil` if it is not set. A value
/// that is not UTF-8 is an error.
fn env_var(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:env";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let var = match arg_string(ctx, name, 0) {
        Ok(var) => var,
        Err(e) => return Err(e),
    };

    if var.is_empty() || var.contains('=') || var.contains('\0') {
        return nil();
    }

    match env::var_os(&var) {
        Some(value) => match os_string_to_string(name, &format!("the value of {var}"), value) {
            Ok(value) => Ok(string_cell(ctx, value)),
            Err(e) => Err(e),
        },

        None => nil(),
    }
}

/// `os:set_env(name, value)`.
fn set_env(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:set_env";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let var = match arg_string(ctx, name, 0) {
        Ok(var) => var,
        Err(e) => return Err(e),
    };

    let value = match arg_string(ctx, name, 1) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    match check_env_name(name, &var) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    if value.contains('\0') {
        return Err(fail(format!("{name}() value must not contain NUL")));
    }

    // SAFETY: changing the environment is only unsound while another OS
    // thread reads it. Axol runs every Fire thread (they are green threads)
    // on one OS thread, and no std module starts OS threads that read the
    // environment. If Axol ever runs Fire code or std calls on other OS
    // threads, this must be revisited.
    unsafe {
        env::set_var(&var, &value);
    }

    nil()
}

/// `os:remove_env(name)`: no error if the variable is not set.
fn remove_env(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:remove_env";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let var = match arg_string(ctx, name, 0) {
        Ok(var) => var,
        Err(e) => return Err(e),
    };

    match check_env_name(name, &var) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    // SAFETY: see `set_env`: one OS thread runs all Fire code and no std
    // module reads the environment from another OS thread.
    unsafe {
        env::remove_var(&var);
    }

    nil()
}

/// `os:envs()`: a map from name to value, sorted by name. Variables whose
/// name or value is not UTF-8 are left out (read them with `os:env` to get
/// an error that names them).
fn envs(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "os:envs") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut vars: Vec<(String, String)> = env::vars_os()
        .filter_map(
            |(key, value)| match (key.into_string(), value.into_string()) {
                (Ok(key), Ok(value)) => Some((key, value)),
                _ => None,
            },
        )
        .collect();

    vars.sort();

    let entries = vars
        .into_iter()
        .map(|(key, value)| (FireMapKey::String(key), string_cell(ctx, value)))
        .collect();

    Ok(map_cell(ctx, entries))
}

// ======================
// Directories
// ======================

fn path_to_string(name: &str, path: std::path::PathBuf) -> Result<String, FireError> {
    os_string_to_string(name, "path", path.into_os_string())
}

/// `os:current_dir()`.
fn current_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:current_dir";

    match expect_no_args(ctx, name) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match env::current_dir() {
        Ok(dir) => match path_to_string(name, dir) {
            Ok(dir) => Ok(string_cell(ctx, dir)),
            Err(e) => Err(e),
        },

        Err(e) => Err(fail(format!(
            "{name}() failed to read the current directory: {e}"
        ))),
    }
}

/// `os:set_current_dir(path)`.
fn set_current_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:set_current_dir";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let path = match arg_string(ctx, name, 0) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    match env::set_current_dir(&path) {
        Ok(()) => nil(),
        Err(e) => Err(fail(format!("{name}() failed to change to '{path}': {e}"))),
    }
}

/// `os:home_dir()`: `HOME` (`USERPROFILE` on Windows), or `nil` if unset.
fn home_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:home_dir";

    match expect_no_args(ctx, name) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

    match env::var_os(var) {
        Some(value) if !value.is_empty() => {
            match os_string_to_string(name, &format!("the value of {var}"), value) {
                Ok(value) => Ok(string_cell(ctx, value)),
                Err(e) => Err(e),
            }
        }

        _ => nil(),
    }
}

/// `os:temp_dir()`: the directory for temporary files.
fn temp_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "os:temp_dir";

    match expect_no_args(ctx, name) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match path_to_string(name, env::temp_dir()) {
        Ok(dir) => Ok(string_cell(ctx, dir)),
        Err(e) => Err(e),
    }
}

/// `os:cpu_count()`: how many threads can run in parallel, at least 1.
fn cpu_count(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "os:cpu_count") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let count = match std::thread::available_parallelism() {
        Ok(count) => count.get(),
        Err(_) => 1,
    };

    Ok(int_cell(usize_to_int(count)))
}
