//! The std as the editor sees it. The std is native, so nothing in it says
//! what its functions take or do. The files in `std/` do: they are Fire code
//! that never runs, with a declaration for each name, and they are read as any
//! other file is.
//!
//! There is one for each module, one for the names that need no import
//! (`GLOBALS`) and one for the methods of values such as strings (`METHODS`).
//! The tests below compare them with the std: the names it registers, and how
//! many arguments each function takes. When a function changes, its declaration
//! has to change too: of which types its arguments are, and what the text says,
//! is not something a test can see.
//!
//! What the syntax of Fire cannot say is always written the same way:
//!
//! - **Optional parameters**: the last paragraph of the documentation is
//!   ``Optional: `name`.``, with each of them. They are the last parameters.
//! - **Constants whose value is not shown**, because it depends on the system or
//!   has no literal: the value is in parentheses. Any other value is the real
//!   one.
//! - **Types called as a keyword**: the methods of a `vec` are in `type Vec`.
//!   `BUILTINS` says which is which.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use fire::lexer::FireToken;

use super::analyze::canonical;

/// The names that every file has.
pub const GLOBALS: &str = "globals";

/// The types of `BUILTINS`.
pub const METHODS: &str = "methods";

const FILES: [(&str, &str); 19] = [
    (GLOBALS, include_str!("std/globals.fire")),
    (METHODS, include_str!("std/methods.fire")),
    ("bits", include_str!("std/bits.fire")),
    ("bytes", include_str!("std/bytes.fire")),
    ("channels", include_str!("std/channels.fire")),
    ("collections", include_str!("std/collections.fire")),
    ("ffi", include_str!("std/ffi.fire")),
    ("fs", include_str!("std/fs.fire")),
    ("io", include_str!("std/io.fire")),
    ("math", include_str!("std/math.fire")),
    ("net", include_str!("std/net.fire")),
    ("os", include_str!("std/os.fire")),
    ("package", include_str!("std/package.fire")),
    ("path", include_str!("std/path.fire")),
    ("process", include_str!("std/process.fire")),
    ("random", include_str!("std/random.fire")),
    ("strings", include_str!("std/strings.fire")),
    ("threads", include_str!("std/threads.fire")),
    ("time", include_str!("std/time.fire")),
];

/// The types in `METHODS`, and the kind of value each one is: the names that
/// `kind_name` gives.
pub const BUILTINS: [(&str, &str); 7] = [
    ("Vec", "vec"),
    ("String", "string"),
    ("Map", "map"),
    ("Object", "object"),
    ("Type", "type"),
    ("Module", "module"),
    ("Thread", "thread"),
];

/// The text of one of the files, by its name without `.fire`.
pub fn text(name: &str) -> Option<&'static str> {
    FILES
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, text)| *text)
}

/// The name of the file of a module that `import` finds.
pub fn module(name: &str) -> Option<&'static str> {
    FILES
        .iter()
        .map(|(file, _)| *file)
        .find(|file| *file == name && ![GLOBALS, METHODS].contains(file))
}

/// The names of the modules.
pub fn modules() -> impl Iterator<Item = &'static str> {
    FILES.iter().filter_map(|(file, _)| module(file))
}

/// Whether a type hint can be only this keyword, whose values have no methods.
pub fn is_plain(token: &FireToken) -> bool {
    matches!(
        token,
        FireToken::Int
            | FireToken::Uint
            | FireToken::Byte
            | FireToken::Float32
            | FireToken::Float64
            | FireToken::Bool
            | FireToken::Func
            | FireToken::Oper
    )
}

/// The type in `METHODS` for a type hint that starts with `token`: `string`, or
/// the `vec` of `vec[int]`.
pub fn builtin_of(token: &FireToken) -> Option<&'static str> {
    match token {
        FireToken::Vec => Some("Vec"),
        FireToken::String => Some("String"),
        FireToken::Map => Some("Map"),
        FireToken::Type => Some("Type"),
        FireToken::Mod => Some("Module"),
        FireToken::Thread => Some("Thread"),
        _ => None,
    }
}

/// Where the user's programs keep what they can make again.
pub(super) fn cache_folder() -> Option<PathBuf> {
    let folder = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
    };

    if cfg!(windows) {
        folder("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        folder("HOME").map(|home| home.join("Library/Caches"))
    } else {
        folder("XDG_CACHE_HOME").or_else(|| folder("HOME").map(|home| home.join(".cache")))
    }
}

/// Where the files are put for the editor to open, one folder for each version
/// of Axol.
fn folder() -> Option<PathBuf> {
    cache_folder().map(|cache| {
        cache
            .join("axol")
            .join(format!("std-{}", env!("CARGO_PKG_VERSION")))
    })
}

/// The path a file has when it is on the disk; it may not be there yet.
pub fn path_of(name: &str) -> PathBuf {
    let file = format!("{name}.fire");

    match folder() {
        Some(folder) => canonical(&folder.join(file)),
        // It is never opened. This tells it from the others.
        None => Path::new("std").join(file),
    }
}

/// Whether `path`, canonical, is one of these files, opened by the editor.
pub fn is_std_file(path: &Path) -> bool {
    let name = path.file_stem().and_then(|name| name.to_str());

    name.is_some_and(|name| text(name).is_some() && path_of(name) == path)
}

/// Puts `text` at `path`, one that `path_of` gave, so that the editor can open
/// it. Whether it is there.
pub fn write(path: &Path, text: &str) -> bool {
    if fs::read_to_string(path).is_ok_and(|current| current == text) {
        return true;
    }

    let Some(folder) = path.parent().filter(|_| path.is_absolute()) else {
        return false;
    };

    // Another server may be reading it, so it appears complete.
    let new = path.with_extension(format!("{}.new", process::id()));

    let written = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, path));

    if written.is_err() {
        let _ = fs::remove_file(&new);
    }

    written.is_ok()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use fire::lexer::lex_source;
    use fire::parser::*;
    use fire::prelude::*;

    use super::*;
    use crate::debug::error::format_fire_error_with_env;
    use crate::execute::{AxolEnvironment, AxolRunOptions, load_and_init, prepare};
    use crate::lsp::index::{AxolIndex, AxolScope, AxolSymbol, AxolSymbolKind};
    use crate::standard::import::AxolImporter;
    use crate::standard::methods;
    use crate::standard::standard::setup;

    /// The names of a file or module, and those inside each of its types.
    type Names = BTreeMap<String, BTreeSet<String>>;

    /// What Fire itself gives to maps: they are in no table of Axol.
    const FIRE_MAP_METHODS: [&str; 4] = ["has", "remove", "len", "keys"];

    /// The fields of a type of the std that are not for programs.
    fn is_internal(name: &str) -> bool {
        name.starts_with("__")
    }

    fn described(name: &str) -> Names {
        let index = AxolIndex::new(text(name).unwrap());

        index
            .globals()
            .map(|symbol| {
                let members = index.members(symbol);

                (
                    index.symbols[symbol].name.clone(),
                    members
                        .map(|member| index.symbols[member].name.clone())
                        .collect(),
                )
            })
            .collect()
    }

    fn registered(fire: &FireEnv, unit: &FireUnit) -> Names {
        let name_of = |name| fire.get_pooled_name(name).unwrap().clone();

        unit.globals()
            .iter()
            .map(|(name, value)| {
                let members = match fire.get_heap(*value.value()) {
                    Some(FireValue::Box(FireBox::Type(FireType::Custom(custom)))) => custom
                        .fields
                        .keys()
                        .map(|name| name_of(*name))
                        .filter(|name| !is_internal(name))
                        .collect(),

                    _ => BTreeSet::new(),
                };

                (name_of(*name), members)
            })
            .collect()
    }

    #[test]
    fn the_modules_and_globals_are_the_ones_of_the_std() {
        let mut fire = FireEnv::new();
        let mut unit = FireUnit::library();

        let registry = setup(&mut fire, &mut unit, &AxolRunOptions::default()).unwrap();

        let modules: BTreeSet<&str> = registry.keys().map(String::as_str).collect();

        let files = FILES
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| module(name).is_some())
            .collect();

        assert_eq!(modules, files);

        for (name, unit) in &registry {
            assert_eq!(registered(&fire, unit), described(name), "{name}");
        }

        // Each file gets an `import` of its own, in `import::prelude_for`.
        let mut globals = registered(&fire, &unit);
        globals.insert("import".to_string(), BTreeSet::new());

        assert_eq!(globals, described(GLOBALS));
    }

    #[test]
    fn the_methods_are_the_ones_of_the_tables() {
        let mut expected = Names::new();

        for (kind, methods) in methods::tables() {
            let (builtin, _) = BUILTINS
                .iter()
                .find(|(_, of)| *of == kind)
                .unwrap_or_else(|| panic!("{kind} has no type"));

            let names = methods.iter().map(|(name, _)| name.to_string());

            expected.insert(builtin.to_string(), names.collect());
        }

        expected
            .get_mut("Map")
            .unwrap()
            .extend(FIRE_MAP_METHODS.map(String::from));

        assert_eq!(expected, described(METHODS));
    }

    /// `FIRE_MAP_METHODS` is written by hand. Fire only gives the list in the
    /// error for a name that is not in it.
    #[test]
    fn the_map_methods_of_fire_are_these() {
        let mut fire = FireEnv::new();
        let source = "func main() { const m = {}; return m.nope; }";
        let unit = fire.load_program_from_source(source, 0).unwrap();

        if let Some(init) = unit.init() {
            fire.run(init, &unit).unwrap();
        }

        let error = fire.run_global_function("main", &unit, Vec::new()).err();

        let [others @ .., last] = &FIRE_MAP_METHODS;
        let list = format!("the methods {} and {last}\"", others.join(", "));
        let error = format!("{error:?}");

        assert!(error.contains(&list), "{error}");
    }

    #[test]
    fn all_of_it_is_documented_and_has_types() {
        for (file, text) in FILES {
            let index = AxolIndex::new(text);

            assert!(index.docs.is_some(), "{file} has no `//!`");

            for (at, symbol) in index.symbols.iter().enumerate() {
                let name = format!("{file}: {}", symbol.name);

                if symbol.kind != AxolSymbolKind::Param {
                    assert!(symbol.docs.is_some(), "{name} is not documented");
                }

                match symbol.kind {
                    AxolSymbolKind::Type => {}

                    AxolSymbolKind::Func | AxolSymbolKind::Oper | AxolSymbolKind::Method => {
                        assert!(symbol.returns.is_some(), "{name} does not say its return");
                        assert_optional(&index, at, &name);
                    }

                    AxolSymbolKind::Param if symbol.name == "self" => {
                        let function = &index.symbols[symbol.parent.unwrap()];
                        assert_eq!(function.kind, AxolSymbolKind::Method, "{name}");
                    }

                    _ => assert!(symbol.hint.is_some(), "{name} has no type"),
                }

                if symbol.kind == AxolSymbolKind::Method {
                    let first = params(&index, at).next();
                    let first = first.map(|param| param.name.as_str());

                    assert_eq!(first, Some("self"), "{name}");
                }
            }
        }
    }

    fn params(index: &AxolIndex, function: usize) -> impl Iterator<Item = &AxolSymbol> {
        index.symbols.iter().filter(move |symbol| {
            symbol.kind == AxolSymbolKind::Param && symbol.parent == Some(function)
        })
    }

    /// The optional parameters that the documentation has are the last ones.
    fn assert_optional(index: &AxolIndex, function: usize, name: &str) {
        let docs = index.symbols[function].docs.as_deref().unwrap();

        let Some((_, optional)) = docs.split_once("Optional: ") else {
            assert!(!docs.to_lowercase().contains("optional"), "{name}");
            return;
        };

        let params: Vec<String> = params(index, function)
            .map(|param| format!("`{}`", param.name))
            .collect();

        let optional = optional.strip_suffix('.').unwrap_or_default();
        let count = optional.split(", ").count();

        assert_eq!(
            optional,
            params[params.len().saturating_sub(count)..].join(", "),
            "{name}"
        );
    }

    #[test]
    fn they_are_fire() {
        for (file, text) in FILES {
            let tokens = lex_source(text.to_string(), 0).unwrap();

            parse_program(tokens).unwrap_or_else(|e| panic!("{file}: {e:?}"));
        }
    }

    /// The values that the editor shows: the literals.
    #[test]
    fn the_constants_have_their_values() {
        let mut fire = FireEnv::new();
        let mut unit = FireUnit::library();
        let registry = setup(&mut fire, &mut unit, &AxolRunOptions::default()).unwrap();

        let mut shown = Vec::new();

        for (name, unit) in &registry {
            let index = AxolIndex::new(text(name).unwrap());

            for symbol in &index.symbols {
                if symbol.scope != AxolScope::File || symbol.kind != AxolSymbolKind::Const {
                    continue;
                }

                let (start, end) = symbol.value.unwrap();

                if let Some(FireToken::LeftParenthesis) = index.token(start) {
                    continue;
                }

                let value = unit
                    .globals()
                    .iter()
                    .find(|(name, _)| fire.get_pooled_name(**name) == Some(&symbol.name))
                    .and_then(|(_, value)| fire.get_heap(*value.value()));

                let same = match (index.token(start), value) {
                    (
                        Some(FireToken::Float64Literal(shown)),
                        Some(FireValue::Cell(FireCell::Float64(value))),
                    ) => shown == value,

                    (
                        Some(FireToken::UintLiteral(shown)),
                        Some(FireValue::Cell(FireCell::Uint(value))),
                    ) => shown == value,

                    _ => false,
                };

                assert!(same && end == start + 1, "{name}:{}", symbol.name);
                shown.push(symbol.name.clone());
            }
        }

        shown.sort();
        assert_eq!(shown, ["e", "null", "pi", "tau"]);
    }

    /// A value of each of `BUILTINS`, in the programs of `errors_of`.
    const RECEIVERS: [(&str, &str); 7] = [
        ("Vec", "[1]"),
        ("String", "\"a\""),
        ("Map", "{\"a\" = 1}"),
        ("Object", "P:{x = 1}"),
        ("Type", "P"),
        ("Module", "threads"),
        ("Thread", "threads:spawn(f)"),
    ];

    /// How many arguments a declaration takes, without `self`.
    struct Arity {
        min: usize,

        /// `None` if the last parameter takes all that is left.
        max: Option<usize>,
    }

    impl Arity {
        fn of(index: &AxolIndex, function: usize) -> Self {
            let params: Vec<&AxolSymbol> = params(index, function)
                .filter(|param| param.name != "self")
                .collect();

            let docs = index.symbols[function].docs.as_deref().unwrap();

            let optional = match docs.split_once("Optional: ") {
                Some((_, optional)) => optional.split(", ").count(),
                None => 0,
            };

            let variadic = params.iter().any(|param| param.variadic);
            let max = params.len() - usize::from(variadic);

            Self {
                min: max - optional,
                max: (!variadic).then_some(max),
            }
        }

        /// What the std says when it gets `got` arguments, which are not enough
        /// or too many.
        fn error(&self, name: &str, got: usize) -> String {
            let min = self.min;
            let arguments = if min == 1 { "argument" } else { "arguments" };

            match self.max {
                Some(0) => format!("{name}() takes no arguments"),
                Some(max) if max == min => {
                    format!("{name}() expected {min} {arguments}, got {got}")
                }
                Some(max) => format!("{name}() expected {min} to {max} arguments, got {got}"),
                None => format!("{name}() expected at least {min} {arguments}, got {got}"),
            }
        }
    }

    /// The message of the error of each of `calls`, or `None` if it works.
    fn errors_of(file: &str, calls: &[String]) -> Vec<Option<String>> {
        let mut source = String::from("import(\"threads\") as threads;\n");

        if module(file).is_some_and(|file| file != "threads") {
            source.push_str(&format!("import(\"{file}\") as {file};\n"));
        }

        source.push_str("type P { var x: int; }\nfunc f() {}\n");

        for (at, call) in calls.iter().enumerate() {
            source.push_str(&format!("func call_{at}() {{ return {call}; }}\n"));
        }

        let AxolEnvironment {
            mut fire, imports, ..
        } = prepare(FireEnv::new(), None, &AxolRunOptions::default()).unwrap();

        let importer = AxolImporter {
            file: PathBuf::from("arity.fire"),
            package: None,
        };

        let unit = load_and_init(&mut fire, &imports, importer, &source)
            .unwrap_or_else(|e| panic!("{file}: {e:?}\n{source}"));

        (0..calls.len())
            .map(|at| {
                let result = fire.run_global_function(&format!("call_{at}"), &unit, Vec::new());
                let error = result.err()?;
                let text = format_fire_error_with_env(error, &imports.error_sources, &fire);
                let line = text.lines().next().unwrap_or_default();

                Some(line.trim_start_matches("error: ").to_string())
            })
            .collect()
    }

    /// Calls everything with one argument more than its declaration takes, and
    /// with one less. The error says how many it really takes. The arguments
    /// are `nil`, so nothing is done even where the check is missing.
    #[test]
    fn everything_takes_the_arguments_that_its_declaration_says() {
        let mut wrong = Vec::new();
        let mut any_count = Vec::new();
        let mut checked = 0;

        for (file, text) in FILES {
            let index = AxolIndex::new(text);

            let mut calls = Vec::new();
            let mut expected = Vec::new();

            for (at, symbol) in index.symbols.iter().enumerate() {
                // An `oper` always has its two sides.
                if ![AxolSymbolKind::Func, AxolSymbolKind::Method].contains(&symbol.kind) {
                    continue;
                }

                let name = &symbol.name;
                let owner = symbol
                    .parent
                    .map(|owner| index.symbols[owner].name.as_str());

                // What is called, and the name it has in errors. A method of a
                // module is called on its type, since not every handle can be
                // made here, and arguments are counted before `self` is checked.
                let (callee, shown) = match owner {
                    Some(owner) if file == METHODS => {
                        let (_, value) = RECEIVERS.iter().find(|(of, _)| *of == owner).unwrap();
                        (format!("{value}.{name}"), name.clone())
                    }

                    Some(owner) => {
                        let method = format!("{file}:{owner}.{name}");
                        (method.clone(), method)
                    }

                    None if file == GLOBALS => (name.clone(), name.clone()),

                    None => {
                        let function = format!("{file}:{name}");
                        (function.clone(), function)
                    }
                };

                let arity = Arity::of(&index, at);
                let less = arity.min.checked_sub(1);
                let more = arity.max.map(|max| max + 1);

                if less.is_none() && more.is_none() {
                    any_count.push(shown);
                    continue;
                }

                checked += 1;

                for got in less.into_iter().chain(more) {
                    let args = vec!["nil"; got].join(", ");

                    calls.push(format!("{callee}({args})"));

                    expected.push(match (file, owner) {
                        (GLOBALS, _) if name == "import" => format!("{name}() takes exactly one argument"),

                        (METHODS, Some("Map")) if FIRE_MAP_METHODS.contains(&name.as_str()) => {
                            let takes = arity.min;
                            let arguments = if takes == 1 { "argument" } else { "arguments" };

                            format!(
                                "unsupported operation: the map method '{name}' takes {takes} {arguments}, found {got}"
                            )
                        }

                        _ => arity.error(&shown, got),
                    });
                }
            }

            for ((call, expected), error) in calls.iter().zip(expected).zip(errors_of(file, &calls))
            {
                if error.as_ref() != Some(&expected) {
                    wrong.push(format!("{call}\n  expected: {expected}\n  got: {error:?}"));
                }
            }
        }

        assert!(wrong.is_empty(), "{}", wrong.join("\n"));

        // No count is wrong for these.
        any_count.sort();
        assert_eq!(
            any_count,
            ["io:eprint", "io:eprintln", "io:print", "io:println"]
        );
        assert!(checked > 200, "{checked}");
    }
}
