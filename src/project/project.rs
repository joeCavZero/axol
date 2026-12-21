//! Axol projects: a folder with an `axol.toml` at its root.
//!
//! ```toml
//! name = "hello"
//! version = "0.1.0"
//! entry = "src"        # optional, "src" by default
//! ```
//!
//! The program starts at `<entry>/mod.fire`, which declares `func main`.
//! The manifest is read by a small parser of `key = "string"` lines: the
//! fields are few and the project depends on no TOML crate.

use std::fs;
use std::path::{Component, Path, PathBuf};

/// The manifest's file name.
pub const MANIFEST: &str = "axol.toml";

/// The file every importable folder (and the entry) holds.
pub const MODULE_FILE: &str = "mod.fire";

const DEFAULT_ENTRY: &str = "src";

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
    /// The entry folder, relative to the root.
    pub entry: String,
}

impl AxolProject {
    /// The entry folder: the root of `/...` imports.
    pub fn entry_dir(&self) -> PathBuf {
        self.root.join(&self.manifest.entry)
    }

    /// The file the program starts from: `<entry>/mod.fire`.
    pub fn entry_file(&self) -> PathBuf {
        self.entry_dir().join(MODULE_FILE)
    }
}

/// Parses the text of an `axol.toml`.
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

    match check_entry(&entry) {
        Ok(()) => {}
        Err(problem) => return Err(problem),
    }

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

/// The entry is a relative folder inside the project.
fn check_entry(entry: &str) -> Result<(), String> {
    let path = Path::new(entry);

    if entry.is_empty() {
        return Err("'entry' must not be empty".to_string());
    }

    let inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));

    if inside {
        Ok(())
    } else {
        Err(format!(
            "'entry' must be a folder inside the project, got '{entry}'"
        ))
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

    match parse_manifest(&text) {
        Ok(manifest) => Ok(AxolProject {
            root: root.to_path_buf(),
            manifest,
        }),

        Err(problem) => Err(format!(
            "invalid '{}': {problem}",
            manifest_path.to_string_lossy()
        )),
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
/// `name/src/mod.fire` with a `main` that prints `Hello, world!`. Returns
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

    let src = root.join(DEFAULT_ENTRY);

    let result = fs::create_dir_all(&src)
        .and_then(|()| fs::write(root.join(MANIFEST), manifest))
        .and_then(|()| fs::write(src.join(MODULE_FILE), main));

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
            "# a project\nname = \"hello\"  # its name\nversion = \"0.1.0\"\n\nentry = \"app\"\n",
        )
        .unwrap();

        assert_eq!(
            manifest,
            AxolManifest {
                name: "hello".into(),
                version: "0.1.0".into(),
                entry: "app".into(),
            }
        );
    }

    #[test]
    fn entry_defaults_to_src() {
        let manifest = parse_manifest("name = \"a\"\nversion = \"1\"\n").unwrap();

        assert_eq!(manifest.entry, "src");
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
            (
                "name = \"a\"\nversion = \"1\"\nentry = \"../x\"",
                "must be a folder inside the project",
            ),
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
