//! Axol projects: a folder with an `axol.toml` at its root.
//!
//! ```toml
//! name = "hello"
//! version = "0.1.0"
//! entry = "src/main.fire"   # optional, this by default
//! out = "dist"              # optional, where `axol build` puts its file
//!
//! [dependencies]            # optional, see `dependency`
//! util = { path = "../util" }
//! ```
//!
//! The program starts at the entry file, which declares `func main`. The
//! folder holding it is the root of `/...` imports. A `mod.fire` in that
//! folder is something else, and optional: what the project exports as a
//! library.
//!
//! The manifest is read by a small parser, one line at a time: the fields are
//! few and the project depends on no TOML crate.

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::dependency::{AxolDependency, parse_dependency};

/// The manifest's file name.
pub const MANIFEST: &str = "axol.toml";

/// The file every importable folder holds: what the folder exports.
pub const MODULE_FILE: &str = "mod.fire";

const DEFAULT_ENTRY: &str = "src/main.fire";

/// What a new library exports: the `mod.fire` next to the default entry.
const DEFAULT_MODULE: &str = "src/mod.fire";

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

    /// The folder for `axol build`, relative to the root.
    pub out: Option<String>,
    pub dependencies: Vec<AxolDependency>,
}

impl AxolProject {
    /// The file the program starts from.
    pub fn entry_file(&self) -> PathBuf {
        self.root.join(&self.manifest.entry)
    }
}

/// Parses the text of an `axol.toml`. The `entry` is not checked here:
/// `load_project` does it, since it depends on the project's files. Nor is
/// `out`, which `search_project` checks: it means nothing in a library.
pub fn parse_manifest(text: &str) -> Result<AxolManifest, String> {
    let mut name = None;
    let mut version = None;
    let mut entry = None;
    let mut out = None;

    // `None` before the `[dependencies]` line.
    let mut dependencies: Option<Vec<AxolDependency>> = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw_line).trim();

        if line.is_empty() {
            continue;
        }

        if line.starts_with('[') {
            let section = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .map(str::trim);

            if section != Some("dependencies") {
                return Err(format!(
                    "line {line_number}: unknown section '{line}' (the only one is [dependencies])"
                ));
            }

            if dependencies.is_some() {
                return Err(format!(
                    "line {line_number}: section [dependencies] appears twice"
                ));
            }

            dependencies = Some(Vec::new());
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

        if let Some(dependencies) = &mut dependencies {
            let dependency = match parse_dependency(key, value) {
                Ok(dependency) => dependency,
                Err(problem) => return Err(format!("line {line_number}: {problem}")),
            };

            if dependencies.iter().any(|known| known.name == key) {
                return Err(format!(
                    "line {line_number}: dependency '{key}' is set twice"
                ));
            }

            dependencies.push(dependency);
            continue;
        }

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
            "out" => &mut out,

            _ => {
                return Err(format!(
                    "line {line_number}: unknown field '{key}' (fields: name, version, entry, out)"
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
        out,
        dependencies: dependencies.unwrap_or_default(),
    })
}

/// The line without a `#` comment (a `#` inside quotes is kept).
pub(crate) fn strip_comment(line: &str) -> &str {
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
    match take_string(value) {
        Some((text, "")) => Some(text),
        _ => None,
    }
}

/// `text` as a double-quoted string.
pub(crate) fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The double-quoted string `text` starts with, and what comes after it.
pub(crate) fn take_string(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut out = String::new();

    loop {
        match chars.next()? {
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                _ => return None,
            },

            '"' => return Some((out, chars.as_str())),

            c => out.push(c),
        }
    }
}

/// The entry is a `.fire` file inside the project (`root`), but not a
/// `mod.fire`. It may not exist: only running the project needs it.
fn check_entry(root: &Path, entry: &str) -> Result<(), String> {
    let path = Path::new(entry);

    if entry.is_empty() {
        return Err("entry must not be empty".to_string());
    }

    let outside = || format!("entry must be a file inside the project, got \"{entry}\"");

    if !stays_inside(path) {
        return Err(outside());
    }

    let file = root.join(path);

    if file.is_dir() {
        return Err(format!(
            "entry must be a file, e.g. \"{}\" (\"{entry}\" is a folder)",
            super::shown_path(&path.join(ENTRY_FILE_NAME))
        ));
    }

    if !entry.ends_with(".fire") {
        return Err(format!("entry must end in .fire, got \"{entry}\""));
    }

    if path.file_name().is_some_and(|name| name == MODULE_FILE) {
        return Err(format!(
            "entry can't be a {MODULE_FILE}, got \"{entry}\": {MODULE_FILE} is what a folder exports; the program starts in another file, e.g. \"{}\"",
            super::shown_path(&path.with_file_name(ENTRY_FILE_NAME))
        ));
    }

    // A symbolic link may still lead out of the project.
    match (
        crate::project::canonicalize(root),
        crate::project::canonicalize(&file),
    ) {
        (Ok(root), Ok(file)) if !file.starts_with(&root) => Err(outside()),
        _ => Ok(()),
    }
}

/// Whether a relative path never leaves the folder it starts at, symbolic links
/// aside.
fn stays_inside(path: &Path) -> bool {
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// `out` is a folder inside the project (`root`), which may not exist.
fn check_out(root: &Path, out: &str) -> Result<(), String> {
    let path = Path::new(out);

    if out.is_empty() {
        return Err("out must not be empty".to_string());
    }

    let outside = || format!("out must be a folder inside the project, got \"{out}\"");

    if !stays_inside(path) {
        return Err(outside());
    }

    // A symbolic link may still lead out of the project. What does not exist
    // yet is not one.
    let folder = root.join(path);

    let real = folder
        .ancestors()
        .find_map(|folder| crate::project::canonicalize(folder).ok());

    match (crate::project::canonicalize(root), real) {
        (Ok(root), Some(real)) if !real.starts_with(&root) => Err(outside()),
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
    match search_project(start) {
        Ok(Some(project)) => Ok(project),

        Ok(None) => Err(format!(
            "no {MANIFEST} found in '{}' or any folder above it: create a project with 'axol new <name>' or run a file with 'axol run <file.fire>'",
            start.to_string_lossy()
        )),

        Err(problem) => Err(problem),
    }
}

/// `find_project` for when a project is optional: `None` if there is no
/// `axol.toml`, and an error only if there is one and it is invalid.
pub fn search_project(start: &Path) -> Result<Option<AxolProject>, String> {
    match start.ancestors().find(|dir| dir.join(MANIFEST).is_file()) {
        Some(dir) => {
            let project = match load_project(dir) {
                Ok(project) => project,
                Err(problem) => return Err(problem),
            };

            let checked = match &project.manifest.out {
                Some(out) => check_out(dir, out),
                None => Ok(()),
            };

            match checked {
                Ok(()) => Ok(Some(project)),

                Err(problem) => Err(format!(
                    "invalid '{}': {problem}",
                    dir.join(MANIFEST).to_string_lossy()
                )),
            }
        }

        None => Ok(None),
    }
}

/// Creates the project `name` in `parent`: `name/axol.toml` and
/// `name/src/main.fire` with a `main` that prints `Hello, world!`. Returns
/// the project's folder.
pub fn create_project(parent: &Path, name: &str) -> Result<PathBuf, String> {
    create(
        parent,
        name,
        &format!("entry = \"{DEFAULT_ENTRY}\"\n"),
        DEFAULT_ENTRY,
        "import(\"io\") as io;\n\nfunc main() {\n    io:println(\"Hello, world!\");\n}\n",
    )
}

/// Creates the library `name` in `parent`: `name/axol.toml` and
/// `name/src/mod.fire` with an example function. Returns its folder.
pub fn create_library(parent: &Path, name: &str) -> Result<PathBuf, String> {
    create(
        parent,
        name,
        "",
        DEFAULT_MODULE,
        "// What the library exports: every name declared here, except those that\n// start with `_`.\n\nfunc greet(name) {\n    return \"Hello, \" .. name .. \"!\";\n}\n",
    )
}

/// Creates the folder `name` in `parent` with an `axol.toml`, which ends with
/// the lines `fields`, and the source file `file`.
fn create(
    parent: &Path,
    name: &str,
    fields: &str,
    file: &str,
    source: &str,
) -> Result<PathBuf, String> {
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

    let manifest = format!("name = \"{name}\"\nversion = \"0.1.0\"\n{fields}");

    let result = fs::create_dir_all(root.join("src"))
        .and_then(|()| fs::write(root.join(MANIFEST), manifest))
        .and_then(|()| fs::write(root.join(file), source));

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
    use crate::project::{AxolDependencySource, AxolGitReference};

    #[test]
    fn parses_a_manifest() {
        let manifest = parse_manifest(
            "# a project\nname = \"hello\"  # its name\nversion = \"0.1.0\"\n\nentry = \"app/start.fire\"\nout = \"dist\"\n",
        )
        .unwrap();

        assert_eq!(
            manifest,
            AxolManifest {
                name: "hello".into(),
                version: "0.1.0".into(),
                entry: "app/start.fire".into(),
                out: Some("dist".into()),
                dependencies: Vec::new(),
            }
        );
    }

    #[test]
    fn entry_defaults_to_src_main() {
        let manifest = parse_manifest("name = \"a\"\nversion = \"1\"\n").unwrap();

        assert_eq!(manifest.entry, "src/main.fire");
        assert_eq!(manifest.out, None);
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
            ("name", "line 1: expected 'key = \"value\"'"),
            ("[package]", "line 1: unknown section '[package]'"),
            ("[[dependencies]]", "unknown section '[[dependencies]]'"),
            ("[dependencies", "unknown section '[dependencies'"),
            (
                "[dependencies]\n\n[dependencies]",
                "line 3: section [dependencies] appears twice",
            ),
            (
                "[dependencies]\nname = \"a\"",
                "line 2: dependency 'name': expected '{ field = \"value\", ... }' (name, version, entry and out go before",
            ),
            (
                "[dependencies]\na = { path = \"x\" }\na = { path = \"y\" }",
                "line 3: dependency 'a' is set twice",
            ),
            (
                "[dependencies]\n# comment\na = { pth = \"x\" }",
                "line 3: dependency 'a': unknown field 'pth'",
            ),
            (
                "[dependencies]\nA = { path = \"x\" }",
                "line 2: invalid dependency name 'A'",
            ),
            (
                "[dependencies]\na = { path = \"x\" }",
                "missing field 'name'",
            ),
        ];

        for (text, expected) in cases {
            let error = parse_manifest(text).unwrap_err();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn parses_dependencies() {
        let manifest = parse_manifest(
            r##"name = "jogo"
version = "0.1.0"

[dependencies]  # libraries
vec2   = { git = "github:joeCavZero/vec2", version = "v1.0.0" }
fisica = { git = "https://gitlab.com/ana/fisica.git", branch = "main" } # physics

util   = { path = "../a, b} #1" }
"##,
        )
        .unwrap();

        let git = |name: &str, url: &str, reference| AxolDependency {
            name: name.into(),
            source: AxolDependencySource::Git {
                url: url.into(),
                reference,
            },
        };

        assert_eq!(
            manifest.dependencies,
            [
                git(
                    "vec2",
                    "github:joeCavZero/vec2",
                    AxolGitReference::Version("v1.0.0".into())
                ),
                git(
                    "fisica",
                    "https://gitlab.com/ana/fisica.git",
                    AxolGitReference::Branch("main".into())
                ),
                AxolDependency {
                    name: "util".into(),
                    source: AxolDependencySource::Path("../a, b} #1".into()),
                },
            ]
        );
    }

    #[test]
    fn hash_inside_a_string_is_not_a_comment() {
        let manifest = parse_manifest("name = \"a#b\"\nversion = \"1\"").unwrap();

        assert_eq!(manifest.name, "a#b");
    }
}
