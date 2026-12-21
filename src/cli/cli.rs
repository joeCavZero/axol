use crate::execute::*;

#[derive(Debug, PartialEq, Eq)]
pub enum AxolCLI {
    Run {
        entry: Option<String>,
        mode: AxolRunMode,
        /// Everything after the file, passed to the program as `os:args()`.
        args: Vec<String>,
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

            Some("version") | Some("-v") | Some("--version") => AxolCLI::Version,

            Some("help") | Some("-h") | Some("--help") => AxolCLI::Help,

            Some(_) | None => AxolCLI::Help,
        }
    }

    /// Runs the command and returns the process exit code: `0` on success,
    /// `1` on error.
    pub fn run(&self) -> i32 {
        match self {
            Self::Run { entry, mode, args } => {
                let entry = match entry {
                    Some(entry) => entry,

                    None => {
                        eprintln!(
                            "axol run: missing file to run (usage: axol run [--script] <file.fire> [args...])"
                        );
                        return 1;
                    }
                };

                let options = AxolRunOptions { args: args.clone() };

                match execute_file(entry, *mode, &options) {
                    Ok(()) => 0,

                    Err(e) => {
                        eprintln!("{e}");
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

/// Parses the arguments after `run`: optional flags (`--script` / `-s`),
/// the file, then the program's arguments. Everything after the file goes
/// to the program, flags included (`axol run a.fire -s x` passes `-s`,
/// `x`). An unknown flag before the file falls back to the help.
fn parse_run(args: impl Iterator<Item = String>) -> AxolCLI {
    let mut entry = None;
    let mut mode = AxolRunMode::Program;
    let mut program_args = Vec::new();

    for arg in args {
        if entry.is_some() {
            program_args.push(arg);
            continue;
        }

        match arg.as_str() {
            "--script" | "-s" => mode = AxolRunMode::Script,

            _ if arg.starts_with('-') => return AxolCLI::Help,

            _ => entry = Some(arg),
        }
    }

    AxolCLI::Run {
        entry,
        mode,
        args: program_args,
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
    run <file> [args...]          Run a source file in program mode (calls main)
    run --script <file> [args...] Run a source file in script mode (alias: -s)

    Arguments after the file go to the program (os:args()), even when they
    look like flags.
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

    #[test]
    fn parses_run_modes() {
        assert_eq!(
            parse(&["run", "a.fire"]),
            AxolCLI::Run {
                entry: Some("a.fire".into()),
                mode: AxolRunMode::Program,
                args: vec![]
            }
        );
        assert_eq!(
            parse(&["run", "--script", "a.fire"]),
            AxolCLI::Run {
                entry: Some("a.fire".into()),
                mode: AxolRunMode::Script,
                args: vec![]
            }
        );
        assert_eq!(
            parse(&["run", "-s", "a.fire"]),
            AxolCLI::Run {
                entry: Some("a.fire".into()),
                mode: AxolRunMode::Script,
                args: vec![]
            }
        );
        assert_eq!(
            parse(&["run"]),
            AxolCLI::Run {
                entry: None,
                mode: AxolRunMode::Program,
                args: vec![]
            }
        );
    }

    #[test]
    fn arguments_after_the_file_go_to_the_program() {
        assert_eq!(
            parse(&["run", "a.fire", "x", "-s", "y"]),
            AxolCLI::Run {
                entry: Some("a.fire".into()),
                mode: AxolRunMode::Program,
                args: vec!["x".into(), "-s".into(), "y".into()]
            }
        );
        assert_eq!(
            parse(&["run", "--script", "a.fire", "b.fire"]),
            AxolCLI::Run {
                entry: Some("a.fire".into()),
                mode: AxolRunMode::Script,
                args: vec!["b.fire".into()]
            }
        );
    }

    #[test]
    fn unknown_input_shows_help() {
        assert_eq!(parse(&[]), AxolCLI::Help);
        assert_eq!(parse(&["nope"]), AxolCLI::Help);
        assert_eq!(parse(&["run", "--nope", "a.fire"]), AxolCLI::Help);
        assert_eq!(parse(&["-v"]), AxolCLI::Version);
    }
}
