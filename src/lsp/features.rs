//! What the editor asks about an open file: what a name is, where it was
//! declared, and what the file has.

use std::rc::Rc;

use fire::lexer::FireToken;

use super::index::{AxolScope, AxolSymbol, AxolSymbolKind, AxolTokens};
use super::infer::{returned_type, type_text, variable_type};
use super::position::{AxolLspPosition, AxolLspRange, AxolTokenPlace, is_inside};
use super::resolve::{AxolFile, AxolMeaning, AxolWorkspace};
use super::std_files::BUILTINS;

/// The longest value shown for a `const`.
const MAX_VALUE: usize = 60;

/// How deep the tree of symbols goes. The JSON of each level has two.
const MAX_LEVELS: usize = 32;

const START: AxolLspRange = {
    let start = AxolLspPosition {
        line: 0,
        character: 0,
    };

    AxolLspRange { start, end: start }
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolHover {
    /// Markdown.
    pub text: String,

    /// The name it is about.
    pub range: AxolLspRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolLocation {
    pub uri: String,
    pub range: AxolLspRange,
}

/// The numbers are the ones of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolOutlineKind {
    Module = 2,
    Class = 5,
    Method = 6,
    Field = 8,
    Function = 12,
    Variable = 13,
    Constant = 14,
    Operator = 25,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolOutline {
    pub name: String,
    pub kind: AxolOutlineKind,

    /// The whole declaration, and only its name.
    pub range: AxolLspRange,
    pub name_range: AxolLspRange,
    pub children: Vec<AxolOutline>,
}

/// The signature and the documentation of the name at `position`.
pub fn hover(workspace: &AxolWorkspace, position: AxolLspPosition) -> Option<AxolHover> {
    let file = &workspace.file;
    let (token, meaning) = shown_at(workspace, position)?;
    let originals = workspace.originals(meaning);

    let mut signatures = Vec::new();

    // Another name, and what it is in the end.
    for (index, meaning) in originals.iter().enumerate() {
        match meaning {
            AxolMeaning::Symbol(file, symbol) if index == 0 || index + 1 == originals.len() => {
                signatures.push(inferred_signature(workspace, token, file, *symbol));
            }

            AxolMeaning::Module(_) if index == 0 => {
                let import = (token.saturating_sub(2), token + 2);

                signatures.push(file.source(import).to_string());
            }

            _ => {}
        }
    }

    let mut text = code_block(&signatures.join("\n"));

    if let Some(docs) = documentation(&originals) {
        text.push_str("\n\n");
        text.push_str(&docs);
    }

    Some(AxolHover {
        text,
        range: file.places()[token].range,
    })
}

/// The Markdown about a name that `AxolWorkspace::originals` gave: the type it is
/// a method of, and the first documentation there is.
pub fn documentation(originals: &[AxolMeaning]) -> Option<String> {
    let owner = originals
        .last()
        .and_then(method_owner)
        .map(|owner| format!("Method of `{owner}`."));

    let docs = originals.iter().find_map(|meaning| match meaning {
        AxolMeaning::Symbol(file, symbol) => file.index.symbols[*symbol].docs.clone(),
        AxolMeaning::Module(file) => file.index.docs.clone(),
    });

    match (owner, docs) {
        (Some(owner), Some(docs)) => Some(format!("{owner}\n\n{docs}")),
        (owner, docs) => owner.or(docs),
    }
}

/// The type that a method is of. The ones of the values are not called by the
/// names that their types have in the std files.
fn method_owner(meaning: &AxolMeaning) -> Option<&str> {
    let AxolMeaning::Symbol(file, symbol) = meaning else {
        return None;
    };

    let method = &file.index.symbols[*symbol];

    if method.kind != AxolSymbolKind::Method {
        return None;
    }

    let owner = file.index.symbols[method.parent?].name.as_str();

    let builtin = BUILTINS
        .iter()
        .find(|(name, _)| file.is_methods && *name == owner);

    Some(builtin.map_or(owner, |(_, kind)| kind))
}

/// Where the name at `position` was declared.
pub fn definition(workspace: &AxolWorkspace, position: AxolLspPosition) -> Option<AxolLocation> {
    let (_, meaning) = shown_at(workspace, position)?;

    let (file, range) = match &meaning {
        AxolMeaning::Symbol(file, symbol) => {
            let token = file.index.symbols[*symbol].token;

            (file, file.places()[token].range)
        }

        AxolMeaning::Module(file) => (file, START),
    };

    Some(AxolLocation {
        uri: workspace.uri_of(file)?,
        range,
    })
}

/// The names of the file, with the members of each type and `mod` in it. What
/// is inside functions is not there.
pub fn outline(file: &AxolFile) -> Vec<AxolOutline> {
    let symbols = &file.index.symbols;

    // How deep each one is, or `None` if it is not shown.
    let mut levels: Vec<Option<usize>> = Vec::with_capacity(symbols.len());

    // A member always comes after what it is in.
    for symbol in symbols {
        levels.push(match (symbol.scope, symbol.parent) {
            (AxolScope::File, _) => Some(0),

            (AxolScope::Member, Some(parent)) => levels
                .get(parent)
                .copied()
                .flatten()
                .map(|level| level + 1)
                .filter(|level| *level < MAX_LEVELS),

            _ => None,
        });
    }

    let mut roots = Vec::new();
    let mut children: Vec<Vec<AxolOutline>> = symbols.iter().map(|_| Vec::new()).collect();

    // From the last one, so that each has all its members when its turn comes.
    for (index, symbol) in symbols.iter().enumerate().rev() {
        if levels[index].is_none() {
            continue;
        }

        let mut members = std::mem::take(&mut children[index]);
        members.reverse();

        let found = outline_of(file, symbol, members);

        match symbol.parent {
            Some(parent) => children[parent].push(found),
            None => roots.push(found),
        }
    }

    roots.reverse();
    roots
}

fn outline_of(file: &AxolFile, symbol: &AxolSymbol, children: Vec<AxolOutline>) -> AxolOutline {
    let places = file.places();
    let name_range = places[symbol.token].range;

    let last = places[symbol.tokens.1.max(symbol.token + 1) - 1].range;

    AxolOutline {
        name: symbol.name.clone(),
        kind: outline_kind(file, symbol),
        range: AxolLspRange {
            start: places[symbol.tokens.0].range.start,
            end: last.end,
        },
        name_range,
        children,
    }
}

pub fn outline_kind(file: &AxolFile, symbol: &AxolSymbol) -> AxolOutlineKind {
    // What a variable has says more than that it is one.
    let value = symbol.value.and_then(|value| {
        if file.index.import_at(value.0).is_some() && value.1 == value.0 + 4 {
            return Some(AxolOutlineKind::Module);
        }

        match (symbol.header, file.index.token(value.0)) {
            (Some(_), Some(FireToken::Func)) => Some(AxolOutlineKind::Function),
            (Some(_), Some(FireToken::Oper)) => Some(AxolOutlineKind::Operator),
            (Some(_), Some(FireToken::Type)) => Some(AxolOutlineKind::Class),
            (Some(_), Some(FireToken::Mod)) => Some(AxolOutlineKind::Module),
            _ => None,
        }
    });

    match symbol.kind {
        AxolSymbolKind::Func => AxolOutlineKind::Function,
        AxolSymbolKind::Oper => AxolOutlineKind::Operator,
        AxolSymbolKind::Type => AxolOutlineKind::Class,
        AxolSymbolKind::Mod => AxolOutlineKind::Module,
        AxolSymbolKind::Method => AxolOutlineKind::Method,
        AxolSymbolKind::Field => AxolOutlineKind::Field,
        AxolSymbolKind::Const => value.unwrap_or(AxolOutlineKind::Constant),

        AxolSymbolKind::Var | AxolSymbolKind::Param | AxolSymbolKind::Each => {
            value.unwrap_or(AxolOutlineKind::Variable)
        }
    }
}

/// The token at `position` and what it means. Between two tokens, it may be
/// the one that ends there: the cursor is after the last letter of a name.
pub fn meaning_at(
    workspace: &AxolWorkspace,
    position: AxolLspPosition,
) -> Option<(usize, AxolMeaning)> {
    let file = &workspace.file;

    tokens_at(file, position).find_map(|token| Some((token, workspace.meaning(file, token)?)))
}

/// `meaning_at`, or what is inferred: it may be wrong, and is only for who reads.
fn shown_at(workspace: &AxolWorkspace, position: AxolLspPosition) -> Option<(usize, AxolMeaning)> {
    let file = &workspace.file;

    meaning_at(workspace, position).or_else(|| {
        tokens_at(file, position)
            .find_map(|token| Some((token, workspace.inferred_meaning(file, token)?)))
    })
}

fn tokens_at(file: &AxolFile, position: AxolLspPosition) -> impl Iterator<Item = usize> {
    let tokens = if is_inside(&file.text, position) {
        touching(file.places(), position)
    } else {
        [None, None]
    };

    tokens.into_iter().flatten()
}

/// The token that has the character at `position`, and the one that ends right
/// before it.
pub fn touching(places: &[AxolTokenPlace], position: AxolLspPosition) -> [Option<usize>; 2] {
    let after = places.partition_point(|place| place.range.start <= position);

    let Some(last) = after.checked_sub(1) else {
        return [None, None];
    };

    let end = places[last].range.end;

    if position < end {
        let before = last
            .checked_sub(1)
            .filter(|before| places[*before].range.end == position);

        [Some(last), before]
    } else {
        [None, (position == end).then_some(last)]
    }
}

/// What a function takes and gives, each part in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolSignature {
    pub params: Vec<String>,

    /// Whether the last parameter takes the rest of the arguments.
    pub variadic: bool,
    pub returns: Option<String>,
}

impl AxolSignature {
    /// `(a: int, b...) -> int`
    pub fn text(&self) -> String {
        let params = self.params.join(", ");

        match &self.returns {
            Some(returns) => format!("({params}) -> {returns}"),
            None => format!("({params})"),
        }
    }
}

/// The signature of a function; `None` if `symbol` is not one. With
/// `has_self`, without the first parameter of a method: the object, that is
/// not written among the arguments.
pub fn function_signature(file: &AxolFile, symbol: usize, has_self: bool) -> Option<AxolSignature> {
    let index = &file.index;
    let function = &index.symbols[symbol];

    let is_function = match function.kind {
        AxolSymbolKind::Func | AxolSymbolKind::Oper | AxolSymbolKind::Method => true,

        _ => {
            function.header.is_some()
                && matches!(
                    function.value.and_then(|value| index.token(value.0)),
                    Some(FireToken::Func | FireToken::Oper)
                )
        }
    };

    if !is_function {
        return None;
    }

    let line = |tokens| {
        file.source(tokens)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let has_self = has_self && function.kind == AxolSymbolKind::Method;
    let params: Vec<&AxolSymbol> = index.params(symbol).skip(usize::from(has_self)).collect();

    Some(AxolSignature {
        variadic: params.last().is_some_and(|param| param.variadic),
        params: params.iter().map(|param| line(param.tokens)).collect(),
        returns: function
            .returns
            .filter(|hint| !file.is_inferred(*hint))
            .map(line),
    })
}

/// `signature`, with the types that are not written and can be inferred, as the token
/// `at` of the file of the request would write them.
fn inferred_signature(
    workspace: &AxolWorkspace,
    at: usize,
    file: &Rc<AxolFile>,
    symbol: usize,
) -> String {
    let index = &file.index;
    let declared = &index.symbols[symbol];

    // What it is another name of is shown below it.
    let is_import = declared
        .value
        .is_some_and(|value| index.import_at(value.0).is_some() && index.is_path(value));

    let has_type = declared.hint.is_none_or(|hint| file.is_inferred(hint))
        && !is_import
        && match declared.kind {
            AxolSymbolKind::Var
            | AxolSymbolKind::Const
            | AxolSymbolKind::Field
            | AxolSymbolKind::Each => true,

            // The others may get anything.
            AxolSymbolKind::Param => workspace.self_type(file, symbol).is_some(),
            _ => false,
        };

    let hint = has_type
        .then(|| variable_type(workspace, file, symbol))
        .flatten()
        .map(|found| type_text(workspace, &workspace.file, at, &found));

    // The value may be what the function gives: `func() { ... }()`.
    let is_whole = declared.value.is_none() || index.is_literal(symbol);

    let gives = declared.returns.is_none_or(|hint| file.is_inferred(hint))
        && is_whole
        && function_signature(file, symbol, false).is_some();

    let returns = gives
        .then(|| returned_type(workspace, file, symbol))
        .flatten()
        .filter(|found| !found.is_nil())
        .map(|found| type_text(workspace, &workspace.file, at, &found));

    let mut text = signature_with(file, symbol, hint.as_deref());

    if let Some(returns) = returns {
        text.push_str(&format!(" -> {returns}"));
    }

    text
}

/// The declaration as it is in the file, without its body.
pub fn signature(file: &Rc<AxolFile>, symbol: usize) -> String {
    signature_with(file, symbol, None)
}

/// `signature`, with this type hint if there is none.
fn signature_with(file: &Rc<AxolFile>, symbol: usize, inferred: Option<&str>) -> String {
    let index = &file.index;
    let declared = &index.symbols[symbol];
    let is_written = |hint: &AxolTokens| !file.is_inferred(*hint);

    let header = declared.header.map(|(start, end)| {
        // Without the `->` either.
        let inferred = declared.returns.filter(|hint| !is_written(hint));

        (start, inferred.map_or(end, |hint| hint.0 - 1))
    });

    match declared.kind {
        AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Field => {}

        AxolSymbolKind::Param | AxolSymbolKind::Each => {
            return with_hint(file.source(declared.tokens), inferred);
        }

        AxolSymbolKind::Func
        | AxolSymbolKind::Oper
        | AxolSymbolKind::Type
        | AxolSymbolKind::Mod
        | AxolSymbolKind::Method => {
            return dedented(file, header.unwrap_or(declared.tokens));
        }
    }

    // One of the names of a declaration that may have more.
    let name_end = declared
        .hint
        .filter(is_written)
        .map_or(declared.token + 1, |(_, end)| end);

    let name = with_hint(file.source((declared.token, name_end)), inferred);

    let value = match (header, declared.value) {
        (Some(header), _) => Some(dedented(file, header)),

        (None, Some(value)) if is_shown(file, declared, value) => {
            Some(file.source(value).to_string())
        }

        _ => None,
    };

    let word = if declared.constant { "const" } else { "var" };

    match value {
        Some(value) if declared.from_as && declared.constant => format!("{value} as const {name}"),
        Some(value) if declared.from_as => format!("{value} as {name}"),
        Some(value) => format!("{word} {name} = {value}"),
        None => format!("{word} {name}"),
    }
}

fn with_hint(name: &str, hint: Option<&str>) -> String {
    match hint {
        Some(hint) => format!("{name}: {hint}"),
        None => name.to_string(),
    }
}

/// Whether the value says what the name is: an import, a path that is only
/// another name, or a short literal that never changes.
fn is_shown(file: &AxolFile, symbol: &AxolSymbol, value: AxolTokens) -> bool {
    let index = &file.index;
    let (start, end) = value;

    if index.import_at(start).is_some() && end == start + 4 {
        return true;
    }

    if index.is_path(value) {
        return symbol.from_as || symbol.constant;
    }

    symbol.constant && is_short_literal(file, value)
}

/// Whether the value is only a literal that fits in a line with its name.
pub(super) fn is_short_literal(file: &AxolFile, (start, end): AxolTokens) -> bool {
    let index = &file.index;

    let literal = match index.token(start) {
        Some(FireToken::Minus) => start + 1,
        _ => start,
    };

    let is_literal = literal + 1 == end
        && matches!(
            index.token(literal),
            Some(
                FireToken::IntLiteral(_)
                    | FireToken::UintLiteral(_)
                    | FireToken::ByteLiteral(_)
                    | FireToken::Float32Literal(_)
                    | FireToken::Float64Literal(_)
                    | FireToken::StringLiteral(_)
                    | FireToken::True
                    | FireToken::False
                    | FireToken::Nil
            )
        );

    let text = file.source((start, end));

    is_literal && !text.contains(['\n', '\r']) && text.chars().count() <= MAX_VALUE
}

/// The text of these tokens, without the indentation of their first line in
/// the others.
fn dedented(file: &AxolFile, tokens: AxolTokens) -> String {
    let source = file.source(tokens);
    let start = file.places()[tokens.0].start;
    let line = file.text[..start].rfind('\n').map_or(0, |end| end + 1);

    let indentation = file.text[line..start].len() - file.text[line..start].trim_start().len();
    let indentation = &file.text[line..line + indentation];

    source
        .lines()
        .map(|line| line.strip_prefix(indentation).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The fence is longer than any in the code.
fn code_block(code: &str) -> String {
    let mut fence = String::from("```");

    while code.contains(&fence) {
        fence.push('`');
    }

    format!("{fence}fire\n{code}\n{fence}")
}
