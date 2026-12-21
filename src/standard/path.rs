//! The `path` module: lexical path manipulation.
//!
//! Every function works on the text of the path and never touches the
//! disk, except `absolute`, which reads the current directory. Reading and
//! writing files is `fs`.

use std::path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf};

use fire::prelude::*;

use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    match register_constant(
        fire,
        &mut module,
        "sep",
        FireValue::Box(FireBox::String(MAIN_SEPARATOR_STR.to_string())),
    ) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let functions: [(&str, AxolNativeFunction); 10] = [
        ("join", join),
        ("parent", parent),
        ("file_name", file_name),
        ("stem", stem),
        ("extension", extension),
        ("with_extension", with_extension),
        ("is_absolute", is_absolute),
        ("components", components),
        ("normalize", normalize),
        ("absolute", absolute),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

fn path_string(name: &str, path: &Path) -> Result<String, FireError> {
    match path.to_str() {
        Some(text) => Ok(text.to_string()),

        None => Err(fail(format!(
            "{name}() path is not valid UTF-8: {}",
            path.to_string_lossy()
        ))),
    }
}

fn one_path(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<String, FireError> {
    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    arg_string(ctx, name, 0)
}

/// A part of the path as a string, or `nil` when there is none.
fn optional_part(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    part: impl Fn(&Path) -> Option<&std::ffi::OsStr>,
) -> Result<FireBindedCell, FireError> {
    let path = match one_path(ctx, name) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    match part(Path::new(&path)) {
        Some(part) if !part.is_empty() => match part.to_str() {
            Some(part) => Ok(string_cell(ctx, part.to_string())),
            None => Err(fail(format!("{name}() path is not valid UTF-8"))),
        },

        _ => nil(),
    }
}

/// `path:join(a, b, ...)`: the paths joined with the separator. Like Rust's
/// `PathBuf::push`, an absolute path replaces what came before it:
/// `join("a", "/b", "c")` is `"/b/c"`.
fn join(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "path:join";

    match expect_args_at_least(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut joined = PathBuf::new();

    for index in 0..ctx.args_len() {
        match arg_string(ctx, name, index) {
            Ok(part) => joined.push(part),
            Err(e) => return Err(e),
        }
    }

    match path_string(name, &joined) {
        Ok(joined) => Ok(string_cell(ctx, joined)),
        Err(e) => Err(e),
    }
}

/// `path:parent(p)`: `p` without its last component, or `nil` when there is
/// nothing before it (`"a.txt"`, `"/"`).
fn parent(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    optional_part(ctx, "path:parent", |path| {
        path.parent().map(Path::as_os_str)
    })
}

/// `path:file_name(p)`: the last component, or `nil` (`"/"`, `"a/.."`).
fn file_name(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    optional_part(ctx, "path:file_name", Path::file_name)
}

/// `path:stem(p)`: the file name without its extension (`"a.tar.gz"` gives
/// `"a.tar"`, `".bashrc"` gives `".bashrc"`), or `nil`.
fn stem(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    optional_part(ctx, "path:stem", Path::file_stem)
}

/// `path:extension(p)`: the extension without the dot (`"gz"` for
/// `"a.tar.gz"`), or `nil` (`".bashrc"` has none).
fn extension(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    optional_part(ctx, "path:extension", Path::extension)
}

/// `path:with_extension(p, ext)`: `p` with its extension replaced (or
/// added); an empty `ext` removes it.
fn with_extension(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "path:with_extension";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let path = match arg_string(ctx, name, 0) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    let ext = match arg_string(ctx, name, 1) {
        Ok(ext) => ext,
        Err(e) => return Err(e),
    };

    match path_string(name, &Path::new(&path).with_extension(ext)) {
        Ok(result) => Ok(string_cell(ctx, result)),
        Err(e) => Err(e),
    }
}

/// `path:is_absolute(p)`.
fn is_absolute(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match one_path(ctx, "path:is_absolute") {
        Ok(path) => Ok(bool_cell(Path::new(&path).is_absolute())),
        Err(e) => Err(e),
    }
}

fn component_text(component: Component) -> String {
    match component {
        Component::RootDir => MAIN_SEPARATOR_STR.to_string(),
        Component::CurDir => ".".to_string(),
        Component::ParentDir => "..".to_string(),
        Component::Prefix(prefix) => prefix.as_os_str().to_string_lossy().into_owned(),
        Component::Normal(part) => part.to_string_lossy().into_owned(),
    }
}

/// `path:components(p)`: the parts of `p`; the root is the separator
/// (`"/a/b"` gives `["/", "a", "b"]`). Repeated separators and inner `.`
/// are dropped.
fn components(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match one_path(ctx, "path:components") {
        Ok(path) => {
            let parts = Path::new(&path).components().map(component_text).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// Removes `.` and resolves `..` on the text only, without following links.
/// `..` past the root of an absolute path is dropped; at the start of a
/// relative path it stays. An empty result is `"."`.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut prefix_and_root = PathBuf::new();
    let mut parts: Vec<Component> = Vec::new();
    let mut absolute = false;

    for component in path.components() {
        match component {
            Component::Prefix(_) => prefix_and_root.push(component.as_os_str()),

            Component::RootDir => {
                prefix_and_root.push(component.as_os_str());
                absolute = true;
            }

            Component::CurDir => {}

            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }

                _ if absolute => {}

                _ => parts.push(component),
            },

            Component::Normal(_) => parts.push(component),
        }
    }

    let mut result = prefix_and_root;

    for part in parts {
        result.push(part.as_os_str());
    }

    if result.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        result
    }
}

/// `path:normalize(p)`: `"a/./b/../c"` gives `"a/c"`, `"/../a"` gives
/// `"/a"`, `"../a"` stays.
fn normalize(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "path:normalize";

    let path = match one_path(ctx, name) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    match path_string(name, &normalize_path(Path::new(&path))) {
        Ok(result) => Ok(string_cell(ctx, result)),
        Err(e) => Err(e),
    }
}

/// `path:absolute(p)`: `p` made absolute against the current directory,
/// without resolving links or checking that it exists.
fn absolute(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "path:absolute";

    let path = match one_path(ctx, name) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    match std::path::absolute(&path) {
        Ok(result) => match path_string(name, &result) {
            Ok(result) => Ok(string_cell(ctx, result)),
            Err(e) => Err(e),
        },

        Err(e) => Err(fail(format!("{name}() failed for '{path}': {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn normalize_cases() {
        let cases = [
            ("a/./b/../c", "a/c"),
            ("/../a", "/a"),
            ("../a", "../a"),
            ("a/../..", ".."),
            ("a/..", "."),
            ("", "."),
            ("/a/b/../../..", "/"),
            ("./a//b/", "a/b"),
        ];

        for (input, expected) in cases {
            assert_eq!(
                normalize_path(Path::new(input)),
                PathBuf::from(expected),
                "{input}"
            );
        }
    }
}
