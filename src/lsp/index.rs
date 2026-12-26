//! What a file declares, read from its tokens.
//!
//! A file being edited is almost always incomplete, and Fire's parser stops at
//! the first error. This goes over the tokens once, with a stack of its own
//! instead of recursion, and never fails: a statement that is cut short ends
//! where the next one starts.
//!
//! Nothing here looks at other files: see `resolve`.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use fire::lexer::{FireComment, FirePositionedToken, FireToken, scan_source};

use crate::check::declares_import;

/// How many blocks may be one inside the other for `AxolIndex::never_ends`.
const MAX_BLOCKS: usize = 50;

/// Tokens from the first index to before the second.
pub type AxolTokens = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolSymbolKind {
    /// `var x`, and `value as x;`.
    Var,

    /// `const x`, and `value as const x;`.
    Const,
    Func,
    Oper,
    Type,
    Mod,
    Param,

    /// A variable of a type.
    Field,
    Method,

    /// A variable of `for each`.
    Each,
}

/// Where a name can be written alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolScope {
    /// Declared at the top: in the whole file.
    File,

    /// These tokens, but not the functions declared among them: a Fire
    /// function does not see the names around it.
    Tokens { from: usize, to: usize },

    /// Nowhere: a member of a `mod` or `type` is always `m:x` or `o.x`, even
    /// inside it.
    Member,
}

/// What a name gets, where it is declared or assigned to, or a function returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolGiven {
    /// No value is written: `var x;`, `return;`. It is `nil`.
    Nothing,
    Value(AxolTokens),

    /// Something is still to be written: `x = ;`.
    Incomplete,
}

/// A name that gets another value: `x`, `a:x` or `a.x`.
#[derive(Debug, Clone, Copy)]
pub struct AxolAssignment {
    /// The path that ends in the name. After a `.`, only the name.
    pub target: AxolTokens,
    pub is_attribute: bool,

    /// The token of the `=`, `+=`, `++`...
    pub operator: usize,

    /// With `++` and `--`, it is `Nothing`.
    pub given: AxolGiven,
}

/// A variable of a `for each`.
#[derive(Debug, Clone, Copy)]
pub struct AxolEach {
    /// What it goes through.
    pub through: AxolTokens,

    /// Which of the names it is, and how many there are.
    pub position: usize,
    pub count: usize,
}

/// The blocks of an `if`.
#[derive(Debug, Default)]
struct Branches {
    /// The `{` of each one.
    blocks: Vec<usize>,
    has_else: bool,
}

/// The places where the names of a file get their values, by name.
#[derive(Debug, Default)]
struct Given {
    /// By symbol, for those that are written alone.
    alone: HashMap<usize, Vec<usize>>,

    /// `a:x` and `a.x`.
    members: HashMap<String, Vec<usize>>,

    /// `T:{x = 1}`: the values.
    fields: HashMap<String, Vec<AxolTokens>>,

    /// By function.
    returns: HashMap<usize, Vec<AxolGiven>>,
}

#[derive(Debug, Clone)]
pub struct AxolSymbol {
    pub name: String,
    pub kind: AxolSymbolKind,

    /// The token of the name.
    pub token: usize,

    /// The whole declaration.
    pub tokens: AxolTokens,

    /// The declaration of a `func`, `oper`, `type` or `mod` without its body.
    /// It may be the value of a variable: `const f = func(a) { ... }`.
    pub header: Option<AxolTokens>,

    /// The `{` of the body that comes after `header`.
    body: Option<usize>,

    pub scope: AxolScope,

    /// The function around it, 0 for none.
    function: usize,

    /// The `type` or `mod` it is a member of, or the function it is a
    /// parameter of.
    pub parent: Option<usize>,

    /// Declared with `const`.
    pub constant: bool,

    /// Declared by `value as name;`.
    pub from_as: bool,

    /// A parameter that takes the rest of the arguments: `name...`.
    pub variadic: bool,

    /// The type after `name:`.
    pub hint: Option<AxolTokens>,

    /// The type after `->`.
    pub returns: Option<AxolTokens>,

    /// The types after `type Name:`.
    pub supers: Vec<AxolTokens>,

    pub value: Option<AxolTokens>,

    /// `value`, or why there is none.
    pub given: AxolGiven,

    /// The `///` lines above it, without the slashes.
    pub docs: Option<String>,
}

#[derive(Debug)]
pub struct AxolIndex {
    pub tokens: Vec<FirePositionedToken>,

    /// In the order they are written.
    pub symbols: Vec<AxolSymbol>,

    /// The `//!` lines at the top of the file.
    pub docs: Option<String>,

    /// Whether the file has its own `import`.
    pub own_import: bool,

    /// The symbols of each name.
    by_name: HashMap<String, Vec<usize>>,

    /// The bracket that closes or opens each one.
    pairs: Vec<Option<usize>>,

    /// Which tokens have a meaning that they do not show: the `:` before a
    /// type, and the words `each` and `in`.
    marked: Vec<bool>,

    /// What is assigned to: `a:b` in `a:b = 1;`.
    assigned: Vec<AxolTokens>,

    /// The other names that are assigned to: `x` in `a.x = 1;`.
    attributes: Vec<usize>,

    /// The bodies of functions; the first one is the whole file.
    functions: Vec<AxolTokens>,

    /// Where types are written: hints, and what comes after `type T:`.
    types: Vec<AxolTokens>,

    /// Of them, the ones after `type T:`.
    supers: Vec<AxolTokens>,

    /// Where what a type has inside starts: `var`, `func`...
    type_items: Vec<usize>,

    /// Where only the `in` of a `for each` can be.
    before_in: Vec<usize>,

    /// In the order they are written.
    assignments: Vec<AxolAssignment>,

    /// The names of `assigned` and `attributes`.
    assigned_names: HashSet<String>,

    /// The fields of each `T:{x = 1}`: the name and the value.
    constructed: Vec<(usize, AxolTokens)>,

    /// What each `return` gives, with the number of its function.
    returns: Vec<(usize, AxolGiven)>,

    /// The variables of `for each`, by symbol.
    each: HashMap<usize, AxolEach>,

    /// The last statement of each block, by its `{`.
    last_statements: HashMap<usize, AxolTokens>,

    /// Each `if`, by where it starts.
    branches: HashMap<usize, Branches>,

    given: OnceCell<Given>,
}

impl AxolIndex {
    pub fn new(text: &str) -> Self {
        let scan = scan_source(text, 0);
        let own_import = declares_import(&scan.tokens);

        let mut index = Builder::new(&scan.tokens).build();

        let comments = LineComments::new(&scan.comments, &scan.tokens);

        for symbol in &mut index.symbols {
            let start = symbol.tokens.0;

            let documented = !matches!(symbol.kind, AxolSymbolKind::Param | AxolSymbolKind::Each);

            if documented && is_first_in_line(&scan.tokens, start) {
                symbol.docs = comments.above(scan.tokens[start].position.line);
            }
        }

        for (at, symbol) in index.symbols.iter().enumerate() {
            let same = index.by_name.entry(symbol.name.clone()).or_default();

            same.push(at);
        }

        index.docs = comments.top();
        index.own_import = own_import;
        index.tokens = scan.tokens;

        index.assigned_names = index
            .assignments
            .iter()
            .filter_map(|assignment| index.name(assignment.target.1 - 1))
            .map(String::from)
            .collect();

        index
    }

    pub fn token(&self, index: usize) -> Option<&FireToken> {
        self.tokens.get(index).map(|token| &token.value)
    }

    /// The name that the token `index` is, if it is one.
    pub fn name(&self, index: usize) -> Option<&str> {
        match self.token(index) {
            Some(FireToken::Identifier(name)) if !self.marked[index] => Some(name),
            _ => None,
        }
    }

    /// Whether the token is a `:` between two names or before a `{`, and not
    /// one that comes before a type.
    pub fn is_path_colon(&self, index: usize) -> bool {
        matches!(self.token(index), Some(FireToken::Colon)) && !self.marked[index]
    }

    /// The bracket that closes or opens the one at `index`.
    pub fn pair(&self, index: usize) -> Option<usize> {
        self.pairs.get(index).copied().flatten()
    }

    /// The symbol whose name is the token `index`.
    pub fn declared_at(&self, index: usize) -> Option<usize> {
        self.symbols.iter().position(|symbol| symbol.token == index)
    }

    /// What `name` is, written alone in the token `at`: the innermost
    /// declaration wins, and the last one of the same place.
    pub fn find(&self, name: &str, at: usize) -> Option<usize> {
        self.find_in(name, at, self.function_at(at))
    }

    /// `find`, when the function around `at` is known.
    pub fn find_in(&self, name: &str, at: usize, function: usize) -> Option<usize> {
        let same = self.by_name.get(name)?;

        same.iter()
            .map(|index| (*index, &self.symbols[*index]))
            .filter_map(|(index, symbol)| match symbol.scope {
                AxolScope::File => Some((0, symbol.token, index)),

                AxolScope::Tokens { from, to } => (symbol.function == function
                    && (from..to).contains(&at))
                .then_some((from + 1, symbol.token, index)),

                AxolScope::Member => None,
            })
            .max()
            .map(|(_, _, index)| index)
    }

    /// All that can be written alone in the token `at`, each name once, with
    /// whether it is only visible around there. The one of each name is the
    /// one `find` gives.
    pub fn visible(&self, at: usize) -> Vec<(usize, bool)> {
        let function = self.function_at(at);
        let mut found: HashMap<&str, (usize, usize, usize)> = HashMap::new();

        for (index, symbol) in self.symbols.iter().enumerate() {
            let place = match symbol.scope {
                AxolScope::File => (0, symbol.token, index),

                AxolScope::Tokens { from, to }
                    if symbol.function == function && (from..to).contains(&at) =>
                {
                    (from + 1, symbol.token, index)
                }

                _ => continue,
            };

            let current = found.entry(&symbol.name).or_insert(place);
            *current = place.max(*current);
        }

        let mut found: Vec<(usize, bool)> = found
            .into_values()
            .map(|(from, _, index)| (index, from > 0))
            .collect();

        found.sort_unstable();
        found
    }

    /// The symbols with the name of `symbol`, itself included.
    pub fn same_name(&self, symbol: usize) -> impl Iterator<Item = usize> + '_ {
        let same = self.by_name.get(&self.symbols[symbol].name);

        same.into_iter().flatten().copied()
    }

    /// Whether the token `at` is where a type goes.
    pub fn is_type_place(&self, at: usize) -> bool {
        self.types
            .iter()
            .any(|(from, to)| (*from..*to).contains(&at))
    }

    /// Whether the token `at` is in what a type extends.
    pub fn is_super(&self, at: usize) -> bool {
        self.supers
            .iter()
            .any(|(from, to)| (*from..*to).contains(&at))
    }

    /// Whether what a type has inside starts at the token `at`.
    pub fn is_type_item(&self, at: usize) -> bool {
        self.type_items.contains(&at)
    }

    /// Whether only the `in` of a `for each` can be at the token `at`.
    pub fn is_before_in(&self, at: usize) -> bool {
        self.before_in.contains(&at)
    }

    /// Whether the token is the `{` of the body of a function.
    pub fn is_function_body(&self, open: usize) -> bool {
        self.functions[1..].iter().any(|(from, _)| *from == open)
    }

    /// The parameters of a function.
    pub fn params(&self, function: usize) -> impl Iterator<Item = &AxolSymbol> {
        self.symbols[function + 1..].iter().filter(move |symbol| {
            symbol.kind == AxolSymbolKind::Param && symbol.parent == Some(function)
        })
    }

    /// The members of a `type` or `mod`.
    pub fn members(&self, parent: usize) -> impl Iterator<Item = usize> + '_ {
        self.symbols
            .iter()
            .enumerate()
            .filter(move |(_, symbol)| {
                symbol.parent == Some(parent) && symbol.kind != AxolSymbolKind::Param
            })
            .map(|(index, _)| index)
    }

    /// The names of the whole file.
    pub fn globals(&self) -> impl Iterator<Item = usize> + '_ {
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| symbol.scope == AxolScope::File)
            .map(|(index, _)| index)
    }

    /// Whether something in the file gives another value to `symbol`.
    pub fn is_reassigned(&self, symbol: usize) -> bool {
        let declared = &self.symbols[symbol];

        if !self.assigned_names.contains(&declared.name) {
            return false;
        }

        // `m.x = 1` is `m:x = 1`. In a type, each object has its own.
        let is_of_module = declared.scope == AxolScope::Member
            && !matches!(
                declared.kind,
                AxolSymbolKind::Field | AxolSymbolKind::Method
            );

        let mut attributes = self.attributes.iter();

        if is_of_module && attributes.any(|at| self.name(*at) == Some(&declared.name)) {
            return true;
        }

        self.assigned.iter().any(|&(start, end)| {
            if self.name(end - 1) != Some(&declared.name) {
                return false;
            }

            // Of a member, only the name is compared: it is enough to know
            // that the value may be another.
            match declared.scope {
                AxolScope::Member => end - start > 1,
                _ => end - start == 1 && self.find(&declared.name, start) == Some(symbol),
            }
        })
    }

    /// Whether the token `at` is the name of something that gets another value.
    pub fn is_assigned(&self, at: usize) -> bool {
        self.attributes.contains(&at) || self.assigned.iter().any(|(_, end)| *end == at + 1)
    }

    /// Whether a symbol is declared inside a function.
    pub fn is_in_function(&self, symbol: usize) -> bool {
        self.symbols[symbol].function > 0
    }

    /// Whether the token `at` is in the body of a function.
    pub fn is_inside_function(&self, at: usize) -> bool {
        self.function_at(at) > 0
    }

    /// Whether two symbols are declared in the same place, where only one of
    /// them could have a name.
    pub fn are_together(&self, left: usize, right: usize) -> bool {
        let (left, right) = (&self.symbols[left], &self.symbols[right]);

        match (left.scope, right.scope) {
            (AxolScope::File, AxolScope::File) => true,
            (AxolScope::Member, AxolScope::Member) => left.parent == right.parent,

            // They end together, however they start.
            (AxolScope::Tokens { to: left_end, .. }, AxolScope::Tokens { to, .. }) => {
                left.function == right.function && left_end == to
            }

            _ => false,
        }
    }

    /// Whether the value of a symbol, or what it is, is a `type { ... }`.
    pub fn is_type(&self, symbol: usize) -> bool {
        let declared = &self.symbols[symbol];

        declared.kind == AxolSymbolKind::Type
            || declared.header.is_some()
                && declared
                    .value
                    .is_some_and(|value| matches!(self.token(value.0), Some(FireToken::Type)))
    }

    /// The path of an `import("path")` that starts at the token `index`, if
    /// it is a call of Axol's `import`.
    pub fn import_at(&self, index: usize) -> Option<&str> {
        match (self.token(index + 2), self.token(index + 3)) {
            (Some(FireToken::StringLiteral(path)), Some(FireToken::RightParenthesis))
                if self.is_import(index) =>
            {
                Some(path)
            }

            _ => None,
        }
    }

    /// Whether the token is the name of Axol's `import`, in a call.
    pub fn is_import(&self, index: usize) -> bool {
        matches!(self.token(index), Some(FireToken::Identifier(name)) if name == "import")
            && matches!(self.token(index + 1), Some(FireToken::LeftParenthesis))
            && !matches!(
                index.checked_sub(1).and_then(|before| self.token(before)),
                Some(FireToken::Dot | FireToken::Colon)
            )
            && !self.own_import
            && self.find("import", index).is_none()
    }

    /// Whether the tokens are only a path: `a:b:c`, or `import("x"):a`.
    pub fn is_path(&self, (start, end): AxolTokens) -> bool {
        let mut at = if self.import_at(start).is_some() {
            start + 4
        } else if self.name(start).is_some() {
            start + 1
        } else {
            return false;
        };

        while at + 1 < end && self.is_path_colon(at) && self.name(at + 1).is_some() {
            at += 2;
        }

        at == end
    }

    /// Whether the value of a symbol is all in its `header` and body.
    pub fn is_literal(&self, symbol: usize) -> bool {
        let symbol = &self.symbols[symbol];

        match (symbol.header, symbol.value) {
            (Some(header), Some(value)) => {
                header.0 == value.0
                    && symbol.body.is_some_and(|open| match self.pair(open) {
                        Some(close) => close + 1 == value.1,
                        // Still being written.
                        None => true,
                    })
            }

            _ => false,
        }
    }

    /// Where the expression that ends before the token `end` starts, going
    /// back through calls, members and indices: `a:b(1)[2].c`.
    pub fn chain_start(&self, end: usize) -> Option<usize> {
        let mut index = end.checked_sub(1)?;

        // The last `(` or `[` that was reached, with only a path before it.
        let mut bracket = None;

        loop {
            let previous = match self.token(index)? {
                FireToken::Identifier(_) => {
                    let Some(before) = index.checked_sub(1) else {
                        return Some(index);
                    };

                    let is_member = matches!(self.token(before), Some(FireToken::Dot))
                        || self.is_path_colon(before);

                    if !is_member {
                        // In `a plus (b).c` the name is an operation, and
                        // what is in the brackets is not its argument.
                        return Some(match bracket {
                            Some(bracket) if self.is_infix(index) => bracket,
                            _ => index,
                        });
                    }

                    before.checked_sub(1)?
                }

                token @ (FireToken::RightParenthesis
                | FireToken::RightBracket
                | FireToken::RightCurlyBrace) => {
                    let is_block = matches!(token, FireToken::RightCurlyBrace);
                    let open = self.pair(index)?;

                    bracket = Some(open);

                    match open.checked_sub(1) {
                        Some(before) if is_block && self.is_path_colon(before) => {
                            before.checked_sub(1)?
                        }

                        Some(before) if !is_block && self.ends_operand(before) => before,
                        _ => return Some(open),
                    }
                }

                _ => return Some(index),
            };

            index = previous;
        }
    }

    /// Whether the name at `index` comes right after a value, in its line.
    pub fn is_infix(&self, index: usize) -> bool {
        let Some(before) = index.checked_sub(1) else {
            return false;
        };

        let after_value = match self.token(before) {
            Some(
                FireToken::RightParenthesis
                | FireToken::RightBracket
                | FireToken::StringLiteral(_)
                | FireToken::IntLiteral(_)
                | FireToken::UintLiteral(_)
                | FireToken::ByteLiteral(_)
                | FireToken::Float32Literal(_)
                | FireToken::Float64Literal(_)
                | FireToken::True
                | FireToken::False
                | FireToken::Nil,
            ) => true,

            _ => self.name(before).is_some(),
        };

        after_value && !is_first_in_line(&self.tokens, index)
    }

    /// Whether what is before a `(` or `[` is called or indexed.
    pub fn ends_operand(&self, index: usize) -> bool {
        self.name(index).is_some()
            || matches!(
                self.token(index),
                Some(
                    FireToken::RightParenthesis
                        | FireToken::RightBracket
                        | FireToken::RightCurlyBrace
                )
            )
    }

    /// The `{` of the `T:{x = 1}` where the token `index` is the name of a
    /// field.
    pub fn construction_of(&self, index: usize) -> Option<usize> {
        if !matches!(self.token(index + 1), Some(FireToken::Equals)) {
            return None;
        }

        self.construction_around(index)
    }

    /// The same, when what comes after the name was not written yet.
    pub fn construction_around(&self, index: usize) -> Option<usize> {
        let mut before = index.checked_sub(1)?;

        if !matches!(
            self.token(before),
            Some(FireToken::LeftCurlyBrace | FireToken::Comma)
        ) {
            return None;
        }

        loop {
            match self.token(before)? {
                FireToken::LeftCurlyBrace => {
                    return before
                        .checked_sub(1)
                        .filter(|colon| self.is_path_colon(*colon))
                        .map(|_| before);
                }

                FireToken::LeftParenthesis | FireToken::LeftBracket | FireToken::Semicolon => {
                    return None;
                }

                FireToken::RightCurlyBrace
                | FireToken::RightParenthesis
                | FireToken::RightBracket => before = self.pair(before)?,

                _ => {}
            }

            before = before.checked_sub(1)?;
        }
    }

    /// The innermost function around the token `at`: 0 if there is none.
    pub fn function_at(&self, at: usize) -> usize {
        // They are in the order they start.
        let started = self.functions.partition_point(|(from, _)| *from <= at);

        self.functions[..started]
            .iter()
            .rposition(|(_, to)| at < *to)
            .unwrap_or(0)
    }

    // What names get.

    fn given(&self) -> &Given {
        self.given.get_or_init(|| {
            let mut given = Given::default();

            for (at, assignment) in self.assignments.iter().enumerate() {
                let (start, end) = assignment.target;

                let Some(name) = self.name(end - 1) else {
                    continue;
                };

                if assignment.is_attribute || end - start > 1 {
                    let same = given.members.entry(name.to_string()).or_default();

                    same.push(at);
                } else if let Some(symbol) = self.find(name, start) {
                    given.alone.entry(symbol).or_default().push(at);
                }
            }

            for (name, value) in &self.constructed {
                if let Some(name) = self.name(*name) {
                    let same = given.fields.entry(name.to_string()).or_default();

                    same.push(*value);
                }
            }

            for (function, value) in &self.returns {
                given.returns.entry(*function).or_default().push(*value);
            }

            given
        })
    }

    /// Where the name `symbol`, written alone, gets another value.
    pub fn assignments_to(&self, symbol: usize) -> impl Iterator<Item = &AxolAssignment> {
        self.assignments_in(self.given().alone.get(&symbol))
    }

    /// Where a member called `name` gets another value, whatever it is of.
    pub fn assignments_to_members(&self, name: &str) -> impl Iterator<Item = &AxolAssignment> {
        self.assignments_in(self.given().members.get(name))
    }

    /// The names that get another value as members of something: `a:x` and `a.x`.
    pub fn assigned_members(&self) -> impl Iterator<Item = usize> + '_ {
        self.assignments
            .iter()
            .filter(|assignment| {
                assignment.is_attribute || assignment.target.1 - assignment.target.0 > 1
            })
            .map(|assignment| assignment.target.1 - 1)
    }

    fn assignments_in(&self, found: Option<&Vec<usize>>) -> impl Iterator<Item = &AxolAssignment> {
        let found = found.map_or(&[] as &[usize], Vec::as_slice);

        found.iter().map(|at| &self.assignments[*at])
    }

    /// What a field called `name` gets in each `T:{name = 1}`.
    pub fn constructed_with(&self, name: &str) -> &[AxolTokens] {
        self.given()
            .fields
            .get(name)
            .map_or(&[], |values| values.as_slice())
    }

    pub fn each(&self, symbol: usize) -> Option<&AxolEach> {
        self.each.get(&symbol)
    }

    /// The `{` of the body of a function.
    pub fn body(&self, symbol: usize) -> Option<usize> {
        self.symbols[symbol].body
    }

    /// What each `return` of the function whose body starts at `open` gives. Those of
    /// the functions inside it are not there.
    pub fn returns(&self, open: usize) -> &[AxolGiven] {
        self.functions[1..]
            .binary_search_by_key(&open, |(from, _)| *from)
            .ok()
            .and_then(|function| self.given().returns.get(&(function + 1)))
            .map_or(&[], |values| values.as_slice())
    }

    /// Whether what is after the block that starts at `open` is surely never reached
    /// from its end: it ends in a `return`, a `throw(...)` of Axol, or an `if` with an
    /// `else` whose blocks all end so.
    pub fn never_ends(&self, open: usize) -> bool {
        self.never_ends_at(open, MAX_BLOCKS)
    }

    fn never_ends_at(&self, open: usize, depth: usize) -> bool {
        let last = self.last_statements.get(&open);

        // Without its `}`, there may be more to come.
        let (Some(&(start, end)), Some(_), Some(depth)) =
            (last, self.pair(open), depth.checked_sub(1))
        else {
            return false;
        };

        match self.token(start) {
            Some(FireToken::Return) => true,
            Some(FireToken::LeftCurlyBrace) => self.never_ends_at(start, depth),

            Some(FireToken::If) => self.branches.get(&start).is_some_and(|branches| {
                branches.has_else
                    && branches
                        .blocks
                        .iter()
                        .all(|open| self.never_ends_at(*open, depth))
            }),

            Some(FireToken::Identifier(name)) => {
                let is_call = matches!(self.token(start + 1), Some(FireToken::LeftParenthesis))
                    && self.pair(start + 1).is_some_and(|close| {
                        close + 1 == end
                            || close + 2 == end
                                && matches!(self.token(close + 1), Some(FireToken::Semicolon))
                    });

                name == "throw" && is_call && self.find("throw", start).is_none()
            }

            _ => false,
        }
    }
}

/// The documentation comments: those alone in their lines.
struct LineComments<'a> {
    /// `///`, without the slashes, by line.
    outer: HashMap<usize, &'a str>,

    /// `//!` before any code, in order.
    inner: Vec<(usize, &'a str)>,
}

impl<'a> LineComments<'a> {
    fn new(comments: &'a [FireComment], tokens: &[FirePositionedToken]) -> Self {
        let mut outer = HashMap::new();
        let mut inner = Vec::new();

        let first_code = tokens.first().map(|token| token.position.line);

        for comment in comments {
            let line = comment.position.line;

            // After a `//` there is no code, so any in the line is before.
            let next = tokens.partition_point(|token| token.position.line <= line);

            if next
                .checked_sub(1)
                .is_some_and(|last| tokens[last].position.line == line)
            {
                continue;
            }

            let text = &comment.text;

            if let Some(text) = text.strip_prefix("///") {
                if !text.starts_with('/') {
                    outer.insert(line, text.strip_prefix(' ').unwrap_or(text));
                }
            } else if let Some(text) = text.strip_prefix("//!")
                && first_code.is_none_or(|first| line < first)
            {
                inner.push((line, text.strip_prefix(' ').unwrap_or(text)));
            }
        }

        Self { outer, inner }
    }

    /// The `///` lines right above `line`.
    fn above(&self, line: usize) -> Option<String> {
        let mut lines: Vec<&str> = (1..line)
            .rev()
            .map_while(|line| self.outer.get(&line).copied())
            .collect();

        lines.reverse();

        documentation(&lines)
    }

    fn top(&self) -> Option<String> {
        let mut lines = Vec::new();
        let mut last = None;

        for &(line, text) in &self.inner {
            // Apart in the file, apart in the text.
            if last.is_some_and(|last| last + 1 < line) {
                lines.push("");
            }

            lines.push(text);
            last = Some(line);
        }

        documentation(&lines)
    }
}

fn documentation(lines: &[&str]) -> Option<String> {
    let text = lines.join("\n");

    (!text.trim().is_empty()).then_some(text)
}

fn is_first_in_line(tokens: &[FirePositionedToken], index: usize) -> bool {
    match (index.checked_sub(1), tokens.get(index)) {
        (Some(before), Some(token)) => tokens[before].position.line != token.position.line,
        _ => true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    /// Statements: the file, a function, an `if`...
    Block,
    ModBody,
    TypeBody,

    /// The arms of a `match`.
    MatchBody,

    /// `for (...; ...; ...)`.
    ForParens,

    Paren,
    Bracket,

    /// `{k = v}`
    Map,

    /// `T:{x = v}`
    Object,
}

impl FrameKind {
    fn has_statements(self) -> bool {
        matches!(
            self,
            Self::Block | Self::ModBody | Self::TypeBody | Self::MatchBody | Self::ForParens
        )
    }

    fn is_brace(self) -> bool {
        !matches!(self, Self::Paren | Self::Bracket | Self::ForParens)
    }
}

/// What the end of a frame means outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// The expression goes on; whether it can end there.
    Expression(bool),

    /// The statement ends, unless it is an `if` and an `else` follows.
    Statement,
}

/// An open bracket, or the file.
struct Frame {
    kind: FrameKind,
    after: After,

    /// The bracket.
    open: usize,

    /// The `type` or `mod` this is the body of.
    owner: Option<usize>,

    /// The function of the code in it.
    function: usize,

    /// If this is the body of a function: its number.
    body_of: Option<usize>,

    statement: Option<Statement>,

    /// Whether the expression read so far could end here. It tells the `{` of
    /// a map from the one of a block, and `a plus b` from `a.b`.
    complete: bool,

    /// The names that are visible up to its end.
    names: Vec<usize>,

    /// The innermost frame with statements, which may be this one.
    statements: usize,

    /// How many `(` and `[` are open since the last `{`, this one included:
    /// a `)` or `]` with none to close is found without looking for it.
    parens: usize,
    brackets: usize,

    /// How many `{` are open, this one included.
    braces: usize,

    /// In a `T:{x = 1}`, the name of the field being read and where its value starts.
    field: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatementKind {
    /// `var` or `const`.
    Names,

    /// It starts with an expression: it may be an assignment or an `as`
    /// declaration.
    Expression,
    If,
    Match,
    For,
    Return,
    Other,
}

struct Statement {
    kind: StatementKind,
    start: usize,

    /// The names it declares.
    names: Vec<usize>,

    /// Where the value being read starts, and how many came before it.
    value: Option<usize>,
    values: usize,

    /// The commas of a list of targets: `a, b = 1, 2;`.
    commas: Vec<usize>,

    /// After the `=` or the `as`, there is no other.
    settled: bool,

    /// There was a `try`, whose `else` starts no block.
    has_try: bool,

    /// There was a block: an `else` is the one of an `if`.
    had_block: bool,

    /// Names that are only visible in the block to come.
    inner: Vec<usize>,

    /// Names of `for (var i...)`, visible up to the end.
    outer: Vec<usize>,

    /// The assignments that it is, one for each target. `None` for `v[0]`.
    targets: Vec<Option<usize>>,

    /// Where what a `for each` goes through starts.
    through: Option<usize>,

    /// If it is an `if`.
    branches: Branches,
}

impl Statement {
    fn new(kind: StatementKind, start: usize) -> Self {
        Self {
            kind,
            start,
            names: Vec::new(),
            value: None,
            values: 0,
            commas: Vec::new(),
            settled: false,
            has_try: false,
            had_block: false,
            inner: Vec::new(),
            outer: Vec::new(),
            targets: Vec::new(),
            through: None,
            branches: Branches::default(),
        }
    }
}

struct Builder<'a> {
    tokens: &'a [FirePositionedToken],
    index: AxolIndex,

    /// Never empty: the first one is the file.
    frames: Vec<Frame>,
}

impl<'a> Builder<'a> {
    fn new(tokens: &'a [FirePositionedToken]) -> Self {
        Self {
            tokens,

            index: AxolIndex {
                tokens: Vec::new(),
                symbols: Vec::new(),
                docs: None,
                own_import: false,
                by_name: HashMap::new(),
                pairs: vec![None; tokens.len()],
                marked: vec![false; tokens.len()],
                assigned: Vec::new(),
                attributes: Vec::new(),
                functions: vec![(0, usize::MAX)],
                types: Vec::new(),
                supers: Vec::new(),
                type_items: Vec::new(),
                before_in: Vec::new(),
                assignments: Vec::new(),
                assigned_names: HashSet::new(),
                constructed: Vec::new(),
                returns: Vec::new(),
                each: HashMap::new(),
                last_statements: HashMap::new(),
                branches: HashMap::new(),
                given: OnceCell::new(),
            },

            frames: vec![Frame {
                kind: FrameKind::Block,
                after: After::Statement,
                open: 0,
                owner: None,
                function: 0,
                body_of: None,
                statement: None,
                complete: false,
                names: Vec::new(),
                statements: 0,
                parens: 0,
                brackets: 0,
                braces: 0,
                field: None,
            }],
        }
    }

    fn build(mut self) -> AxolIndex {
        let mut at = 0;

        while at < self.tokens.len() {
            self.interrupt(at);

            let frame = self.frame();

            at = if frame.kind.has_statements() && frame.statement.is_none() {
                self.start_statement(at)
            } else {
                self.expression(at)
            };
        }

        while self.frames.len() > 1 {
            self.pop(at);
        }

        self.end_statement(at, at);
        self.index
    }

    fn get(&self, index: usize) -> Option<&'a FireToken> {
        self.tokens.get(index).map(|token| &token.value)
    }

    fn previous(&self, index: usize) -> Option<&'a FireToken> {
        index.checked_sub(1).and_then(|index| self.get(index))
    }

    fn is_name(&self, index: usize) -> bool {
        matches!(self.get(index), Some(FireToken::Identifier(_)))
    }

    fn is_word(&self, index: usize, word: &str) -> bool {
        matches!(self.get(index), Some(FireToken::Identifier(name)) if name == word)
    }

    fn is_first_in_line(&self, index: usize) -> bool {
        is_first_in_line(self.tokens, index)
    }

    fn frame(&self) -> &Frame {
        &self.frames[self.frames.len() - 1]
    }

    fn frame_mut(&mut self) -> &mut Frame {
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    /// The innermost statement, whatever brackets are open in it.
    fn innermost_statement(&mut self) -> Option<&mut Statement> {
        let index = self.frame().statements;

        self.frames[index].statement.as_mut()
    }

    // Where a statement ends without its `;`.

    /// Ends what is open if the token `at` can only start a statement.
    fn interrupt(&mut self, at: usize) {
        let frame = self.frame();

        if frame
            .statement
            .as_ref()
            .is_some_and(|statement| statement.start == at)
        {
            return;
        }

        if self.is_first_in_line(at) {
            if !self.starts_line(at) {
                return;
            }

            // Brackets that were left open.
            while matches!(self.frame().kind, FrameKind::Paren | FrameKind::Bracket)
                || (self.frame().kind == FrameKind::ForParens && self.frame().statement.is_some())
            {
                self.pop(at);
            }

            // Neither has statements: it was the `{` of a block.
            self.turn_into_block();
        } else if !(self.frame().kind.has_statements() && self.starts_anywhere(at)) {
            return;
        }

        self.end_statement(at, at);
    }

    /// Whether the token, which is the first of its line, starts a statement
    /// whatever comes before it.
    fn starts_line(&self, at: usize) -> bool {
        match self.get(at) {
            Some(FireToken::Type) => self.is_type_declaration(at),

            Some(FireToken::Identifier(name)) => {
                if name == "import"
                    && matches!(self.get(at + 1), Some(FireToken::LeftParenthesis))
                    && !matches!(self.previous(at), Some(FireToken::Dot | FireToken::Colon))
                {
                    // `import("x");` alone does nothing: it is the value of
                    // the line above, as in `var x =`.
                    let is_whole_value =
                        matches!(self.get(at + 2), Some(FireToken::StringLiteral(_)))
                            && matches!(self.get(at + 3), Some(FireToken::RightParenthesis))
                            && !matches!(self.get(at + 4), Some(FireToken::As));

                    return !is_whole_value;
                }

                // `_square:area as area;`. After an operator, as in `var p =`,
                // it is a conversion if it is written further in; in brackets
                // it never is, for there is no `;` there.
                let in_brackets =
                    matches!(self.frame().kind, FrameKind::Paren | FrameKind::Bracket);

                let is_further_in = self.frame().statement.as_ref().is_some_and(|statement| {
                    self.tokens[at].position.column > self.tokens[statement.start].position.column
                });

                (in_brackets || self.frame().complete || !is_further_in) && self.is_alias(at)
            }

            // Not the `else` of a `try`.
            Some(FireToken::Else) => {
                let statement = self.frames[self.frame().statements].statement.as_ref();

                matches!(
                    self.get(at + 1),
                    Some(FireToken::LeftCurlyBrace | FireToken::If)
                ) && statement.is_some_and(|statement| {
                    !statement.has_try
                        && !(statement.kind == StatementKind::If && statement.had_block)
                })
            }

            _ => self.starts_anywhere(at),
        }
    }

    /// `starts_line`, for the words that never are inside an expression.
    fn starts_anywhere(&self, at: usize) -> bool {
        match self.get(at) {
            Some(
                FireToken::Var
                | FireToken::Return
                | FireToken::Match
                | FireToken::For
                | FireToken::While
                | FireToken::Loop
                | FireToken::Break
                | FireToken::Continue,
            ) => true,

            Some(FireToken::Const) => !matches!(self.previous(at), Some(FireToken::As)),
            Some(FireToken::If) => !matches!(self.previous(at), Some(FireToken::Else)),

            // Without a name, a value: `func(a) { }`, `[func, mod]`.
            Some(FireToken::Func | FireToken::Oper | FireToken::Mod) => self.is_named(at),

            _ => false,
        }
    }

    /// Whether the word at `at` has its name after it, in the same line: a
    /// word alone is still being written, and does not name the next line.
    fn is_named(&self, at: usize) -> bool {
        self.is_name(at + 1) && !self.is_first_in_line(at + 1)
    }

    /// Whether `type Name` declares a type, and is not the value of one.
    fn is_type_declaration(&self, at: usize) -> bool {
        if !self.is_named(at) {
            return false;
        }

        if matches!(self.get(at + 2), Some(FireToken::LeftCurlyBrace) | None)
            || self.is_first_in_line(at + 2)
        {
            return true;
        }

        if !matches!(self.get(at + 2), Some(FireToken::Colon)) {
            return false;
        }

        // `type A: B, geo:C {`
        let mut next = at + 3;

        while matches!(
            self.get(next),
            Some(FireToken::Identifier(_) | FireToken::Colon | FireToken::Comma)
        ) {
            if self.is_first_in_line(next) {
                return true;
            }

            next += 1;
        }

        matches!(self.get(next), Some(FireToken::LeftCurlyBrace) | None)
    }

    /// Whether `path as name;` is at `at`.
    fn is_alias(&self, at: usize) -> bool {
        let mut next = at + 1;

        while matches!(self.get(next), Some(FireToken::Colon))
            && self.is_name(next + 1)
            && !self.is_first_in_line(next + 1)
        {
            next += 2;
        }

        matches!(self.get(next), Some(FireToken::As)) && self.is_as_declaration(next)
    }

    /// Whether the `as` at `at` declares names, up to the end of the
    /// statement.
    fn is_as_declaration(&self, at: usize) -> bool {
        let mut next = at + 1;

        if matches!(self.get(next), Some(FireToken::Const)) {
            next += 1;
        }

        loop {
            if !self.is_name(next) || self.is_first_in_line(next) {
                return false;
            }

            next += 1;

            if matches!(self.get(next), Some(FireToken::Colon)) {
                let end = self.hint_end(next + 1, |_, _| true);

                if end == next + 1 {
                    return false;
                }

                next = end;
            }

            if !matches!(self.get(next), Some(FireToken::Comma)) {
                break;
            }

            next += 1;
        }

        match self.get(next) {
            None | Some(FireToken::Semicolon | FireToken::RightCurlyBrace) => true,

            // Without its `;`, right before another statement.
            Some(FireToken::Identifier(_)) => self.is_first_in_line(next),
            Some(FireToken::Type) => self.is_first_in_line(next) && self.is_named(next),
            Some(_) => self.is_first_in_line(next) && self.starts_anywhere(next),
        }
    }

    // Statements.

    fn begin(&mut self, kind: StatementKind, start: usize) {
        let frame = self.frame_mut();

        frame.complete = false;
        frame.statement = Some(Statement::new(kind, start));
    }

    /// Reads the start of a statement. Returns the token to go on from.
    fn start_statement(&mut self, at: usize) -> usize {
        let Some(token) = self.get(at) else {
            return at + 1;
        };

        let is_arm = self.frame().kind == FrameKind::MatchBody;

        if self.frame().kind == FrameKind::TypeBody {
            self.index.type_items.push(at);
        }

        match token {
            FireToken::Semicolon => at + 1,

            FireToken::Const
                if matches!(
                    self.get(at + 1),
                    Some(FireToken::Func | FireToken::Oper | FireToken::Type | FireToken::Mod)
                ) && self.is_named(at + 1) =>
            {
                self.declaration(at, at + 1)
            }

            FireToken::Var | FireToken::Const => self.names(at),

            FireToken::Func | FireToken::Oper | FireToken::Type | FireToken::Mod
                if self.is_named(at) =>
            {
                self.declaration(at, at)
            }

            FireToken::For => {
                self.begin(StatementKind::For, at);

                if self.is_word(at + 1, "each") {
                    self.each(at + 1)
                } else {
                    at + 1
                }
            }

            FireToken::If => {
                self.begin(StatementKind::If, at);
                at + 1
            }

            // The rest of an `if` that something was written in the middle
            // of, or of a `match`.
            FireToken::Else => {
                self.begin(StatementKind::If, at);
                self.block_else(at)
            }

            FireToken::Match => {
                self.begin(StatementKind::Match, at);
                at + 1
            }

            FireToken::Loop => {
                self.begin(StatementKind::Other, at);
                self.frame_mut().complete = true;
                at + 1
            }

            FireToken::While | FireToken::Break | FireToken::Continue => {
                self.begin(StatementKind::Other, at);
                at + 1
            }

            FireToken::Return => {
                self.begin(StatementKind::Return, at);

                if let Some(statement) = &mut self.frame_mut().statement {
                    statement.value = Some(at + 1);
                }

                at + 1
            }

            FireToken::LeftCurlyBrace if !is_arm => {
                self.begin(StatementKind::Other, at);
                self.push(FrameKind::Block, at, After::Statement);
                at + 1
            }

            FireToken::RightCurlyBrace => self.expression(at),

            _ => {
                let kind = if is_arm {
                    StatementKind::Other
                } else {
                    StatementKind::Expression
                };

                self.begin(kind, at);
                self.expression(at)
            }
        }
    }

    /// Ends the statement of the innermost frame, if there is one, before the
    /// token `end`. Its last value ends before `value_end`.
    fn end_statement(&mut self, value_end: usize, end: usize) {
        self.end_value(value_end);

        let frame = self.frame_mut();
        frame.complete = false;

        let Some(statement) = frame.statement.take() else {
            return;
        };

        let (open, kind) = (frame.open, frame.kind);

        if kind == FrameKind::Block {
            self.index
                .last_statements
                .insert(open, (statement.start, end));
        }

        if statement.kind == StatementKind::If {
            self.index
                .branches
                .insert(statement.start, statement.branches);
        }

        for target in statement.targets.iter().skip(statement.values).flatten() {
            let assignment = &mut self.index.assignments[*target];

            // `a, b = 1;`. The other operators need all the values.
            if matches!(
                self.tokens[assignment.operator].value,
                FireToken::Equals | FireToken::DoublePlus | FireToken::DoubleMinus
            ) {
                assignment.given = AxolGiven::Nothing;
            }
        }

        for (position, name) in statement.names.into_iter().enumerate() {
            let symbol = &mut self.index.symbols[name];

            symbol.given = match symbol.value {
                Some(value) => AxolGiven::Value(value),
                None if statement.settled && position < statement.values => AxolGiven::Incomplete,
                None => AxolGiven::Nothing,
            };

            symbol.tokens = (statement.start, end);

            // A name is not visible in its own value.
            if let AxolScope::Tokens { from, .. } = &mut symbol.scope {
                *from = end;
            }
        }

        for name in statement.outer {
            self.hide(name, end);
        }
    }

    /// Ends the value being read, and gives it to its name.
    fn end_value(&mut self, end: usize) {
        let frame = self.frame_mut();

        let Some(statement) = &mut frame.statement else {
            return;
        };

        if let Some(start) = statement.value.take() {
            let name = statement.names.get(statement.values).copied();
            let target = statement.targets.get(statement.values).copied().flatten();

            statement.values += 1;

            if statement.kind == StatementKind::Return {
                let function = frame.function;

                let given = if start < end {
                    AxolGiven::Value((start, end))
                } else {
                    AxolGiven::Nothing
                };

                self.index.returns.push((function, given));
                return;
            }

            if let Some(target) = target
                && start < end
            {
                self.index.assignments[target].given = AxolGiven::Value((start, end));
            }

            if let Some(name) = name
                && start < end
            {
                self.index.symbols[name].value = Some((start, end));
            }
        }
    }

    /// The scope of `name` ends before `end`.
    fn hide(&mut self, name: usize, end: usize) {
        if let AxolScope::Tokens { to, .. } = &mut self.index.symbols[name].scope {
            *to = end;
        }
    }

    // Declarations.

    /// Adds the name at `token`, as one of the innermost frame.
    fn declare(&mut self, token: usize, kind: AxolSymbolKind, constant: bool) -> usize {
        let is_file = self.frames.len() == 1;
        let frame = self.frame();
        let owner = frame.owner;

        let (kind, scope) = match (frame.kind, kind) {
            (FrameKind::TypeBody, AxolSymbolKind::Var | AxolSymbolKind::Const) => {
                (AxolSymbolKind::Field, AxolScope::Member)
            }

            (FrameKind::TypeBody, AxolSymbolKind::Func) => {
                (AxolSymbolKind::Method, AxolScope::Member)
            }

            (FrameKind::TypeBody | FrameKind::ModBody, kind) => (kind, AxolScope::Member),
            (_, kind) if is_file => (kind, AxolScope::File),

            (_, kind) => (
                kind,
                AxolScope::Tokens {
                    from: usize::MAX,
                    to: usize::MAX,
                },
            ),
        };

        let symbol = self.symbol(token, kind, scope, owner);

        self.index.symbols[symbol].constant = constant;
        self.frame_mut().names.push(symbol);
        symbol
    }

    fn symbol(
        &mut self,
        token: usize,
        kind: AxolSymbolKind,
        scope: AxolScope,
        parent: Option<usize>,
    ) -> usize {
        let name = match self.get(token) {
            Some(FireToken::Identifier(name)) => name.clone(),
            _ => String::new(),
        };

        self.index.symbols.push(AxolSymbol {
            name,
            kind,
            token,
            tokens: (token, token + 1),
            header: None,
            body: None,
            scope,
            function: self.frame().function,
            parent,
            constant: false,
            from_as: false,
            variadic: false,
            hint: None,
            returns: None,
            supers: Vec::new(),
            value: None,
            given: AxolGiven::Nothing,
            docs: None,
        });

        self.index.symbols.len() - 1
    }

    /// `var a: T, b = x, y;`, from the `var` or `const`.
    fn names(&mut self, at: usize) -> usize {
        self.begin(StatementKind::Names, at);

        let constant = matches!(self.get(at), Some(FireToken::Const));

        let kind = if constant {
            AxolSymbolKind::Const
        } else {
            AxolSymbolKind::Var
        };

        if !self.is_named(at) {
            return at + 1;
        }

        let next = self.name_list(at + 1, kind, constant);

        if matches!(self.get(next), Some(FireToken::Equals)) {
            if let Some(statement) = &mut self.frame_mut().statement {
                statement.value = Some(next + 1);
                statement.settled = true;
            }

            return next + 1;
        }

        next
    }

    /// `a: T, b`: declares each one. Returns the token after them.
    fn name_list(&mut self, at: usize, kind: AxolSymbolKind, constant: bool) -> usize {
        let mut next = at;

        while self.is_name(next) {
            // The next line, after a comma that has nothing yet.
            if next > at && self.is_first_in_line(next) && self.starts_line(next) {
                break;
            }

            let symbol = self.declare(next, kind, constant);

            if let Some(statement) = &mut self.frame_mut().statement {
                statement.names.push(symbol);
            }

            next = self.name_hint(next + 1, symbol);

            if !matches!(self.get(next), Some(FireToken::Comma)) {
                break;
            }

            next += 1;
        }

        next
    }

    /// Reads the `: T` of a name, if there is one.
    fn name_hint(&mut self, at: usize, symbol: usize) -> usize {
        if !matches!(self.get(at), Some(FireToken::Colon)) {
            return at;
        }

        self.index.marked[at] = true;

        let end = self.hint(at + 1);

        if end > at + 1 {
            self.index.symbols[symbol].hint = Some((at + 1, end));
        }

        end
    }

    /// Reads a type hint, and returns the token after it.
    fn hint(&mut self, at: usize) -> usize {
        let end = self.hint_end(at, Self::starts_line);
        let mut open = Vec::new();

        for index in at..end {
            match self.get(index) {
                Some(FireToken::LeftBracket) => open.push(index),

                Some(FireToken::RightBracket) => {
                    if let Some(start) = open.pop() {
                        self.join(start, index);
                    }
                }

                _ => {}
            }
        }

        self.index.types.push((at, end));
        end
    }

    /// The token after a type hint: `int|geo:Point|map[string -> vec[int]]`.
    /// Outside brackets, it also ends at the first token of a line where
    /// `is_end` says so. `starts_line` may call this one, so that one must
    /// not be `starts_line` again.
    fn hint_end(&self, at: usize, is_end: fn(&Self, usize) -> bool) -> usize {
        let mut next = at;
        let mut depth = 0usize;

        // Whether a type is next, and not what goes between two.
        let mut expected = true;

        loop {
            let Some(token) = self.get(next) else {
                return next;
            };

            if self.is_first_in_line(next)
                && (is_end(self, next) && depth == 0 || self.starts_anywhere(next))
            {
                return next;
            }

            match token {
                token if expected && is_type_word(token) => {
                    expected = false;

                    while matches!(token, FireToken::Identifier(_))
                        && matches!(self.get(next + 1), Some(FireToken::Colon))
                        && self.is_name(next + 2)
                    {
                        next += 2;
                    }
                }

                FireToken::Pipe if !expected => expected = true,
                FireToken::Arrow if !expected && depth > 0 => expected = true,

                FireToken::LeftBracket
                    if !expected
                        && matches!(self.previous(next), Some(FireToken::Vec | FireToken::Map)) =>
                {
                    depth += 1;
                    expected = true;
                }

                FireToken::RightBracket if depth > 0 => {
                    depth -= 1;
                    expected = false;
                }

                _ => return next,
            }

            next += 1;
        }
    }

    /// `func f(a) -> T {`, `type T: A {`..., whose word is at `word`. The
    /// statement starts at `start`, where there may be a `const`.
    fn declaration(&mut self, start: usize, word: usize) -> usize {
        self.begin(StatementKind::Other, start);

        let kind = match self.get(word) {
            Some(FireToken::Func) => AxolSymbolKind::Func,
            Some(FireToken::Oper) => AxolSymbolKind::Oper,
            Some(FireToken::Type) => AxolSymbolKind::Type,
            _ => AxolSymbolKind::Mod,
        };

        let symbol = self.declare(word + 1, kind, start != word);

        if let Some(statement) = &mut self.frame_mut().statement {
            statement.names.push(symbol);
        }

        let next = self.header(start, word, word + 2, Some(symbol), After::Statement);

        // No body yet.
        if !matches!(self.get(next - 1), Some(FireToken::LeftCurlyBrace)) {
            self.end_statement(next, next);
        }

        next
    }

    /// Reads what comes before the body of a `func`, `oper`, `type` or `mod`
    /// whose word is at `word`, from the token `at`, and opens the body, if
    /// it is there.
    fn header(
        &mut self,
        start: usize,
        word: usize,
        at: usize,
        symbol: Option<usize>,
        after: After,
    ) -> usize {
        let mut next = at;
        let mut params = Vec::new();

        let body = match self.get(word) {
            Some(FireToken::Func | FireToken::Oper) => {
                if matches!(self.get(next), Some(FireToken::LeftParenthesis)) {
                    next = self.params(next, symbol, &mut params);
                }

                if matches!(self.get(next), Some(FireToken::Arrow)) {
                    let end = self.hint(next + 1);

                    if let Some(symbol) = symbol
                        && end > next + 1
                    {
                        self.index.symbols[symbol].returns = Some((next + 1, end));
                    }

                    next = end;
                }

                FrameKind::Block
            }

            Some(FireToken::Type) => {
                if matches!(self.get(next), Some(FireToken::Colon)) {
                    self.index.marked[next] = true;
                    next = self.supers(next + 1, symbol);
                }

                FrameKind::TypeBody
            }

            _ => FrameKind::ModBody,
        };

        if let Some(symbol) = symbol {
            self.index.symbols[symbol].header = Some((start, next));
        }

        if !matches!(self.get(next), Some(FireToken::LeftCurlyBrace)) {
            return next;
        }

        if let Some(symbol) = symbol {
            self.index.symbols[symbol].body = Some(next);
        }

        self.push(body, next, after);

        let owner = (body != FrameKind::Block).then_some(symbol).flatten();
        let is_function = body == FrameKind::Block;

        if is_function {
            self.index.functions.push((next, usize::MAX));
        }

        let function = self.index.functions.len() - 1;
        let frame = self.frame_mut();

        frame.owner = owner;

        if is_function {
            frame.function = function;
            frame.body_of = Some(function);
            frame.names.extend(&params);

            for param in params {
                let param = &mut self.index.symbols[param];

                param.function = function;
                param.scope = AxolScope::Tokens {
                    from: next,
                    to: usize::MAX,
                };
            }
        }

        next + 1
    }

    /// `(a: T, b...)`, from its `(`. A name that is followed by anything else
    /// is already what comes after an incomplete list.
    fn params(&mut self, open: usize, function: Option<usize>, params: &mut Vec<usize>) -> usize {
        let mut next = open + 1;

        loop {
            if self.is_first_in_line(next) && self.starts_line(next) {
                return next;
            }

            if matches!(self.get(next), Some(FireToken::RightParenthesis)) {
                self.join(open, next);
                return next + 1;
            }

            // Alone at the end of a line, it is one if there is something of the
            // list before it.
            let is_param = self.is_name(next)
                && (matches!(
                    self.get(next + 1),
                    None | Some(
                        FireToken::Comma
                            | FireToken::Colon
                            | FireToken::TripleDot
                            | FireToken::RightParenthesis
                    )
                ) || self.is_first_in_line(next + 1) && !self.is_first_in_line(next));

            if !is_param || (self.is_first_in_line(next) && self.is_other_line(next)) {
                return next;
            }

            let param = self.symbol(
                next,
                AxolSymbolKind::Param,
                AxolScope::Tokens { from: 0, to: 0 },
                function,
            );

            params.push(param);
            next += 1;

            if matches!(self.get(next), Some(FireToken::TripleDot)) {
                self.index.symbols[param].variadic = true;
                next += 1;
            }

            next = self.name_hint(next, param);
            self.index.symbols[param].tokens.1 = next;

            match self.get(next) {
                Some(FireToken::Comma) => next += 1,
                Some(FireToken::RightParenthesis) => {}
                _ => return next,
            }
        }
    }

    /// Whether the line of a list of parameters that starts at `at` is
    /// already something else: `io:println(1);` or `a:b as c;`.
    fn is_other_line(&self, at: usize) -> bool {
        matches!(self.get(at + 1), Some(FireToken::Colon))
            && !matches!(
                self.get(self.hint_end(at + 2, Self::starts_line)),
                None | Some(FireToken::Comma | FireToken::RightParenthesis)
            )
    }

    /// `A, geo:B`, after the `:` of a type.
    fn supers(&mut self, at: usize, symbol: Option<usize>) -> usize {
        let mut next = at;

        while self.is_name(next) && !(self.is_first_in_line(next) && self.starts_line(next)) {
            let start = next;
            next += 1;

            while matches!(self.get(next), Some(FireToken::Colon)) && self.is_name(next + 1) {
                next += 2;
            }

            if let Some(symbol) = symbol {
                self.index.symbols[symbol].supers.push((start, next));
            }

            if !matches!(self.get(next), Some(FireToken::Comma)) {
                break;
            }

            next += 1;
        }

        self.index.types.push((at, next));
        self.index.supers.push((at, next));
        next
    }

    /// `each i, v in`, from the `each`.
    fn each(&mut self, at: usize) -> usize {
        self.index.marked[at] = true;

        let mut next = at + 1;

        while self.is_name(next) && !self.is_first_in_line(next) && !self.is_word(next, "in") {
            let symbol = self.symbol(
                next,
                AxolSymbolKind::Each,
                AxolScope::Tokens { from: 0, to: 0 },
                None,
            );

            self.index.symbols[symbol].constant = true;

            if let Some(statement) = &mut self.frame_mut().statement {
                statement.inner.push(symbol);
            }

            next = self.name_hint(next + 1, symbol);
            self.index.symbols[symbol].tokens.1 = next;

            if !matches!(self.get(next), Some(FireToken::Comma)) {
                break;
            }

            next += 1;
        }

        if self.is_word(next, "in") && !self.is_first_in_line(next) {
            self.index.marked[next] = true;
            next += 1;

            if let Some(statement) = &mut self.frame_mut().statement {
                statement.through = Some(next);
            }
        } else {
            self.index.before_in.push(next);
        }

        next
    }

    /// The names of `value as [const] a, b;`, from the `as`.
    fn as_names(&mut self, at: usize) -> usize {
        let constant = matches!(self.get(at + 1), Some(FireToken::Const));

        let kind = if constant {
            AxolSymbolKind::Const
        } else {
            AxolSymbolKind::Var
        };

        let first = self.index.symbols.len();
        let next = self.name_list(at + 1 + usize::from(constant), kind, constant);

        for symbol in &mut self.index.symbols[first..] {
            symbol.from_as = true;
        }

        if let Some(statement) = &mut self.frame_mut().statement {
            let value = (statement.start, at);

            statement.settled = true;
            self.index.symbols[first].value = Some(value);
        }

        next
    }

    // Brackets.

    fn join(&mut self, open: usize, close: usize) {
        self.index.pairs[open] = Some(close);
        self.index.pairs[close] = Some(open);
    }

    fn push(&mut self, kind: FrameKind, open: usize, after: After) {
        let around = self.frame();
        let function = around.function;

        let statements = if kind.has_statements() {
            self.frames.len()
        } else {
            around.statements
        };

        let (parens, brackets) = match kind {
            FrameKind::Paren | FrameKind::ForParens => (around.parens + 1, around.brackets),
            FrameKind::Bracket => (around.parens, around.brackets + 1),
            _ => (0, 0),
        };

        let braces = around.braces + usize::from(kind.is_brace());

        self.frames.push(Frame {
            kind,
            after,
            open,
            owner: None,
            function,
            body_of: None,
            statement: None,
            complete: false,
            names: Vec::new(),
            statements,
            parens,
            brackets,
            braces,
            field: None,
        });
    }

    /// Closes the innermost frame before the token `end`. The file is never
    /// closed.
    fn pop(&mut self, end: usize) {
        self.end_statement(end, end);
        self.end_field(end);

        if self.frames.len() == 1 {
            return;
        }

        let Some(frame) = self.frames.pop() else {
            return;
        };

        if let Some(function) = frame.body_of {
            self.index.functions[function].1 = end;
        }

        if frame.kind == FrameKind::ForParens
            && let Some(statement) = &mut self.frame_mut().statement
        {
            statement.outer.extend(frame.names);
            return;
        }

        for name in frame.names {
            self.hide(name, end);
        }
    }

    /// Ends the value of a field of a `T:{x = 1}`, if one is being read.
    fn end_field(&mut self, end: usize) {
        if let Some((name, start)) = self.frame_mut().field.take() {
            self.index.constructed.push((name, (start, end)));
        }
    }

    /// The innermost frame has statements after all.
    fn turn_into_block(&mut self) {
        let index = self.frames.len() - 1;
        let frame = self.frame_mut();

        if matches!(frame.kind, FrameKind::Map | FrameKind::Object) {
            frame.kind = FrameKind::Block;
            frame.complete = false;
            frame.field = None;
            frame.statements = index;
        }
    }

    /// Closes the innermost bracket that `is_open` accepts, with those left
    /// open in it. The caller knows that there is one.
    fn close(&mut self, at: usize, is_open: fn(FrameKind) -> bool) -> After {
        while !is_open(self.frame().kind) {
            self.pop(at);
        }

        let frame = self.frame();
        let after = frame.after;

        self.join(frame.open, at);
        self.pop(at);

        after
    }

    fn close_brace(&mut self, at: usize) -> usize {
        // It closes nothing.
        if self.frame().braces == 0 {
            while self.frames.len() > 1 {
                self.pop(at);
            }

            self.end_statement(at, at);
            return at + 1;
        }

        match self.close(at, FrameKind::is_brace) {
            After::Expression(complete) => self.frame_mut().complete = complete,

            After::Statement => {
                let has_else = matches!(self.get(at + 1), Some(FireToken::Else));

                match &mut self.frame_mut().statement {
                    Some(statement) if statement.kind == StatementKind::If && has_else => {
                        statement.had_block = true;
                    }

                    _ => self.end_statement(at + 1, at + 1),
                }
            }
        }

        at + 1
    }

    fn open_brace(&mut self, at: usize) -> usize {
        let is_object =
            matches!(self.previous(at), Some(FireToken::Colon)) && !self.index.marked[at - 1];

        let frame = self.frame_mut();
        let complete = frame.complete;

        if is_object || !complete {
            let kind = if is_object {
                FrameKind::Object
            } else {
                FrameKind::Map
            };

            self.push(kind, at, After::Expression(true));
            return at + 1;
        }

        if !frame.kind.has_statements() {
            self.push(FrameKind::Block, at, After::Expression(true));
            return at + 1;
        }

        let mut kind = FrameKind::Block;
        let mut names = Vec::new();

        if let Some(statement) = &mut frame.statement {
            if statement.kind == StatementKind::Match {
                kind = FrameKind::MatchBody;
            }

            if statement.kind == StatementKind::If {
                statement.branches.blocks.push(at);
            }

            names = std::mem::take(&mut statement.inner);

            if let Some(start) = statement.through.take() {
                for (position, name) in names.iter().enumerate() {
                    let each = AxolEach {
                        through: (start, at),
                        position,
                        count: names.len(),
                    };

                    self.index.each.insert(*name, each);
                }
            }
        }

        self.push(kind, at, After::Statement);

        for name in names {
            self.index.symbols[name].scope = AxolScope::Tokens {
                from: at,
                to: usize::MAX,
            };
            self.frame_mut().names.push(name);
        }

        at + 1
    }

    /// The `else` of an `if` or a `match`.
    fn block_else(&mut self, at: usize) -> usize {
        match self.get(at + 1) {
            Some(FireToken::LeftCurlyBrace) => {
                if let Some(statement) = &mut self.frame_mut().statement {
                    statement.branches.blocks.push(at + 1);
                    statement.branches.has_else = true;
                }

                self.push(FrameKind::Block, at + 1, After::Statement);
                at + 2
            }

            Some(FireToken::If) => {
                self.frame_mut().complete = false;
                at + 2
            }

            _ => at + 1,
        }
    }

    // Expressions.

    /// Reads one token of an expression, or a whole header if it is a `func`,
    /// `type` or `mod` there. Returns the token to go on from.
    fn expression(&mut self, at: usize) -> usize {
        let Some(token) = self.get(at) else {
            return at + 1;
        };

        let in_statement = self.frame().kind.has_statements();
        let complete = self.frame().complete;
        let next = self.get(at + 1);

        self.frame_mut().complete = match token {
            FireToken::Semicolon => {
                while matches!(self.frame().kind, FrameKind::Paren | FrameKind::Bracket) {
                    self.pop(at);
                }

                self.turn_into_block();
                self.end_statement(at, at + 1);
                return at + 1;
            }

            FireToken::LeftCurlyBrace => return self.open_brace(at),
            FireToken::RightCurlyBrace => return self.close_brace(at),

            FireToken::LeftParenthesis => {
                let is_for = matches!(self.previous(at), Some(FireToken::For));

                let kind = if is_for && in_statement {
                    FrameKind::ForParens
                } else {
                    FrameKind::Paren
                };

                self.push(kind, at, After::Expression(true));
                return at + 1;
            }

            FireToken::LeftBracket => {
                self.push(FrameKind::Bracket, at, After::Expression(true));
                return at + 1;
            }

            FireToken::RightParenthesis | FireToken::RightBracket => {
                let frame = self.frame();

                // One that closes nothing is ignored. It never closes what is
                // outside a `{`.
                if matches!(token, FireToken::RightParenthesis) {
                    if frame.parens > 0 {
                        self.close(at, |kind| {
                            matches!(kind, FrameKind::Paren | FrameKind::ForParens)
                        });
                        self.frame_mut().complete = true;
                    }
                } else if frame.brackets > 0 {
                    self.close(at, |kind| kind == FrameKind::Bracket);
                    self.frame_mut().complete = true;
                }

                return at + 1;
            }

            FireToken::Comma => {
                if in_statement {
                    self.end_value(at);

                    if let Some(statement) = &mut self.frame_mut().statement {
                        if statement.kind == StatementKind::Names || !statement.targets.is_empty() {
                            statement.value = Some(at + 1);
                        } else if !statement.settled {
                            statement.commas.push(at);
                        }
                    }
                }

                self.end_field(at);
                false
            }

            FireToken::Equals
            | FireToken::PlusEquals
            | FireToken::MinusEquals
            | FireToken::AsteriskEquals
            | FireToken::DoubleAsteriskEquals
            | FireToken::SlashEquals
            | FireToken::PercentEquals
            | FireToken::DoublePlus
            | FireToken::DoubleMinus => {
                if in_statement {
                    self.assignment(at);
                } else if matches!(token, FireToken::Equals) {
                    self.field(at);
                }

                matches!(token, FireToken::DoublePlus | FireToken::DoubleMinus)
            }

            FireToken::As => {
                let may_declare = in_statement
                    && self.frame().statement.as_ref().is_some_and(|statement| {
                        statement.kind == StatementKind::Expression
                            && !statement.settled
                            && statement.commas.is_empty()
                            && statement.start < at
                    });

                if may_declare && self.is_as_declaration(at) {
                    return self.as_names(at);
                }

                false
            }

            FireToken::Func | FireToken::Oper
                if matches!(next, Some(FireToken::LeftParenthesis)) =>
            {
                // `a oper(l, r) { } b`: between two values.
                let is_infix = matches!(token, FireToken::Oper) && complete;

                return self.literal(at, !is_infix);
            }

            FireToken::Type
                if matches!(next, Some(FireToken::Colon | FireToken::LeftCurlyBrace)) =>
            {
                return self.literal(at, true);
            }

            FireToken::Mod if matches!(next, Some(FireToken::LeftCurlyBrace)) => {
                return self.literal(at, true);
            }

            // `type Point`: the name is still to come.
            FireToken::Type => false,

            FireToken::Identifier(_) => match self.previous(at) {
                Some(FireToken::Dot) => true,
                Some(FireToken::Colon) => complete,
                // After a value, it is an operation: `a plus b`.
                _ => !complete,
            },

            FireToken::Dot | FireToken::Colon => complete,

            FireToken::Try => {
                if let Some(statement) = self.innermost_statement() {
                    statement.has_try = true;
                }

                false
            }

            FireToken::Else => {
                let of_if = in_statement
                    && self.frame().statement.as_ref().is_some_and(|statement| {
                        statement.kind == StatementKind::If && statement.had_block
                    });

                if of_if {
                    return self.block_else(at);
                }

                false
            }

            FireToken::TripleDot
            | FireToken::IntLiteral(_)
            | FireToken::UintLiteral(_)
            | FireToken::ByteLiteral(_)
            | FireToken::Float32Literal(_)
            | FireToken::Float64Literal(_)
            | FireToken::StringLiteral(_)
            | FireToken::True
            | FireToken::False => true,

            token => is_type_word(token),
        };

        at + 1
    }

    /// A `func`, `oper`, `type` or `mod` that is a value. If it is the one of
    /// a name, what is in it belongs to that name.
    fn literal(&mut self, at: usize, complete: bool) -> usize {
        let frame = self.frame();

        let name = frame
            .statement
            .as_ref()
            .filter(|statement| frame.kind.has_statements() && statement.value == Some(at))
            .and_then(|statement| statement.names.get(statement.values).copied());

        let next = self.header(at, at, at + 1, name, After::Expression(complete));

        if !matches!(self.get(next - 1), Some(FireToken::LeftCurlyBrace)) {
            self.frame_mut().complete = complete;
        }

        next
    }

    /// Notes the field that gets a value with the `=` at `at`, in a `T:{x = 1}`.
    fn field(&mut self, at: usize) {
        let frame = self.frame();

        let is_first =
            at >= 2 && (frame.open == at - 2 || matches!(self.get(at - 2), Some(FireToken::Comma)));

        if frame.kind == FrameKind::Object
            && frame.field.is_none()
            && is_first
            && self.is_name(at - 1)
        {
            self.frame_mut().field = Some((at - 1, at + 1));
        }
    }

    /// Notes the targets of the assignment at `at`.
    fn assignment(&mut self, at: usize) {
        let Some(statement) = &mut self.frame_mut().statement else {
            return;
        };

        if statement.kind != StatementKind::Expression || statement.settled {
            return;
        }

        statement.settled = true;

        let start = statement.start;
        let mut ends = std::mem::take(&mut statement.commas);
        ends.push(at);

        let has_values = !matches!(
            self.get(at),
            Some(FireToken::DoublePlus | FireToken::DoubleMinus)
        );

        let mut targets = Vec::with_capacity(ends.len());

        for end in ends {
            let mut first = end;

            // Back through `a:b`.
            while first > start && self.is_name(first - 1) {
                first -= 1;

                if first > start && matches!(self.get(first - 1), Some(FireToken::Colon)) {
                    first -= 1;
                } else {
                    break;
                }
            }

            let is_attribute =
                first > start && matches!(self.previous(first), Some(FireToken::Dot));

            let target = if is_attribute && first < end {
                self.index.attributes.push(end - 1);
                Some((end - 1, end))
            } else if first < end && self.is_name(first) && !is_attribute {
                self.index.assigned.push((first, end));
                Some((first, end))
            } else {
                None
            };

            targets.push(target.map(|target| {
                self.index.assignments.push(AxolAssignment {
                    target,
                    is_attribute,
                    operator: at,
                    given: AxolGiven::Incomplete,
                });

                self.index.assignments.len() - 1
            }));
        }

        if let Some(statement) = &mut self.frame_mut().statement {
            statement.targets = targets;
            statement.value = has_values.then_some(at + 1);
        }
    }
}

/// Whether the token can be a whole type.
fn is_type_word(token: &FireToken) -> bool {
    matches!(
        token,
        FireToken::Identifier(_)
            | FireToken::Nil
            | FireToken::Int
            | FireToken::Uint
            | FireToken::Float32
            | FireToken::Float64
            | FireToken::String
            | FireToken::Byte
            | FireToken::Bool
            | FireToken::Any
            | FireToken::Type
            | FireToken::Mod
            | FireToken::Func
            | FireToken::Oper
            | FireToken::Thread
            | FireToken::Vec
            | FireToken::Map
    )
}
