//! What a variable without a type hint has, and what a function without a `->`
//! gives, inferred from the code.
//!
//! It is only a help for who reads: `resolve` says what is certain, and that is
//! what renaming, finding uses and the warnings need. What a `vec` or `map` has
//! inside, for one, comes from the value as it was written, and may change later.
//!
//! Variables and functions can need each other in circles. So all of them start
//! with no type at all, and are found again with what was found before, until
//! nothing changes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

use fire::lexer::FireToken;

use super::index::{
    AxolAssignment, AxolGiven, AxolIndex, AxolScope, AxolSymbol, AxolSymbolKind, AxolTokens,
};
use super::resolve::{
    AxolFile, AxolMeaning, AxolWorkspace, Member, Value, exports, may_name_a_type,
};
use super::std_files;

/// How many tokens one answer may read.
const MAX_STEPS: usize = 200_000;

/// How many names and expressions may be waiting for another.
const MAX_DEPTH: usize = 300;

/// How many times all is found again.
const MAX_ROUNDS: usize = 10;

/// A type with more alternatives than this says nothing to who reads it.
const MAX_KINDS: usize = 8;

/// Nor does one with more than this many `vec` and `map` one inside the other.
const MAX_LEVELS: usize = 5;

/// How many modules a type may be inside of, for its name to be written.
const MAX_PATH: usize = 3;

/// How many names are looked at to find the one of a type.
const MAX_NAMES: usize = 5000;

/// One of the alternatives of a type.
#[derive(Clone)]
enum Kind {
    Nil,
    Int,
    Uint,
    Byte,
    F32,
    F64,
    Bool,
    String,
    Func,
    Oper,
    Type,
    Mod,
    Thread,

    /// With what the items are, if it is known.
    Vec(Option<AxolType>),

    /// With what the keys and the values are.
    Map(Option<AxolType>, Option<AxolType>),

    /// An object of the type that this symbol is.
    Object(Rc<AxolFile>, usize),
}

/// What a value can be: `int`, `Point|nil`. It is never empty, has nothing twice, and
/// its `nil` is the last.
#[derive(Clone)]
pub struct AxolType(Rc<Vec<Kind>>);

/// What is known of the type of a value.
#[derive(Clone)]
enum Guess {
    /// No value was found that it can have: it is an error to run it, or it needs
    /// something that is still being found.
    Nothing,
    Known(AxolType),
    Unknown,
}

/// What an expression gives.
#[derive(Clone)]
enum Given {
    /// This one, always: a module, a type or a function.
    Named(Value),
    Typed(Guess),
}

/// What has a type to be found.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Symbol(PathBuf, usize),

    /// What the function whose body starts at this `{` returns.
    Returned(PathBuf, usize),
}

struct Entry {
    guess: Guess,

    /// The last round it was found in, or started to be.
    round: usize,
    is_ready: bool,
}

struct Inference<'a> {
    workspace: &'a AxolWorkspace,
    found: HashMap<Key, Entry>,

    /// What `AxolWorkspace::value_of` gave.
    named: HashMap<(PathBuf, usize), Option<Value>>,

    round: usize,

    /// Whether something is not what it was in the round before.
    changed: bool,

    /// Whether something was needed to find itself.
    circular: bool,

    steps: usize,
    depth: usize,
}

impl Kind {
    /// Whether all the values of `other` are also of this kind.
    fn includes(&self, other: &Self) -> bool {
        let same = |mine: &Option<AxolType>, other: &Option<AxolType>| match (mine, other) {
            (None, _) => true,
            (Some(mine), Some(other)) => mine.includes(other),
            (Some(_), None) => false,
        };

        match (self, other) {
            (Self::Vec(mine), Self::Vec(other)) => same(mine, other),

            (Self::Map(key, value), Self::Map(other_key, other_value)) => {
                same(key, other_key) && same(value, other_value)
            }

            (Self::Object(file, symbol), Self::Object(other_file, other)) => {
                symbol == other && file.path == other_file.path
            }

            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    fn is_number(&self) -> bool {
        matches!(
            self,
            Self::Int | Self::Uint | Self::Byte | Self::F32 | Self::F64
        )
    }
}

impl AxolType {
    fn new(kind: Kind) -> Self {
        Self(Rc::new(vec![kind]))
    }

    fn includes(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
            || other
                .0
                .iter()
                .all(|kind| self.0.iter().any(|mine| mine.includes(kind)))
    }

    /// `self|other`. `None` if it has too many alternatives.
    fn or(self, other: Self) -> Option<Self> {
        if self.includes(&other) {
            return Some(self);
        }

        let mut kinds = Rc::unwrap_or_clone(self.0);

        for kind in other.0.iter() {
            if kinds.iter().any(|mine| mine.includes(kind)) {
                continue;
            }

            kinds.retain(|mine| !kind.includes(mine));
            kinds.push(kind.clone());
        }

        if kinds.len() > MAX_KINDS {
            return None;
        }

        // The others stay as they are.
        kinds.sort_by_key(|kind| matches!(kind, Kind::Nil));

        Some(Self(Rc::new(kinds)))
    }

    /// How many `vec` and `map` are one inside the other.
    fn levels(&self) -> usize {
        let of = |part: &Option<Self>| part.as_ref().map_or(0, Self::levels);

        let levels = self.0.iter().map(|kind| match kind {
            Kind::Vec(item) => 1 + of(item),
            Kind::Map(key, value) => 1 + of(key).max(of(value)),
            _ => 0,
        });

        levels.max().unwrap_or(0)
    }

    pub fn is_nil(&self) -> bool {
        self.0.iter().all(|kind| matches!(kind, Kind::Nil))
    }

    fn is_bool(&self) -> bool {
        self.0.iter().all(|kind| matches!(kind, Kind::Bool))
    }

    /// The only alternative that is not `nil`.
    fn only(&self) -> Option<&Kind> {
        let mut kinds = self.0.iter().filter(|kind| !matches!(kind, Kind::Nil));

        match (kinds.next(), kinds.next()) {
            (Some(kind), None) => Some(kind),
            _ => None,
        }
    }

    /// The types of objects in it.
    fn objects(&self, found: &mut Vec<(Rc<AxolFile>, usize)>) {
        for kind in self.0.iter() {
            match kind {
                Kind::Object(file, symbol) => found.push((file.clone(), *symbol)),
                Kind::Vec(Some(item)) => item.objects(found),

                Kind::Map(Some(key), Some(value)) => {
                    key.objects(found);
                    value.objects(found);
                }

                _ => {}
            }
        }
    }

    /// It as a type hint. `name` gives the one of a type.
    fn text(&self, name: &dyn Fn(&Rc<AxolFile>, usize) -> String) -> String {
        let kinds: Vec<String> = self
            .0
            .iter()
            .map(|kind| match kind {
                Kind::Nil => "nil".to_string(),
                Kind::Int => "int".to_string(),
                Kind::Uint => "uint".to_string(),
                Kind::Byte => "byte".to_string(),
                Kind::F32 => "f32".to_string(),
                Kind::F64 => "f64".to_string(),
                Kind::Bool => "bool".to_string(),
                Kind::String => "string".to_string(),
                Kind::Func => "func".to_string(),
                Kind::Oper => "oper".to_string(),
                Kind::Type => "type".to_string(),
                Kind::Mod => "mod".to_string(),
                Kind::Thread => "thread".to_string(),
                Kind::Vec(Some(item)) => format!("vec[{}]", item.text(name)),
                Kind::Vec(None) => "vec".to_string(),

                Kind::Map(Some(key), Some(value)) => {
                    format!("map[{} -> {}]", key.text(name), value.text(name))
                }

                Kind::Map(..) => "map".to_string(),
                Kind::Object(file, symbol) => name(file, *symbol),
            })
            .collect();

        kinds.join("|")
    }
}

impl Guess {
    fn of(kind: Kind) -> Self {
        let found = AxolType::new(kind);

        if found.levels() > MAX_LEVELS {
            Self::Unknown
        } else {
            Self::Known(found)
        }
    }

    /// What is one or the other.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Nothing, found) | (found, Self::Nothing) => found,
            (Self::Known(left), Self::Known(right)) => {
                left.or(right).map_or(Self::Unknown, Self::Known)
            }
        }
    }

    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Known(left), Self::Known(right)) => left.includes(right) && right.includes(left),
            (Self::Nothing, Self::Nothing) | (Self::Unknown, Self::Unknown) => true,
            _ => false,
        }
    }

    fn known(self) -> Option<AxolType> {
        match self {
            Self::Known(found) => Some(found),
            _ => None,
        }
    }

    /// What `give` says of each alternative, together.
    fn each(self, mut give: impl FnMut(&Kind) -> Self) -> Self {
        match self {
            Self::Known(found) => found
                .0
                .iter()
                .fold(Self::Nothing, |all, kind| all.or(give(kind))),

            other => other,
        }
    }
}

impl Given {
    fn of(kind: Kind) -> Self {
        Self::Typed(Guess::of(kind))
    }

    fn guess(self) -> Guess {
        match self {
            Self::Typed(guess) => guess,
            Self::Named(Value::File(_) | Value::Mod(..)) => Guess::of(Kind::Mod),
            Self::Named(Value::Type(..)) => Guess::of(Kind::Type),
            Self::Named(Value::Func(file, symbol)) => Guess::of(kind_of_function(&file, symbol)),

            Self::Named(Value::Object(file, symbol)) if !file.is_methods => {
                Guess::of(Kind::Object(file, symbol))
            }

            Self::Named(Value::Object(..) | Value::Plain) => Guess::Unknown,
        }
    }
}

const UNKNOWN: Given = Given::Typed(Guess::Unknown);

/// The type of the variable or field `symbol`, if the code says it. `None` also for
/// what is not one: another name of a module, type or function.
pub fn variable_type(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    symbol: usize,
) -> Option<AxolType> {
    let found = settle(workspace, |inference| inference.symbol(file, symbol));

    match found {
        Given::Typed(guess) => guess.known(),
        Given::Named(_) => None,
    }
}

/// What the function `symbol` returns, if the code says it.
pub fn returned_type(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    symbol: usize,
) -> Option<AxolType> {
    settle(workspace, |inference| {
        Given::Typed(inference.returned(file, symbol))
    })
    .guess()
    .known()
}

/// What the expression made of these tokens gives, when `AxolWorkspace::evaluate`
/// does not know. Of `T|nil`, it is `T`.
pub(super) fn value_at(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    tokens: AxolTokens,
) -> Option<Value> {
    let found = settle(workspace, |inference| inference.value(file, tokens));

    let guess = match found {
        Given::Named(value) => return Some(value),
        Given::Typed(guess) => guess,
    };

    let found = guess.known()?;
    let kind = found.only()?;

    match (kind, builtin(kind)) {
        (Kind::Object(file, symbol), _) => Some(Value::Object(file.clone(), *symbol)),
        (_, Some(name)) => workspace.builtin_value(name),
        _ => Some(Value::Plain),
    }
}

/// `found` as `file` would write it at the token `at`. A type that it has no name
/// for is there by its own.
pub fn type_text(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    at: usize,
    found: &AxolType,
) -> String {
    text_and_unnamed(workspace, file, at, found).0
}

/// `type_text`, if `file` has a name for every type.
pub(super) fn written_type(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    at: usize,
    found: &AxolType,
) -> Option<String> {
    match text_and_unnamed(workspace, file, at, found) {
        (text, false) => Some(text),
        (_, true) => None,
    }
}

fn text_and_unnamed(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    at: usize,
    found: &AxolType,
) -> (String, bool) {
    let mut wanted = Vec::new();
    found.objects(&mut wanted);

    let names = if wanted.is_empty() {
        HashMap::new()
    } else {
        workspace.for_limit(MAX_STEPS, || type_names(workspace, file, at, &wanted))
    };

    let name = |file: &Rc<AxolFile>, symbol| names.get(&(file.path.clone(), symbol)).cloned();

    let text = found.text(&|file, symbol| {
        name(file, symbol).unwrap_or_else(|| file.index.symbols[symbol].name.clone())
    });

    let is_unnamed = wanted
        .iter()
        .any(|(file, symbol)| name(file, *symbol).is_none());

    (text, is_unnamed)
}

/// The shortest way to write each of these types at the token `at` of `file`: `Point`,
/// `geo:Point`. Those with none are not there.
fn type_names(
    workspace: &AxolWorkspace,
    file: &Rc<AxolFile>,
    at: usize,
    wanted: &[(Rc<AxolFile>, usize)],
) -> HashMap<(PathBuf, usize), String> {
    let mut names = HashMap::new();

    let visible = file.index.visible(at).into_iter();

    let mut lists = VecDeque::from([(
        String::new(),
        0,
        visible
            .map(|(symbol, _)| AxolMeaning::Symbol(file.clone(), symbol))
            .collect::<Vec<_>>(),
    )]);

    let mut seen = HashSet::new();
    let mut left = MAX_NAMES;

    while let Some((path, depth, list)) = lists.pop_front() {
        // A type by its own name, before the other names it has.
        for by_its_name in [true, false] {
            for meaning in &list {
                let AxolMeaning::Symbol(file, symbol) = meaning else {
                    continue;
                };

                let name = &file.index.symbols[*symbol].name;

                let has_the_name = || {
                    let mut wanted = wanted.iter();

                    wanted.any(|(owner, found)| owner.index.symbols[*found].name == *name)
                };

                if by_its_name && !has_the_name() || !may_name_a_type(file, *symbol) {
                    continue;
                }

                if left == 0 {
                    return names;
                }

                left -= 1;

                match workspace.value_of(file, *symbol) {
                    Some(Value::Type(owner, found)) => {
                        let key = (owner.path.clone(), found);

                        if wanted.iter().any(|(w, s)| w.path == key.0 && *s == found) {
                            names.entry(key).or_insert_with(|| format!("{path}{name}"));
                        }
                    }

                    Some(Value::File(module)) if !by_its_name && depth < MAX_PATH => {
                        if seen.insert((module.path.clone(), None)) {
                            lists.push_back((
                                format!("{path}{name}:"),
                                depth + 1,
                                exports(&module),
                            ));
                        }
                    }

                    Some(Value::Mod(owner, module)) if !by_its_name && depth < MAX_PATH => {
                        if seen.insert((owner.path.clone(), Some(module))) {
                            let members = owner.index.members(module);

                            lists.push_back((
                                format!("{path}{name}:"),
                                depth + 1,
                                members
                                    .map(|member| AxolMeaning::Symbol(owner.clone(), member))
                                    .collect(),
                            ));
                        }
                    }

                    _ => {}
                }
            }
        }

        if names.len() == wanted.len() {
            break;
        }
    }

    names
}

/// Finds something as many times as needed for it to stop changing.
fn settle(workspace: &AxolWorkspace, find: impl Fn(&mut Inference) -> Given) -> Given {
    workspace.for_limit(MAX_STEPS, || {
        let mut inference = Inference {
            workspace,
            found: HashMap::new(),
            named: HashMap::new(),
            round: 0,
            changed: false,
            circular: false,
            steps: MAX_STEPS,
            depth: 0,
        };

        for round in 1..=MAX_ROUNDS {
            inference.round = round;
            inference.changed = false;
            inference.circular = false;

            let found = find(&mut inference);

            if !inference.circular || !inference.changed {
                return found;
            }
        }

        UNKNOWN
    })
}

impl Inference<'_> {
    /// Notes that `count` more things were looked at.
    fn step(&mut self, count: usize) -> Option<()> {
        match self.steps.checked_sub(count) {
            Some(left) => {
                self.steps = left;
                Some(())
            }

            None => {
                self.steps = 0;
                None
            }
        }
    }

    /// Runs `find`, unless too much is waiting for it.
    fn deeper<T>(&mut self, find: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_DEPTH {
            return None;
        }

        self.depth += 1;
        let found = find(self);
        self.depth -= 1;

        found
    }

    /// What `key` is, found once in each round. While that happens, it is what it was
    /// in the round before.
    fn once(&mut self, key: Key, find: impl FnOnce(&mut Self) -> Guess) -> Guess {
        if let Some(entry) = self.found.get(&key)
            && entry.round == self.round
        {
            self.circular |= !entry.is_ready;
            return entry.guess.clone();
        }

        let round = self.round;

        let entry = self.found.entry(key.clone()).or_insert(Entry {
            guess: Guess::Nothing,
            round,
            is_ready: false,
        });

        entry.round = round;
        entry.is_ready = false;

        let guess = self
            .deeper(|this| Some(find(this)))
            .unwrap_or(Guess::Unknown);

        if let Some(entry) = self.found.get_mut(&key) {
            self.changed |= !entry.guess.is(&guess);
            entry.guess = guess.clone();
            entry.is_ready = true;
        }

        guess
    }

    // Names.

    /// What the name `name`, written alone in the token `at`, has.
    fn name(&mut self, file: &Rc<AxolFile>, name: &str, at: usize) -> Given {
        match self.workspace.find(file, name, at) {
            Some((owner, symbol)) => self.symbol(&owner, symbol),
            None => UNKNOWN,
        }
    }

    fn symbol(&mut self, file: &Rc<AxolFile>, symbol: usize) -> Given {
        if self.step(1).is_none() {
            return UNKNOWN;
        }

        if let Some(value) = self.named(file, symbol) {
            return Given::Named(value);
        }

        let key = Key::Symbol(file.path.clone(), symbol);

        Given::Typed(self.once(key, |this| this.find_symbol(file, symbol)))
    }

    /// The module, type or function that `symbol` always is.
    fn named(&mut self, file: &Rc<AxolFile>, symbol: usize) -> Option<Value> {
        let key = (file.path.clone(), symbol);

        if let Some(found) = self.named.get(&key) {
            return found.clone();
        }

        let index = &file.index;
        let declared = &index.symbols[symbol];

        // The hint says what it is, but not which one. And an object can have
        // something else in the place of a method.
        let may_be_another = declared.hint.is_some()
            || declared.variadic
            || matches!(declared.kind, AxolSymbolKind::Param | AxolSymbolKind::Each)
            || declared.kind == AxolSymbolKind::Method
                && index
                    .assignments_to_members(&declared.name)
                    .next()
                    .is_some()
            || is_repeated(index, symbol);

        let found = if may_be_another {
            None
        } else {
            self.workspace.value_of(file, symbol)
        };

        let found = found.filter(|value| !matches!(value, Value::Object(..) | Value::Plain));

        self.named.insert(key, found.clone());
        found
    }

    fn find_symbol(&mut self, file: &Rc<AxolFile>, symbol: usize) -> Guess {
        let index = &file.index;
        let declared = &index.symbols[symbol];

        if declared.variadic {
            let item = declared.hint.and_then(|hint| self.hint(file, hint).known());

            return Guess::of(Kind::Vec(item));
        }

        if let Some(hint) = declared.hint {
            return self.hint(file, hint);
        }

        // A contour says it when it is known.
        let is_unsaid = file.is_outline
            && matches!(declared.given, AxolGiven::Nothing)
            && matches!(
                declared.kind,
                AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Field
            );

        if is_unsaid || is_repeated(index, symbol) {
            return Guess::Unknown;
        }

        let first = match declared.kind {
            AxolSymbolKind::Param => {
                return match self.workspace.self_type(file, symbol) {
                    Some(owner) if !index.is_reassigned(symbol) => {
                        Guess::of(Kind::Object(file.clone(), owner))
                    }

                    _ => Guess::Unknown,
                };
            }

            AxolSymbolKind::Each => self.each(file, symbol),
            AxolSymbolKind::Var => self.given(file, declared.given),

            AxolSymbolKind::Const => return self.given(file, declared.given),

            AxolSymbolKind::Field => {
                let guess = self.given(file, declared.given);

                if declared.constant {
                    return guess;
                }

                let guess = index.constructed_with(&declared.name).iter().fold(
                    guess,
                    |all, value| match all {
                        Guess::Unknown => all,
                        _ => all.or(self.value(file, *value).guess()),
                    },
                );

                let assigned = index.assignments_to_members(&declared.name);

                return match self.assigned(file, symbol, guess, assigned) {
                    // It must get something in another file.
                    Guess::Known(found) if found.is_nil() => Guess::Unknown,
                    guess => guess,
                };
            }

            AxolSymbolKind::Type => Guess::of(Kind::Type),
            AxolSymbolKind::Mod => Guess::of(Kind::Mod),

            AxolSymbolKind::Func | AxolSymbolKind::Oper | AxolSymbolKind::Method => {
                Guess::of(kind_of_function(file, symbol))
            }
        };

        if declared.scope == AxolScope::Member {
            // Any file that reaches a `mod` can change what it has.
            if declared.kind == AxolSymbolKind::Var && is_seen_by_others(file, symbol) {
                return Guess::Unknown;
            }

            let assigned = index.assignments_to_members(&declared.name);

            return self.assigned(file, symbol, first, assigned);
        }

        self.assigned(file, symbol, first, index.assignments_to(symbol))
    }

    /// What `symbol` has, that starts as `first` and gets the values of `assigned`.
    fn assigned<'a>(
        &mut self,
        file: &Rc<AxolFile>,
        symbol: usize,
        first: Guess,
        assigned: impl Iterator<Item = &'a AxolAssignment>,
    ) -> Guess {
        let index = &file.index;
        let mut all = first;

        for assignment in assigned {
            if matches!(all, Guess::Unknown) || self.step(1).is_none() {
                return Guess::Unknown;
            }

            let guess = match index.token(assignment.operator) {
                Some(FireToken::Equals) => self.given(file, assignment.given),

                // Only the type of the left matters, and it is this one.
                Some(operator) => match (assignment.given, method_of_assignment(operator)) {
                    (AxolGiven::Incomplete, _) | (_, None) => Guess::Unknown,

                    (_, Some(method)) => {
                        let left = self.symbol(file, symbol).guess();

                        self.arithmetic(left, method)
                    }
                },

                None => Guess::Unknown,
            };

            all = all.or(guess);
        }

        all
    }

    fn given(&mut self, file: &Rc<AxolFile>, given: AxolGiven) -> Guess {
        match given {
            AxolGiven::Nothing => Guess::of(Kind::Nil),
            AxolGiven::Value(value) => self.value(file, value).guess(),
            AxolGiven::Incomplete => Guess::Unknown,
        }
    }

    /// The variable of a `for each`.
    fn each(&mut self, file: &Rc<AxolFile>, symbol: usize) -> Guess {
        let Some(each) = file.index.each(symbol) else {
            return Guess::Unknown;
        };

        let is_first_of_two = each.count == 2 && each.position == 0;

        let through = match each.count {
            1 | 2 => self.value(file, each.through).guess(),
            _ => Guess::Unknown,
        };

        through.each(|kind| match kind {
            Kind::Vec(_) if is_first_of_two => Guess::of(Kind::Int),
            Kind::Vec(item) => item.clone().map_or(Guess::Unknown, Guess::Known),
            Kind::Map(key, _) if is_first_of_two => known(key),
            Kind::Map(_, value) => known(value),

            // It is an error to go through it.
            Kind::Nil => Guess::Nothing,
            _ => Guess::Unknown,
        })
    }

    // Functions.

    /// What calling `value` gives.
    fn call(&mut self, value: Value) -> Guess {
        match value {
            Value::Func(file, symbol) => self.returned(&file, symbol),

            // An inherited `__new` makes what it says, whatever the type is.
            Value::Type(file, symbol) => match self.member_of(&file, symbol, "__new") {
                Some((owner, new)) => match self.symbol(&owner, new) {
                    Given::Named(Value::Func(owner, new)) => self.returned(&owner, new),
                    _ => Guess::Unknown,
                },

                None => Guess::Unknown,
            },

            _ => Guess::Unknown,
        }
    }

    /// What the function `symbol` returns.
    fn returned(&mut self, file: &Rc<AxolFile>, symbol: usize) -> Guess {
        let index = &file.index;
        let function = &index.symbols[symbol];

        // `throw`, of Axol, never does.
        if file.is_std && function.name == "throw" {
            return Guess::Nothing;
        }

        if let Some(hint) = function.returns {
            return self.hint(file, hint);
        }

        match index.body(symbol) {
            // They have nothing inside.
            Some(open) if !file.is_std && !file.is_outline => self.returned_by(file, open),
            _ => Guess::Unknown,
        }
    }

    /// What the function whose body starts at `open` returns, without a `->`.
    fn returned_by(&mut self, file: &Rc<AxolFile>, open: usize) -> Guess {
        // What comes after may be of it or not.
        if file.index.pair(open).is_none() {
            return Guess::Unknown;
        }

        let key = Key::Returned(file.path.clone(), open);

        self.once(key, |this| {
            let mut all = Guess::Nothing;

            for given in file.index.returns(open) {
                if matches!(all, Guess::Unknown) || this.step(1).is_none() {
                    return Guess::Unknown;
                }

                all = all.or(this.given(file, *given));
            }

            if file.index.never_ends(open) {
                all
            } else {
                all.or(Guess::of(Kind::Nil))
            }
        })
    }

    // Members.

    /// The member `name` of a type.
    fn member_of(
        &mut self,
        file: &Rc<AxolFile>,
        symbol: usize,
        name: &str,
    ) -> Option<(Rc<AxolFile>, usize)> {
        // All the symbols of the file are looked at.
        self.step(1 + file.index.symbols.len() / 16)?;

        match self.workspace.find_member(file, symbol, name) {
            Member::Found(owner, member) => Some((owner, member)),
            Member::Missing | Member::Unknown => None,
        }
    }

    /// What `value.name` or `value:name` has.
    fn member(&mut self, value: Given, name: &str, is_colon: bool) -> Given {
        let value = match value {
            Given::Named(value) => value,

            // Of `T|nil`, only `T` has members.
            Given::Typed(guess) => {
                let found = match guess {
                    Guess::Known(found) => found,
                    guess => return Given::Typed(guess),
                };

                let Some(kind) = found.only() else {
                    return Given::Typed(if found.is_nil() {
                        Guess::Nothing
                    } else {
                        Guess::Unknown
                    });
                };

                let value = match (kind, builtin(kind)) {
                    (Kind::Object(file, symbol), _) => Some(Value::Object(file.clone(), *symbol)),
                    (_, Some(name)) => self.workspace.builtin_value(name),
                    _ => None,
                };

                match value {
                    Some(value) => value,
                    None => return UNKNOWN,
                }
            }
        };

        let size = match &value {
            Value::File(file)
            | Value::Mod(file, _)
            | Value::Type(file, _)
            | Value::Object(file, _)
            | Value::Func(file, _) => file.index.symbols.len(),

            Value::Plain => 0,
        };

        if self.step(1 + size / 16).is_none() {
            return UNKNOWN;
        }

        match self.workspace.member(&value, name, is_colon) {
            Some(AxolMeaning::Symbol(owner, member)) => self.symbol(&owner, member),
            Some(AxolMeaning::Module(_)) | None => UNKNOWN,
        }
    }

    /// What the special method `name` of an object gives.
    fn special(&mut self, file: &Rc<AxolFile>, symbol: usize, name: &str) -> Guess {
        let Some((owner, method)) = self.member_of(file, symbol, name) else {
            return Guess::Unknown;
        };

        match self.symbol(&owner, method) {
            Given::Named(value) => self.call(value),
            Given::Typed(_) => Guess::Unknown,
        }
    }

    // Operators.

    /// `left + right`, and the others that give what the left is: the right is of the
    /// same type, or it is an error.
    fn arithmetic(&mut self, left: Guess, method: &str) -> Guess {
        left.each(|kind| match kind {
            Kind::Object(file, symbol) => self.special(file, *symbol, method),
            Kind::String if method == "__concat" => Guess::of(Kind::String),
            kind if kind.is_number() && method != "__concat" => Guess::of(kind.clone()),
            _ => Guess::Nothing,
        })
    }

    /// `left < right`, `!left`...: a bool, unless the left is an object.
    fn question(&mut self, left: Guess, method: &str) -> Guess {
        left.each(|kind| match kind {
            Kind::Object(file, symbol) => self.special(file, *symbol, method),
            _ => Guess::of(Kind::Bool),
        })
    }

    fn negate(&mut self, value: Guess) -> Guess {
        value.each(|kind| match kind {
            Kind::Object(file, symbol) => self.special(file, *symbol, "__negate"),
            Kind::Int | Kind::F32 | Kind::F64 => Guess::of(kind.clone()),
            _ => Guess::Nothing,
        })
    }

    /// `left & right` and `left | right`, that always look at both.
    fn both(&mut self, left: Guess, method: &str) -> Guess {
        left.each(|kind| match kind {
            Kind::Object(file, symbol) => self.special(file, *symbol, method),
            Kind::Bool => Guess::of(Kind::Bool),
            _ => Guess::Unknown,
        })
    }

    /// `v[0]`
    fn item(&mut self, value: Guess) -> Guess {
        value.each(|kind| match kind {
            Kind::String => Guess::of(Kind::String),
            Kind::Vec(item) => known(item),
            Kind::Map(_, value) => known(value),
            Kind::Nil => Guess::Nothing,
            _ => Guess::Unknown,
        })
    }

    // Expressions.

    /// What the expression made of all these tokens gives.
    fn value(&mut self, file: &Rc<AxolFile>, (start, end): AxolTokens) -> Given {
        let mut at = start;

        match self.expression(file, &mut at, end, 0) {
            Some(found) if at == end => found,

            // It is still being written, or it is not Fire.
            _ => UNKNOWN,
        }
    }

    /// Reads the expression at `at`, up to an operator that binds less than `min`. The
    /// numbers are the ones of Fire's parser. `None` if it is not a whole one.
    fn expression(
        &mut self,
        file: &Rc<AxolFile>,
        at: &mut usize,
        end: usize,
        min: u8,
    ) -> Option<Given> {
        self.deeper(|this| {
            let mut left = this.prefix(file, at, end)?;

            while *at < end {
                this.step(1)?;

                if is_operation(&file.index, *at) {
                    if OPERATION < min {
                        break;
                    }

                    left = Given::Typed(this.operation(file, at, end)?);
                    this.skip(file, at, end, OPERATION + 1)?;
                    continue;
                }

                let operator = file.index.token(*at)?;

                let Some((binds, right)) = binding(operator) else {
                    break;
                };

                if binds < min {
                    break;
                }

                *at += 1;

                if matches!(operator, FireToken::As) {
                    let start = *at;

                    *at = end_of_type(&file.index, start, end)?;
                    left = Given::Typed(this.hint(file, (start, *at)));
                    continue;
                }

                // The only ones that may give what is on the right.
                if matches!(operator, FireToken::DoubleAmpersand | FireToken::DoublePipe) {
                    let right = this.expression(file, at, end, right)?.guess();

                    left = Given::Typed(match (left.guess(), right) {
                        (Guess::Known(left), Guess::Known(right))
                            if left.is_bool() && right.is_bool() =>
                        {
                            Guess::of(Kind::Bool)
                        }

                        (Guess::Nothing, Guess::Nothing) => Guess::Nothing,

                        (Guess::Nothing, Guess::Known(found))
                        | (Guess::Known(found), Guess::Nothing)
                            if found.is_bool() =>
                        {
                            Guess::Nothing
                        }

                        _ => Guess::Unknown,
                    });

                    continue;
                }

                this.skip(file, at, end, right)?;

                let value = left.guess();

                left = Given::Typed(match operator {
                    FireToken::DoubleEquals | FireToken::ExclamationEquals => Guess::of(Kind::Bool),
                    FireToken::LessThan => this.question(value, "__less"),
                    FireToken::LessThanEquals => this.question(value, "__less_equal"),
                    FireToken::GreaterThan => this.question(value, "__greater"),
                    FireToken::GreaterThanEquals => this.question(value, "__greater_equal"),
                    FireToken::Ampersand => this.both(value, "__and"),
                    FireToken::Pipe => this.both(value, "__or"),
                    operator => this.arithmetic(value, arithmetic_method(operator)?),
                });

                let is_ordering = |token: Option<&FireToken>| {
                    matches!(
                        token,
                        Some(
                            FireToken::LessThan
                                | FireToken::LessThanEquals
                                | FireToken::GreaterThan
                                | FireToken::GreaterThanEquals
                        )
                    )
                };

                // `a < b < c` is `a < b & b < c`.
                if is_ordering(Some(operator))
                    && *at < end
                    && is_ordering(file.index.token(*at))
                    && !matches!(&left, Given::Typed(Guess::Known(found)) if found.is_bool())
                {
                    left = UNKNOWN;
                }
            }

            Some(left)
        })
    }

    /// Reads the operation of `a op b`, and gives what it returns.
    fn operation(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Guess> {
        let start = *at;

        *at = end_of_operation(&file.index, start, end)?;

        Some(match file.index.name(start) {
            Some(_) => match self.path(file, (start, *at)) {
                Given::Named(value @ Value::Func(..)) => self.call(value),
                _ => Guess::Unknown,
            },

            None => Guess::Unknown,
        })
    }

    /// What `a:b:c` has.
    fn path(&mut self, file: &Rc<AxolFile>, (start, end): AxolTokens) -> Given {
        let Some(name) = file.index.name(start) else {
            return UNKNOWN;
        };

        let mut value = self.name(file, name, start);

        for at in (start + 2..end).step_by(2) {
            let Some(name) = file.index.name(at) else {
                return UNKNOWN;
            };

            value = self.member(value, name, true);
        }

        value
    }

    /// Reads what an operator has on its left: `-x`, `!x`, `try f()` or a value.
    fn prefix(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Given> {
        let token = file.index.token(*at).filter(|_| *at < end)?;

        match token {
            FireToken::Minus | FireToken::Exclamation => {
                *at += 1;

                let value = self.expression(file, at, end, UNARY)?.guess();

                Some(Given::Typed(match token {
                    FireToken::Minus => self.negate(value),
                    _ => self.question(value, "__not"),
                }))
            }

            FireToken::Try => {
                *at += 1;

                let mut value = self.postfix(file, at, end)?.guess();

                if *at < end && is_operation(&file.index, *at) {
                    value = self.operation(file, at, end)?;
                    *at = end_of_postfix(&file.index, *at, end)?;
                }

                let failed = if *at < end && matches!(file.index.token(*at), Some(FireToken::Else))
                {
                    *at += 1;
                    self.deeper(|this| this.prefix(file, at, end))?.guess()
                } else {
                    Guess::of(Kind::Nil)
                };

                Some(Given::Typed(value.or(failed)))
            }

            _ => self.postfix(file, at, end),
        }
    }

    /// Reads a value, and then the members, calls and indices after it.
    fn postfix(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Given> {
        let index = &file.index;
        let mut value = self.primary(file, at, end)?;

        while *at < end {
            let start = *at;

            let Some(next) = end_of_suffix(index, start, end)? else {
                break;
            };

            self.step(1)?;
            *at = next;

            value = match index.token(start)? {
                FireToken::LeftParenthesis => Given::Typed(match value {
                    Given::Named(value) => self.call(value),
                    Given::Typed(Guess::Nothing) => Guess::Nothing,
                    Given::Typed(_) => Guess::Unknown,
                }),

                FireToken::LeftBracket => Given::Typed(self.item(value.guess())),

                FireToken::Colon if index.name(start + 1).is_none() => match value {
                    Given::Named(Value::Type(owner, symbol)) => {
                        Given::of(Kind::Object(owner, symbol))
                    }

                    _ => UNKNOWN,
                },

                token => {
                    let is_colon = matches!(token, FireToken::Colon);

                    self.member(value, index.name(start + 1)?, is_colon)
                }
            };
        }

        Some(value)
    }

    /// Reads what an expression can start with.
    fn primary(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Given> {
        let index = &file.index;
        let start = *at;

        *at = end_of_primary(index, start, end)?;

        if let Some(path) = index.import_at(start) {
            return Some(match self.workspace.import(file, path) {
                Some(module) => Given::Named(Value::File(module)),
                None => Given::of(Kind::Mod),
            });
        }

        let kind = match index.token(start)? {
            FireToken::Nil => Kind::Nil,
            FireToken::IntLiteral(_) => Kind::Int,
            FireToken::UintLiteral(_) => Kind::Uint,
            FireToken::ByteLiteral(_) => Kind::Byte,
            FireToken::Float32Literal(_) => Kind::F32,
            FireToken::Float64Literal(_) => Kind::F64,
            FireToken::StringLiteral(_) => Kind::String,
            FireToken::True | FireToken::False => Kind::Bool,

            FireToken::LeftParenthesis => {
                return Some(self.value(file, (start + 1, *at - 1)));
            }

            FireToken::LeftBracket => return Some(Given::Typed(self.vector(file, start))),
            FireToken::LeftCurlyBrace => return Some(Given::Typed(self.map(file, start))),

            FireToken::Identifier(_) => {
                return Some(self.name(file, index.name(start)?, start));
            }

            // Alone, they are types: `x = int;`.
            FireToken::Func if *at > start + 1 => Kind::Func,
            FireToken::Oper if *at > start + 1 => Kind::Oper,
            FireToken::Mod if *at > start + 1 => Kind::Mod,
            _ => Kind::Type,
        };

        Some(Given::of(kind))
    }

    /// The `[1, 2]` that starts at `open`.
    fn vector(&mut self, file: &Rc<AxolFile>, open: usize) -> Guess {
        let Some(close) = file.index.pair(open) else {
            return Guess::Unknown;
        };

        let mut at = open + 1;
        let mut items = Guess::Nothing;

        if at == close {
            return Guess::of(Kind::Vec(None));
        }

        while at < close {
            let item = self.expression(file, &mut at, close, 0);
            let is_ended = at == close || matches!(file.index.token(at), Some(FireToken::Comma));

            let item = match item {
                Some(item) if is_ended => item.guess(),
                _ => return Guess::Unknown,
            };

            // An error, or it is still being found.
            if matches!(item, Guess::Nothing) {
                return Guess::Nothing;
            }

            items = items.or(item);
            at += 1;

            if matches!(items, Guess::Unknown) {
                break;
            }
        }

        Guess::of(Kind::Vec(items.known()))
    }

    /// The `{"a" = 1}` that starts at `open`.
    fn map(&mut self, file: &Rc<AxolFile>, open: usize) -> Guess {
        let Some(close) = file.index.pair(open) else {
            return Guess::Unknown;
        };

        let mut at = open + 1;
        let mut both = [Guess::Nothing, Guess::Nothing];

        if at == close {
            return Guess::of(Kind::Map(None, None));
        }

        while at < close {
            for (part, is_key) in both.iter_mut().zip([true, false]) {
                let item = self.expression(file, &mut at, close, 0);

                let is_ended = match file.index.token(at) {
                    Some(FireToken::Equals) => is_key,
                    Some(FireToken::Comma) => !is_key,
                    _ => !is_key && at == close,
                };

                let item = match item {
                    Some(item) if is_ended => item.guess(),
                    _ => return Guess::Unknown,
                };

                if matches!(item, Guess::Nothing) {
                    return Guess::Nothing;
                }

                *part = std::mem::replace(part, Guess::Nothing).or(item);
                at += 1;
            }

            if both.iter().all(|part| matches!(part, Guess::Unknown)) {
                break;
            }
        }

        let [key, value] = both;

        Guess::of(Kind::Map(key.known(), value.known()))
    }

    /// Goes over the expression at `at`, that ends where `expression` would say. There
    /// is no recursion here: a sum may have thousands of terms.
    fn skip(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize, min: u8) -> Option<()> {
        let index = &file.index;

        // An operator ends the expression if it binds less than all those that are
        // waiting for their right side.
        let mut min = min;

        *at = end_of_operand(index, *at, end)?;

        while *at < end {
            self.step(1)?;

            if is_operation(index, *at) {
                if OPERATION < min {
                    break;
                }

                *at = end_of_operation(index, *at, end)?;
                *at = end_of_operand(index, *at, end)?;
                continue;
            }

            let operator = index.token(*at)?;

            let Some((binds, right)) = binding(operator) else {
                break;
            };

            if binds < min {
                break;
            }

            *at = if matches!(operator, FireToken::As) {
                end_of_type(index, *at + 1, end)?
            } else {
                min = min.min(right);
                end_of_operand(index, *at + 1, end)?
            };
        }

        Some(())
    }

    // Type hints.

    /// The type that a hint says: `T`, `geo:T`, `vec[T]`, `T|nil`.
    fn hint(&mut self, file: &Rc<AxolFile>, (start, end): AxolTokens) -> Guess {
        let mut at = start;

        match self.hint_at(file, &mut at, end) {
            Some(guess) if at == end => guess,
            _ => Guess::Unknown,
        }
    }

    fn hint_at(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Guess> {
        self.deeper(|this| {
            let mut all = Guess::Nothing;

            loop {
                this.step(1)?;

                let guess = this.alternative(file, at, end)?;
                all = all.or(guess);

                if *at >= end || !matches!(file.index.token(*at), Some(FireToken::Pipe)) {
                    return Some(all);
                }

                *at += 1;
            }
        })
    }

    fn alternative(&mut self, file: &Rc<AxolFile>, at: &mut usize, end: usize) -> Option<Guess> {
        let index = &file.index;
        let start = *at;

        let has_items =
            start + 1 < end && matches!(index.token(start + 1), Some(FireToken::LeftBracket));

        let kind = match index.token(start).filter(|_| start < end)? {
            FireToken::Vec if has_items => {
                *at += 2;
                let item = self.hint_at(file, at, end)?;

                Kind::Vec(item.known())
            }

            FireToken::Map if has_items => {
                *at += 2;
                let key = self.hint_at(file, at, end)?;

                if !matches!(index.token(*at), Some(FireToken::Arrow)) {
                    return None;
                }

                *at += 1;
                let value = self.hint_at(file, at, end)?;

                Kind::Map(key.known(), value.known())
            }

            token => {
                *at = end_of_type(index, start, end)?;

                return Some(match token {
                    FireToken::Nil => Guess::of(Kind::Nil),
                    FireToken::Int => Guess::of(Kind::Int),
                    FireToken::Uint => Guess::of(Kind::Uint),
                    FireToken::Byte => Guess::of(Kind::Byte),
                    FireToken::Float32 => Guess::of(Kind::F32),
                    FireToken::Float64 => Guess::of(Kind::F64),
                    FireToken::Bool => Guess::of(Kind::Bool),
                    FireToken::String => Guess::of(Kind::String),
                    FireToken::Func => Guess::of(Kind::Func),
                    FireToken::Oper => Guess::of(Kind::Oper),
                    FireToken::Type => Guess::of(Kind::Type),
                    FireToken::Mod => Guess::of(Kind::Mod),
                    FireToken::Thread => Guess::of(Kind::Thread),
                    FireToken::Vec => Guess::of(Kind::Vec(None)),
                    FireToken::Map => Guess::of(Kind::Map(None, None)),

                    FireToken::Identifier(_) => match self.path(file, (start, *at)) {
                        Given::Named(Value::Type(owner, symbol)) => {
                            Guess::of(Kind::Object(owner, symbol))
                        }

                        _ => Guess::Unknown,
                    },

                    // `any`
                    _ => Guess::Unknown,
                });
            }
        };

        if !matches!(index.token(*at), Some(FireToken::RightBracket)) {
            return None;
        }

        *at += 1;
        Some(Guess::of(kind))
    }
}

fn known(found: &Option<AxolType>) -> Guess {
    found.clone().map_or(Guess::Unknown, Guess::Known)
}

/// The type in the std file `METHODS` with the methods of a kind.
fn builtin(kind: &Kind) -> Option<&'static str> {
    let token = match kind {
        Kind::String => FireToken::String,
        Kind::Vec(_) => FireToken::Vec,
        Kind::Map(..) => FireToken::Map,
        Kind::Type => FireToken::Type,
        Kind::Mod => FireToken::Mod,
        Kind::Thread => FireToken::Thread,
        _ => return None,
    };

    std_files::builtin_of(&token)
}

fn kind_of_function(file: &AxolFile, symbol: usize) -> Kind {
    let index = &file.index;
    let declared = &index.symbols[symbol];

    let is_oper = declared.kind == AxolSymbolKind::Oper
        || declared.header.is_some()
            && declared
                .value
                .is_some_and(|value| matches!(index.token(value.0), Some(FireToken::Oper)));

    if is_oper { Kind::Oper } else { Kind::Func }
}

/// Whether the name is declared twice at the top of the file. Each one has its own
/// values, but which of them a use is about depends on when it runs.
fn is_repeated(index: &AxolIndex, symbol: usize) -> bool {
    let is_top = |symbol: &AxolSymbol| symbol.scope == AxolScope::File;

    is_top(&index.symbols[symbol])
        && index
            .same_name(symbol)
            .filter(|other| is_top(&index.symbols[*other]))
            .nth(1)
            .is_some()
}

/// Whether another file can reach the `mod` that `symbol` is a member of.
fn is_seen_by_others(file: &AxolFile, symbol: usize) -> bool {
    let mut outer = &file.index.symbols[symbol];

    while let Some(parent) = outer.parent {
        outer = &file.index.symbols[parent];
    }

    // The entry file and one with no project can't be imported.
    let is_imported = file
        .package
        .as_ref()
        .is_some_and(|package| package.entry != file.path);

    is_imported && outer.scope == AxolScope::File && !outer.name.starts_with('_')
}

// Where things end. All give `None` for what is not whole.

/// How much the name between two values binds: `a is b`.
const OPERATION: u8 = 9;

/// The least that an operator binds to be part of what `-` and `!` are about.
const UNARY: u8 = 16;

/// How much an operator binds to its left and to its right.
fn binding(operator: &FireToken) -> Option<(u8, u8)> {
    Some(match operator {
        FireToken::DoublePipe | FireToken::Pipe => (2, 3),
        FireToken::DoubleAmpersand | FireToken::Ampersand => (4, 5),
        FireToken::DoubleEquals | FireToken::ExclamationEquals => (6, 7),

        FireToken::LessThan
        | FireToken::LessThanEquals
        | FireToken::GreaterThan
        | FireToken::GreaterThanEquals => (8, 9),

        FireToken::DoubleDot => (10, 10),
        FireToken::Plus | FireToken::Minus => (11, 12),
        FireToken::Asterisk | FireToken::Slash | FireToken::Percent => (13, 14),
        FireToken::As => (15, 16),
        FireToken::DoubleAsterisk => (16, 15),
        _ => return None,
    })
}

/// The special method that an operator calls when the left is an object.
fn arithmetic_method(operator: &FireToken) -> Option<&'static str> {
    Some(match operator {
        FireToken::Plus => "__add",
        FireToken::Minus => "__subtract",
        FireToken::Asterisk => "__multiply",
        FireToken::Slash => "__divide",
        FireToken::Percent => "__remainder",
        FireToken::DoubleAsterisk => "__power",
        FireToken::DoubleDot => "__concat",
        _ => return None,
    })
}

/// The one of `+=`, `++`...
fn method_of_assignment(operator: &FireToken) -> Option<&'static str> {
    arithmetic_method(&match operator {
        FireToken::PlusEquals | FireToken::DoublePlus => FireToken::Plus,
        FireToken::MinusEquals | FireToken::DoubleMinus => FireToken::Minus,
        FireToken::AsteriskEquals => FireToken::Asterisk,
        FireToken::SlashEquals => FireToken::Slash,
        FireToken::PercentEquals => FireToken::Percent,
        FireToken::DoubleAsteriskEquals => FireToken::DoubleAsterisk,
        _ => return None,
    })
}

/// Whether the operation of an `a op b` is at `at`, which is after a value.
fn is_operation(index: &AxolIndex, at: usize) -> bool {
    index.name(at).is_some() || matches!(index.token(at), Some(FireToken::Oper))
}

fn end_of_operation(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    match index.name(start) {
        Some(_) => end_of_path(index, start, end),
        None => end_of_primary(index, start, end).filter(|next| *next > start + 1),
    }
}

/// `a:b:c`
fn end_of_path(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    index.name(start).filter(|_| start < end)?;

    let mut at = start + 1;

    while at < end && index.is_path_colon(at) {
        index.name(at + 1).filter(|_| at + 1 < end)?;
        at += 2;
    }

    Some(at)
}

/// What comes after `as`, or one of the types of a hint, without what is in it.
fn end_of_type(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    match index.token(start).filter(|_| start < end)? {
        FireToken::Identifier(_) => end_of_path(index, start, end),
        token if is_type_word(token) => Some(start + 1),
        _ => None,
    }
}

/// `-x`, `!x`, `try f() else x`, or a value with what comes after it.
fn end_of_operand(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    let mut at = start;

    loop {
        match index.token(at).filter(|_| at < end)? {
            FireToken::Minus | FireToken::Exclamation => at += 1,

            FireToken::Try => {
                at = end_of_postfix(index, at + 1, end)?;

                if at < end && is_operation(index, at) {
                    at = end_of_operation(index, at, end)?;
                    at = end_of_postfix(index, at, end)?;
                }

                if at >= end || !matches!(index.token(at), Some(FireToken::Else)) {
                    return Some(at);
                }

                at += 1;
            }

            _ => return end_of_postfix(index, at, end),
        }
    }
}

fn end_of_postfix(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    let mut at = end_of_primary(index, start, end)?;

    while at < end
        && let Some(next) = end_of_suffix(index, at, end)?
    {
        at = next;
    }

    Some(at)
}

/// The call, index or member at `at`: `Some(None)` if there is none.
fn end_of_suffix(index: &AxolIndex, at: usize, end: usize) -> Option<Option<usize>> {
    let next = match index.token(at)? {
        FireToken::LeftParenthesis | FireToken::LeftBracket => index.pair(at)? + 1,

        FireToken::Colon if matches!(index.token(at + 1), Some(FireToken::LeftCurlyBrace)) => {
            index.pair(at + 1)? + 1
        }

        FireToken::Colon | FireToken::Dot => {
            index.name(at + 1)?;
            at + 2
        }

        _ => return Some(None),
    };

    (next <= end).then_some(Some(next))
}

/// What an expression can start with: a name, a literal, or something in brackets.
fn end_of_primary(index: &AxolIndex, start: usize, end: usize) -> Option<usize> {
    let next = index.token(start + 1);

    let is_literal = match index.token(start).filter(|_| start < end)? {
        FireToken::LeftParenthesis | FireToken::LeftBracket | FireToken::LeftCurlyBrace => {
            return index
                .pair(start)
                .map(|close| close + 1)
                .filter(|next| *next <= end);
        }

        FireToken::Identifier(_) => {
            index.name(start)?;

            return Some(match index.import_at(start) {
                Some(_) => start + 4,
                None => start + 1,
            });
        }

        FireToken::Nil
        | FireToken::IntLiteral(_)
        | FireToken::UintLiteral(_)
        | FireToken::ByteLiteral(_)
        | FireToken::Float32Literal(_)
        | FireToken::Float64Literal(_)
        | FireToken::StringLiteral(_)
        | FireToken::True
        | FireToken::False => return Some(start + 1),

        FireToken::Func | FireToken::Oper => matches!(next, Some(FireToken::LeftParenthesis)),
        FireToken::Mod => matches!(next, Some(FireToken::LeftCurlyBrace)),

        FireToken::Type => match next {
            Some(FireToken::LeftCurlyBrace | FireToken::Colon) => true,

            // `type Point`: the type itself.
            _ => return end_of_type(index, start + 1, end).or(Some(start + 1)),
        },

        token if is_type_word(token) => false,
        _ => return None,
    };

    if !is_literal {
        return Some(start + 1);
    }

    // Before the body there are only names and types, that have no `{`.
    let mut at = start + 1;

    while at < end {
        match index.token(at)? {
            FireToken::LeftCurlyBrace => {
                return index
                    .pair(at)
                    .map(|close| close + 1)
                    .filter(|next| *next <= end);
            }

            FireToken::LeftParenthesis => at = index.pair(at)? + 1,
            FireToken::Semicolon => return None,
            _ => at += 1,
        }
    }

    None
}

fn is_type_word(token: &FireToken) -> bool {
    std_files::is_plain(token)
        || std_files::builtin_of(token).is_some()
        || matches!(token, FireToken::Any | FireToken::Nil)
}
