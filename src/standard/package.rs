//! The `package` module: the files that come with a package.
//!
//! The other modules of the std are the same for every file. This one is made
//! for each `import`, with the package of the file that wrote it, so a
//! library finds its own files whoever calls it.

use std::path::{Component, MAIN_SEPARATOR, Path};
use std::rc::Rc;

use fire::prelude::*;

use crate::project::{AxolPackage, AxolStorage};
use crate::standard::utils::*;

/// The name that `import` resolves it with.
pub const NAME: &str = "package";

const NEEDS_PROJECT: &str = "needs a project: create one with axol new";

/// The module of a file without a package. The registry has it, so everything
/// that looks for a std module finds this one too.
pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    Ok(unit_for(fire, None))
}

/// The module of the files of a package, and where they are.
pub fn unit_for(fire: &mut FireEnv, files: Option<(Rc<AxolPackage>, AxolStorage)>) -> FireUnit {
    let mut module = FireUnit::library();

    let function = FireFunction::new_native(move |ctx| path(ctx, files.as_ref()));

    // Not with `register_functions`, which pins what it registers: each import
    // makes a module, whose functions must be collected with it.
    let name = fire.ensure_pooled_name_ptr("path".to_string());
    let function = fire.create_heap_value(FireValue::Box(FireBox::Function(function)));

    module.insert_global(name, FireBinded::Immutable(function));
    module
}

/// `package:path(path)`: the absolute path of `path`, which starts at the
/// folder of the `axol.toml`. It does not look at the disk, but in a `.axol`
/// the first call extracts the files of the package.
fn path(
    ctx: &mut FireNativeFunctionCallContext,
    files: Option<&(Rc<AxolPackage>, AxolStorage)>,
) -> Result<FireBindedCell, FireError> {
    let name = "package:path";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let path = match arg_string(ctx, name, 0) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    let (package, storage) = match files {
        Some(files) => files,
        None => return Err(fail(format!("{name}() {NEEDS_PROJECT}"))),
    };

    // Before anything is extracted.
    let full = parts_of(&path).and_then(|parts| match storage.folder(package) {
        Ok(dir) => join(&dir, &parts),
        Err(problem) => Err(problem),
    });

    match full {
        Ok(path) => Ok(string_cell(ctx, path)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// The parts of a path, written with `/`, that stays inside its folder.
fn parts_of(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() {
        return Err("got an empty path".to_string());
    }

    let mut parts = Vec::new();

    for part in Path::new(path).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),

            Component::CurDir => {}

            Component::ParentDir => {
                return Err(format!("'..' is not allowed: '{path}'"));
            }

            // `C:x` is not absolute, but it is not inside the folder either.
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "'{path}' is absolute: a path starts at the folder of the axol.toml"
                ));
            }
        }
    }

    Ok(parts)
}

/// `parts` inside `dir`, with the separator of the system.
fn join(dir: &Path, parts: &[String]) -> Result<String, String> {
    let mut full = match dir.to_str() {
        Some(dir) => dir.to_string(),

        None => {
            return Err(format!(
                "the folder of the package is not valid UTF-8: {}",
                dir.to_string_lossy()
            ));
        }
    };

    for part in parts {
        if !full.ends_with(MAIN_SEPARATOR) {
            full.push(MAIN_SEPARATOR);
        }

        // As text: on Windows, `PathBuf::push` would leave the folder for a
        // part such as `C:`.
        full.push_str(part);
    }

    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_in(dir: &Path, path: &str) -> Result<String, String> {
        parts_of(path).and_then(|parts| join(dir, &parts))
    }

    #[test]
    fn paths_start_at_the_folder() {
        let dir = std::env::temp_dir().join("pack age");

        for (path, parts) in [
            ("a", vec!["a"]),
            ("native/x.so", vec!["native", "x.so"]),
            ("./a//b/./c/", vec!["a", "b", "c"]),
            ("a..b/...", vec!["a..b", "..."]),
            (".", vec![]),
        ] {
            let expected = parts.iter().fold(dir.clone(), |dir, part| dir.join(part));

            assert_eq!(
                path_in(&dir, path).as_deref(),
                expected.to_str().ok_or(&String::new())
            );
        }
    }

    #[test]
    fn paths_stay_in_the_folder() {
        let dir = std::env::temp_dir();

        assert_eq!(path_in(&dir, "").unwrap_err(), "got an empty path");

        for path in ["..", "a/../b", "../a", "a/.."] {
            let error = path_in(&dir, path).unwrap_err();
            assert_eq!(error, format!("'..' is not allowed: '{path}'"));
        }

        let mut absolute = vec!["/", "/etc/x"];

        if cfg!(windows) {
            absolute.extend([r"C:\x", "C:/x", "C:x", r"\x", r"\\server\share\x"]);
        }

        for path in absolute {
            let error = path_in(&dir, path).unwrap_err();
            assert!(error.contains("is absolute"), "{path}: {error}");
        }
    }

    /// Each import makes a module, so nothing of it may stay when it is no
    /// longer used.
    #[test]
    fn a_module_is_collected() {
        let mut fire = FireEnv::new();

        setup(&mut fire).unwrap();
        fire.mark_and_sweep();

        let pinned = fire.pinned().len();

        for _ in 0..100 {
            let unit = unit_for(&mut fire, None);
            unit.create_module_heap(&mut fire);
        }

        fire.mark_and_sweep();

        assert_eq!(fire.pinned().len(), pinned);
        assert_eq!(fire.heap().len(), pinned);
    }
}
