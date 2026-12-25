//! The call around the cursor: which function it is of, and which argument is
//! being written.

use std::sync::Arc;

use fire::lexer::FireToken;

use super::features::{AxolSignature, documentation, function_signature};
use super::index::AxolIndex;
use super::position::{AxolLspPosition, offset_at};
use super::resolve::{AxolMeaning, AxolWorkspace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolArguments {
    /// The name as it is in the call.
    pub name: String,
    pub signature: AxolSignature,

    /// Markdown.
    pub docs: Option<String>,

    /// The parameter of the argument at the cursor. If there are more
    /// arguments than parameters, it is none of them.
    pub active: usize,
}

/// The call around `position`, the innermost one.
pub fn arguments(
    documents: &[(String, Arc<String>)],
    uri: &str,
    position: AxolLspPosition,
) -> Option<AxolArguments> {
    let workspace = AxolWorkspace::new(documents, uri)?;
    let file = &workspace.file;
    let index = &file.index;
    let offset = offset_at(&file.text, position)?;

    let before = file.places().partition_point(|place| place.end <= offset);
    let (open, count) = open_call(index, before)?;
    let callee = workspace.callee(file, open)?;

    let signature = function_signature(&callee.file, callee.function, callee.has_self)?;

    let active = match signature.params.len().checked_sub(1) {
        Some(last) if signature.variadic => count.min(last),
        _ => count,
    };

    let mut docs = documentation(&[AxolMeaning::Symbol(callee.file, callee.function)]);

    if docs.is_none()
        && let Some((file, symbol)) = callee.constructed
    {
        docs = documentation(&[AxolMeaning::Symbol(file, symbol)]);
    }

    Some(AxolArguments {
        name: index.name(open - 1).unwrap_or("func").to_string(),
        signature,
        docs,
        active,
    })
}

/// The `(` of the call that the token `end` would be in, and how many commas
/// there are from it up to there.
fn open_call(index: &AxolIndex, end: usize) -> Option<(usize, usize)> {
    let mut at = end;
    let mut commas = 0;

    while let Some(before) = at.checked_sub(1) {
        at = before;

        match index.token(at)? {
            // Another call, or a value, that ended.
            FireToken::RightParenthesis | FireToken::RightBracket | FireToken::RightCurlyBrace => {
                at = index.pair(at).unwrap_or(at)
            }

            FireToken::Comma => commas += 1,

            FireToken::LeftParenthesis => {
                let last = at.checked_sub(1)?;

                // The parameters of a declaration.
                if index.declared_at(last).is_some()
                    || matches!(index.token(last), Some(FireToken::Func | FireToken::Oper))
                {
                    return None;
                }

                if index.ends_operand(last) && !index.is_infix(last) {
                    return Some((at, commas));
                }

                commas = 0;
            }

            // The commas were of a vector, or of a map.
            FireToken::LeftBracket => commas = 0,

            FireToken::LeftCurlyBrace => {
                if index.is_function_body(at) {
                    return None;
                }

                commas = 0;
            }

            // It is a statement: a call that is open before it was never
            // closed.
            FireToken::Semicolon
            | FireToken::Var
            | FireToken::Const
            | FireToken::Return
            | FireToken::If
            | FireToken::Match
            | FireToken::For
            | FireToken::While
            | FireToken::Loop
            | FireToken::Break
            | FireToken::Continue => return None,

            _ => {}
        }
    }

    None
}
