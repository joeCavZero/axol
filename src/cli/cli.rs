use std::env;
use std::path::{Path, PathBuf};

use crate::bundle::{AXOL_EXTENSION, AxolBuild, AxolBuildRequest, build, plan};
use crate::check::{AxolCheck, check};
use crate::debug::error::{format_message, format_warning, stderr_wants_color, stdout_wants_color};
use crate::execute::*;
use crate::libraries::{self, AxolAddRequest, AxolReport};
use crate::lsp;
use crate::project::{
    AxolProject, canonicalize, create_library, create_project, find_project, is_dependency_name,
    relative_path, shown_path,
};
use crate::testing::{AxolTestFilter, run_tests};

#[derive(Debug, PartialEq, Eq)]
pub enum AxolCLI {
    /// `axol run [-- args...]` runs the project around the current folder;
    /// `axol run <file.fire> [args...]` runs a single file, and
    /// `axol run <file.axol> [args...]` a program made by `axol build`.
    Run {
        file: Option<String>,
        /// Passed to the program as `os:args()`.
        args: Vec<String>,
    },
    /// `axol build [--lib] [--out <folder>]` makes a `.axol` of the project around
    /// the current folder; the error is a problem in the arguments.
    Build(Result<AxolBuildRequest, String>),
    /// `axol check` checks the project around the current folder, and
    /// `axol check <file.fire>` a single file, without running anything.
    Check {
        file: Option<String>,
    },
    /// `axol test` runs the tests of the project around the current folder;
    /// `axol test <name>`, those with `<name>` in `file::function`;
    /// `axol test --exact <file>::<function>`, only that one.
    Test {
        filter: AxolTestFilter,
    },
    /// `axol new <name>` creates a project; `axol new --lib <name>`, a
    /// library.
    New {
        lib: bool,
        name: Option<String>,
    },
    /// `axol install` downloads what `[dependencies]` needs.
    Install,
    /// `axol add --git <url> ...` or `axol add --path <path> ...`; the
    /// error is a problem in the arguments.
    Add(Result<AxolAddRequest, String>),
    /// `axol update [name]` moves branches to their newest commits.
    Update {
        name: Option<String>,
    },
    /// `axol libs` shows the tree of libraries.
    Libs,
    /// `axol remove <name>` removes a dependency.
    Remove {
        name: String,
    },
    /// `axol lsp` is the language server that editors start: it speaks LSP
    /// on stdin and stdout.
    Lsp,
    Version,
    Help,
}

impl AxolCLI {
    pub fn new(os_args: Vec<String>) -> Self {
        let mut args = os_args.into_iter();

        args.next();

        match args.next().as_deref() {
            Some("run") => parse_run(args),

            Some("build") => parse_build(args),

            Some("check") => parse_check(args),

            Some("test") => parse_test(args),

            Some("new") => parse_new(args),

            Some("install") if args.len() == 0 => AxolCLI::Install,

            Some("add") => AxolCLI::Add(parse_add(args)),

            Some("update") => parse_update(args),

            Some("libs") if args.len() == 0 => AxolCLI::Libs,

            Some("remove") => parse_remove(args),

            // Some editors' clients add `--stdio`.
            Some("lsp") => match (args.next().as_deref(), args.next()) {
                (None | Some("--stdio"), None) => AxolCLI::Lsp,
                _ => AxolCLI::Help,
            },

            Some("version") | Some("-v") | Some("--version") => AxolCLI::Version,

            Some("help") | Some("-h") | Some("--help") => AxolCLI::Help,

            Some(_) | None => AxolCLI::Help,
        }
    }

    /// Runs the command and returns the process exit code: `0` on success,
    /// `1` on error.
    pub fn run(&self) -> i32 {
        colored::control::set_override(stderr_wants_color());

        match self {
            Self::Run { file, args } => {
                let options = AxolRunOptions {
                    args: args.clone(),
                    ..AxolRunOptions::default()
                };

                let target = match find_target("run", file.as_deref()) {
                    Ok(target) => target,

                    Err(e) => {
                        eprintln!("{}", format_message(&e));
                        return 1;
                    }
                };

                match execute(&target, &options) {
                    Ok(()) => 0,

                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                }
            }

            Self::Build(Err(problem)) => {
                eprintln!("{}", format_message(problem));
                1
            }

            Self::Build(Ok(request)) => match build_project(request) {
                Ok((shown, built)) => {
                    print_build(&shown, &built);
                    0
                }

                Err(e) => {
                    if !e.is_empty() {
                        eprintln!("{e}");
                    }

                    1
                }
            },

            Self::Check { file } => {
                let checked = find_target("check", file.as_deref())
                    .map_err(|e| format_message(&e))
                    .and_then(|target| check(&target));

                let found = match checked {
                    Ok(found) => found,

                    Err(e) => {
                        eprintln!("{e}");
                        return 1;
                    }
                };

                if !print_check(&found) {
                    return 1;
                }

                match found.files {
                    1 => println!("checked 1 file"),
                    count => println!("checked {count} files"),
                }

                0
            }

            Self::Test { filter } => {
                let project = match current_project() {
                    Ok(project) => project,

                    Err(e) => {
                        eprintln!("{}", format_message(&e));
                        return 1;
                    }
                };

                // Everything about the tests goes to stdout, errors included.
                colored::control::set_override(stdout_wants_color());

                match run_tests(&project, filter) {
                    Ok(summary) if summary.total() == 0 => {
                        println!("no tests found");
                        0
                    }

                    Ok(summary) => {
                        println!("\n{} passed, {} failed", summary.passed, summary.failed);
                        i32::from(summary.failed > 0)
                    }

                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                }
            }

            Self::New { lib, name } => {
                let name = match name {
                    Some(name) => name,

                    None => {
                        let problem = if *lib {
                            "missing library name (usage: axol new --lib <name>)"
                        } else {
                            "missing project name (usage: axol new <name>)"
                        };

                        eprintln!("{}", format_message(problem));
                        return 1;
                    }
                };

                let cwd = match env::current_dir() {
                    Ok(cwd) => cwd,

                    Err(e) => {
                        eprintln!(
                            "{}",
                            format_message(&format!("cannot read the current folder: {e}"))
                        );
                        return 1;
                    }
                };

                let created = if *lib {
                    create_library(&cwd, name)
                } else {
                    create_project(&cwd, name)
                };

                match created {
                    Ok(_) if *lib => {
                        // The folder's name may not be a valid one there.
                        let dependency = if is_dependency_name(name) {
                            name
                        } else {
                            "lib"
                        };

                        println!(
                            "Created library '{name}'. To use it, add to the axol.toml of a project next to it:\n    [dependencies]\n    {dependency} = {{ path = \"../{name}\" }}\nand import it with import(\"@{dependency}\")"
                        );
                        0
                    }

                    Ok(_) => {
                        println!(
                            "Created project '{name}'. Run it with:\n    cd {name}\n    axol run"
                        );
                        0
                    }

                    Err(e) => {
                        eprintln!("{}", format_message(&e));
                        1
                    }
                }
            }

            Self::Install => run_command(libraries::install),

            Self::Add(Ok(request)) => run_command(|cwd| libraries::add(cwd, request)),

            Self::Add(Err(problem)) => {
                eprintln!("{}", format_message(problem));
                1
            }

            Self::Update { name } => run_command(|cwd| libraries::update(cwd, name.as_deref())),

            Self::Libs => run_command(|cwd| libraries::libs(cwd).map(only_message)),

            Self::Remove { name } => {
                run_command(|cwd| libraries::remove(cwd, name).map(only_message))
            }

            Self::Lsp => lsp::serve(),

            Self::Version => {
                print_version();
                0
            }

            Self::Help => {
                print_help();
                0
            }
        }
    }
}

/// Shows what `check` found; whether there are no errors.
fn print_check(found: &AxolCheck) -> bool {
    let report = found.report();

    if !report.is_empty() {
        eprintln!("{report}");
    }

    found.errors.is_none()
}

/// Checks and builds the project around the current folder. Returns also the path
/// of the file, as the user calls it. The error is already formatted, and empty if
/// it was already shown.
fn build_project(request: &AxolBuildRequest) -> Result<(String, AxolBuild), String> {
    let cwd = match env::current_dir() {
        Ok(cwd) => cwd,

        Err(e) => {
            return Err(format_message(&format!(
                "cannot read the current folder: {e}"
            )));
        }
    };

    let project = match current_project() {
        Ok(project) => project,
        Err(e) => return Err(format_message(&e)),
    };

    // Before the errors in its code: they are not why it can't be built.
    let plan = match plan(&project, request, &cwd) {
        Ok(plan) => plan,
        Err(e) => return Err(format_message(&e)),
    };

    let built = match check(&AxolTarget::Project(project.clone())) {
        Ok(found) if print_check(&found) => build(&project, &plan),
        Ok(_) => Err(String::new()),
        Err(e) => Err(e),
    };

    built.map(|built| {
        let shown = match &request.out {
            Some(out) => shown_path(&Path::new(out).join(&plan.name)),
            None => shown_from(&cwd, &built.path),
        };

        (shown, built)
    })
}

/// `file` as it is called from the folder `cwd`: `../game.axol`.
fn shown_from(cwd: &Path, file: &Path) -> String {
    let real = |path: &Path| canonicalize(path).unwrap_or(path.to_path_buf());

    relative_path(&real(cwd), &real(file)).unwrap_or_else(|| file.to_string_lossy().into_owned())
}

fn print_build(shown: &str, built: &AxolBuild) {
    let modules = match built.modules {
        1 => "1 module".to_string(),
        count => format!("{count} modules"),
    };

    println!("created {shown}: {modules}, {}", shown_size(built.size));

    if built.files.is_empty() {
        println!("no other files are in it");
    } else {
        println!("these files are in it too:");
    }

    for (path, size) in &built.files {
        println!("    {path} ({})", shown_size(*size));
    }

    for warning in &built.warnings {
        eprintln!("{}", format_warning(warning));
    }
}

fn shown_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;

    let size = bytes as f64;

    if bytes < 1024 {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else {
        format!("{:.1} MB", size / (KB * KB))
    }
}

fn only_message(message: String) -> AxolReport {
    AxolReport {
        message,
        warnings: Vec::new(),
    }
}

/// Runs a command on the current folder, prints what it returns and gives
/// the exit code.
fn run_command(command: impl FnOnce(&Path) -> Result<AxolReport, String>) -> i32 {
    let result = match env::current_dir() {
        Ok(cwd) => command(&cwd),
        Err(e) => Err(format!("cannot read the current folder: {e}")),
    };

    match result {
        Ok(report) => {
            println!("{}", report.message);

            for warning in &report.warnings {
                eprintln!("{}", format_warning(warning));
            }

            0
        }

        Err(problem) => {
            eprintln!("{}", format_message(&problem));
            1
        }
    }
}

/// What `axol run` and `axol check` (`command`) work on: the given `.fire`
/// file, or the project found from the current folder upwards. A `.axol` only
/// runs: `check` says why.
fn find_target(command: &str, file: Option<&str>) -> Result<AxolTarget, String> {
    match file {
        Some(file) if file.ends_with(".fire") => Ok(AxolTarget::File(PathBuf::from(file))),

        Some(file)
            if Path::new(file)
                .extension()
                .is_some_and(|e| e == AXOL_EXTENSION) =>
        {
            Ok(AxolTarget::Bundle(PathBuf::from(file)))
        }

        Some(file) => Err(format!(
            "'{file}' is not a .fire file: to {command} a project, use 'axol {command}' inside it"
        )),

        None => match current_project() {
            Ok(project) => Ok(AxolTarget::Project(project)),
            Err(e) => Err(e),
        },
    }
}

/// The project found from the current folder upwards.
fn current_project() -> Result<AxolProject, String> {
    match env::current_dir() {
        Ok(cwd) => find_project(&cwd),
        Err(e) => Err(format!("cannot read the current folder: {e}")),
    }
}

/// Parses the arguments after `run`:
///
/// - nothing: the project;
/// - `-- args...`: the project, with arguments;
/// - `<file> args...`: a single file; everything after it goes to the
///   program, flags included.
///
/// Any other flag first falls back to the help.
fn parse_run(mut args: impl Iterator<Item = String>) -> AxolCLI {
    match args.next() {
        None => AxolCLI::Run {
            file: None,
            args: Vec::new(),
        },

        Some(first) if first == "--" => AxolCLI::Run {
            file: None,
            args: args.collect(),
        },

        Some(first) if first.starts_with('-') => AxolCLI::Help,

        Some(first) => AxolCLI::Run {
            file: Some(first),
            args: args.collect(),
        },
    }
}

/// Parses the arguments after `build`: each one at most once, in any order.
fn parse_build(mut args: impl Iterator<Item = String>) -> AxolCLI {
    const USAGE: &str = "usage: axol build [--lib] [--out <folder>]";

    let mut request = AxolBuildRequest::default();

    while let Some(flag) = args.next() {
        let problem = match flag.as_str() {
            "--lib" if !request.lib => {
                request.lib = true;
                continue;
            }

            "--out" if request.out.is_none() => match args.next() {
                Some(folder) => {
                    request.out = Some(folder);
                    continue;
                }

                None => format!("missing the folder of '--out' ({USAGE})"),
            },

            "--lib" | "--out" => format!("'{flag}' is set twice"),
            _ => format!("unexpected argument '{flag}' ({USAGE})"),
        };

        return AxolCLI::Build(Err(problem));
    }

    AxolCLI::Build(Ok(request))
}

/// Parses the arguments after `check`: at most one file.
fn parse_check(mut args: impl Iterator<Item = String>) -> AxolCLI {
    match (args.next(), args.next()) {
        (None, _) => AxolCLI::Check { file: None },

        (Some(file), None) if !file.starts_with('-') => AxolCLI::Check { file: Some(file) },

        _ => AxolCLI::Help,
    }
}

/// Parses the arguments after `test`: at most one name, after `--exact` if it is
/// a whole one.
fn parse_test(args: impl Iterator<Item = String>) -> AxolCLI {
    let mut args = args.peekable();
    let is_exact = args.next_if(|arg| arg == "--exact").is_some();

    let filter = match (args.next(), args.next()) {
        (None, _) if !is_exact => AxolTestFilter::All,

        (Some(name), None) if !name.starts_with('-') => {
            if is_exact {
                AxolTestFilter::Exact(name)
            } else {
                AxolTestFilter::With(name)
            }
        }

        _ => return AxolCLI::Help,
    };

    AxolCLI::Test { filter }
}

/// Parses the arguments after `new`: exactly one name, after `--lib` for a
/// library.
fn parse_new(args: impl Iterator<Item = String>) -> AxolCLI {
    let mut args = args.peekable();
    let lib = args.next_if(|arg| arg == "--lib").is_some();

    match (args.next(), args.next()) {
        (Some(name), None) if !name.starts_with('-') => AxolCLI::New {
            lib,
            name: Some(name),
        },

        (None, None) => AxolCLI::New { lib, name: None },

        _ => AxolCLI::Help,
    }
}

/// Parses the arguments after `add`: each flag at most once, with a value.
fn parse_add(mut args: impl Iterator<Item = String>) -> Result<AxolAddRequest, String> {
    const USAGE: &str = "usage: axol add --git <url> [--version <tag> | --branch <name> | --commit <commit>] [--as <name>], or axol add --path <folder or file.axol> [--as <name>]";

    let mut request = AxolAddRequest::default();
    let source = &mut request.source;

    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--git" => &mut source.git,
            "--path" => &mut source.path,
            "--version" => &mut source.version,
            "--branch" => &mut source.branch,
            "--commit" => &mut source.commit,
            "--as" => &mut request.name,
            _ => return Err(format!("unexpected argument '{flag}' ({USAGE})")),
        };

        if slot.is_some() {
            return Err(format!("'{flag}' is set twice"));
        }

        match args.next() {
            Some(value) => *slot = Some(value),
            None => return Err(format!("missing the value of '{flag}' ({USAGE})")),
        }
    }

    if source.git.is_none() && source.path.is_none() {
        return Err(format!("missing '--git' or '--path' ({USAGE})"));
    }

    Ok(request)
}

/// Parses the arguments after `update`: at most one name.
fn parse_update(mut args: impl Iterator<Item = String>) -> AxolCLI {
    match (args.next(), args.next()) {
        (None, _) => AxolCLI::Update { name: None },

        (Some(name), None) if !name.starts_with('-') => AxolCLI::Update { name: Some(name) },

        _ => AxolCLI::Help,
    }
}

/// Parses the arguments after `remove`: exactly one name.
fn parse_remove(mut args: impl Iterator<Item = String>) -> AxolCLI {
    match (args.next(), args.next()) {
        (Some(name), None) if !name.starts_with('-') => AxolCLI::Remove { name },
        _ => AxolCLI::Help,
    }
}

fn print_version() {
    println!("Axol {}", env!("CARGO_PKG_VERSION"));
}

fn print_help() {
    println!(
        "\
Axol - Fire runtime and package manager

USAGE:
    axol <COMMAND>

COMMANDS:
    new <name>                    Create a project: <name>/axol.toml and
                                  <name>/src/main.fire
    new --lib <name>              Create a library: <name>/axol.toml and
                                  <name>/src/mod.fire. Projects list it in
                                  [dependencies] and import it as \"@name\"
    run                           Run the project around the current folder
                                  (looks for axol.toml upwards; calls main
                                  of its entry file, src/main.fire by default)
    run -- [args...]              Run the project with arguments (os:args())
    run <file.fire> [args...]     Run a single file (calls main; std imports
                                  only). Arguments after the file go to the
                                  program, even when they look like flags.
    run <file.axol> [args...]     Run a program made by 'axol build'
    build                         Make <name>.axol: one file with the compiled
                                  project, its libraries and the other files
                                  of both. Who uses it needs Axol, but not the
                                  source code. Without an entry file, it is a
                                  library, for 'axol add --path'
    build --lib                   Make a library, even with an entry file,
                                  which stays out
    build --out <folder>          Put the file in <folder>, not next to
                                  axol.toml. The same as out = \"<folder>\"
                                  there, and wins over it
    check                         Check every file of the project without
                                  running anything: syntax, unknown names,
                                  assignments to constants and imports. It
                                  also warns about members a module does not
                                  have, and imports and local names that
                                  nothing uses. It can't see what only shows
                                  up when the program runs: types and
                                  argument counts
    check <file.fire>             Check a single file
    test                          Run the project's tests: the functions in
                                  tests/ whose name starts with test_. A test
                                  fails if an error leaves it
    test <name>                   Run the tests with <name> in
                                  file::function, such as
                                  tests/geometry.fire::test_square
    test --exact <file>::<function>
                                  Run only that test, or all the ones of
                                  <file>, without the ::<function>
    install                       Install the libraries of [dependencies] in
                                  .axol/, at the commits of axol.lock, and
                                  remove the ones no longer used
    add --git <url> [--version <tag> | --branch <name> | --commit <commit>]
                                  Add a library from a git repository, such
                                  as github:owner/repo (by default, its
                                  highest vX.Y.Z tag), and install it
    add --path <folder>           Add a library from a folder
    add --path <file.axol>        Add a library made by 'axol build'
    add ... --as <name>           Choose the name it is imported with
    remove <name>                 Remove a library from the project
    update [name]                 Move the libraries that follow a branch to
                                  its newest commit (only <name> and what it
                                  uses, if given), and tell about new versions
    libs                          Show the libraries as a tree
    lsp                           Start the language server, which editors
                                  use to show errors and documentation and
                                  to complete names as you type (LSP on
                                  stdin and stdout)
    version                       Show Axol version
    help                          Show this help
"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> AxolCLI {
        let mut os_args = vec!["axol".to_string()];
        os_args.extend(args.iter().map(|arg| arg.to_string()));

        AxolCLI::new(os_args)
    }

    fn run(file: Option<&str>, args: &[&str]) -> AxolCLI {
        AxolCLI::Run {
            file: file.map(String::from),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    #[test]
    fn parses_run() {
        assert_eq!(parse(&["run"]), run(None, &[]));
        assert_eq!(parse(&["run", "a.fire"]), run(Some("a.fire"), &[]));
        assert_eq!(parse(&["run", "--"]), run(None, &[]));
        assert_eq!(parse(&["run", "--", "x", "--y"]), run(None, &["x", "--y"]));
    }

    #[test]
    fn parses_check() {
        assert_eq!(parse(&["check"]), AxolCLI::Check { file: None });
        assert_eq!(
            parse(&["check", "a.fire"]),
            AxolCLI::Check {
                file: Some("a.fire".into())
            }
        );
        assert_eq!(parse(&["check", "a.fire", "b.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["check", "--all"]), AxolCLI::Help);
    }

    #[test]
    fn parses_build() {
        let request = |lib, out: Option<&str>| {
            AxolCLI::Build(Ok(AxolBuildRequest {
                lib,
                out: out.map(String::from),
            }))
        };

        assert_eq!(parse(&["build"]), request(false, None));
        assert_eq!(parse(&["build", "--lib"]), request(true, None));
        assert_eq!(parse(&["build", "--out", "x"]), request(false, Some("x")));

        for args in [["--lib", "--out", "x"], ["--out", "x", "--lib"]] {
            let args = [&["build"][..], &args].concat();
            assert_eq!(parse(&args), request(true, Some("x")));
        }

        for (args, expected) in [
            (&["build", "x"][..], "unexpected argument 'x'"),
            (&["build", "--out"], "missing the folder of '--out'"),
            (&["build", "--lib", "--lib"], "'--lib' is set twice"),
            (
                &["build", "--out", "a", "--out", "b"],
                "'--out' is set twice",
            ),
        ] {
            let AxolCLI::Build(Err(error)) = parse(args) else {
                panic!("expected an error: {args:?}");
            };

            assert!(error.contains(expected), "{args:?}: {error}");
        }
    }

    #[test]
    fn sizes() {
        for (bytes, expected) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1536, "1.5 KB"),
            (3 << 20, "3.0 MB"),
        ] {
            assert_eq!(shown_size(bytes), expected);
        }
    }

    #[test]
    fn parses_lsp() {
        assert_eq!(parse(&["lsp"]), AxolCLI::Lsp);
        assert_eq!(parse(&["lsp", "--stdio"]), AxolCLI::Lsp);
        assert_eq!(parse(&["lsp", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["lsp", "--stdio", "x"]), AxolCLI::Help);
    }

    #[test]
    fn parses_test() {
        assert_eq!(
            parse(&["test"]),
            AxolCLI::Test {
                filter: AxolTestFilter::All
            }
        );
        assert_eq!(
            parse(&["test", "square"]),
            AxolCLI::Test {
                filter: AxolTestFilter::With("square".into()),
            }
        );
        assert_eq!(
            parse(&["test", "--exact", "tests/a.fire::test_a"]),
            AxolCLI::Test {
                filter: AxolTestFilter::Exact("tests/a.fire::test_a".to_string())
            }
        );
        assert_eq!(parse(&["test", "--exact"]), AxolCLI::Help);
        assert_eq!(parse(&["test", "--exact", "a", "b"]), AxolCLI::Help);
        assert_eq!(parse(&["test", "a", "--exact"]), AxolCLI::Help);
        assert_eq!(parse(&["test", "a", "b"]), AxolCLI::Help);
        assert_eq!(parse(&["test", "--all"]), AxolCLI::Help);
    }

    #[test]
    fn arguments_after_the_file_go_to_the_program() {
        assert_eq!(
            parse(&["run", "a.fire", "x", "-s", "y"]),
            run(Some("a.fire"), &["x", "-s", "y"])
        );
        assert_eq!(
            parse(&["run", "a.fire", "b.fire"]),
            run(Some("a.fire"), &["b.fire"])
        );
    }

    #[test]
    fn parses_new() {
        assert_eq!(
            parse(&["new", "hello"]),
            AxolCLI::New {
                lib: false,
                name: Some("hello".into())
            }
        );
        assert_eq!(
            parse(&["new", "--lib", "hello"]),
            AxolCLI::New {
                lib: true,
                name: Some("hello".into())
            }
        );
        assert_eq!(
            parse(&["new"]),
            AxolCLI::New {
                lib: false,
                name: None
            }
        );
        assert_eq!(
            parse(&["new", "--lib"]),
            AxolCLI::New {
                lib: true,
                name: None
            }
        );
        assert_eq!(parse(&["new", "--lib", "a", "b"]), AxolCLI::Help);
        assert_eq!(parse(&["new", "--lib", "--lib"]), AxolCLI::Help);
        assert_eq!(parse(&["new", "a", "b"]), AxolCLI::Help);
        assert_eq!(parse(&["new", "--x"]), AxolCLI::Help);
    }

    #[test]
    fn parses_library_commands() {
        assert_eq!(parse(&["install"]), AxolCLI::Install);
        assert_eq!(parse(&["install", "x"]), AxolCLI::Help);
        assert_eq!(
            parse(&["remove", "x"]),
            AxolCLI::Remove { name: "x".into() }
        );
        assert_eq!(parse(&["update"]), AxolCLI::Update { name: None });
        assert_eq!(
            parse(&["update", "x"]),
            AxolCLI::Update {
                name: Some("x".into())
            }
        );
        assert_eq!(parse(&["update", "x", "y"]), AxolCLI::Help);
        assert_eq!(parse(&["update", "--all"]), AxolCLI::Help);
        assert_eq!(parse(&["libs"]), AxolCLI::Libs);
        assert_eq!(parse(&["libs", "x"]), AxolCLI::Help);
        assert_eq!(parse(&["remove"]), AxolCLI::Help);
        assert_eq!(parse(&["remove", "x", "y"]), AxolCLI::Help);

        let AxolCLI::Add(Ok(request)) = parse(&[
            "add",
            "--as",
            "x",
            "--git",
            "github:a/b",
            "--branch",
            "main",
        ]) else {
            panic!("expected a request");
        };

        assert_eq!(request.name.as_deref(), Some("x"));
        assert_eq!(request.source.git.as_deref(), Some("github:a/b"));
        assert_eq!(request.source.branch.as_deref(), Some("main"));

        for (args, expected) in [
            (&["add"][..], "missing '--git' or '--path'"),
            (&["add", "--as", "x"], "missing '--git' or '--path'"),
            (&["add", "--git"], "missing the value of '--git'"),
            (&["add", "x"], "unexpected argument 'x'"),
            (
                &["add", "--path", "a", "--path", "b"],
                "'--path' is set twice",
            ),
        ] {
            let AxolCLI::Add(Err(error)) = parse(args) else {
                panic!("expected an error: {args:?}");
            };

            assert!(error.contains(expected), "{args:?}: {error}");
        }
    }

    #[test]
    fn unknown_input_shows_help() {
        assert_eq!(parse(&[]), AxolCLI::Help);
        assert_eq!(parse(&["nope"]), AxolCLI::Help);
        assert_eq!(parse(&["run", "--script", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["run", "-s", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["-v"]), AxolCLI::Version);
    }

    #[test]
    fn a_file_must_end_in_fire() {
        let error = find_target("run", Some("prog")).unwrap_err();
        assert!(error.contains("is not a .fire file"), "{error}");
    }
}
