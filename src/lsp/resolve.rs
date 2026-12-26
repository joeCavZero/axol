//! What a name is, through the files of the program.
//!
//! It reads files and runs nothing: when what a name is depends on something
//! that only happens at run time, the answer is that it is not known.
//!
//! Imports, aliases and supertypes can go in circles, and a file can have any
//! number of them, so each request has a limit of steps.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread;

use fire::lexer::FireToken;

use super::analyze::{AxolHome, canonical, find_home};
use super::index::{AxolIndex, AxolScope, AxolSymbolKind, AxolTokens};
use super::infer::value_at;
use super::position::{AxolTokenPlace, token_places};
use super::uri::{file_path, file_uri};
use super::{library_files, std_files};
use crate::bundle::index::AxolModuleOutline;
use crate::project::{AxolPackage, AxolPackages, AxolStorage};
use crate::standard::import::{AxolImportTarget, AxolImporter, resolve_import};

/// How many names and expressions a request may look at.
const MAX_STEPS: usize = 2000;

/// How many a request for a list may look at, and for each thing in it.
const MAX_LIST_STEPS: usize = 20_000;
const MAX_ITEM_STEPS: usize = 200;

/// How many threads read the files of a project.
const MAX_THREADS: usize = 8;

/// How many of them may be waiting for another.
const MAX_DEPTH: usize = 100;

pub struct AxolFile {
    /// Canonical.
    pub path: PathBuf,

    /// The one the editor gave, if the file is open there.
    pub uri: Option<String>,
    pub text: Arc<String>,
    pub index: AxolIndex,

    /// Whether it is one of the std, whose text is in this program and not on the
    /// disk.
    pub is_std: bool,

    /// Whether it is the contour of a module of a `.axol`, whose code is not there.
    /// Its path is not on the disk either.
    pub is_outline: bool,

    /// In a contour, the first token of each type that the author did not write, and
    /// whether it is certain.
    inferred: HashMap<usize, bool>,

    /// Whether it has the methods of the values that are not objects.
    pub is_methods: bool,

    /// Where its imports are resolved.
    pub package: Option<Rc<AxolPackage>>,
    places: OnceCell<Vec<AxolTokenPlace>>,
}

impl AxolFile {
    fn new(
        path: PathBuf,
        uri: Option<String>,
        text: Arc<String>,
        package: Option<Rc<AxolPackage>>,
    ) -> Self {
        let index = AxolIndex::new(&text);

        Self::with_index(path, uri, text, package, index)
    }

    /// `index` is the one of `text`.
    fn with_index(
        path: PathBuf,
        uri: Option<String>,
        text: Arc<String>,
        package: Option<Rc<AxolPackage>>,
        index: AxolIndex,
    ) -> Self {
        Self {
            is_std: false,
            is_outline: false,
            inferred: HashMap::new(),
            is_methods: path == std_files::path_of(std_files::METHODS),
            path,
            uri,
            index,
            text,
            package,
            places: OnceCell::new(),
        }
    }

    /// A module of a `.axol`.
    fn outline(
        path: PathBuf,
        uri: Option<String>,
        outline: AxolModuleOutline,
        package: Option<Rc<AxolPackage>>,
    ) -> Self {
        let inferred = outline.inferred.iter();

        Self {
            is_outline: true,
            inferred: inferred.map(|hint| (hint.token, hint.is_certain)).collect(),
            ..Self::new(path, uri, Arc::new(outline.text), package)
        }
    }

    /// Whether the author did not write this type.
    pub fn is_inferred(&self, hint: AxolTokens) -> bool {
        self.inferred.contains_key(&hint.0)
    }

    /// Whether the code leaves no doubt about this type.
    fn is_certain(&self, hint: AxolTokens) -> bool {
        self.inferred.get(&hint.0).copied().unwrap_or(true)
    }

    /// Where each token of the index is.
    pub fn places(&self) -> &[AxolTokenPlace] {
        self.places
            .get_or_init(|| token_places(&self.text, &self.index.tokens))
    }

    /// The text of these tokens, as it is in the file.
    pub fn source(&self, tokens: AxolTokens) -> &str {
        let places = self.places();

        let range = tokens
            .1
            .checked_sub(1)
            .and_then(|last| Some(places.get(tokens.0)?.start..places.get(last)?.end));

        range
            .and_then(|range| self.text.get(range))
            .unwrap_or_default()
    }
}

/// What a name, or the text of an import, stands for.
#[derive(Clone)]
pub enum AxolMeaning {
    /// A declaration of a file, by its place in `AxolIndex::symbols`.
    Symbol(Rc<AxolFile>, usize),

    /// A whole file.
    Module(Rc<AxolFile>),
}

/// What an expression gives, as far as it can be known.
#[derive(Clone)]
pub(super) enum Value {
    /// What `import` gives.
    File(Rc<AxolFile>),
    Mod(Rc<AxolFile>, usize),
    Type(Rc<AxolFile>, usize),
    Func(Rc<AxolFile>, usize),

    /// An object of this type.
    Object(Rc<AxolFile>, usize),

    /// A number, a bool or a function: it has nothing after a `.`.
    Plain,
}

/// What can come after the `.` of a value.
pub enum AxolMembers {
    /// The names of its type, each one once, and the methods that all the
    /// values of its kind have.
    Known(Vec<AxolMeaning>, Vec<AxolMeaning>),

    /// It is not known what the value is.
    Unknown,
}

/// What a name is in a type hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxolTypeUse {
    Type,

    /// A module, with some type in it.
    Module,
    None,
}

/// What is called: `f(1)`, `p.move(1)`, `T(1)`.
pub struct AxolCallee {
    pub file: Rc<AxolFile>,

    /// The function, method or `__new`.
    pub function: usize,

    /// Whether what is before the `.` is its first argument.
    pub has_self: bool,

    /// The type, if it is one that is called.
    pub constructed: Option<(Rc<AxolFile>, usize)>,
}

/// A member of a type.
pub(super) enum Member {
    Found(Rc<AxolFile>, usize),
    Missing,

    /// One of the supertypes is not known, and may have it.
    Unknown,
}

/// The files a request looks at, each one read once.
pub struct AxolWorkspace {
    /// The file of the request.
    pub file: Rc<AxolFile>,

    /// The texts in the editor, by canonical path.
    open: HashMap<PathBuf, (String, Arc<String>)>,
    packages: AxolPackages,
    files: RefCell<HashMap<PathBuf, Option<Rc<AxolFile>>>>,

    /// Those of the std, by name: they are also in `files`.
    std: RefCell<HashMap<&'static str, Rc<AxolFile>>>,

    /// The folder the editor opened, if it is a link, and the real one.
    link: Option<(PathBuf, PathBuf)>,

    steps: Cell<usize>,
    depth: Cell<usize>,

    /// Whether some answer is not there only because of a limit.
    gave_up: Cell<bool>,

    /// What each import leads to, by the file it is in: finding it looks at the
    /// disk.
    imports: RefCell<HashMap<(PathBuf, String), Option<Rc<AxolFile>>>>,

    /// Why the `axol.toml` around the file can't be used.
    pub problem: Option<String>,

    /// The symbols whose value is being found: one that needs itself has none.
    active: RefCell<Vec<(PathBuf, usize)>>,
}

impl AxolWorkspace {
    /// For a request about `uri`, one of the open `documents`. `None` if it
    /// is not open or not Fire code.
    pub fn new(documents: &[(String, Arc<String>)], uri: &str) -> Option<Self> {
        let (_, text) = documents.iter().find(|(open, _)| open == uri)?;

        let AxolHome {
            path,
            package,
            packages,
            problem,
        } = find_home(uri)?;

        let open = documents
            .iter()
            .filter_map(|(uri, text)| {
                Some((canonical(&file_path(uri)?), (uri.clone(), text.clone())))
            })
            .collect();

        let link = file_path(uri).and_then(|opened| find_link(&opened, &path));

        Some(Self {
            link,
            open,
            problem,
            ..Self::with_file(path, Some(uri.to_string()), text.clone(), package, packages)
        })
    }

    /// Without an editor: `path` is canonical, and has this text.
    pub fn of(
        path: PathBuf,
        text: Arc<String>,
        package: Option<AxolPackage>,
        packages: AxolPackages,
    ) -> Self {
        Self::with_file(path, None, text, package, packages)
    }

    fn with_file(
        path: PathBuf,
        uri: Option<String>,
        text: Arc<String>,
        package: Option<AxolPackage>,
        packages: AxolPackages,
    ) -> Self {
        // One of a library is there already, with it.
        let known = packages.outline(&path);
        let package = package.map(|package| packages.insert(package));

        let file = match known {
            Some(outline) if outline.text == *text => {
                AxolFile::outline(path.clone(), uri, outline, package)
            }

            known => AxolFile {
                is_outline: known.is_some() || library_files::is_library_file(&path),
                ..AxolFile::new(path.clone(), uri, text, package)
            },
        };

        let file = Rc::new(file);

        Self {
            files: RefCell::new(HashMap::from([(path, Some(file.clone()))])),
            file,
            std: RefCell::default(),
            open: HashMap::new(),
            packages,
            link: None,
            steps: Cell::new(MAX_STEPS),
            depth: Cell::new(0),
            gave_up: Cell::new(false),
            imports: RefCell::default(),
            problem: None,
            active: RefCell::default(),
        }
    }

    /// The URI to give the editor for `file`. If it opened the project by a
    /// link, all the files of the project are shown there. `None` if it is a file
    /// of the std or of a `.axol` and it could not be put on the disk.
    pub fn uri_of(&self, file: &AxolFile) -> Option<String> {
        if let Some(uri) = &file.uri {
            return Some(uri.clone());
        }

        if file.is_std && !std_files::write(&file.path, &file.text) {
            return None;
        }

        if file.is_outline {
            let AxolStorage::Bundle(bundle) = self.packages.storage_of(file.package.as_ref()?)
            else {
                return None;
            };

            return library_files::put(&bundle, &file.path, &file.text).map(|path| file_uri(&path));
        }

        let linked = self.link.as_ref().and_then(|(link, real)| {
            let path = link.join(file.path.strip_prefix(real).ok()?);

            (canonical(&path) == file.path).then_some(path)
        });

        Some(file_uri(linked.as_ref().unwrap_or(&file.path)))
    }

    /// What the token `at` stands for, when `meaning` does not know: the member of a
    /// value whose type is inferred. It is not certain, so it is only to be shown.
    pub fn inferred_meaning(&self, file: &Rc<AxolFile>, at: usize) -> Option<AxolMeaning> {
        let index = &file.index;
        let name = index.name(at)?;
        let before = at.checked_sub(1)?;

        if !matches!(index.token(before), Some(FireToken::Dot)) {
            return None;
        }

        let value = value_at(self, file, (index.chain_start(before)?, before))?;

        self.member(&value, name, false)
    }

    /// `evaluate`, or what is inferred.
    fn evaluate_or_infer(&self, file: &Rc<AxolFile>, tokens: AxolTokens) -> Option<Value> {
        self.evaluate(file, tokens)
            .or_else(|| value_at(self, file, tokens))
    }

    /// What the token `at` of `file` stands for: a name, used or declared, or
    /// the text of an import.
    pub fn meaning(&self, file: &Rc<AxolFile>, at: usize) -> Option<AxolMeaning> {
        let index = &file.index;

        if let Some(FireToken::StringLiteral(_)) = index.token(at) {
            let path = index.import_at(at.checked_sub(2)?)?;

            return self.import(file, path).map(AxolMeaning::Module);
        }

        let name = index.name(at)?;

        if let Some(symbol) = index.declared_at(at) {
            return Some(AxolMeaning::Symbol(file.clone(), symbol));
        }

        // The type of `T:{name = 1}`.
        if let Some(open) = index.construction_of(at) {
            let end = open.checked_sub(1)?;

            return match self.evaluate(file, (index.chain_start(end)?, end))? {
                Value::Type(owner, symbol) => self.field(&owner, symbol, name),
                _ => None,
            };
        }

        let before = at.checked_sub(1).filter(|before| {
            index.is_path_colon(*before) || matches!(index.token(*before), Some(FireToken::Dot))
        });

        match before {
            Some(before) => {
                let value = self.evaluate(file, (index.chain_start(before)?, before))?;

                self.member(&value, name, index.is_path_colon(before))
            }

            None => {
                let (file, symbol) = self.find(file, name, at)?;

                Some(AxolMeaning::Symbol(file, symbol))
            }
        }
    }

    /// `meaning`, and what it is another name of, up to the original.
    pub fn originals(&self, meaning: AxolMeaning) -> Vec<AxolMeaning> {
        let mut found = vec![meaning];
        let mut seen = HashSet::new();

        while let Some(AxolMeaning::Symbol(file, symbol)) = found.last() {
            if !seen.insert((file.path.clone(), *symbol)) {
                // A circle has no original.
                found.truncate(1);
                break;
            }

            match self.original(file, *symbol) {
                Some(original) => found.push(original),
                None => break,
            }
        }

        found
    }

    /// What `symbol` is another name of: `a:b as c;`, `const c = a:b;`, or an
    /// import. A `var` with the value of another is not, unless the value has
    /// a declaration of its own, as a function does.
    fn original(&self, file: &Rc<AxolFile>, symbol: usize) -> Option<AxolMeaning> {
        let index = &file.index;
        let declared = &index.symbols[symbol];
        let (start, end) = declared.value?;

        // The last one is the slowest to know.
        if !index.is_path((start, end)) || !declared.constant && index.is_reassigned(symbol) {
            return None;
        }

        if let Some(path) = index.import_at(start)
            && end == start + 4
        {
            return self.import(file, path).map(AxolMeaning::Module);
        }

        let original = self.meaning(file, end - 1)?;

        let is_alias = declared.from_as
            || declared.constant
            || match &original {
                AxolMeaning::Module(_) => true,
                AxolMeaning::Symbol(file, symbol) => file.index.symbols[*symbol].header.is_some(),
            };

        is_alias.then_some(original)
    }

    // Lists.

    /// Lets a request look at more, for each thing in a list has its own limit.
    pub fn start_list(&self) {
        self.steps.set(MAX_LIST_STEPS);
    }

    /// Runs `look` with the limit of one thing in a list.
    pub fn for_item<T>(&self, look: impl FnOnce() -> T) -> T {
        let left = self.steps.get();
        let limit = left.min(MAX_ITEM_STEPS);

        self.steps.set(limit);
        let found = look();
        self.steps.set(left - (limit - self.steps.get()));

        found
    }

    /// Runs `look` with a limit of its own, whatever was used before: a search
    /// through a whole project must not end in the middle of it. Whether
    /// something is missing because of the limit is in `gave_up`.
    pub(super) fn for_token<T>(&self, look: impl FnOnce() -> T) -> T {
        self.steps.set(MAX_STEPS);
        look()
    }

    /// Runs `look` with this limit, and leaves everything else as it was: what it could
    /// not find changes nothing for the others.
    pub(super) fn for_limit<T>(&self, limit: usize, look: impl FnOnce() -> T) -> T {
        let steps = self.steps.replace(limit);
        let depth = self.depth.replace(0);
        let gave_up = self.gave_up.get();

        let found = look();

        self.steps.set(steps);
        self.depth.set(depth);
        self.gave_up.set(gave_up);
        found
    }

    /// Whether some answer since the start is not there because of a limit.
    pub(super) fn gave_up(&self) -> bool {
        self.gave_up.get()
    }

    /// What can come after the `.` in the token `dot`.
    pub fn members_before(&self, file: &Rc<AxolFile>, dot: usize) -> Option<AxolMembers> {
        let start = file.index.chain_start(dot)?;

        let Some(value) = self.evaluate_or_infer(file, (start, dot)) else {
            let is_number = matches!(
                file.index.token(start),
                Some(
                    FireToken::IntLiteral(_)
                        | FireToken::UintLiteral(_)
                        | FireToken::ByteLiteral(_)
                        | FireToken::Float32Literal(_)
                        | FireToken::Float64Literal(_)
                )
            );

            return (!is_number).then_some(AxolMembers::Unknown);
        };

        let (file, symbol, builtin) = match &value {
            Value::File(_) | Value::Mod(..) => {
                return Some(AxolMembers::Known(
                    Vec::new(),
                    self.builtin_members("Module"),
                ));
            }

            Value::Type(file, symbol) => (file, *symbol, "Type"),
            Value::Object(file, symbol) => (file, *symbol, "Object"),
            Value::Func(..) | Value::Plain => return None,
        };

        let mut own = Vec::new();
        self.add_members(
            file,
            symbol,
            &mut HashSet::new(),
            &mut HashSet::new(),
            &mut own,
        );

        let shared = if file.is_methods {
            Vec::new()
        } else {
            let mut shared = self.builtin_members(builtin);

            shared.retain(|method| {
                let name = method.name();

                !own.iter().any(|member: &AxolMeaning| member.name() == name)
            });

            shared
        };

        Some(AxolMembers::Known(own, shared))
    }

    /// Adds the members of a type and of what it extends, in the order that
    /// `find_member` looks for them.
    fn add_members(
        &self,
        file: &Rc<AxolFile>,
        symbol: usize,
        names: &mut HashSet<String>,
        types: &mut HashSet<(PathBuf, usize)>,
        members: &mut Vec<AxolMeaning>,
    ) {
        if !types.insert((file.path.clone(), symbol)) || self.depth.get() >= MAX_DEPTH {
            return;
        }

        let index = &file.index;

        for member in last_of_each(index, index.members(symbol)) {
            if names.insert(index.symbols[member].name.clone()) {
                members.push(AxolMeaning::Symbol(file.clone(), member));
            }
        }

        for tokens in index.symbols[symbol].supers.iter().rev() {
            if let Some(Value::Type(owner, parent)) = self.evaluate(file, *tokens) {
                self.depth.set(self.depth.get() + 1);
                self.add_members(&owner, parent, names, types, members);
                self.depth.set(self.depth.get() - 1);
            }
        }
    }

    /// The methods of a type of the std file `METHODS`.
    pub fn builtin_members(&self, name: &str) -> Vec<AxolMeaning> {
        let Some((file, symbol)) = self.builtin(name) else {
            return Vec::new();
        };

        file.index
            .members(symbol)
            .map(|member| AxolMeaning::Symbol(file.clone(), member))
            .collect()
    }

    /// The names that every file has.
    pub fn globals(&self) -> Vec<AxolMeaning> {
        self.std_file(std_files::GLOBALS)
            .map(|file| exports(&file))
            .unwrap_or_default()
    }

    /// What a module shows, if what is before the `:` in the token `colon` is
    /// one.
    pub fn exports_before(&self, file: &Rc<AxolFile>, colon: usize) -> Option<Vec<AxolMeaning>> {
        let start = file.index.chain_start(colon)?;

        match self.evaluate(file, (start, colon))? {
            Value::File(module) => Some(exports(&module)),

            Value::Mod(owner, symbol) => Some(
                last_of_each(&owner.index, owner.index.members(symbol))
                    .into_iter()
                    .map(|member| AxolMeaning::Symbol(owner.clone(), member))
                    .collect(),
            ),

            _ => None,
        }
    }

    /// The fields of the type before the `:{` whose `{` is the token `open`.
    pub fn fields_before(&self, file: &Rc<AxolFile>, open: usize) -> Option<Vec<AxolMeaning>> {
        let end = open.checked_sub(1)?;

        match self.evaluate(file, (file.index.chain_start(end)?, end))? {
            Value::Type(owner, symbol) => {
                let mut members = Vec::new();

                self.add_members(
                    &owner,
                    symbol,
                    &mut HashSet::new(),
                    &mut HashSet::new(),
                    &mut members,
                );

                members.retain(|member| member.kind() == Some(AxolSymbolKind::Field));
                Some(members)
            }

            _ => None,
        }
    }

    /// Whether a declaration can be used where a type goes.
    pub fn type_use(&self, meaning: &AxolMeaning) -> AxolTypeUse {
        let AxolMeaning::Symbol(file, symbol) = meaning else {
            return AxolTypeUse::None;
        };

        if !may_name_a_type(file, *symbol) {
            return AxolTypeUse::None;
        }

        match self.value_of(file, *symbol) {
            Some(Value::Type(..)) => AxolTypeUse::Type,

            Some(Value::File(module)) => {
                let has_types = exports(&module).iter().any(|name| match name {
                    AxolMeaning::Symbol(file, symbol) => may_name_a_type(file, *symbol),
                    AxolMeaning::Module(_) => false,
                });

                if has_types {
                    AxolTypeUse::Module
                } else {
                    AxolTypeUse::None
                }
            }

            Some(Value::Mod(owner, symbol)) => {
                let mut members = owner.index.members(symbol);

                if members.any(|member| may_name_a_type(&owner, member)) {
                    AxolTypeUse::Module
                } else {
                    AxolTypeUse::None
                }
            }

            _ => AxolTypeUse::None,
        }
    }

    /// What is called with the `(` in the token `open`. `None` if nothing is, or
    /// it is not known.
    pub fn callee(&self, file: &Rc<AxolFile>, open: usize) -> Option<AxolCallee> {
        let index = &file.index;
        let last = open.checked_sub(1)?;

        let is_member = matches!(
            last.checked_sub(1).and_then(|dot| index.token(dot)),
            Some(FireToken::Dot)
        );

        let mut has_self = false;

        let value = match index.name(last).filter(|_| is_member) {
            Some(name) => {
                let dot = last - 1;
                let receiver = self.evaluate_or_infer(file, (index.chain_start(dot)?, dot))?;

                let AxolMeaning::Symbol(owner, symbol) = self.member(&receiver, name, false)?
                else {
                    return None;
                };

                // Of a type, the methods get the object as any other argument.
                has_self = owner.index.symbols[symbol].kind == AxolSymbolKind::Method
                    && (owner.is_methods || matches!(receiver, Value::Object(..)));

                self.value_of(&owner, symbol)?
            }

            None => self.evaluate_or_infer(file, (index.chain_start(open)?, open))?,
        };

        match value {
            Value::Func(file, function) => Some(AxolCallee {
                file,
                function,
                has_self,
                constructed: None,
            }),

            Value::Type(file, symbol) => match self.find_member(&file, symbol, "__new") {
                Member::Found(owner, new) => match self.value_of(&owner, new)? {
                    Value::Func(owner, function) => Some(AxolCallee {
                        file: owner,
                        function,
                        has_self: false,
                        constructed: Some((file, symbol)),
                    }),

                    _ => None,
                },

                Member::Missing | Member::Unknown => None,
            },

            _ => None,
        }
    }

    /// The paths that an `import` of `file` accepts, each with its file. The
    /// modules of the std are not here.
    pub fn importable(&self, file: &AxolFile) -> Vec<(String, PathBuf)> {
        let Some(package) = &file.package else {
            return Vec::new();
        };

        let importer = AxolImporter {
            file: file.path.clone(),
            package: Some(package.clone()),
        };

        let libraries = package.dependencies.iter().map(|d| format!("@{}", d.name));

        local_paths(&package.root)
            .into_iter()
            .chain(libraries)
            .filter_map(
                |path| match resolve_import(&path, &importer, &self.packages) {
                    Ok(AxolImportTarget::Local { file: found, .. }) if found != file.path => {
                        Some((path, found))
                    }

                    _ => None,
                },
            )
            .collect()
    }

    /// Where the libraries of the project are.
    pub(super) fn packages(&self) -> &AxolPackages {
        &self.packages
    }

    /// The text of a file, if it is open in the editor.
    pub fn open_text(&self, path: &Path) -> Option<&str> {
        self.open.get(path).map(|(_, text)| text.as_str())
    }

    // Files.

    pub(super) fn import(&self, file: &AxolFile, path: &str) -> Option<Rc<AxolFile>> {
        self.step()?;

        let key = (file.path.clone(), path.to_string());

        if let Some(found) = self.imports.borrow().get(&key) {
            return found.clone();
        }

        let found = self.find_import(file, path);

        self.imports.borrow_mut().insert(key, found.clone());
        found
    }

    fn find_import(&self, file: &AxolFile, path: &str) -> Option<Rc<AxolFile>> {
        let importer = AxolImporter {
            file: file.path.clone(),
            package: file.package.clone(),
        };

        match resolve_import(path, &importer, &self.packages) {
            Ok(AxolImportTarget::Local { file, package }) => self.load(file, package),
            Ok(AxolImportTarget::Std(name)) => self.std_file(std_files::module(&name)?),
            Err(_) => None,
        }
    }

    /// One of the files that describe the std. The one in the editor counts only
    /// for what is asked about it.
    fn std_file(&self, name: &'static str) -> Option<Rc<AxolFile>> {
        if let Some(file) = self.std.borrow().get(name) {
            return Some(file.clone());
        }

        let path = std_files::path_of(name);
        let known = self.files.borrow().get(&path).cloned().flatten();

        let file = match known {
            Some(file) => file,

            None => {
                let mut file = AxolFile::new(
                    path.clone(),
                    self.open.get(&path).map(|(uri, _)| uri.clone()),
                    Arc::new(std_files::text(name)?.to_string()),
                    None,
                );

                file.is_std = true;
                Rc::new(file)
            }
        };

        self.files.borrow_mut().insert(path, Some(file.clone()));
        self.std.borrow_mut().insert(name, file.clone());
        Some(file)
    }

    /// The declaration of `name`, written alone in the token `at`: one of the
    /// file, or one that every file has.
    pub(super) fn find(
        &self,
        file: &Rc<AxolFile>,
        name: &str,
        at: usize,
    ) -> Option<(Rc<AxolFile>, usize)> {
        if let Some(symbol) = file.index.find(name, at) {
            return Some((file.clone(), symbol));
        }

        let globals = self.std_file(std_files::GLOBALS)?;
        let symbol = last_named(&globals.index, globals.index.globals(), name)?;

        Some((globals, symbol))
    }

    /// The type with the methods of a kind of value: a string is an object of
    /// `String`.
    fn builtin(&self, name: &str) -> Option<(Rc<AxolFile>, usize)> {
        let file = self.std_file(std_files::METHODS)?;
        let symbol = last_named(&file.index, file.index.globals(), name)?;

        Some((file, symbol))
    }

    pub(super) fn builtin_value(&self, name: &str) -> Option<Value> {
        self.builtin(name)
            .map(|(file, symbol)| Value::Object(file, symbol))
    }

    /// The text in the editor wins over the one on disk.
    pub(crate) fn load(&self, path: PathBuf, package: Rc<AxolPackage>) -> Option<Rc<AxolFile>> {
        if let Some(file) = self.files.borrow().get(&path) {
            return file.clone();
        }

        let file = match self.packages.outline(&path) {
            Some(outline) => Some(AxolFile::outline(
                path.clone(),
                None,
                outline,
                Some(package),
            )),

            None => self
                .read(&path)
                .map(|(uri, text)| AxolFile::new(path.clone(), uri, text, Some(package))),
        };

        let file = file.map(Rc::new);

        self.files.borrow_mut().insert(path, file.clone());
        file
    }

    fn read(&self, path: &Path) -> Option<(Option<String>, Arc<String>)> {
        match self.open.get(path) {
            Some((uri, text)) => Some((Some(uri.clone()), text.clone())),

            None => fs::read_to_string(path)
                .ok()
                .map(|text| (None, Arc::new(text))),
        }
    }

    /// A file that was already read.
    pub(super) fn loaded(&self, path: &Path) -> Option<Rc<AxolFile>> {
        self.files.borrow().get(path).cloned().flatten()
    }

    /// Loads all these files, which are of `package`, if `is_wanted` says so of their
    /// text. Almost all the time of a search in a project goes in reading the
    /// tokens of its files, so that is done by many threads.
    pub(super) fn load_all(
        &self,
        paths: &[PathBuf],
        package: &Rc<AxolPackage>,
        is_wanted: impl Fn(&str) -> bool,
    ) {
        let found: Vec<_> = paths
            .iter()
            .filter(|path| !self.files.borrow().contains_key(*path))
            .filter_map(|path| Some((path, self.read(path)?)))
            .filter(|(_, (_, text))| is_wanted(text))
            .collect();

        let threads = thread::available_parallelism()
            .map_or(1, |count| count.get())
            .clamp(1, MAX_THREADS);

        let size = found.len().div_ceil(threads).max(1);
        let texts: Vec<&str> = found.iter().map(|(_, (_, text))| text.as_str()).collect();

        let indexes: Vec<AxolIndex> = thread::scope(|scope| {
            let workers: Vec<_> = texts
                .chunks(size)
                .map(|texts| {
                    scope.spawn(|| {
                        texts
                            .iter()
                            .map(|text| AxolIndex::new(text))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();

            workers
                .into_iter()
                .flat_map(|worker| match worker.join() {
                    Ok(indexes) => indexes,
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .collect()
        });

        for ((path, (uri, text)), index) in found.into_iter().zip(indexes) {
            let file = AxolFile::with_index(path.clone(), uri, text, Some(package.clone()), index);

            self.files
                .borrow_mut()
                .insert(path.clone(), Some(Rc::new(file)));
        }
    }

    // Values.

    fn step(&self) -> Option<()> {
        match self.steps.get().checked_sub(1) {
            Some(left) => {
                self.steps.set(left);
                Some(())
            }

            None => {
                self.gave_up.set(true);
                None
            }
        }
    }

    /// What the expression made of these tokens gives.
    pub(super) fn evaluate(&self, file: &Rc<AxolFile>, tokens: AxolTokens) -> Option<Value> {
        if self.depth.get() >= MAX_DEPTH {
            self.gave_up.set(true);
            return None;
        }

        self.depth.set(self.depth.get() + 1);
        let value = self.evaluate_chain(file, tokens);
        self.depth.set(self.depth.get() - 1);

        value
    }

    /// A name, an import, a string, a vector, a map or something in parentheses,
    /// and then the members and
    /// calls after it. Anything else has no value that is known.
    fn evaluate_chain(&self, file: &Rc<AxolFile>, (start, end): AxolTokens) -> Option<Value> {
        let index = &file.index;

        if start >= end {
            return None;
        }

        let (mut value, mut at) = if let Some(path) = index.import_at(start) {
            (Value::File(self.import(file, path)?), start + 4)
        } else if let Some(FireToken::LeftParenthesis) = index.token(start) {
            let close = index.pair(start)?;

            (self.evaluate(file, (start + 1, close))?, close + 1)
        } else if let Some(FireToken::StringLiteral(_)) = index.token(start) {
            (self.builtin_value("String")?, start + 1)
        } else if let Some(FireToken::LeftBracket) = index.token(start) {
            (self.builtin_value("Vec")?, index.pair(start)? + 1)
        } else if let Some(FireToken::LeftCurlyBrace) = index.token(start) {
            (self.builtin_value("Map")?, index.pair(start)? + 1)
        } else {
            let (owner, symbol) = self.find(file, index.name(start)?, start)?;

            (self.value_of(&owner, symbol)?, start + 1)
        };

        while at < end {
            self.step()?;

            let is_colon = index.is_path_colon(at);

            (value, at) = match (index.token(at)?, index.token(at + 1)) {
                (FireToken::LeftParenthesis, _) => (self.call(value)?, index.pair(at)? + 1),

                (_, Some(FireToken::LeftCurlyBrace)) if is_colon => match value {
                    Value::Type(owner, symbol) => {
                        (Value::Object(owner, symbol), index.pair(at + 1)? + 1)
                    }

                    _ => return None,
                },

                (token, _) if is_colon || matches!(token, FireToken::Dot) => {
                    match self.member(&value, index.name(at + 1)?, is_colon)? {
                        AxolMeaning::Symbol(owner, symbol) => {
                            (self.value_of(&owner, symbol)?, at + 2)
                        }

                        AxolMeaning::Module(_) => return None,
                    }
                }

                _ => return None,
            };
        }

        (at == end).then_some(value)
    }

    /// `value:name`, or `value.name`.
    pub(super) fn member(&self, value: &Value, name: &str, is_colon: bool) -> Option<AxolMeaning> {
        let (file, symbol) = match value {
            Value::File(file) if is_colon && !name.starts_with('_') => {
                let globals = file.index.globals();

                (file, last_named(&file.index, globals, name)?)
            }

            Value::Mod(file, symbol) if is_colon => {
                let members = file.index.members(*symbol);

                (file, last_named(&file.index, members, name)?)
            }

            Value::Type(file, symbol) | Value::Object(file, symbol) if !is_colon => {
                match self.find_member(file, *symbol, name) {
                    Member::Found(file, symbol) => return Some(AxolMeaning::Symbol(file, symbol)),
                    Member::Unknown => return None,
                    Member::Missing if file.is_methods => return None,
                    Member::Missing => {}
                }

                let builtin = match value {
                    Value::Type(..) => "Type",
                    _ => "Object",
                };

                return self.method(builtin, name);
            }

            // `io.keys()`. A name of its own wins: `m.x` is `m:x`.
            Value::File(..) | Value::Mod(..) if !is_colon => {
                return self
                    .member(value, name, true)
                    .or_else(|| self.method("Module", name));
            }

            _ => return None,
        };

        Some(AxolMeaning::Symbol(file.clone(), symbol))
    }

    /// A method that the values of a kind have.
    fn method(&self, builtin: &str, name: &str) -> Option<AxolMeaning> {
        let (file, symbol) = self.builtin(builtin)?;

        self.field(&file, symbol, name)
    }

    fn field(&self, file: &Rc<AxolFile>, symbol: usize, name: &str) -> Option<AxolMeaning> {
        match self.find_member(file, symbol, name) {
            Member::Found(file, symbol) => Some(AxolMeaning::Symbol(file, symbol)),
            Member::Missing | Member::Unknown => None,
        }
    }

    /// Looks for a member in a type and in what it extends. Its own win, and
    /// then those of the last supertype.
    pub(super) fn find_member(&self, file: &Rc<AxolFile>, symbol: usize, name: &str) -> Member {
        let index = &file.index;

        if let Some(found) = last_named(index, index.members(symbol), name) {
            return Member::Found(file.clone(), found);
        }

        if self.step().is_none() || self.depth.get() >= MAX_DEPTH {
            self.gave_up.set(true);
            return Member::Unknown;
        }

        for tokens in index.symbols[symbol].supers.iter().rev() {
            let Some(Value::Type(owner, parent)) = self.evaluate(file, *tokens) else {
                return Member::Unknown;
            };

            self.depth.set(self.depth.get() + 1);
            let found = self.find_member(&owner, parent, name);
            self.depth.set(self.depth.get() - 1);

            match found {
                Member::Missing => {}
                found => return found,
            }
        }

        Member::Missing
    }

    /// The value of a name, if it always is the same.
    pub(super) fn value_of(&self, file: &Rc<AxolFile>, symbol: usize) -> Option<Value> {
        self.step()?;

        let key = (file.path.clone(), symbol);

        if self.active.borrow().contains(&key) {
            return None;
        }

        self.active.borrow_mut().push(key);
        let value = self.find_value(file, symbol);
        self.active.borrow_mut().pop();

        value
    }

    fn find_value(&self, file: &Rc<AxolFile>, symbol: usize) -> Option<Value> {
        let index = &file.index;
        let declared = &index.symbols[symbol];

        // It is a vector of them.
        if declared.variadic {
            return self.builtin_value("Vec");
        }

        if let Some(object) = declared.hint.and_then(|hint| self.hinted(file, hint)) {
            return Some(object);
        }

        // Only a guess, and the value that is there may not be the only one.
        if declared.hint.is_some_and(|hint| !file.is_certain(hint)) {
            return None;
        }

        if !declared.constant && index.is_reassigned(symbol) {
            return None;
        }

        match declared.kind {
            AxolSymbolKind::Func | AxolSymbolKind::Oper | AxolSymbolKind::Method => {
                Some(Value::Func(file.clone(), symbol))
            }

            AxolSymbolKind::Type => Some(Value::Type(file.clone(), symbol)),
            AxolSymbolKind::Mod => Some(Value::Mod(file.clone(), symbol)),

            AxolSymbolKind::Param => self
                .self_type(file, symbol)
                .map(|owner| Value::Object(file.clone(), owner)),

            AxolSymbolKind::Each => None,

            // Each object has its own, which any file can change.
            AxolSymbolKind::Field if !declared.constant => None,

            AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Field => {
                let value = declared.value?;

                if !index.is_literal(symbol) {
                    return self.evaluate(file, value);
                }

                match index.token(value.0)? {
                    FireToken::Type => Some(Value::Type(file.clone(), symbol)),
                    FireToken::Mod => Some(Value::Mod(file.clone(), symbol)),
                    _ => Some(Value::Func(file.clone(), symbol)),
                }
            }
        }
    }

    /// The type of the object that the parameter `symbol` is, if it is the `self` of a
    /// method.
    pub(super) fn self_type(&self, file: &AxolFile, symbol: usize) -> Option<usize> {
        let symbols = &file.index.symbols;
        let method = symbols[symbol].parent?;
        let owner = symbols[method].parent?;

        let is_self = symbols[symbol].name == "self"
            && symbols[method].kind == AxolSymbolKind::Method
            && symbols
                .iter()
                .position(|other| other.parent == Some(method))
                == Some(symbol);

        is_self.then_some(owner)
    }

    /// A value of the type that a hint names: `T`, `geo:T`, `vec[T]` or `T|nil`.
    fn hinted(&self, file: &Rc<AxolFile>, (start, end): AxolTokens) -> Option<Value> {
        if !file.is_certain((start, end)) {
            return None;
        }

        let index = &file.index;
        let mut only = None;
        let mut first = start;
        let mut inside = 0;

        for at in start..=end {
            if at < end {
                match index.token(at) {
                    Some(FireToken::LeftBracket) => inside += 1,
                    Some(FireToken::RightBracket) => inside -= 1,
                    _ => {}
                }

                if inside > 0 || !matches!(index.token(at), Some(FireToken::Pipe)) {
                    continue;
                }
            }

            if !matches!(index.token(first), Some(FireToken::Nil)) {
                if only.is_some() {
                    return None;
                }

                only = Some((first, at));
            }

            first = at + 1;
        }

        let only = only?;

        if index.token(only.0).is_some_and(std_files::is_plain) {
            return Some(Value::Plain);
        }

        if let Some(builtin) = index.token(only.0).and_then(std_files::builtin_of) {
            return self.builtin_value(builtin);
        }

        match self.evaluate(file, only)? {
            Value::Type(owner, symbol) => Some(Value::Object(owner, symbol)),
            _ => None,
        }
    }

    /// What calling `value` gives.
    fn call(&self, value: Value) -> Option<Value> {
        let returns = |file: &Rc<AxolFile>, function: usize| {
            file.index.symbols[function]
                .returns
                .and_then(|hint| self.hinted(file, hint))
        };

        match value {
            Value::Func(file, symbol) => returns(&file, symbol),

            // An inherited `__new` makes an object of the type it is in.
            Value::Type(file, symbol) => match self.find_member(&file, symbol, "__new") {
                Member::Found(owner, new) => returns(&owner, new).or_else(|| {
                    let parent = owner.index.symbols[new].parent?;

                    Some(Value::Object(owner, parent))
                }),

                Member::Missing | Member::Unknown => None,
            },

            _ => None,
        }
    }
}

impl AxolMeaning {
    /// `None` for a whole file.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Symbol(file, symbol) => Some(&file.index.symbols[*symbol].name),
            Self::Module(_) => None,
        }
    }

    /// Whether it is of a type or `mod`.
    pub fn is_member(&self) -> bool {
        match self {
            Self::Symbol(file, symbol) => file.index.symbols[*symbol].scope == AxolScope::Member,

            Self::Module(_) => false,
        }
    }

    pub fn kind(&self) -> Option<AxolSymbolKind> {
        match self {
            Self::Symbol(file, symbol) => Some(file.index.symbols[*symbol].kind),
            Self::Module(_) => None,
        }
    }
}

/// What a file shows to those that import it.
pub(super) fn exports(file: &Rc<AxolFile>) -> Vec<AxolMeaning> {
    last_of_each(&file.index, file.index.globals())
        .into_iter()
        .filter(|symbol| !file.index.symbols[*symbol].name.starts_with('_'))
        .map(|symbol| AxolMeaning::Symbol(file.clone(), symbol))
        .collect()
}

/// Whether what is written in a declaration leaves it possible: it is a type or
/// module, or another name.
pub(super) fn may_name_a_type(file: &AxolFile, symbol: usize) -> bool {
    let index = &file.index;
    let declared = &index.symbols[symbol];

    match (declared.kind, declared.value) {
        (AxolSymbolKind::Type | AxolSymbolKind::Mod, _) => true,

        (AxolSymbolKind::Var | AxolSymbolKind::Const, Some(value)) => {
            matches!(index.token(value.0), Some(FireToken::Type | FireToken::Mod))
                || index.is_path(value)
        }

        _ => false,
    }
}

/// How many files and folders `local_paths` looks at.
const MAX_FILES: usize = 5000;

/// The import paths of the files and folders in `root`, allowed or not.
fn local_paths(root: &Path) -> Vec<String> {
    let mut paths = vec!["/".to_string()];
    let mut folders = vec![(root.to_path_buf(), String::new())];
    let mut seen = HashSet::new();
    let mut left = MAX_FILES;

    while let Some((folder, path)) = folders.pop() {
        // A link may lead to a folder around it.
        if !seen.insert(canonical(&folder)) {
            continue;
        }

        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };

        for entry in entries.flatten() {
            if left == 0 {
                return paths;
            }

            left -= 1;

            let name = entry.file_name();

            let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
                continue;
            };

            if let Some(name) = name.strip_suffix(".fire") {
                // A `mod.fire` is imported by its folder.
                if name != "mod" {
                    paths.push(format!("{path}/{name}"));
                }
            } else if entry.path().is_dir() {
                let path = format!("{path}/{name}");

                paths.push(path.clone());
                folders.push((entry.path(), path));
            }
        }
    }

    paths.sort();
    paths.dedup();
    paths
}

/// Of each name, the last one: `last_named` of all of them.
pub(super) fn last_of_each(index: &AxolIndex, symbols: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut last: HashMap<&str, usize> = HashMap::new();

    for symbol in symbols {
        last.insert(&index.symbols[symbol].name, symbol);
    }

    let mut found: Vec<usize> = last.into_values().collect();

    found.sort_unstable();
    found
}

/// The last one is what the name is, when it was declared more than once.
fn last_named(
    index: &AxolIndex,
    symbols: impl Iterator<Item = usize>,
    name: &str,
) -> Option<usize> {
    symbols
        .filter(|symbol| index.symbols[*symbol].name == name)
        .last()
}

/// Where `opened` and `path`, the same file, stop being the same: a link and
/// the folder it leads to.
fn find_link(opened: &Path, path: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut link = opened;
    let mut real = path;

    while link.file_name().is_some() && link.file_name() == real.file_name() {
        link = link.parent()?;
        real = real.parent()?;
    }

    (link != real && real != path).then(|| (link.to_path_buf(), real.to_path_buf()))
}
