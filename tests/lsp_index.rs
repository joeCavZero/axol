//! What the language server sees in a file, compared with Fire's parser: on
//! the files of the repository, and on them with something incomplete in the
//! middle.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use axol::lsp::index::{AxolIndex, AxolScope, AxolSymbolKind};
use common::{examples_dir, fire_files, manifest_dir};
use fire::lexer::lex_source;
use fire::parser::*;
use fire::prelude::*;

/// Line and column of a name.
type Place = (usize, usize);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Declared {
    name: String,
    kind: AxolSymbolKind,
    constant: bool,

    /// Visible in the whole file.
    global: bool,

    /// The name of the type, module or function it is a part of.
    parent: Option<Place>,
    hint: bool,
    value: bool,
    returns: bool,
    supers: usize,
}

type Declarations = BTreeMap<Place, Declared>;

fn from_index(text: &str) -> Declarations {
    let index = AxolIndex::new(text);

    let place = |token: usize| {
        let position = &index.tokens[token].position;
        (position.line, position.column.unwrap_or(0))
    };

    index
        .symbols
        .iter()
        .map(|symbol| {
            (
                place(symbol.token),
                Declared {
                    name: symbol.name.clone(),
                    kind: symbol.kind,
                    constant: symbol.constant,
                    global: symbol.scope == AxolScope::File,
                    parent: symbol
                        .parent
                        .map(|parent| place(index.symbols[parent].token)),
                    hint: symbol.hint.is_some(),
                    value: symbol.value.is_some(),
                    returns: symbol.returns.is_some(),
                    supers: symbol.supers.len(),
                },
            )
        })
        .collect()
}

/// The same, from the tree of Fire's parser.
#[derive(Default)]
struct Walker {
    found: Declarations,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    File,
    Module,
    Local,
}

fn place_of(name: &FirePositioned<String>) -> Place {
    (name.position.line, name.position.column.unwrap_or(0))
}

fn is_constant<T>(binded: &FireBinded<T>) -> bool {
    matches!(binded, FireBinded::Immutable(_))
}

impl Walker {
    fn add(&mut self, name: &FirePositioned<String>, kind: AxolSymbolKind) -> &mut Declared {
        self.found
            .entry(place_of(name))
            .or_insert_with(|| Declared {
                name: name.value.clone(),
                kind,
                constant: false,
                global: false,
                parent: None,
                hint: false,
                value: false,
                returns: false,
                supers: 0,
            })
    }

    fn declaration(
        &mut self,
        declaration: &FireBinded<FireDeclaration>,
        level: Level,
        parent: Option<Place>,
    ) {
        let constant = is_constant(declaration);
        let global = level == Level::File;

        let name = match declaration.value() {
            FireDeclaration::Var(list) => {
                let list = &list.value;

                let kind = if constant {
                    AxolSymbolKind::Const
                } else {
                    AxolSymbolKind::Var
                };

                for (index, name) in list.names.iter().enumerate() {
                    let value = list.value_at(index);
                    let declared = self.add(&name.name, kind);

                    declared.constant = constant;
                    declared.global = global;
                    declared.parent = parent;
                    declared.hint = name.type_hint.is_some();
                    declared.value = value.is_some();

                    if let Some(value) = value {
                        self.named_value(value, &name.name);
                    }
                }

                return;
            }

            FireDeclaration::Function(function) => {
                self.add(&function.value.name, AxolSymbolKind::Func);
                self.function(
                    &function.value.params,
                    &function.value.return_type,
                    &function.value.body,
                    Some(&function.value.name),
                );
                &function.value.name
            }

            FireDeclaration::Operation(operation) => {
                self.add(&operation.value.name, AxolSymbolKind::Oper);
                self.function(
                    &operation.value.params,
                    &operation.value.return_type,
                    &operation.value.body,
                    Some(&operation.value.name),
                );
                &operation.value.name
            }

            FireDeclaration::Type(declared) => {
                let declared = &declared.value;

                self.add(&declared.name, AxolSymbolKind::Type).supers = declared.supers.len();
                self.members(&declared.fields, &declared.functions, Some(&declared.name));
                &declared.name
            }

            FireDeclaration::Module(module) => {
                self.add(&module.value.name, AxolSymbolKind::Mod);

                for inner in &module.value.body {
                    self.declaration(inner, Level::Module, Some(place_of(&module.value.name)));
                }

                &module.value.name
            }
        };

        let declared = self.found.get_mut(&place_of(name)).unwrap();

        declared.constant = constant;
        declared.global = global;
        declared.parent = parent;
    }

    fn function(
        &mut self,
        params: &[FirePositionedFunctionParam],
        returns: &Option<FirePositionedTypeHint>,
        body: &[FirePositionedStatement],
        name: Option<&FirePositioned<String>>,
    ) {
        let parent = name.map(place_of);

        if let Some(declared) = parent.and_then(|parent| self.found.get_mut(&parent)) {
            declared.returns = returns.is_some();
        }

        for param in params {
            let declared = self.add(&param.value.name, AxolSymbolKind::Param);

            declared.hint = param.value.type_hint.is_some();
            declared.parent = parent;
        }

        self.statements(body);
    }

    fn members(
        &mut self,
        fields: &[FireBinded<FirePositionedVariableDeclaration>],
        functions: &[FireBinded<FirePositionedFunctionDeclaration>],
        owner: Option<&FirePositioned<String>>,
    ) {
        let parent = owner.map(place_of);

        for field in fields {
            let declared = self.add(&field.value().value.name, AxolSymbolKind::Field);

            declared.constant = is_constant(field);
            declared.parent = parent;
            declared.hint = field.value().value.type_hint.is_some();
            declared.value = field.value().value.value.is_some();

            if let Some(value) = &field.value().value.value {
                self.named_value(value, &field.value().value.name);
            }
        }

        for method in functions {
            let function = &method.value().value;
            let declared = self.add(&function.name, AxolSymbolKind::Method);

            declared.constant = is_constant(method);
            declared.parent = parent;

            self.function(
                &function.params,
                &function.return_type,
                &function.body,
                Some(&function.name),
            );
        }
    }

    fn statements(&mut self, statements: &[FirePositionedStatement]) {
        for statement in statements {
            self.statement(&statement.value);
        }
    }

    fn statement(&mut self, statement: &FireStatement) {
        match statement {
            FireStatement::Block(body) | FireStatement::Loop(body) => self.statements(body),
            FireStatement::Declaration(inner) => self.declaration(inner, Level::Local, None),

            FireStatement::Return(value) => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }

            FireStatement::If(inner) => {
                self.expression(&inner.condition);
                self.statements(&inner.then_branch);
                self.statements(inner.else_branch.as_deref().unwrap_or_default());
            }

            FireStatement::Match(inner) => {
                self.expression(&inner.value);

                for arm in &inner.arms {
                    self.expression(&arm.pattern);
                    self.statements(&arm.body);
                }

                self.statements(inner.elsing.as_deref().unwrap_or_default());
            }

            FireStatement::While(inner) => {
                self.expression(&inner.condition);
                self.statements(&inner.body);
            }

            FireStatement::For(inner) => {
                for part in [&inner.initializer, &inner.increment].into_iter().flatten() {
                    self.statement(&part.value);
                }

                if let Some(condition) = &inner.condition {
                    self.expression(condition);
                }

                self.statements(&inner.body);
            }

            FireStatement::ForEach(inner) => {
                for name in inner.position_name.iter().chain([&inner.value_name]) {
                    let declared = self.add(&name.name, AxolSymbolKind::Each);

                    declared.constant = true;
                    declared.hint = name.type_hint.is_some();
                }

                self.expression(&inner.iterable);
                self.statements(&inner.body);
            }

            FireStatement::Break | FireStatement::Continue => {}

            FireStatement::Assign(inner) => {
                for expression in inner.targets.iter().chain(&inner.values) {
                    self.expression(expression);
                }
            }

            FireStatement::Expression(inner) => self.expression(inner),
        }
    }

    /// The value of `name`: what is in a literal belongs to it.
    fn named_value(&mut self, value: &FirePositionedExpression, name: &FirePositioned<String>) {
        match &value.value {
            FireExpression::Literal(literal) => self.literal(&literal.value, Some(name)),

            FireExpression::Type(inner) => match &inner.value {
                FireTypeExpression::TypeLiteral(literal) => self.type_literal(literal, Some(name)),
                _ => self.expression(value),
            },

            _ => self.expression(value),
        }
    }

    fn type_literal(&mut self, literal: &FireTypeLiteral, name: Option<&FirePositioned<String>>) {
        if let Some(declared) = name.and_then(|name| self.found.get_mut(&place_of(name))) {
            declared.supers = literal.supers.len();
        }

        self.members(&literal.fields, &literal.functions, name);
    }

    fn literal(&mut self, literal: &FireLiteral, name: Option<&FirePositioned<String>>) {
        match literal {
            FireLiteral::Type(inner) => self.type_literal(inner, name),

            FireLiteral::Function(inner) => {
                self.function(&inner.params, &inner.return_type, &inner.body, name);
            }

            FireLiteral::Operation(inner) => {
                self.function(&inner.params, &inner.return_type, &inner.body, name);
            }

            FireLiteral::Module(inner) => {
                for declaration in &inner.body {
                    self.declaration(declaration, Level::Module, name.map(place_of));
                }
            }

            FireLiteral::Vector(items) => {
                for item in items {
                    self.expression(item);
                }
            }

            FireLiteral::Map(entries) => {
                for entry in entries {
                    self.expression(&entry.key);
                    self.expression(&entry.value);
                }
            }

            _ => {}
        }
    }

    fn expression(&mut self, expression: &FirePositionedExpression) {
        match &expression.value {
            FireExpression::Literal(literal) => self.literal(&literal.value, None),

            FireExpression::Type(inner) => match &inner.value {
                FireTypeExpression::TypeLiteral(literal) => self.type_literal(literal, None),
                FireTypeExpression::Custom(inner) => self.expression(inner),
                _ => {}
            },

            FireExpression::Identifier(_) => {}
            FireExpression::Unary { value, .. } => self.expression(value),

            FireExpression::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }

            FireExpression::ComparisonChain { operands, .. } => {
                for operand in operands {
                    self.expression(operand);
                }
            }

            FireExpression::FuncCall(call) => {
                self.expression(&call.function);
                self.arguments(&call.args);
            }

            FireExpression::MethodCall(call) => {
                self.expression(&call.object);
                self.arguments(&call.args);
            }

            FireExpression::AttributeAccess(access) => self.expression(&access.object),
            FireExpression::MemberAccess(access) => self.expression(&access.object),

            FireExpression::Index(access) => {
                self.expression(&access.object);
                self.expression(&access.index);
            }

            FireExpression::ObjectConstruction(construction) => {
                self.expression(&construction.object_type);

                for field in &construction.fields {
                    self.expression(&field.value);
                }
            }

            FireExpression::OperationCall {
                left,
                operation,
                right,
            } => {
                self.expression(left);
                self.expression(operation);
                self.expression(right);
            }

            FireExpression::Try { value, elsing } => {
                self.expression(value);

                if let Some(elsing) = elsing {
                    self.expression(elsing);
                }
            }
        }
    }

    fn arguments(&mut self, arguments: &[FirePositionedFunctionCallArg]) {
        for argument in arguments {
            self.expression(&argument.value.expression);
        }
    }
}

/// `None` if Fire finds a syntax error.
fn from_parser(text: &str) -> Option<Declarations> {
    let tokens = lex_source(text.to_string(), 0).ok()?;

    let Ok(FireAST::Program(declarations)) = parse_program(tokens) else {
        return None;
    };

    let mut walker = Walker::default();

    for declaration in &declarations {
        walker.declaration(declaration, Level::File, None);
    }

    Some(walker.found)
}

/// The `.fire` files of the repository that Fire's parser accepts: one that
/// someone is editing may be broken for a while.
fn sources() -> Vec<(PathBuf, String, Declarations)> {
    let mut files = fire_files(&examples_dir());

    // It has every construct of the language, and Fire is always next to Axol.
    files.push(manifest_dir().join("../fire/fire-highlighting/examples/sample.fire"));

    let sources: Vec<_> = files
        .into_iter()
        .filter_map(|file| {
            let text = fs::read_to_string(&file).ok()?;
            let declared = from_parser(&text)?;

            Some((file, text, declared))
        })
        .collect();

    assert!(sources.len() >= 10, "only {} files", sources.len());
    sources
}

#[test]
fn the_index_is_what_the_parser_sees() {
    let mut total = 0;

    for (file, text, expected) in sources() {
        let found = from_index(&text);

        for place in expected.keys().chain(found.keys()) {
            assert_eq!(
                found.get(place),
                expected.get(place),
                "{}:{}:{}",
                file.display(),
                place.0,
                place.1
            );
        }

        total += expected.len();
    }

    assert!(total > 100, "only {total} declarations");
}

#[test]
fn as_declares_only_when_it_ends_the_statement() {
    for (code, expected) in [
        ("q as p;", vec!["p"]),
        ("q as const p: int, r;", vec!["p", "r"]),
        ("f(1)[2].x as p }", vec!["p"]),
        ("var p = q as T;", vec!["p"]),
        ("return q as T;", vec![]),
        ("f(q as T);", vec![]),
        ("x = q as T;", vec![]),
        ("q as T + 1;", vec![]),
        ("(q as T).x;", vec![]),
        ("if q as T { var y; }", vec!["y"]),
    ] {
        let index = AxolIndex::new(&format!("func f() {{ {code}"));
        let names: Vec<_> = index.symbols[1..]
            .iter()
            .map(|symbol| symbol.name.as_str())
            .collect();

        assert_eq!(names, expected, "{code}");
    }
}

/// The example in `docs/comments.md`: all it declares is documented.
#[test]
fn the_documented_places_are_read() {
    let docs = fs::read_to_string(manifest_dir().join("docs/comments.md")).unwrap();
    let example = docs.split("```fire\n").nth(1).unwrap();
    let example = example.split("\n```").next().unwrap();
    let index = AxolIndex::new(example);

    assert_eq!(
        index.docs.as_deref(),
        Some("Shapes and their areas.\n\nAll the sizes are in **pixels**.")
    );

    let documented = index.symbols.iter().filter(|symbol| symbol.docs.is_some());
    assert_eq!(documented.count(), 12);

    for symbol in &index.symbols {
        assert_eq!(
            symbol.docs.is_none(),
            symbol.kind == AxolSymbolKind::Param,
            "{}",
            symbol.name
        );
    }
}

/// The names, without what an incomplete statement may change about them.
fn names(declarations: &Declarations) -> BTreeMap<Place, (&str, AxolSymbolKind)> {
    declarations
        .iter()
        .map(|(place, declared)| (*place, (declared.name.as_str(), declared.kind)))
        .collect()
}

/// Runs `check` on each case of each file, as many at a time as the machine
/// can: there are thousands. `cases` says how many a file has.
fn each_case(cases: fn(&str) -> usize, check: fn(&str, &str, &Declarations, usize)) {
    let sources = sources();

    let all: Vec<_> = sources
        .iter()
        .flat_map(|(file, text, expected)| {
            (0..cases(text)).map(move |case| (file, text, expected, case))
        })
        .collect();

    let next = AtomicUsize::new(0);
    let threads = thread::available_parallelism().map_or(1, usize::from);

    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((file, text, expected, case)) =
                    all.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    check(&file.display().to_string(), text, expected, *case);
                }
            });
        }
    });
}

#[test]
fn every_prefix_has_what_is_in_the_lines_before() {
    each_case(str::len, |file, text, expected, end| {
        let Some(prefix) = text.get(..end) else {
            // In the middle of a character.
            return;
        };

        let last = prefix.split('\n').count();
        let before = |place: &Place| place.0 < last;

        let mut expected = names(expected);
        expected.retain(|place, _| before(place));

        let found = from_index(prefix);
        let mut found = names(&found);
        found.retain(|place, _| before(place));

        assert_eq!(found, expected, "{file}: the first {end} bytes");
    });
}

const PIECES: [&str; 8] = [
    "va",
    "io:",
    "x.",
    "foo(a, [1",
    "var q = ",
    "var s = \"abc",
    "func z(",
    "12abc",
];

/// Pieces that, with the line below, are correct code that declares something
/// else, or that can not be told from it.
fn is_ambiguous(piece: &str, indented: bool, below: &str) -> bool {
    match piece {
        // `var q = [1, 2] as pair` converts the value, and `[1 [1, 2] as pair`
        // converts the item: only a name can start an `as` declaration there.
        "var q = " | "foo(a, [1" | "var s = \"abc" if below == "[1, 2] as pair, second: int;" => {
            true
        }

        // Further in than the `var`, it is the rest of its value.
        "var q = " => !indented && below.starts_with("p as "),

        _ => false,
    }
}

#[test]
fn an_incomplete_line_does_not_hide_the_others() {
    each_case(
        |text| text.lines().count() + 1,
        |file, text, expected, at| {
            let lines: Vec<&str> = text.lines().collect();

            let below = lines[at..]
                .iter()
                .copied()
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default();

            let indentation = &below[..below.len() - below.trim_start().len()];

            let expected: BTreeMap<_, _> = names(expected)
                .into_iter()
                .map(|((line, column), name)| ((line + usize::from(line > at), column), name))
                .collect();

            // As if typed there, and at the start of the line.
            for (piece, indented) in PIECES
                .iter()
                .flat_map(|piece| [(piece, true), (piece, false)])
            {
                if is_ambiguous(piece, indented, below.trim()) {
                    continue;
                }

                let line = format!("{}{piece}", if indented { indentation } else { "" });
                let mut edited = lines.clone();
                edited.insert(at, &line);

                let found = from_index(&edited.join("\n"));
                let mut found = names(&found);
                found.retain(|place, _| place.0 != at + 1);

                assert_eq!(found, expected, "{file}: {line:?} in the line {}", at + 1);
            }
        },
    );
}

/// A long file, and texts made to be slow: none may take time that grows with
/// the square of their size.
#[test]
fn the_index_takes_little_time() {
    let sample: String = sources().into_iter().map(|(_, text, _)| text).collect();
    let mut texts = vec![sample.repeat(6)];

    for unit in [
        "{",
        "[",
        "(",
        "}",
        ")",
        "((]",
        "{(}",
        "({}",
        "[}",
        "(try ",
        "a as b: c |\n",
        "a:\n",
        "a:b as c,\n",
        "func z(",
        "func z(a: b|\n",
        "type T: A,\n",
        "var a: vec[",
        "var a = {",
        "mod m {",
        "type T { var a = ",
        "for (",
        "for each a in ",
        "match a {",
        "if a {} else ",
        "x = 1;",
        "a, ",
        "f(a).b\n",
        "import(\n",
        "\"",
        "///\n",
        "as ",
        "T:{x = ",
        "else {\n",
    ] {
        texts.push(unit.repeat(20_000));
    }

    // Closed far away from where they were opened.
    for (open, close) in [("(", "]"), ("(", "{}"), ("[{", "}"), ("{", "else {}")] {
        texts.push(open.repeat(20_000) + &close.repeat(20_000));
    }

    thread::scope(|scope| {
        for text in &texts {
            scope.spawn(move || {
                let start = Instant::now();
                let index = AxolIndex::new(text);
                let time = start.elapsed();

                let cut: String = text.chars().take(20).collect();

                println!("{cut:?}: {} tokens, {time:?}", index.tokens.len());
                assert!(time < Duration::from_secs(20), "{cut:?}: {time:?}");
            });
        }
    });
}
