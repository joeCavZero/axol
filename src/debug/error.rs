//! Renders Fire errors like rustc does:
//!
//! ```text
//! error: attribute not found: 'missing'
//!  --> src/broken.fire:5:13
//!   |
//! 5 |     return p.missing;
//!   |             ^
//!   |
//!   = stack trace:
//!       in fail at src/broken.fire:5:13
//!       in main at src/main.fire:2:22
//! ```
//!
//! A call that appears several times (recursion) is shown once, with the
//! count: `in f at src/main.fire:1:20 (50 times)`. Fire only gives the 50
//! innermost calls.
//!
//! Compile errors come from Fire's diagnostics (message, detail, position);
//! runtime errors are unwrapped down to their cause. Paths are relative to
//! the project root, or to the current folder for a single file. The stack
//! trace is shown only when there is more than one call.
//!
//! A `.axol` has no source code: the line is not shown, only where it is. In a
//! project that uses a library that is one, that goes only for its files.

use std::{
    cell::RefCell,
    collections::HashMap,
    io::IsTerminal,
    path::{Path, PathBuf},
    rc::Rc,
};

use colored::Colorize;
use fire::prelude::*;

use crate::debug::source::{FireFunctionSpan, FireSourceFile};

/// The files behind Fire's source ids, and the folder their paths are shown
/// relative to.
#[derive(Clone, Default)]
pub struct FireErrorSources {
    paths: Rc<RefCell<HashMap<usize, PathBuf>>>,
    files: Rc<RefCell<HashMap<usize, Option<Rc<FireSourceFile>>>>>,
    base: Rc<RefCell<Option<PathBuf>>>,

    /// All the files are in a `.axol`: their paths must not be read from disk. In
    /// a project this is false, and the ones of a library that is a `.axol` are
    /// known by `insert_functions`.
    bundled: bool,
}

impl FireErrorSources {
    pub fn new() -> Self {
        Self::default()
    }

    /// The sources of a `.axol`, which has no text to show.
    pub fn bundled() -> Self {
        Self {
            bundled: true,
            ..Self::default()
        }
    }

    /// The functions of a source whose text is not known.
    pub fn insert_functions(&self, id: usize, functions: Vec<FireFunctionSpan>) {
        let file = FireSourceFile::without_text(functions);

        self.files.borrow_mut().insert(id, Some(Rc::new(file)));
    }

    /// Shows paths relative to `base` (the project root, or the current
    /// folder) when they are inside it.
    pub fn set_base(&self, base: &Path) {
        *self.base.borrow_mut() = Some(base.to_path_buf());
    }

    pub fn insert_path(&self, id: usize, path: &Path) {
        self.paths.borrow_mut().insert(id, path.to_path_buf());
        self.files.borrow_mut().remove(&id);
    }

    pub fn get_or_insert_path(&self, path: &Path) -> usize {
        {
            let paths = self.paths.borrow();

            if let Some((id, _)) = paths.iter().find(|(_, known)| known.as_path() == path) {
                return *id;
            }
        }

        let id = {
            let paths = self.paths.borrow();
            paths.keys().max().map(|id| id + 1).unwrap_or(0)
        };

        self.insert_path(id, path);

        id
    }

    /// The path of a source as shown to the user.
    pub fn display_path(&self, id: usize) -> String {
        let path = match self.paths.borrow().get(&id) {
            Some(path) => path.clone(),
            None => return format!("<source #{id}>"),
        };

        let relative = match self.base.borrow().as_ref() {
            Some(base) => match path.strip_prefix(base) {
                Ok(relative) => relative.to_path_buf(),
                Err(_) => path.clone(),
            },
            None => path.clone(),
        };

        crate::project::shown_path(&relative)
    }

    /// The source of `id`, read once.
    fn file(&self, id: usize) -> Option<Rc<FireSourceFile>> {
        if let Some(file) = self.files.borrow().get(&id) {
            return file.clone();
        }

        if self.bundled {
            return None;
        }

        let file = match self.paths.borrow().get(&id) {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => Some(Rc::new(FireSourceFile::new(&text))),
                Err(_) => None,
            },
            None => None,
        };

        self.files.borrow_mut().insert(id, file.clone());

        file
    }
}

/// Whether errors written to stderr should be colored: never with
/// `NO_COLOR`, always with `CLICOLOR_FORCE`, else only on a terminal.
pub fn stderr_wants_color() -> bool {
    wants_color(std::io::stderr().is_terminal())
}

/// `stderr_wants_color`, for what `axol test` writes to stdout.
pub fn stdout_wants_color() -> bool {
    wants_color(std::io::stdout().is_terminal())
}

fn wants_color(is_terminal: bool) -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());

    if set("NO_COLOR") {
        return false;
    }

    if std::env::var_os("CLICOLOR_FORCE").is_some_and(|value| value != "0") {
        return true;
    }

    is_terminal
}

/// An error that is not a Fire error (a missing file, a bad manifest...),
/// with the same `error:` header.
pub fn format_message(message: &str) -> String {
    header(message)
}

/// Something the user should know that did not stop the command.
pub fn format_warning(message: &str) -> String {
    format!("{} {message}", "warning:".yellow().bold())
}

/// A warning about the code at `position`, rendered as an error is.
pub fn format_warning_at(
    message: &str,
    position: FirePosition,
    sources: &FireErrorSources,
) -> String {
    let report = Report::new(message.to_string(), None, Some(position), &[]);

    render_as(format_warning(message), &report, sources)
}

/// Renders a Fire error: each independent error in turn, separated by a
/// blank line, then `N errors` when there are several.
pub fn format_fire_error_with_env(
    error: FireError,
    sources: &FireErrorSources,
    env: &FireEnv,
) -> String {
    format_fire_errors_with_env(&[error], sources, env)
}

/// `format_fire_error_with_env` for the errors of several files, counted
/// together.
pub fn format_fire_errors_with_env(
    errors: &[FireError],
    sources: &FireErrorSources,
    env: &FireEnv,
) -> String {
    let mut blocks: Vec<String> = reports(errors, env)
        .iter()
        .map(|report| render(report, sources))
        .collect();

    if blocks.len() > 1 {
        blocks.push(format!("{} errors", blocks.len()).bold().to_string());
    }

    blocks.join("\n\n")
}

/// An error as plain data, for whoever shows it in another way.
#[derive(Debug, Clone)]
pub struct AxolProblem {
    pub message: String,
    pub detail: Option<String>,
    pub position: Option<FirePosition>,
}

/// The errors `format_fire_errors_with_env` renders, in the same order.
pub fn problems(errors: &[FireError], env: &FireEnv) -> Vec<AxolProblem> {
    reports(errors, env)
        .into_iter()
        .map(|report| AxolProblem {
            message: report.message,
            detail: report.detail,
            position: report.position,
        })
        .collect()
}

/// The independent errors in `errors`, each one once.
fn reports(errors: &[FireError], env: &FireEnv) -> Vec<Report> {
    let mut found = Vec::new();

    for error in errors {
        collect(error, &mut Vec::new(), env, &mut found);
    }

    let mut unique: Vec<Report> = Vec::new();

    for report in found {
        if !unique.iter().any(|seen| seen.same_as(&report)) {
            unique.push(report);
        }
    }

    unique
}

/// A position around an error.
#[derive(Clone)]
struct Around {
    position: FirePosition,

    /// The call in progress there, as opposed to the instruction that failed.
    /// A native function that fails gives both, for a single call.
    is_call: bool,
}

/// A line of the stack trace.
struct Frame {
    position: FirePosition,
    times: usize,
}

/// One error to show.
struct Report {
    message: String,
    /// Shown next to the `^`.
    detail: Option<String>,
    position: Option<FirePosition>,
    /// Where each active call was, innermost first; the first is `position`.
    /// Each position appears once.
    frames: Vec<Frame>,
    /// A compile error in an imported module: `frames` are the imports that
    /// loaded it, not calls.
    compile: bool,
}

impl Report {
    fn new(
        message: String,
        detail: Option<String>,
        position: Option<FirePosition>,
        chain: &[Around],
    ) -> Self {
        let mut frames: Vec<Frame> = Vec::new();

        let own = position.iter().map(|position| Around {
            position: position.clone(),
            is_call: false,
        });

        let mut inner: Option<Around> = None;

        for around in own.chain(chain.iter().rev().cloned()) {
            let position = &around.position;

            // Native frames without a call position come as line 0.
            if position.line == 0 {
                continue;
            }

            // The same call again, not one more.
            let repeated = inner
                .as_ref()
                .is_some_and(|inner| !inner.is_call && inner.position.equals(position));

            if !repeated {
                match frames
                    .iter_mut()
                    .find(|frame| frame.position.equals(position))
                {
                    Some(frame) => frame.times += 1,

                    None => frames.push(Frame {
                        position: position.clone(),
                        times: 1,
                    }),
                }
            }

            inner = Some(around);
        }

        let position = match position {
            Some(position) => Some(position),
            None => frames.first().map(|frame| frame.position.clone()),
        };

        let detail = detail.filter(|detail| *detail != message && !detail.is_empty());

        Self {
            message,
            detail,
            position,
            frames,
            compile: false,
        }
    }

    fn same_as(&self, other: &Self) -> bool {
        let same_position = match (&self.position, &other.position) {
            (Some(left), Some(right)) => left.equals(right),
            (None, None) => true,
            _ => false,
        };

        self.message == other.message && self.detail == other.detail && same_position
    }
}

/// Walks `error` down to its causes. `chain` holds the positions of the
/// calls around the current error, outermost first.
fn collect(error: &FireError, chain: &mut Vec<Around>, env: &FireEnv, out: &mut Vec<Report>) {
    match error {
        FireError::Diagnostic(diagnostic) => out.push(diagnostic_report(diagnostic, chain)),

        FireError::Diagnostics(diagnostics) => {
            for diagnostic in diagnostics {
                out.push(diagnostic_report(diagnostic, chain));
            }
        }

        FireError::PositionedError { error, position } => {
            chain.push(Around {
                position: position.clone(),
                // Fire wraps the error of an instruction in its calls.
                is_call: matches!(**error, FireError::PositionedError { .. }),
            });
            collect(error, chain, env, out);
            chain.pop();
        }

        FireError::PositionedMessage { message, position } => {
            out.push(Report::new(
                message.clone(),
                None,
                Some(position.clone()),
                chain,
            ));
        }

        // The first error is the cause; the runtime adds context after it
        // while unwinding ("native function call failed", the instruction),
        // which would only repeat it.
        FireError::Stack(errors) => {
            let depth = chain.len();

            for error in errors {
                match error {
                    FireError::Position(position) => chain.push(Around {
                        position: position.clone(),
                        is_call: false,
                    }),

                    _ => {
                        let before = out.len();
                        collect(error, chain, env, out);

                        if out.len() > before {
                            break;
                        }
                    }
                }
            }

            chain.truncate(depth);
        }

        FireError::Position(position) => {
            out.push(Report::new(
                "error".to_string(),
                None,
                Some(position.clone()),
                chain,
            ));
        }

        other => out.push(Report::new(
            error_message(other, env),
            error_detail(other),
            None,
            chain,
        )),
    }
}

fn diagnostic_report(diagnostic: &FireDiagnostic, chain: &[Around]) -> Report {
    let mut report = Report::new(
        diagnostic.message.clone(),
        diagnostic.detail.clone(),
        diagnostic.position.clone(),
        chain,
    );

    // The diagnostic's own position is not a call.
    if diagnostic.position.is_some() && !report.frames.is_empty() {
        report.frames.remove(0);
    }

    report.compile = true;
    report
}

fn header(message: &str) -> String {
    format!("{}{}", "error".red().bold(), format!(": {message}").bold())
}

fn render(report: &Report, sources: &FireErrorSources) -> String {
    render_as(header(&report.message), report, sources)
}

/// `render`, with another first line.
fn render_as(first: String, report: &Report, sources: &FireErrorSources) -> String {
    let mut lines = vec![first];

    let position = match &report.position {
        Some(position) => position,

        None => {
            if let Some(detail) = &report.detail {
                lines.push(format!("  {} {detail}", "=".blue().bold()));
            }

            return lines.join("\n");
        }
    };

    let file = sources.file(position.id);
    let code = file.as_ref().and_then(|file| file.line(position.line));

    let width = position.line.to_string().len();
    let gutter = " ".repeat(width);
    let bar = "|".blue().bold();

    lines.push(format!(
        "{gutter}{} {}",
        "-->".blue().bold(),
        location(position, sources)
    ));

    match (code, &file) {
        (Some(code), Some(file)) => {
            let column = match position.column {
                Some(column) => column,
                None => file.first_column(position.line),
            };

            // Keeps tabs before the column, so the `^` lines up.
            let padding: String = code
                .chars()
                .take(column.saturating_sub(1))
                .map(|ch| if ch == '\t' { '\t' } else { ' ' })
                .collect();

            let marker = match &report.detail {
                Some(detail) => format!("^ {detail}"),
                None => "^".to_string(),
            };

            lines.push(format!("{gutter} {bar}"));
            lines.push(format!(
                "{} {bar} {}",
                position.line.to_string().blue().bold(),
                code.trim_end()
            ));
            lines.push(format!("{gutter} {bar} {padding}{}", marker.red().bold()));
        }

        _ => {
            if let Some(detail) = &report.detail {
                lines.push(format!("{gutter} {} {detail}", "=".blue().bold()));
            }
        }
    }

    if report.compile {
        if !report.frames.is_empty() {
            lines.push(format!("{gutter} {bar}"));
        }

        for frame in &report.frames {
            lines.push(format!(
                "{gutter} {} imported from {}",
                "= note:".blue().bold(),
                location(&frame.position, sources)
            ));
        }
    } else if report.frames.iter().map(|frame| frame.times).sum::<usize>() > 1 {
        lines.push(format!("{gutter} {bar}"));
        lines.push(format!("{gutter} {} stack trace:", "=".blue().bold()));

        for Frame { position, times } in &report.frames {
            let function = match sources.file(position.id) {
                Some(file) => {
                    let column = match position.column {
                        Some(column) => column,
                        None => file.first_column(position.line),
                    };

                    file.function_at(position.line, column)
                        .unwrap_or("<top level>")
                        .to_string()
                }

                None => "<top level>".to_string(),
            };

            let count = match times {
                1 => String::new(),
                _ => format!(" ({times} times)"),
            };

            lines.push(format!(
                "{gutter}     in {function} at {}{count}",
                location(position, sources)
            ));
        }
    }

    lines.join("\n")
}

/// `path:line:column`, or `path:line` without a column.
fn location(position: &FirePosition, sources: &FireErrorSources) -> String {
    let path = sources.display_path(position.id);

    match position.column {
        Some(column) => format!("{path}:{}:{column}", position.line),
        None => format!("{path}:{}", position.line),
    }
}

/// What is shown next to the `^`: the values involved, when the error has
/// them.
fn error_detail(error: &FireError) -> Option<String> {
    match error {
        FireError::TypeMismatch { expected, found } => {
            Some(format!("expected {expected}, found {found}"))
        }

        FireError::InvalidConversion { from, to } => Some(format!("from {from:?} to {to:?}")),

        FireError::InvalidUnaryOperation { operator, operand } => {
            Some(format!("'{operator}' on {operand}"))
        }

        FireError::InvalidBinaryOperationCell {
            operator,
            left,
            right,
        } => Some(format!("{left:?} {operator} {right:?}")),

        FireError::InvalidBinaryOperationValue {
            operator,
            left,
            right,
        } => Some(format!("{left:?} {operator} {right:?}")),

        FireError::IndexOutOfBounds { index, len } => Some(format!("index {index}, length {len}")),

        FireError::WrongArgumentCount { expected, found }
        | FireError::TooManyArguments { expected, found } => {
            Some(format!("expected {expected}, found {found}"))
        }

        FireError::ProgramCounterOutOfBounds { pc, len } => {
            Some(format!("program counter {pc}, {len} instructions"))
        }

        FireError::ExpectedToken { expected, found } => {
            Some(format!("expected {expected}, found {found}"))
        }

        FireError::Raised(error) => error_detail(error),

        _ => None,
    }
}

fn error_message(error: &FireError, env: &FireEnv) -> String {
    match error {
        FireError::Diagnostic(diagnostic) => diagnostic.text(),
        FireError::Diagnostics(diagnostics) => diagnostics
            .iter()
            .map(FireDiagnostic::text)
            .collect::<Vec<_>>()
            .join("; "),
        FireError::Stack(errors) => match errors.first() {
            Some(error) => error_message(error, env),
            None => "unknown error".to_string(),
        },
        FireError::Position(_) => "error".to_string(),
        FireError::PositionedMessage { message, .. } => message.clone(),
        FireError::PositionedError { error, .. } => error_message(error, env),
        FireError::InternalError(message) => format!("internal error: {message}"),
        FireError::NotImplemented(message) => format!("not implemented: {message}"),
        FireError::InvalidState(message) => format!("invalid state: {message}"),
        FireError::NameNotFound(name) => format!("name not found: {}", name_of(*name, env)),
        FireError::NameAlreadyDefined(name) => {
            format!("name already defined: {}", name_of(*name, env))
        }
        FireError::LocalNotFound(index) => format!("local not found: #{index}"),
        FireError::GlobalNotFound(name) => format!("global not found: {}", name_of(*name, env)),
        FireError::AttributeNotFound(name) => {
            format!("attribute not found: {}", name_of(*name, env))
        }
        FireError::AttributeAlreadyDefined(name) => {
            format!("attribute already defined: {}", name_of(*name, env))
        }
        FireError::HeapValueNotFound(ptr) => format!("heap value not found: #{}", ptr.0),
        FireError::InvalidReference(ptr) => format!("invalid reference: #{}", ptr.0),
        FireError::ExpectedReference => "expected a reference".to_string(),
        FireError::DanglingReference(ptr) => format!("dangling reference: #{}", ptr.0),
        FireError::CannotAssignImmutable => "cannot assign to immutable value".to_string(),
        FireError::CannotMutateImmutable => {
            "cannot assign to a const field or member (every member of an imported module is const)"
                .to_string()
        }
        FireError::CannotReadUninitialized => "cannot read uninitialized value".to_string(),
        FireError::CannotAssignUninitialized => "cannot assign uninitialized value".to_string(),
        FireError::ExpectedInitialized => "expected initialized value".to_string(),
        FireError::ExpectedMutable => "expected mutable value".to_string(),
        FireError::ExpectedImmutable => "expected immutable value".to_string(),
        FireError::TypeMismatch { .. } => "type mismatch".to_string(),
        FireError::InvalidConversion { .. } => "invalid conversion".to_string(),
        FireError::CannotInferType => "cannot infer type".to_string(),
        FireError::ExpectedType => "expected a type".to_string(),
        FireError::ExpectedValue => "expected a value".to_string(),
        FireError::ExpectedFunction => "expected a function".to_string(),
        FireError::ExpectedThread => "expected a thread".to_string(),
        FireError::ExpectedObject => "expected an object".to_string(),
        FireError::ExpectedVector => "expected a vector".to_string(),
        FireError::ExpectedModule => "expected a module".to_string(),
        FireError::ExpectedOperation => "expected an operation".to_string(),
        FireError::ExpectedNumber => "expected a number".to_string(),
        FireError::InvalidUnaryOperation { .. } => "invalid unary operation".to_string(),
        FireError::InvalidBinaryOperationCell { .. }
        | FireError::InvalidBinaryOperationValue { .. } => "invalid binary operation".to_string(),
        // These messages are already full sentences ("division by zero:
        // ...", "arithmetic overflow: ...", the global's name, "cannot
        // modify a frozen vector", "strings are immutable: ...").
        FireError::DivisionByZero(message)
        | FireError::FrozenValue(message)
        | FireError::NumericOverflow(message)
        | FireError::UsedBeforeInitialized(message) => message.clone(),
        FireError::NoImplicitConversion(message) => format!("no implicit conversion: {message}"),
        FireError::UnsupportedOperation(message) => format!("unsupported operation: {message}"),
        FireError::ArithmeticOverflow => "arithmetic overflow".to_string(),
        FireError::ArithmeticUnderflow => "arithmetic underflow".to_string(),
        FireError::NegativeUnsignedResult => {
            "unsigned operation produced a negative result".to_string()
        }
        FireError::IndexOutOfBounds { .. } => "index out of bounds".to_string(),
        FireError::InvalidIndexTypeValue(value) => format!("invalid index type: {value:?}"),
        FireError::CannotIndexValue(value) => format!("cannot index value: {value}"),
        FireError::CannotSetIndex(value) => format!("cannot set index on value: {value}"),
        FireError::KeyNotFound(key) => format!("key not found: {key}"),
        FireError::InvalidMapKey(message) => format!("invalid map key: {message}"),
        FireError::DuplicateMapKey(key) => format!("duplicate map key: {key}"),
        FireError::InvalidIteration(message) => format!("invalid iteration: {message}"),
        FireError::UnknownField(message) => format!("unknown field: {message}"),
        FireError::WrongArgumentCount { .. } => "wrong argument count".to_string(),
        FireError::TooManyArguments { .. } => "too many arguments".to_string(),
        // Native functions (the std) fail with their own message here.
        FireError::CannotCallValue(message) => message.clone(),
        FireError::ReturnOutsideFunction => "return outside function".to_string(),
        FireError::MissingReturnValue => "missing return value".to_string(),
        FireError::StackUnderflow => "stack underflow".to_string(),
        FireError::StackOverflow => {
            "stack overflow: too many calls are waiting to return".to_string()
        }
        FireError::EmptyStack => "empty stack".to_string(),
        FireError::FrameNotFound => "frame not found".to_string(),
        FireError::EmptyFrameStack => "empty frame stack".to_string(),
        FireError::InvalidFrame => "invalid frame".to_string(),
        FireError::ProgramCounterOutOfBounds { .. } => "program counter out of bounds".to_string(),
        FireError::InstructionExpectedConstant => "instruction expected a constant".to_string(),
        FireError::InvalidInstruction(instruction) => {
            format!("invalid instruction: {instruction:?}")
        }
        FireError::ThreadNotFound(ptr) => format!("thread not found: #{}", ptr.0),
        FireError::CurrentThreadNotFound => "current thread not found".to_string(),
        FireError::SyntaxError(message) => format!("syntax error: {message}"),
        FireError::UnexpectedToken(token) => format!("unexpected token: {token:?}"),
        FireError::ExpectedToken { .. } => "expected another token".to_string(),
        FireError::InvalidAssignmentTarget => "invalid assignment target".to_string(),
        FireError::InvalidLValue => "invalid left-hand value".to_string(),
        FireError::BreakOutsideLoop => "break outside loop".to_string(),
        FireError::ContinueOutsideLoop => "continue outside loop".to_string(),
        FireError::RaiseOutsideTry => "raise outside try".to_string(),
        FireError::Raised(error) => format!("raised {}", error_message(error, env)),
        FireError::UserError(values) if values.is_empty() => "user error".to_string(),
        FireError::UserError(values) => {
            values.iter().map(thrown_text).collect::<Vec<_>>().join(" ")
        }
    }
}

/// A value given to `throw`, as `io:print` writes it.
fn thrown_text(value: &FireValue) -> String {
    match value {
        FireValue::Box(FireBox::String(text)) => text.clone(),
        FireValue::Cell(FireCell::Int(v)) => v.to_string(),
        FireValue::Cell(FireCell::Uint(v)) => v.to_string(),
        FireValue::Cell(FireCell::Byte(v)) => v.to_string(),
        FireValue::Cell(FireCell::Float32(v)) => v.to_string(),
        FireValue::Cell(FireCell::Float64(v)) => v.to_string(),
        // `throw` takes nothing else.
        other => format!("{other:?}"),
    }
}

fn name_of(name: FireNamePoolPtr, env: &FireEnv) -> String {
    match env.get_pooled_name(name) {
        Some(name) => format!("'{name}'"),
        None => format!("#{}", name.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source file on disk, registered as id 0 with paths relative to its
    /// folder.
    fn sources(name: &str, text: &str) -> FireErrorSources {
        let dir = std::env::temp_dir().join(format!("axol-error-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.fire"), text).unwrap();

        let sources = FireErrorSources::new();
        sources.insert_path(0, &dir.join("a.fire"));
        sources.set_base(&dir);
        sources
    }

    fn render_plain(error: FireError, sources: &FireErrorSources) -> String {
        colored::control::set_override(false);
        format_fire_error_with_env(error, sources, &FireEnv::new())
    }

    fn at(line: usize, column: usize) -> FirePosition {
        FirePosition::new(0, line, Some(column))
    }

    fn diagnostic(
        message: &str,
        detail: Option<&str>,
        line: usize,
        column: usize,
    ) -> FireDiagnostic {
        FireDiagnostic::new(
            FireDiagnosticKind::Syntax,
            message,
            detail.map(String::from),
            Some(at(line, column)),
        )
    }

    #[test]
    fn one_diagnostic() {
        let sources = sources("one", "func main() {\n    var x = 1\n}\n");
        let error = FireError::Diagnostic(diagnostic(
            "missing ';' after variable declaration",
            Some("expected ';', found '}'"),
            2,
            13,
        ));

        assert_eq!(
            render_plain(error, &sources),
            "error: missing ';' after variable declaration\n --> a.fire:2:13\n  |\n2 |     var x = 1\n  |             ^ expected ';', found '}'"
        );
    }

    #[test]
    fn several_diagnostics_end_with_a_count() {
        let sources = sources("several", "a = 1;\nb = 2;\n");
        let first = diagnostic("cannot assign to 'a'", None, 1, 1);
        let second = diagnostic("cannot assign to 'b'", None, 2, 1);
        let error = FireError::Diagnostics(vec![first.clone(), second, first]);

        assert_eq!(
            render_plain(error, &sources),
            "error: cannot assign to 'a'\n --> a.fire:1:1\n  |\n1 | a = 1;\n  | ^\n\n\
             error: cannot assign to 'b'\n --> a.fire:2:1\n  |\n2 | b = 2;\n  | ^\n\n\
             2 errors"
        );
    }

    #[test]
    fn runtime_errors_keep_only_their_cause() {
        let sources = sources("runtime", "func main() {\n    f(1 / 0);\n}\n");
        let error = FireError::new_positioned_error(
            FireError::DivisionByZero("division by zero: 1 / 0".to_string())
                .push(FireError::CannotCallValue(
                    "native function call failed".to_string(),
                ))
                .push(FireError::ExpectedFunction),
            at(2, 7),
        );

        let output = render_plain(error, &sources);

        assert_eq!(
            output,
            "error: division by zero: 1 / 0\n --> a.fire:2:7\n  |\n2 |     f(1 / 0);\n  |       ^"
        );
        assert!(!output.contains("multiple errors") && !output.contains("1."));
    }

    #[test]
    fn nested_calls_show_a_short_stack_trace() {
        let text = "func inner() {\n    return [1][3];\n}\n\nfunc main() {\n    run(inner);\n}\n";
        let sources = sources("trace", text);

        let inner = FireError::new_positioned_error(
            FireError::IndexOutOfBounds { index: 3, len: 1 },
            at(2, 12),
        );
        let error = FireError::new_positioned_error(
            inner.push(FireError::CannotCallValue(
                "native function call failed".to_string(),
            )),
            at(6, 5),
        );

        assert_eq!(
            render_plain(error, &sources),
            "error: index out of bounds\n --> a.fire:2:12\n  |\n2 |     return [1][3];\n  |            ^ index 3, length 1\n  |\n  = stack trace:\n      in inner at a.fire:2:12\n      in main at a.fire:6:5"
        );
    }

    #[test]
    fn tabs_and_unknown_columns() {
        let sources = sources("tabs", "func main() {\n\tboom();\n}\n");
        let error = FireError::new_positioned_error(
            FireError::CannotCallValue("boom failed".to_string()),
            FirePosition::new(0, 2, None),
        );

        assert_eq!(
            render_plain(error, &sources),
            "error: boom failed\n --> a.fire:2\n  |\n2 | \tboom();\n  | \t^"
        );
    }
}
