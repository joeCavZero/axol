use std::env;
use std::path::PathBuf;

use crate::debug::error::{format_message, stderr_wants_color};
use crate::execute::*;
use crate::project::{create_library, create_project, find_project, is_dependency_name};

#[derive(Debug, PartialEq, Eq)]
pub enum AxolCLI {
    /// `axol run [-- args...]` runs the project around the current folder;
    /// `axol run <file.fire> [args...]` runs a single file.
    Run {
        file: Option<String>,
        /// Passed to the program as `os:args()`.
        args: Vec<String>,
    },
    /// `axol new <name>` creates a project; `axol new --lib <name>`, a
    /// library.
    New {
        lib: bool,
        name: Option<String>,
    },
    Version,
    Help,
}

impl AxolCLI {
    pub fn new(os_args: Vec<String>) -> Self {
        let mut args = os_args.into_iter();

        args.next();

        match args.next().as_deref() {
            Some("run") => parse_run(args),

            Some("new") => parse_new(args),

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
                let options = AxolRunOptions { args: args.clone() };

                let target = match run_target(file.as_deref()) {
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

/// What `axol run` runs: the given `.fire` file, or the project found from
/// the current folder upwards.
fn run_target(file: Option<&str>) -> Result<AxolTarget, String> {
    match file {
        Some(file) if file.ends_with(".fire") => Ok(AxolTarget::File(PathBuf::from(file))),

        Some(file) => Err(format!(
            "'{file}' is not a .fire file: to run a project, use 'axol run' inside it"
        )),

        None => {
            let cwd = match env::current_dir() {
                Ok(cwd) => cwd,
                Err(e) => return Err(format!("cannot read the current folder: {e}")),
            };

            match find_project(&cwd) {
                Ok(project) => Ok(AxolTarget::Project(project)),
                Err(e) => Err(e),
            }
        }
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
    fn unknown_input_shows_help() {
        assert_eq!(parse(&[]), AxolCLI::Help);
        assert_eq!(parse(&["nope"]), AxolCLI::Help);
        assert_eq!(parse(&["run", "--script", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["run", "-s", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["-v"]), AxolCLI::Version);
    }

    #[test]
    fn a_file_must_end_in_fire() {
        let error = run_target(Some("prog")).unwrap_err();
        assert!(error.contains("is not a .fire file"), "{error}");
    }
}
