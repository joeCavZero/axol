//! `axol test`: runs the tests of a project, the functions of `tests/` whose
//! name starts with `test_`.
//!
//! Each test gets a new environment, where its file is loaded and
//! initialized again: no global is shared between tests. What belongs to the
//! process (files on disk, environment variables, open sockets) is.
//!
//! Results and errors go to stdout, in order with what the tests print.

use std::fs;
use std::path::{Path, PathBuf};

use colored::Colorize;
use fire::lexer::lex_source;
use fire::parser::{FireAST, FireDeclaration, parse_program};
use fire::prelude::*;

use crate::debug::error::{format_fire_error_with_env, format_message};
use crate::execute::{AxolEnvironment, AxolRunOptions, load_and_init, prepare, remove_extracted};
use crate::project::{AxolFileSearch, AxolPackage, AxolProject, shown_path};
use crate::standard::ffi;
use crate::standard::import::{AxolImporter, load_file};
use crate::standard::utils::fail;

/// What the name of a test starts with.
pub const TEST_PREFIX: &str = "test_";

/// Which tests to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolTestFilter {
    All,

    /// Those with this text in `file::function`.
    With(String),

    /// Only this `file::function`, or all the tests of this `file`.
    Exact(String),
}

impl AxolTestFilter {
    /// Whether the test `name` of the file `file` is to run.
    fn wants(&self, file: &str, name: &str) -> bool {
        match self {
            Self::All => true,
            Self::With(text) => format!("{file}::{name}").contains(text),
            Self::Exact(wanted) => wanted == file || *wanted == format!("{file}::{name}"),
        }
    }

    /// Whether `file` is to be loaded even if none of its tests is to run, so that
    /// its errors show up.
    fn wants_file(&self, file: &str) -> bool {
        match self {
            Self::All => true,
            Self::With(text) => file.contains(text),
            Self::Exact(wanted) => wanted == file,
        }
    }

    /// Whether a test of `file` may be one to run, before knowing which it has.
    fn may_be_in(&self, file: &str) -> bool {
        match self {
            Self::All | Self::With(_) => true,

            Self::Exact(wanted) => wanted
                .strip_prefix(file)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::")),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AxolTestSummary {
    pub passed: usize,

    /// Files that do not compile count as one each.
    pub failed: usize,
}

impl AxolTestSummary {
    pub fn total(&self) -> usize {
        self.passed + self.failed
    }

    /// Counts and prints a result. `error` is already formatted.
    fn add(&mut self, name: &str, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.passed += 1;
                println!("{}    {name}", "ok".green().bold());
            }

            Err(error) => {
                self.failed += 1;
                println!("{}  {name}\n{error}", "FAIL".red().bold());
            }
        }
    }
}

/// A test function of a file.
struct AxolTest {
    name: String,

    /// Why it can't run.
    problem: Option<FireError>,
}

/// Runs the tests of a project that `filter` asks for, printing each result.
/// The error is one that stops all of them, already formatted.
pub fn run_tests(
    project: &AxolProject,
    filter: &AxolTestFilter,
) -> Result<AxolTestSummary, String> {
    let package = match AxolPackage::new(project) {
        Ok(package) => package,
        Err(e) => return Err(format_message(&e)),
    };

    let mut search = AxolFileSearch::new(&package);
    search.add_tests();

    let (files, problems) = search.finish();
    let mut summary = AxolTestSummary::default();

    for problem in problems {
        let name = shown_name(&package, &problem.path);

        if !filter.may_be_in(&name) {
            continue;
        }

        summary.add(&name, Err(format_message(&problem.message)));
    }

    for file in files {
        if !filter.may_be_in(&shown_name(&package, &file)) {
            continue;
        }

        match run_file(&package, file, filter, &mut summary) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    // Unlike a part of a name, this one was surely there.
    if let AxolTestFilter::Exact(wanted) = filter
        && summary.total() == 0
    {
        return Err(format_message(&format!("there is no test '{wanted}'")));
    }

    Ok(summary)
}

/// The name of a file of `tests/`, as in `file::function`.
pub fn shown_name(package: &AxolPackage, file: &Path) -> String {
    shown_path(file.strip_prefix(&package.dir).unwrap_or(file))
}

fn run_file(
    package: &AxolPackage,
    file: PathBuf,
    filter: &AxolTestFilter,
    summary: &mut AxolTestSummary,
) -> Result<(), String> {
    let AxolEnvironment {
        mut fire,
        imports,
        package: owner,
    } = match new_environment(package) {
        Ok(environment) => environment,
        Err(e) => return Err(e),
    };

    let sources = &imports.error_sources;
    let id = sources.get_or_insert_path(&file);
    let shown = shown_name(package, &file);

    // Without its tests, there is no telling whether the filter wants this
    // file: a file that can't be read or parsed always fails.
    let source = match fs::read_to_string(&file) {
        Ok(source) => source,

        Err(e) => {
            let error = format_message(&format!("failed to read '{shown}': {e}"));
            summary.add(&shown, Err(error));
            return Ok(());
        }
    };

    let tests = match find_tests(&source, id) {
        Ok(tests) => tests,

        Err(e) => {
            summary.add(&shown, Err(format_fire_error_with_env(e, sources, &fire)));
            return Ok(());
        }
    };

    let selected: Vec<(String, AxolTest)> = tests
        .into_iter()
        .filter(|test| filter.wants(&shown, &test.name))
        .map(|test| (format!("{shown}::{}", test.name), test))
        .collect();

    if selected.is_empty() && !filter.wants_file(&shown) {
        return Ok(());
    }

    let importer = AxolImporter {
        file: file.clone(),
        package: owner,
    };

    // Loading runs nothing: one failure for the file, not one for each test.
    if let Err(e) = load_file(&mut fire, &imports, importer, &source) {
        summary.add(&shown, Err(format_fire_error_with_env(e, sources, &fire)));
        return Ok(());
    }

    for (name, test) in selected {
        let result = match test.problem {
            Some(problem) => Err(format_fire_error_with_env(problem, sources, &fire)),

            None => match new_environment(package) {
                Ok(environment) => run_test(environment, &file, &source, &test.name),
                Err(e) => return Err(e),
            },
        };

        summary.add(&name, result);
    }

    Ok(())
}

fn new_environment(package: &AxolPackage) -> Result<AxolEnvironment, String> {
    let options = AxolRunOptions {
        in_test: true,
        ..AxolRunOptions::default()
    };

    prepare(FireEnv::new(), Some(package.clone()), &options)
}

/// Loads `file` in its own environment and calls the function `name`.
fn run_test(
    environment: AxolEnvironment,
    file: &Path,
    source: &str,
    name: &str,
) -> Result<(), String> {
    let AxolEnvironment {
        mut fire,
        imports,
        package,
    } = environment;

    let importer = AxolImporter {
        file: file.to_path_buf(),
        package,
    };

    let result = match load_and_init(&mut fire, &imports, importer, source) {
        Ok(unit) => fire.run_global_function(name, &unit, Vec::new()),
        Err(e) => Err(e),
    };

    // As at the end of a program: the process ends after the last test.
    remove_extracted(&imports);
    ffi::forget_libraries();

    match result {
        Ok(_) => Ok(()),
        Err(e) => Err(format_fire_error_with_env(e, &imports.error_sources, &fire)),
    }
}

/// The tests of a file, in the order they are written.
fn find_tests(source: &str, id: usize) -> Result<Vec<AxolTest>, FireError> {
    let ast = match lex_source(source.to_string(), id).and_then(parse_program) {
        Ok(ast) => ast,
        Err(e) => return Err(e),
    };

    let FireAST::Program(declarations) = ast else {
        return Ok(Vec::new());
    };

    let mut tests: Vec<AxolTest> = Vec::new();

    for declaration in declarations {
        let FireDeclaration::Function(function) = declaration.value() else {
            continue;
        };

        let name = &function.value.name;

        if !name.value.starts_with(TEST_PREFIX) {
            continue;
        }

        // Fire keeps the last function of a name: the others would never run.
        let problem = if tests.iter().any(|test| test.name == name.value) {
            Some(format!("the test '{}' is declared twice", name.value))
        } else if !function.value.params.is_empty() {
            Some(format!("the test '{}' can't have parameters", name.value))
        } else {
            None
        };

        tests.push(AxolTest {
            name: name.value.clone(),
            problem: problem.map(|problem| {
                FireError::new_positioned_error(fail(problem), name.position.clone())
            }),
        });
    }

    Ok(tests)
}
