//! The diagnostics of one open file: which rules apply where it is, and the
//! check itself, which must never take the server down.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use fire::lexer::{FireToken, lex_source};
use fire::parser::parse_program;
use fire::prelude::*;

use super::library_files::{self, is_library_file};
use super::position::{AxolLspRange, range_of};
use super::resolve::AxolWorkspace;
use super::std_files::is_std_file;
use super::uri::file_path;
use super::warnings::{AxolWarningKind, AxolWarnings};
use crate::check::check_source;
use crate::debug::error::{AxolProblem, problems};
use crate::execute::{AxolEnvironment, AxolRunOptions, prepare};
use crate::libraries::AXOL_DIR;
use crate::project::{AxolPackage, AxolPackages, search_project};
use crate::standard::import::AxolImporter;

/// How many `{`, `[` and `(` may be open at once. Besides the stack, the time
/// the compiler takes grows much faster than the depth.
const MAX_OPEN: usize = 1000;

const TOO_DEEP: &str = "code is nested too deeply to check in the editor";

const KB: usize = 1024;
const MB: usize = 1024 * KB;

/// The stack a check gets for each token of the file. The compiler is
/// recursive, but the tree of a program is never deeper than its number of
/// tokens. This is twice what the hungriest construction was seen to use.
const STACK_PER_TOKEN: usize = if cfg!(debug_assertions) {
    128 * KB
} else {
    16 * KB
};

/// Only addresses are reserved: memory is used if the code is really deep.
pub const MIN_STACK: usize = 8 * MB;
const MAX_STACK: usize = 1024 * MB;

/// The deepest tree that surely fits in `MAX_STACK`. A file gets here without
/// brackets only with an expression of many thousands of terms.
const MAX_DEPTH: usize = MAX_STACK / (STACK_PER_TOKEN / 2);

/// How many `else` may follow each other: the memory the compiler takes grows
/// with the square of it, and 5000 already take more than 1 GB.
const MAX_ELSE: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolLspDiagnostic {
    pub range: AxolLspRange,
    pub severity: AxolSeverity,
    pub message: String,
    pub issue: AxolIssue,
}

/// What a problem is, for those that something can be done about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolIssue {
    /// Nothing is declared with this name.
    UnknownName {
        name: String,

        /// Whether it is what is assigned to.
        is_target: bool,
    },

    /// After what the error points at.
    MissingSemicolon,

    /// With the first token of what it is about.
    Warning(AxolWarningKind, usize),
    Other,
}

impl AxolIssue {
    /// The one of an error of the compiler, which only has a text.
    fn of(message: &str) -> Self {
        let name = |start: &str| message.strip_prefix(start)?.strip_suffix('\'');

        if let Some(name) = name("unknown value '") {
            return Self::UnknownName {
                name: name.to_string(),
                is_target: false,
            };
        }

        if let Some(name) = name("unknown assignment target '") {
            return Self::UnknownName {
                name: name.to_string(),
                is_target: true,
            };
        }

        if message.starts_with("missing ';'") {
            return Self::MissingSemicolon;
        }

        Self::Other
    }
}

/// Writes a line to stderr: stdout belongs to the protocol. A closed stderr
/// is not a problem, unlike with `eprintln!`.
pub fn log(message: &str) {
    let _ = writeln!(io::stderr(), "axol lsp: {message}");
}

/// The diagnostics of `uri`, one of the open `documents`: the errors, and then the
/// warnings. Nothing of the program runs.
pub fn analyze(documents: &[(String, Arc<String>)], uri: &str) -> Vec<AxolLspDiagnostic> {
    let Some((_, text)) = documents.iter().find(|(open, _)| open == uri) else {
        return Vec::new();
    };

    let mut found = errors(uri, text);

    // With a syntax error, what is not used may only be missing.
    let is_sound = is_checked(uri) && (found.is_empty() || parses(text));

    if is_sound {
        let documents = documents.to_vec();
        let uri = uri.to_string();

        let warnings = isolated(MIN_STACK, move || {
            AxolWorkspace::new(&documents, &uri)
                .map(|workspace| warnings(&workspace))
                .unwrap_or_default()
        });

        found.extend(warnings.unwrap_or_default());
    }

    found
}

fn warnings(workspace: &AxolWorkspace) -> Vec<AxolLspDiagnostic> {
    let file = &workspace.file;
    let places = file.places();

    AxolWarnings::new(workspace)
        .of(file)
        .into_iter()
        .map(|warning| {
            let (start, end) = warning.tokens;

            AxolLspDiagnostic {
                range: AxolLspRange {
                    start: places[start].range.start,
                    end: places[end.max(start + 1) - 1].range.end,
                },
                severity: AxolSeverity::Warning,
                message: warning.message,
                issue: AxolIssue::Warning(warning.kind, start),
            }
        })
        .collect()
}

/// Whether the file is one that has diagnostics, and the rules for it are known.
fn is_checked(uri: &str) -> bool {
    matches!(find_place(uri), Place::Checked(_))
}

/// Whether `text` has no lexical or syntax errors, and is not too deep to know.
pub fn parses(text: &Arc<String>) -> bool {
    let scanned = text.clone();

    let Some(Scan::Tokens(tokens)) = isolated(MIN_STACK, move || scan(&scanned)) else {
        return false;
    };

    let source = text.to_string();

    isolated(stack_for(tokens), move || {
        lex_source(source, 0).and_then(parse_program).is_ok()
    })
    .unwrap_or(false)
}

/// The stack that the compiler needs for a file with so many tokens.
fn stack_for(tokens: usize) -> usize {
    tokens
        .saturating_mul(STACK_PER_TOKEN)
        .clamp(MIN_STACK, MAX_STACK)
}

/// The errors of the file `uri` if its text were `text`, as `axol check` finds them.
pub fn errors(uri: &str, text: &Arc<String>) -> Vec<AxolLspDiagnostic> {
    let file = match find_place(uri) {
        Place::NotFire | Place::Downloaded(_) | Place::Std(_) | Place::Library(_) => {
            return Vec::new();
        }
        Place::BadProject(problem) => return vec![error(text, problem, None)],
        Place::Checked(file) => file,
    };

    let scanned = text.clone();

    let tokens = match isolated(MIN_STACK, move || scan(&scanned)) {
        Some(Scan::Tokens(tokens)) => tokens,

        Some(Scan::TooDeep(position)) => {
            return vec![AxolLspDiagnostic {
                range: range_of(text, Some(&position)),
                severity: AxolSeverity::Warning,
                message: TOO_DEEP.to_string(),
                issue: AxolIssue::Other,
            }];
        }

        None => return Vec::new(),
    };

    let source = text.clone();

    let problems = match isolated(stack_for(tokens), move || find_problems(file, &source)) {
        Some(problems) => problems,
        None => return Vec::new(),
    };

    problems
        .into_iter()
        .map(|problem| {
            let issue = AxolIssue::of(&problem.message);

            let message = match problem.detail {
                Some(detail) => format!("{}\n{detail}", problem.message),
                None => problem.message,
            };

            AxolLspDiagnostic {
                issue,
                ..error(text, message, problem.position.as_ref())
            }
        })
        .collect()
}

fn error(text: &str, message: String, position: Option<&FirePosition>) -> AxolLspDiagnostic {
    AxolLspDiagnostic {
        range: range_of(text, position),
        severity: AxolSeverity::Error,
        message,
        issue: AxolIssue::Other,
    }
}

/// Runs `work` in a thread with `stack` bytes. If it panics or can't start,
/// says so on stderr and gives `None`.
pub fn isolated<T: Send + 'static>(
    stack: usize,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let thread = thread::Builder::new()
        .name("worker".to_string())
        .stack_size(stack)
        .spawn(work);

    match thread {
        Ok(thread) => match thread.join() {
            Ok(value) => Some(value),

            // The panic itself was already written there.
            Err(_) => {
                log("this failed; the server goes on");
                None
            }
        },

        Err(e) => {
            log(&format!("failed to start a thread: {e}"));
            None
        }
    }
}

enum Scan {
    /// How many tokens there are; 0 if the text has a lexical error, since
    /// the compiler stops there too.
    Tokens(usize),

    /// Where the depth passes the limit.
    TooDeep(FirePosition),
}

/// What was read since a bracket was opened.
#[derive(Default)]
struct Level {
    /// How deep the tree of the current statement or item may be, without
    /// what is inside other brackets.
    depth: usize,

    /// How many `else` its chain has so far. Each one is inside the last.
    elses: usize,
}

/// Reads the tokens, which is not recursive, and finds where the tree they
/// make may be too deep for the compiler.
fn scan(text: &str) -> Scan {
    let tokens = match lex_source(text.to_string(), 0) {
        Ok(tokens) => tokens,
        Err(_) => return Scan::Tokens(0),
    };

    let mut current = Level::default();
    let mut around: Vec<Level> = Vec::new();

    // The sum of the depths in `around`.
    let mut depth_around = 0;
    let mut after_block = false;

    for token in &tokens {
        if after_block && starts_statement(&token.value) {
            current = Level::default();
        }

        after_block = matches!(token.value, FireToken::RightCurlyBrace);

        match token.value {
            FireToken::LeftCurlyBrace | FireToken::LeftBracket | FireToken::LeftParenthesis => {
                current.depth += 1;
                depth_around += current.depth;
                around.push(std::mem::take(&mut current));
            }

            // One that closes nothing is an error, where the parser stops.
            FireToken::RightCurlyBrace | FireToken::RightBracket | FireToken::RightParenthesis => {
                if let Some(level) = around.pop() {
                    depth_around -= level.depth;
                    current = level;
                }
            }

            FireToken::Comma | FireToken::Semicolon => current = Level::default(),

            // The `if` or expression before it is not around what follows.
            FireToken::Else => {
                current.elses += 1;
                current.depth = 2 * current.elses;
            }

            _ => current.depth += 1,
        }

        if around.len() > MAX_OPEN
            || current.elses > MAX_ELSE
            || depth_around + current.depth > MAX_DEPTH
        {
            return Scan::TooDeep(token.position.clone());
        }
    }

    Scan::Tokens(tokens.len())
}

/// Whether `token`, right after a `}`, can only start another statement.
fn starts_statement(token: &FireToken) -> bool {
    matches!(
        token,
        FireToken::Identifier(_)
            | FireToken::Var
            | FireToken::Const
            | FireToken::Func
            | FireToken::Oper
            | FireToken::Type
            | FireToken::Mod
            | FireToken::Return
            | FireToken::If
            | FireToken::Match
            | FireToken::For
            | FireToken::While
            | FireToken::Loop
            | FireToken::Break
            | FireToken::Continue
    )
}

/// The errors of `file` with the text `source`. A new `FireEnv` each time: it
/// keeps the globals of all it loads, and would only grow.
fn find_problems(file: CheckedFile, source: &str) -> Vec<AxolProblem> {
    let environment = prepare(FireEnv::new(), file.package, &AxolRunOptions::default());

    let AxolEnvironment {
        mut fire,
        imports,
        package,
    } = match environment {
        Ok(environment) => environment,

        Err(e) => {
            log(&e);
            return Vec::new();
        }
    };

    let importer = AxolImporter {
        file: file.path,
        package,
    };

    let errors = check_source(
        &mut fire,
        &imports,
        &importer,
        file.is_entry,
        source.to_string(),
    );

    problems(&errors, &fire)
}

/// What to do with an open file.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    NotFire,

    /// Code of a library that was downloaded: its canonical path.
    Downloaded(PathBuf),

    /// One of the files that describe the std: its canonical path. They have no
    /// code in their functions.
    Std(PathBuf),

    /// One of the files that describe a library in a `.axol`: its canonical path.
    Library(PathBuf),

    /// Its project's `axol.toml` is invalid, so its rules are unknown.
    BadProject(String),

    Checked(CheckedFile),
}

#[derive(Debug, PartialEq, Eq)]
struct CheckedFile {
    /// Canonical, as the paths of the project are.
    path: PathBuf,

    /// `None` for a file on its own, which only imports the std.
    package: Option<AxolPackage>,

    /// Whether it must declare `func main`. A file on its own does not have
    /// to: it would be born with an error.
    is_entry: bool,
}

/// Where the imports of an open file are resolved.
#[derive(Debug)]
pub struct AxolHome {
    /// Canonical.
    pub path: PathBuf,

    /// `None` for a file on its own, which only imports the std.
    pub package: Option<AxolPackage>,
    pub packages: AxolPackages,

    /// Why there is no `package`, if its `axol.toml` is invalid.
    pub problem: Option<String>,
}

/// The home of the file `uri`: unlike `analyze`, also of a downloaded one.
/// `None` if it is not Fire code.
pub fn find_home(uri: &str) -> Option<AxolHome> {
    let mut problem = None;

    let (path, package) = match find_place(uri) {
        Place::NotFire => return None,

        // Its diagnostics say what is wrong. What the file has is still there.
        Place::BadProject(found) => {
            problem = Some(found);

            let path = file_path(uri).map_or_else(|| PathBuf::from(uri), |path| canonical(&path));

            (path, None)
        }

        Place::Std(path) => (path, None),

        Place::Library(path) => {
            return Some(match library_files::origin(&path) {
                Some((path, package, packages)) => AxolHome {
                    path,
                    package: Some((*package).clone()),
                    packages,
                    problem,
                },

                None => AxolHome {
                    path,
                    package: None,
                    packages: AxolPackages::default(),
                    problem,
                },
            });
        }

        Place::Checked(file) => (file.path, file.package),

        Place::Downloaded(path) => {
            let package = search_project(path.parent().unwrap_or(&path)).and_then(|project| {
                project
                    .map(|project| AxolPackage::new(&project))
                    .transpose()
            });

            // The libraries that it uses are next to it, in the project that
            // downloaded them all.
            let main = path
                .ancestors()
                .find(|folder| folder.file_name().is_some_and(|name| name == AXOL_DIR))
                .and_then(Path::parent);

            return Some(AxolHome {
                packages: main.map(AxolPackages::installed_in).unwrap_or_default(),
                package: package.unwrap_or_default(),
                path,
                problem,
            });
        }
    };

    Some(AxolHome {
        packages: package.as_ref().map(AxolPackages::new).unwrap_or_default(),
        package,
        path,
        problem,
    })
}

fn find_place(uri: &str) -> Place {
    let alone = |path: PathBuf| {
        Place::Checked(CheckedFile {
            path,
            package: None,
            is_entry: false,
        })
    };

    let Some(opened) = file_path(uri) else {
        return alone(PathBuf::from(uri));
    };

    // Editors may send every file they open, `axol.toml` included.
    if opened
        .extension()
        .is_some_and(|extension| extension != "fire")
    {
        return Place::NotFire;
    }

    let path = canonical(&opened);

    if is_downloaded(&opened) || is_downloaded(&path) {
        return Place::Downloaded(path);
    }

    if is_std_file(&path) {
        return Place::Std(path);
    }

    if is_library_file(&path) {
        return Place::Library(path);
    }

    let found = search_project(path.parent().unwrap_or(&path)).and_then(|project| match project {
        Some(project) => AxolPackage::new(&project).map(|package| Some((project, package))),
        None => Ok(None),
    });

    let (project, package) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return alone(path),
        Err(problem) => return Place::BadProject(problem),
    };

    // As `axol run` calls it: the name is not resolved if it is a link.
    let entry = project
        .entry_file()
        .file_name()
        .map(|name| package.root.join(name));

    if let Some(entry) = entry
        && (path == package.entry || canonical_folder(&opened) == entry)
    {
        return Place::Checked(CheckedFile {
            path: entry,
            package: Some(package),
            is_entry: true,
        });
    }

    if !is_checked_with_project(&opened, &path, &package) {
        return alone(path);
    }

    Place::Checked(CheckedFile {
        path,
        package: Some(package),
        is_entry: false,
    })
}

/// Whether the file is where `axol check` looks: the folder where imports
/// start, or `tests/`. A link in there may lead to another folder of the
/// project, so the way the file was opened counts too.
fn is_checked_with_project(opened: &Path, path: &Path, package: &AxolPackage) -> bool {
    let folders = [&package.root, &package.tests];

    folders.iter().any(|folder| path.starts_with(folder))
        || opened
            .ancestors()
            .skip(1)
            .filter_map(|folder| crate::project::canonicalize(folder).ok())
            .any(|folder| folders.contains(&&folder))
}

pub fn is_downloaded(path: &Path) -> bool {
    path.components().any(|part| part.as_os_str() == AXOL_DIR)
}

/// The canonical path of a file that may not be on disk yet.
pub fn canonical(path: &Path) -> PathBuf {
    crate::project::canonicalize(path).unwrap_or_else(|_| canonical_folder(path))
}

/// `path` with its folder canonical, but not its own name. The folder may not
/// exist either: then, the closest one that does.
pub fn canonical_folder(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => canonical(folder).join(name),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The column where `text` is too deep.
    fn too_deep(text: &str) -> Option<usize> {
        match scan(text) {
            Scan::TooDeep(position) => position.column,
            Scan::Tokens(_) => None,
        }
    }

    #[test]
    fn open_brackets() {
        for open in ["{", "[", "("] {
            assert_eq!(too_deep(&open.repeat(MAX_OPEN)), None);
            assert_eq!(too_deep(&open.repeat(MAX_OPEN + 5)), Some(MAX_OPEN + 1));
        }

        assert_eq!(too_deep(&"{[(".repeat(400)), Some(MAX_OPEN + 1));
        assert_eq!(too_deep(&"{}[]()".repeat(MAX_OPEN)), None);
        // Not brackets.
        assert_eq!(too_deep(&format!("\"{}\"", "(".repeat(5000))), None);
        assert_eq!(too_deep(&format!("//{}", "(".repeat(5000))), None);
        assert_eq!(too_deep(&"}".repeat(5000)), None);
    }

    #[test]
    fn long_chains() {
        assert_eq!(too_deep(&"!".repeat(MAX_DEPTH)), None);
        assert_eq!(too_deep(&"!".repeat(MAX_DEPTH + 5)), Some(MAX_DEPTH + 1));
        assert!(too_deep(&"1+".repeat(MAX_DEPTH)).is_some());
        assert!(too_deep(&"f()".repeat(MAX_DEPTH)).is_some());
        // Split between two levels.
        let half = "!".repeat(MAX_DEPTH / 2 + 1);
        assert!(too_deep(&format!("{half}({half}")).is_some());

        assert_eq!(too_deep(&"else if a == 1 { b; } ".repeat(MAX_ELSE)), None);
        assert!(too_deep(&"else if a {} ".repeat(MAX_ELSE + 1)).is_some());
    }

    #[test]
    fn long_files_are_not_deep() {
        for text in [
            "a = 1;",
            "f(x, 1),",
            "func f(a, b) { if a { b; } else { c; } return a; }\n",
            "if a {} ",
            "if a {} else {} ",
            "type T { x: int, func g(self) {} }\n",
        ] {
            // Enough tokens to pass the limit, if they were added up.
            assert_eq!(too_deep(&text.repeat(MAX_DEPTH / 3)), None, "{text}");
        }
    }
}
