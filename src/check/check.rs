//! `axol check`: loads files without running anything, not even their
//! initializers. That finds syntax errors, unknown names and assignments to
//! constants. Then the imports written with a literal path are resolved, as
//! `import` would do.
//!
//! Warnings come after the errors: members that a module does not have, and
//! imports and local names that nothing uses. They are the ones of the editor.
//!
//! What only exists while the program runs is not seen: types, argument
//! counts and imports with a computed path.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use fire::lexer::{FirePositionedToken, FireToken, lex_source};
use fire::prelude::*;

use crate::debug::error::{
    FireErrorSources, format_fire_errors_with_env, format_message, format_warning_at,
};
use crate::execute::{
    AxolEnvironment, AxolRunOptions, AxolTarget, declares_main, missing_entry, prepare,
    single_file_entry,
};
use crate::lsp::analyze::parses;
use crate::lsp::resolve::AxolWorkspace;
use crate::lsp::warnings::AxolWarnings;
use crate::project::{AxolFileSearch, AxolPackage, AxolPackages, AxolProject, MODULE_FILE};
use crate::standard::import::{AxolImporter, AxolImports, find_import, load_file};
use crate::standard::utils::fail;

/// What `check` found. The texts are already formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolCheck {
    /// How many files were checked.
    pub files: usize,

    /// The errors of all the files together, if there is any.
    pub errors: Option<String>,

    /// Nothing that stops the program from running.
    pub warnings: Vec<String>,
}

impl AxolCheck {
    /// The errors and then the warnings; empty if there is nothing to show.
    pub fn report(&self) -> String {
        let mut blocks: Vec<String> = self.errors.iter().cloned().collect();
        blocks.extend(self.warnings.iter().cloned());

        if self.warnings.len() > 1 {
            blocks.push(format!("{} warnings", self.warnings.len()));
        }

        blocks.join("\n\n")
    }
}

/// Checks a project or a single file. The error is one that stops everything.
pub fn check(target: &AxolTarget) -> Result<AxolCheck, String> {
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

        AxolTarget::Bundle(file) => return Err(format_message(&no_source_code(file))),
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

    let mut sound = Vec::new();

    for file in &files {
        let importer = AxolImporter {
            file: file.clone(),
            package: package.clone(),
        };

        let before = errors.len();

        let is_entry = entry.as_ref() == Some(file);

        check_file(&mut fire, &imports, importer, is_entry, &mut errors);

        if errors.len() == before || is_sound(file) {
            sound.push(file.clone());
        }
    }

    let package = package.map(|package| (*package).clone());

    Ok(AxolCheck {
        files: files.len(),
        warnings: find_warnings(&sound, package, &imports.error_sources),

        errors: (!errors.is_empty())
            .then(|| format_fire_errors_with_env(&errors, &imports.error_sources, &fire)),
    })
}

/// The error of checking a `.axol`.
fn no_source_code(file: &Path) -> String {
    format!(
        "'{}' has no source code to check: run 'axol check' in the project it was built from",
        file.to_string_lossy()
    )
}

/// Whether the file has no syntax errors: the ones it has are others.
fn is_sound(file: &PathBuf) -> bool {
    fs::read_to_string(file).is_ok_and(|text| parses(&Arc::new(text)))
}

/// The warnings of `files`, which are of `package` and have no syntax errors.
fn find_warnings(
    files: &[PathBuf],
    package: Option<AxolPackage>,
    sources: &FireErrorSources,
) -> Vec<String> {
    let Some((first, text)) = files
        .first()
        .and_then(|first| Some((first, fs::read_to_string(first).ok()?)))
    else {
        return Vec::new();
    };

    let packages = package.as_ref().map(AxolPackages::new).unwrap_or_default();
    let workspace = AxolWorkspace::of(first.clone(), Arc::new(text), package, packages);
    let finder = AxolWarnings::new(&workspace);

    let mut found = Vec::new();

    for file in workspace.project_files_with(files, &[]) {
        let id = sources.get_or_insert_path(&file.path);

        for warning in finder.of(&file) {
            let position = FirePosition {
                id,
                ..file.index.tokens[warning.tokens.0].position.clone()
            };

            found.push(format_warning_at(&warning.message, position, sources));
        }
    }

    found
}

/// Adds the errors of one file, as it is on disk, to `errors`.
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

    errors.extend(check_source(fire, imports, &importer, is_entry, source));
}

/// The errors of the file `importer` if its text were `source`, whatever is
/// on disk. Only an entry file (`is_entry`) needs a `func main`.
pub fn check_source(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: &AxolImporter,
    is_entry: bool,
    source: String,
) -> Vec<FireError> {
    let id = imports.error_sources.get_or_insert_path(&importer.file);
    let mut errors = Vec::new();

    match load_file(fire, imports, importer.clone(), &source) {
        Ok(unit) if is_entry && !declares_main(fire, &unit) => {
            let shown = imports.error_sources.display_path(id);

            errors.push(fail(format!("'{shown}' must declare func main")));
        }

        Ok(_) => {}
        Err(e) => errors.push(e),
    }

    // A lexical error was already found by `load_file`.
    let tokens = match lex_source(source, id) {
        Ok(tokens) => tokens,
        Err(_) => return errors,
    };

    for (path, position) in literal_imports(&tokens) {
        if let Err(e) = find_import(path, importer, imports) {
            errors.push(FireError::new_positioned_error(e, position.clone()));
        }
    }

    errors
}

/// The paths of the `import("...")` calls, and where each call is. An import
/// right after `try` is left out: the program is ready for it to fail.
pub fn literal_imports(tokens: &[FirePositionedToken]) -> Vec<(&str, &FirePosition)> {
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
pub fn declares_import(tokens: &[FirePositionedToken]) -> bool {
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

    let mut search = AxolFileSearch::new(&package);

    if let Some(entry) = &entry {
        search.add_entry(entry);
    }

    search.add_modules();
    search.add_tests();

    let (files, problems) = search.finish();

    errors.extend(problems.into_iter().map(|problem| fail(problem.message)));

    Ok((entry, files, package))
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
