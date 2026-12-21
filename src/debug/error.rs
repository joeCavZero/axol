use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc};

use colored::Colorize;
use fire::prelude::*;

#[derive(Clone, Default)]
pub struct FireErrorSources {
    sources: Rc<RefCell<HashMap<usize, String>>>,
}

impl FireErrorSources {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_path(&self, id: usize, path: &Path) {
        self.sources
            .borrow_mut()
            .insert(id, path.to_string_lossy().into_owned());
    }

    pub fn get_or_insert_path(&self, path: &Path) -> usize {
        let path = path.to_string_lossy().into_owned();

        {
            let sources = self.sources.borrow();

            if let Some((id, _)) = sources.iter().find(|(_, source)| **source == path) {
                return *id;
            }
        }

        let mut sources = self.sources.borrow_mut();
        let id = sources.keys().max().map(|id| id + 1).unwrap_or(0);

        sources.insert(id, path);

        id
    }

    fn get(&self, id: usize) -> Option<String> {
        self.sources.borrow().get(&id).cloned()
    }
}

#[derive(Clone, Copy, Default)]
struct FireErrorFormatContext<'a> {
    sources: Option<&'a FireErrorSources>,
    env: Option<&'a FireEnv>,
}

pub fn format_fire_error(error: FireError) -> String {
    format_fire_error_impl(error, FireErrorFormatContext::default())
}

pub fn format_fire_error_with_sources(error: FireError, sources: &FireErrorSources) -> String {
    format_fire_error_impl(
        error,
        FireErrorFormatContext {
            sources: Some(sources),
            env: None,
        },
    )
}

pub fn format_fire_error_with_env(
    error: FireError,
    sources: &FireErrorSources,
    env: &FireEnv,
) -> String {
    format_fire_error_impl(
        error,
        FireErrorFormatContext {
            sources: Some(sources),
            env: Some(env),
        },
    )
}

fn format_fire_error_impl(error: FireError, ctx: FireErrorFormatContext<'_>) -> String {
    let mut output = String::new();

    output.push_str(&format!(
        "{} {}\n",
        "[error]".red().bold(),
        error_title(&error, ctx).bold()
    ));

    render_error(&error, &mut output, 0, ctx);

    output.trim_end().to_string()
}

fn render_error(
    error: &FireError,
    output: &mut String,
    indent: usize,
    ctx: FireErrorFormatContext<'_>,
) {
    match error {
        FireError::Stack(errors) => {
            push_line(output, indent, "trace:");

            for (index, error) in errors.iter().enumerate() {
                push_line(
                    output,
                    indent + 1,
                    &format!("{}. {}", index + 1, error_title(error, ctx)),
                );
                render_error_details(error, output, indent + 2, ctx);
            }
        }

        FireError::PositionedError { error, position } => {
            push_line(
                output,
                indent,
                &format!("at {}", format_position(position, ctx)),
            );
            render_error(error, output, indent, ctx);
        }

        FireError::Raised(error) => {
            push_line(output, indent, "raised error:");
            render_error(error, output, indent + 1, ctx);
        }

        _ => render_error_details(error, output, indent, ctx),
    }
}

fn render_error_details(
    error: &FireError,
    output: &mut String,
    indent: usize,
    ctx: FireErrorFormatContext<'_>,
) {
    match error {
        FireError::Stack(_) | FireError::PositionedError { .. } | FireError::Raised(_) => {
            render_error(error, output, indent, ctx);
        }

        FireError::Position(position) => {
            push_line(
                output,
                indent,
                &format!("at {}", format_position(position, ctx)),
            );
        }

        FireError::PositionedMessage { message, position } => {
            push_line(output, indent, message);
            push_line(
                output,
                indent,
                &format!("at {}", format_position(position, ctx)),
            );
        }

        FireError::TypeMismatch { expected, found } => {
            push_line(output, indent, &format!("expected: {expected}"));
            push_line(output, indent, &format!("found: {found}"));
        }

        FireError::InvalidConversion { from, to } => {
            push_line(output, indent, &format!("from: {}", compact_debug(from)));
            push_line(output, indent, &format!("to: {}", compact_debug(to)));
        }

        FireError::InvalidUnaryOperation { operator, operand } => {
            push_line(output, indent, &format!("operator: {operator}"));
            push_line(output, indent, &format!("operand: {operand}"));
        }

        FireError::InvalidBinaryOperationCell {
            operator,
            left,
            right,
        } => {
            push_line(output, indent, &format!("operator: {operator}"));
            push_line(output, indent, &format!("left: {}", compact_debug(left)));
            push_line(output, indent, &format!("right: {}", compact_debug(right)));
        }

        FireError::InvalidBinaryOperationValue {
            operator,
            left,
            right,
        } => {
            push_line(output, indent, &format!("operator: {operator}"));
            push_line(output, indent, &format!("left: {}", compact_debug(left)));
            push_line(output, indent, &format!("right: {}", compact_debug(right)));
        }

        FireError::IndexOutOfBounds { index, len } => {
            push_line(output, indent, &format!("index: {index}"));
            push_line(output, indent, &format!("length: {len}"));
        }

        FireError::WrongArgumentCount { expected, found }
        | FireError::TooManyArguments { expected, found } => {
            push_line(output, indent, &format!("expected: {expected}"));
            push_line(output, indent, &format!("found: {found}"));
        }

        FireError::ProgramCounterOutOfBounds { pc, len } => {
            push_line(output, indent, &format!("program counter: {pc}"));
            push_line(output, indent, &format!("instruction count: {len}"));
        }

        FireError::ExpectedToken { expected, found } => {
            push_line(output, indent, &format!("expected: {expected}"));
            push_line(output, indent, &format!("found: {found}"));
        }

        FireError::UserError(values) => {
            if values.is_empty() {
                push_line(output, indent, "user error without values");
            } else {
                push_line(output, indent, "values:");
                for value in values {
                    push_line(output, indent + 1, &compact_debug(value));
                }
            }
        }

        _ => {
            push_line(output, indent, &error_message(error, ctx));
        }
    }
}

fn error_title(error: &FireError, ctx: FireErrorFormatContext<'_>) -> String {
    match error {
        FireError::Stack(_) => "multiple errors".to_string(),
        FireError::Position(_) => "source position".to_string(),
        FireError::PositionedMessage { message, .. } => message.clone(),
        FireError::PositionedError { error, .. } => error_title(error, ctx),
        FireError::Raised(error) => format!("raised {}", error_title(error, ctx)),
        _ => error_message(error, ctx),
    }
}

fn error_message(error: &FireError, ctx: FireErrorFormatContext<'_>) -> String {
    match error {
        FireError::Stack(errors) => format!("{} errors were reported", errors.len()),
        FireError::Position(position) => format!("position {}", format_position(position, ctx)),
        FireError::PositionedMessage { message, .. } => message.clone(),
        FireError::PositionedError { error, .. } => error_message(error, ctx),
        FireError::InternalError(message) => format!("internal error: {message}"),
        FireError::NotImplemented(message) => format!("not implemented: {message}"),
        FireError::InvalidState(message) => format!("invalid state: {message}"),
        FireError::NameNotFound(name) => format!("name not found: {}", format_name(*name, ctx)),
        FireError::NameAlreadyDefined(name) => {
            format!("name already defined: {}", format_name(*name, ctx))
        }
        FireError::LocalNotFound(index) => format!("local not found: #{index}"),
        FireError::GlobalNotFound(name) => format!("global not found: {}", format_name(*name, ctx)),
        FireError::AttributeNotFound(name) => {
            format!("attribute not found: {}", format_name(*name, ctx))
        }
        FireError::AttributeAlreadyDefined(name) => {
            format!("attribute already defined: {}", format_name(*name, ctx))
        }
        FireError::HeapValueNotFound(ptr) => format!("heap value not found: {}", format_ptr(*ptr)),
        FireError::InvalidReference(ptr) => format!("invalid reference: {}", format_ptr(*ptr)),
        FireError::ExpectedReference => "expected a reference".to_string(),
        FireError::DanglingReference(ptr) => format!("dangling reference: {}", format_ptr(*ptr)),
        FireError::CannotAssignImmutable => "cannot assign to immutable value".to_string(),
        FireError::CannotMutateImmutable => "cannot mutate immutable value".to_string(),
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
        // These two messages already start with "division by zero" /
        // "arithmetic overflow".
        FireError::DivisionByZero(message) => message.clone(),
        FireError::NoImplicitConversion(message) => format!("no implicit conversion: {message}"),
        FireError::UnsupportedOperation(message) => format!("unsupported operation: {message}"),
        FireError::NumericOverflow(message) => message.clone(),
        // Already a full sentence naming the global.
        FireError::UsedBeforeInitialized(message) => message.clone(),
        FireError::ArithmeticOverflow => "arithmetic overflow".to_string(),
        FireError::ArithmeticUnderflow => "arithmetic underflow".to_string(),
        FireError::NegativeUnsignedResult => {
            "unsigned operation produced a negative result".to_string()
        }
        FireError::IndexOutOfBounds { .. } => "index out of bounds".to_string(),
        FireError::InvalidIndexTypeValue(value) => {
            format!("invalid index type: {}", compact_debug(value))
        }
        FireError::CannotIndexValue(value) => format!("cannot index value: {value}"),
        FireError::CannotSetIndex(value) => format!("cannot set index on value: {value}"),
        FireError::KeyNotFound(key) => format!("key not found: {key}"),
        FireError::InvalidMapKey(message) => format!("invalid map key: {message}"),
        FireError::DuplicateMapKey(key) => format!("duplicate map key: {key}"),
        FireError::InvalidIteration(message) => format!("invalid iteration: {message}"),
        FireError::UnknownField(message) => format!("unknown field: {message}"),
        FireError::WrongArgumentCount { .. } => "wrong argument count".to_string(),
        FireError::TooManyArguments { .. } => "too many arguments".to_string(),
        FireError::CannotCallValue(value) => format!("cannot call value: {value}"),
        FireError::ReturnOutsideFunction => "return outside function".to_string(),
        FireError::MissingReturnValue => "missing return value".to_string(),
        FireError::StackUnderflow => "stack underflow".to_string(),
        FireError::StackOverflow => "stack overflow".to_string(),
        FireError::EmptyStack => "empty stack".to_string(),
        FireError::FrameNotFound => "frame not found".to_string(),
        FireError::EmptyFrameStack => "empty frame stack".to_string(),
        FireError::InvalidFrame => "invalid frame".to_string(),
        FireError::ProgramCounterOutOfBounds { .. } => "program counter out of bounds".to_string(),
        FireError::InstructionExpectedConstant => "instruction expected a constant".to_string(),
        FireError::InvalidInstruction(instruction) => {
            format!(
                "invalid instruction: {}",
                format_instruction(instruction, ctx)
            )
        }
        FireError::ThreadNotFound(ptr) => format!("thread not found: {}", format_ptr(*ptr)),
        FireError::CurrentThreadNotFound => "current thread not found".to_string(),
        FireError::SyntaxError(message) => format!("syntax error: {message}"),
        FireError::UnexpectedToken(token) => format!("unexpected token: {}", compact_debug(token)),
        FireError::ExpectedToken { .. } => "expected another token".to_string(),
        FireError::InvalidAssignmentTarget => "invalid assignment target".to_string(),
        FireError::InvalidLValue => "invalid left-hand value".to_string(),
        FireError::BreakOutsideLoop => "break outside loop".to_string(),
        FireError::ContinueOutsideLoop => "continue outside loop".to_string(),
        FireError::RaiseOutsideTry => "raise outside try".to_string(),
        FireError::Raised(error) => format!("raised {}", error_message(error, ctx)),
        FireError::UserError(values) => format!("user error with {} value(s)", values.len()),
    }
}

fn format_position(position: &FirePosition, ctx: FireErrorFormatContext<'_>) -> String {
    let source = ctx
        .sources
        .and_then(|sources| sources.get(position.id))
        .unwrap_or_else(|| format!("source #{}", position.id));

    match position.column {
        Some(column) => format!("{source}, line {}, column {}", position.line, column),
        None => format!("{source}, line {}", position.line),
    }
}

fn format_ptr(ptr: FireHeapPtr) -> String {
    format!("#{}", ptr.0)
}

fn format_name(name: FireNamePoolPtr, ctx: FireErrorFormatContext<'_>) -> String {
    match ctx.env.and_then(|env| env.get_pooled_name(name)) {
        Some(name) => format!("'{name}'"),
        None => format!("#{}", name.0),
    }
}

fn format_instruction(instruction: &FireInstruction, ctx: FireErrorFormatContext<'_>) -> String {
    match instruction {
        FireInstruction::PushString(name) => {
            format!("PushString({})", format_name(*name, ctx))
        }
        FireInstruction::GetAttribute(name) => {
            format!("GetAttribute({})", format_name(*name, ctx))
        }
        FireInstruction::SetAttribute(name) => {
            format!("SetAttribute({})", format_name(*name, ctx))
        }
        FireInstruction::GetMember(name) => {
            format!("GetMember({})", format_name(*name, ctx))
        }
        FireInstruction::SetMember(name) => {
            format!("SetMember({})", format_name(*name, ctx))
        }
        FireInstruction::InitField(name) => {
            format!("InitField({})", format_name(*name, ctx))
        }
        _ => compact_debug(instruction),
    }
}

fn compact_debug(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}")
}

fn push_line(output: &mut String, indent: usize, line: &str) {
    output.push_str(&"  ".repeat(indent));
    output.push_str(line);
    output.push('\n');
}
