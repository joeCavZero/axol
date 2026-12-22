//! Axol projects: a folder with an `axol.toml` at its root.
//!
//! ```toml
//! name = "hello"
//! version = "0.1.0"
//! entry = "src/main.fire"   # optional, this by default
//! ```
//!
//! The program starts at the entry file, which declares `func main`. The
//! folder holding it is the root of `/...` imports. A `mod.fire` in that
//! folder is something else, and optional: what the project exports as a
//! library.
//! The manifest is read by a small parser of `key = "string"` lines: the
//! fields are few and the project depends on no TOML crate.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// The manifest's file name.
pub const MANIFEST: &str = "axol.toml";

/// The file every importable folder holds: what the folder exports.
pub const MODULE_FILE: &str = "mod.fire";

const DEFAULT_ENTRY: &str = "src/main.fire";

/// The entry's usual name, suggested when `entry` names a folder.
const ENTRY_FILE_NAME: &str = "main.fire";

/// A project found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolProject {
    /// The folder holding `axol.toml`.
    pub root: PathBuf,
    pub manifest: AxolManifest,
}

/// The fields of `axol.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolManifest {
    pub name: String,
    pub version: String,
    /// The entry file, relative to the root.
    pub entry: String,
}

impl AxolProject {
    /// The file the program starts from.
    pub fn entry_file(&self) -> PathBuf {
        self.root.join(&self.manifest.entry)
    }
}

/// Parses the text of an `axol.toml`. The `entry` is not checked here:
/// `load_project` does it, since it depends on the project's files.
pub fn parse_manifest(text: &str) -> Result<AxolManifest, String> {
    let mut name = None;
    let mut version = None;
    let mut entry = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw_line).trim();

        if line.is_empty() {
            continue;
        }

        let (key, value) = match line.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),

            None => {
                return Err(format!(
                    "line {line_number}: expected 'key = \"value\"', got '{line}'"
                ));
            }
        };

        let value = match parse_string(value) {
            Some(value) => value,

            None => {
                return Err(format!(
                    "line {line_number}: the value of '{key}' must be a string in double quotes"
                ));
            }
        };

        let slot = match key {
            "name" => &mut name,
            "version" => &mut version,
            "entry" => &mut entry,

            _ => {
                return Err(format!(
                    "line {line_number}: unknown field '{key}' (fields: name, version, entry)"
                ));
            }
        };

        if slot.is_some() {
            return Err(format!("line {line_number}: '{key}' is set twice"));
        }

        *slot = Some(value);
    }

    let name = match name {
        Some(name) if !name.is_empty() => name,
        Some(_) => return Err("'name' must not be empty".to_string()),
        None => return Err("missing field 'name'".to_string()),
    };

    let version = match version {
        Some(version) => version,
        None => return Err("missing field 'version'".to_string()),
    };

    let entry = entry.unwrap_or_else(|| DEFAULT_ENTRY.to_string());

    Ok(AxolManifest {
        name,
        version,
        entry,
    })
}

/// The line without a `#` comment (a `#` inside quotes is kept).
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;

    for (index, c) in line.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '#' {
            return &line[..index];
        }
    }

    line
}

/// A double-quoted string with `\"` and `\\` escapes.
fn parse_string(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();

    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                _ => return None,
            },

            '"' => return None,

            c => out.push(c),
        }
    }

    Some(out)
}

/// The entry is a `.fire` file inside the project (`root`), but not a
/// `mod.fire`. It may not exist: only running the project needs it.
fn check_entry(root: &Path, entry: &str) -> Result<(), String> {
    let path = Path::new(entry);

    if entry.is_empty() {
        return Err("entry must not be empty".to_string());
    }

    let outside = || format!("entry must be a file inside the project, got \"{entry}\"");

    let inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));

    if !inside {
        return Err(outside());
    }

    let file = root.join(path);

    if file.is_dir() {
        return Err(format!(
            "entry must be a file, e.g. \"{}\" (\"{entry}\" is a folder)",
            path.join(ENTRY_FILE_NAME).to_string_lossy()
        ));
    }

    if !entry.ends_with(".fire") {
        return Err(format!("entry must end in .fire, got \"{entry}\""));
    }

    if path.file_name().is_some_and(|name| name == MODULE_FILE) {
        return Err(format!(
            "entry can't be a {MODULE_FILE}, got \"{entry}\": {MODULE_FILE} is what a folder exports; the program starts in another file, e.g. \"{}\"",
            path.with_file_name(ENTRY_FILE_NAME).to_string_lossy()
        ));
    }

    // A symbolic link may still lead out of the project.
    match (fs::canonicalize(root), fs::canonicalize(&file)) {
        (Ok(root), Ok(file)) if !file.starts_with(&root) => Err(outside()),
        _ => Ok(()),
    }
}

/// Reads the project whose `axol.toml` is in `root`.
pub fn load_project(root: &Path) -> Result<AxolProject, String> {
    let manifest_path = root.join(MANIFEST);

    let text = match fs::read_to_string(&manifest_path) {
        Ok(text) => text,

        Err(e) => {
            return Err(format!(
                "failed to read '{}': {e}",
                manifest_path.to_string_lossy()
            ));
        }
    };

    let invalid =
        |problem: String| format!("invalid '{}': {problem}", manifest_path.to_string_lossy());

    let manifest = match parse_manifest(&text) {
        Ok(manifest) => manifest,
        Err(problem) => return Err(invalid(problem)),
    };

    match check_entry(root, &manifest.entry) {
        Ok(()) => Ok(AxolProject {
            root: root.to_path_buf(),
            manifest,
        }),

        Err(problem) => Err(invalid(problem)),
    }
}

/// The project containing `start`: the first folder from `start` upwards
/// that holds an `axol.toml`.
pub fn find_project(start: &Path) -> Result<AxolProject, String> {
    let mut current = Some(start);

    while let Some(dir) = current {
        if dir.join(MANIFEST).is_file() {
            return load_project(dir);
        }

        current = dir.parent();
    }

    Err(format!(
        "no {MANIFEST} found in '{}' or any folder above it: create a project with 'axol new <name>' or run a file with 'axol run <file.fire>'",
        start.to_string_lossy()
    ))
}

/// Creates the project `name` in `parent`: `name/axol.toml` and
/// `name/src/main.fire` with a `main` that prints `Hello, world!`. Returns
/// the project's folder.
pub fn create_project(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '"'])
        && !name.chars().any(char::is_control);

    if !valid {
        return Err(format!(
            "invalid project name '{name}': use a folder name without slashes or quotes"
        ));
    }

    let root = parent.join(name);

    if root.exists() {
        return Err(format!("'{}' already exists", root.to_string_lossy()));
    }

    let manifest = format!("name = \"{name}\"\nversion = \"0.1.0\"\nentry = \"{DEFAULT_ENTRY}\"\n");
    let main = "import(\"io\") as io;\n\nfunc main() {\n    io:println(\"Hello, world!\");\n}\n";

    let result = fs::create_dir_all(root.join("src"))
        .and_then(|()| fs::write(root.join(MANIFEST), manifest))
        .and_then(|()| fs::write(root.join(DEFAULT_ENTRY), main));

    match result {
        Ok(()) => Ok(root),
        Err(e) => Err(format!(
            "failed to create '{}': {e}",
            root.to_string_lossy()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_manifest() {
        let manifest = parse_manifest(
            "# a project\nname = \"hello\"  # its name\nversion = \"0.1.0\"\n\nentry = \"app/start.fire\"\n",
        )
        .unwrap();

        assert_eq!(
            manifest,
            AxolManifest {
                name: "hello".into(),
                version: "0.1.0".into(),
                entry: "app/start.fire".into(),
            }
        );
    }

    #[test]
    fn entry_defaults_to_src_main() {
        let manifest = parse_manifest("name = \"a\"\nversion = \"1\"\n").unwrap();

        assert_eq!(manifest.entry, "src/main.fire");
    }

    #[test]
    fn rejects_bad_manifests() {
        let cases = [
            ("version = \"1\"", "missing field 'name'"),
            ("name = \"a\"", "missing field 'version'"),
            (
                "name = \"a\"\nversion = \"1\"\nentyr = \"src\"",
                "unknown field 'entyr'",
            ),
            (
                "name = a\nversion = \"1\"",
                "must be a string in double quotes",
            ),
            ("name = \"a\"\nname = \"b\"", "'name' is set twice"),
            ("[package]", "expected 'key = \"value\"'"),
        ];

        for (text, expected) in cases {
            let error = parse_manifest(text).unwrap_err();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn hash_inside_a_string_is_not_a_comment() {
        let manifest = parse_manifest("name = \"a#b\"\nversion = \"1\"").unwrap();

        assert_eq!(manifest.name, "a#b");
    }
}
