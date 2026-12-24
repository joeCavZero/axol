//! `axol check`: loads files without running anything, not even their
//! initializers. That finds syntax errors, unknown names and assignments to
//! constants. Then the imports written with a literal path are resolved, as
//! `import` would do.
//!
//! What only exists while the program runs is not seen: types, argument
//! counts, members of modules and imports with a computed path.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::lexer::{FirePositionedToken, FireToken, lex_source};
use fire::prelude::*;

use crate::debug::error::{format_fire_errors_with_env, format_message};
use crate::execute::{
    AxolEnvironment, AxolRunOptions, AxolTarget, declares_main, missing_entry, prepare,
    single_file_entry,
};
use crate::project::{AxolPackage, AxolProject, MANIFEST, MODULE_FILE};
use crate::standard::import::{AxolImporter, AxolImports, find_import, load_file};
use crate::standard::utils::fail;

/// The project's tests, checked too when the folder exists.
const TESTS_DIR: &str = "tests";

/// Checks a project or a single file and returns how many files it checked.
/// The errors of all of them come back together, already formatted.
pub fn check(target: &AxolTarget) -> Result<usize, String> {
    let mut errors = Vec::new();

    let (entry, files, package) = match target {
        AxolTarget::Project(project) => match project_files(project, &mut errors) {
            Ok((entry, files, package)) => (entry, files, Some(package)),
            Err(e) => return Err(format_message(&e)),
        },

        AxolTarget::File(file) => match single_file_entry(file) {
            Ok(file) => (Some(file.clone()), vec![file], None),
            Err(e) => return Err(format_message(&e)),
        },
    };

    let options = AxolRunOptions::default();

    let AxolEnvironment {
        mut fire,
        imports,
        package,
    } = match prepare(FireEnv::new(), package, &options) {
        Ok(environment) => environment,
        Err(e) => return Err(e),
    };

    for file in &files {
        let importer = AxolImporter {
            file: file.clone(),
            package: package.clone(),
        };

        let is_entry = entry.as_ref() == Some(file);

        check_file(&mut fire, &imports, importer, is_entry, &mut errors);
    }

    if errors.is_empty() {
        Ok(files.len())
    } else {
        Err(format_fire_errors_with_env(
            &errors,
            &imports.error_sources,
            &fire,
        ))
    }
}

/// Adds the errors of one file to `errors`.
fn check_file(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: AxolImporter,
    is_entry: bool,
    errors: &mut Vec<FireError>,
) {
    let id = imports.error_sources.get_or_insert_path(&importer.file);
    let shown = imports.error_sources.display_path(id);

    let source = match fs::read_to_string(&importer.file) {
        Ok(source) => source,

        Err(e) => {
            errors.push(fail(format!("failed to read '{shown}': {e}")));
            return;
        }
    };

    match load_file(fire, imports, importer.clone(), &source) {
        Ok(unit) if is_entry && !declares_main(fire, &unit) => {
            errors.push(fail(format!("'{shown}' must declare func main")));
        }

        Ok(_) => {}
        Err(e) => errors.push(e),
    }

    // A lexical error was already found by `load_file`.
    let tokens = match lex_source(source, id) {
        Ok(tokens) => tokens,
        Err(_) => return,
    };

    for (path, position) in literal_imports(&tokens) {
        if let Err(e) = find_import(path, &importer, imports) {
            errors.push(FireError::new_positioned_error(e, position.clone()));
        }
    }
}

/// The paths of the `import("...")` calls, and where each call is. An import
/// right after `try` is left out: the program is ready for it to fail.
fn literal_imports(tokens: &[FirePositionedToken]) -> Vec<(&str, &FirePosition)> {
    if declares_import(tokens) {
        return Vec::new();
    }

    let mut found = Vec::new();

    for (index, window) in tokens.windows(4).enumerate() {
        let [name, open, path, close] = window else {
            continue;
        };

        let FireToken::StringLiteral(path) = &path.value else {
            continue;
        };

        let is_call = is_import(&name.value)
            && matches!(open.value, FireToken::LeftParenthesis)
            && matches!(close.value, FireToken::RightParenthesis);

        let before = index.checked_sub(1).map(|index| &tokens[index].value);

        // `x.import(...)` and `m:import(...)` are other functions.
        let skipped = matches!(
            before,
            Some(FireToken::Dot | FireToken::Colon | FireToken::Try)
        );

        if is_call && !skipped {
            found.push((path.as_str(), &name.position));
        }
    }

    found
}

/// Whether the file has a global of its own called `import`, which takes the
/// place of the native one.
fn declares_import(tokens: &[FirePositionedToken]) -> bool {
    let mut depth = 0usize;

    for pair in tokens.windows(2) {
        match &pair[0].value {
            FireToken::LeftCurlyBrace => depth += 1,
            FireToken::RightCurlyBrace => depth = depth.saturating_sub(1),

            FireToken::Func | FireToken::Var | FireToken::Const | FireToken::As
                if depth == 0 && is_import(&pair[1].value) =>
            {
                return true;
            }

            _ => {}
        }
    }

    false
}

fn is_import(token: &FireToken) -> bool {
    matches!(token, FireToken::Identifier(name) if name == "import")
}

/// The entry, if it exists, and every file to check (the entry included),
/// sorted by path. A project with nothing to run or import is an error too.
fn project_files(
    project: &AxolProject,
    errors: &mut Vec<FireError>,
) -> Result<(Option<PathBuf>, Vec<PathBuf>, AxolPackage), String> {
    let package = match AxolPackage::new(project) {
        Ok(package) => package,
        Err(e) => return Err(e),
    };

    let entry_file = project.entry_file();

    // As `axol run` calls it: the name is not resolved if it is a link.
    let entry = match entry_file.file_name() {
        Some(name) if entry_file.is_file() => Some(package.root.join(name)),
        _ => None,
    };

    if entry.is_none() && !package.root.join(MODULE_FILE).is_file() {
        errors.push(fail(missing_entry(project)));
    }

    let mut search = AxolFileSearch {
        package: &package,
        seen: HashSet::new(),
        files: Vec::new(),
        errors,
    };

    if let Some(entry) = &entry {
        search.seen.insert(package.entry.clone());
        search.files.push(entry.clone());
    }

    for dir in [package.root.clone(), package.dir.join(TESTS_DIR)] {
        // `tests/` may be another project.
        if dir.is_dir() && (dir == package.root || !dir.join(MANIFEST).is_file()) {
            search.add_dir(&dir);
        }
    }

    let mut files = search.files;
    files.sort();

    Ok((entry, files, package))
}

/// Finds the `.fire` files of a package.
struct AxolFileSearch<'a> {
    package: &'a AxolPackage,

    /// Files and folders already visited, by canonical path: links may lead
    /// to the same one twice, or back up.
    seen: HashSet<PathBuf>,
    files: Vec<PathBuf>,
    errors: &'a mut Vec<FireError>,
}

impl AxolFileSearch<'_> {
    fn add_dir(&mut self, dir: &Path) {
        let dir = match fs::canonicalize(dir) {
            Ok(dir) => dir,
            Err(e) => return self.unreadable(dir, &e),
        };

        // What a link shows from outside can't be imported.
        if !dir.starts_with(&self.package.dir) || !self.seen.insert(dir.clone()) {
            return;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => return self.unreadable(&dir, &e),
        };

        for entry in entries.flatten() {
            let path = entry.path();

            // `is_dir` and `is_file` follow links.
            if path.is_dir() {
                let hidden = entry.file_name().to_string_lossy().starts_with('.');

                if !hidden && !path.join(MANIFEST).is_file() {
                    self.add_dir(&path);
                }
            } else if path.is_file() && path.extension().is_some_and(|e| e == "fire") {
                self.add_file(&path);
            }
        }
    }

    fn add_file(&mut self, file: &Path) {
        let file = match fs::canonicalize(file) {
            Ok(file) => file,
            Err(e) => return self.unreadable(file, &e),
        };

        if self.package.check_owner(&file).is_ok() && self.seen.insert(file.clone()) {
            self.files.push(file);
        }
    }

    fn unreadable(&mut self, path: &Path, problem: &std::io::Error) {
        self.errors.push(fail(format!(
            "failed to read '{}': {problem}",
            path.to_string_lossy()
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imports(source: &str) -> Vec<(String, usize)> {
        let tokens = lex_source(source.to_string(), 0).unwrap();

        literal_imports(&tokens)
            .into_iter()
            .map(|(path, position)| (path.to_string(), position.line))
            .collect()
    }

    #[test]
    fn finds_literal_imports() {
        let source = r#"
import("io") as io; // import("comment")
const text = "import(\"text\")";
func f(x) {
    var a = import( "/a" ):b;
    var b = import("/" .. x);
    var c = import(x);
    var d = x.import("method") .. x:import("member");
    var e = try import("maybe") else nil;
    return [import("last")];
}
type T { func import(self, x) { return x; } }
"#;

        assert_eq!(
            imports(source),
            [("io".into(), 2), ("/a".into(), 5), ("last".into(), 10)]
        );
    }

    #[test]
    fn another_import_function_is_not_checked() {
        assert!(imports("func import(x) { return x; }\nvar a = import(\"b\");").is_empty());
    }
}
