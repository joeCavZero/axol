//! Runs the examples, and a file with all the rules, with a check after each value that
//! a variable gets: it must have one of the types that the hover shows.
//!
//! What a `vec` or `map` has inside is not checked: it is only a guess.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use axol::lsp::index::{AxolIndex, AxolSymbolKind};
use axol::lsp::position::{AxolTokenPlace, token_places};
use common::editor::*;
use common::*;
use fire::lexer::FireToken;

/// They use the network.
const SKIPPED: [&str; 2] = ["net_echo.fire", "udp.fire"];

const RULES: &str = "rules.fire";

/// What was found in a program.
#[derive(Default)]
struct Found {
    /// Each variable that was checked, with how many times.
    checked: BTreeMap<String, usize>,

    /// Those whose value was of another type.
    wrong: BTreeSet<String>,

    /// With a type that no code can ask about, or whose code did not run.
    not_checked: BTreeSet<String>,

    /// With no type shown.
    unknown: BTreeSet<String>,

    /// Other names of modules, types and functions.
    names: usize,
}

/// The Fire code that says whether `name` is of the type that the hover shows. `None`
/// if there is none.
fn condition(name: &str, shown: &str) -> Option<String> {
    let mut kinds = vec![String::new()];
    let mut inside = 0;

    for letter in shown.chars() {
        match letter {
            '[' => inside += 1,
            ']' => inside -= 1,
            '|' if inside == 0 => kinds.push(String::new()),
            letter if inside == 0 => kinds.last_mut().unwrap().push(letter),
            _ => {}
        }
    }

    let conditions: Option<Vec<String>> = kinds
        .iter()
        .map(|kind| match kind.as_str() {
            "nil" => Some(format!("{name} == nil")),
            // Fire has no way to ask it.
            "type" => None,

            "int" | "uint" | "byte" | "f32" | "f64" | "bool" | "string" | "func" | "oper"
            | "mod" | "thread" | "vec" | "map" => Some(format!("{name} is ({kind})")),

            kind => Some(format!("{name} impls {kind}")),
        })
        .collect();

    Some(conditions?.join(" || "))
}

/// Where a check can go so that it runs after the statement that has the token `at`.
fn after_statement(index: &AxolIndex, places: &[AxolTokenPlace], at: usize) -> usize {
    let mut at = at;

    loop {
        match index.token(at).expect("a statement with no end") {
            FireToken::Semicolon => return places[at].end,

            // The part of a `for` that runs after each time.
            FireToken::RightParenthesis => {
                assert!(matches!(
                    index.token(at + 1),
                    Some(FireToken::LeftCurlyBrace)
                ));
                return places[at + 1].end;
            }

            FireToken::LeftParenthesis | FireToken::LeftBracket | FireToken::LeftCurlyBrace => {
                at = index.pair(at).unwrap() + 1;
            }

            _ => at += 1,
        }
    }
}

/// The text of a file with a check after each value, where `log` is written with what
/// they say.
fn with_checks(
    editor: &mut Editor,
    path: &Path,
    file: &str,
    log: &Path,
    found: &mut Found,
) -> String {
    let text = fs::read_to_string(path).unwrap();
    let index = AxolIndex::new(&text);
    let places = token_places(&text, &index.tokens);
    let uri = uri_of(path);
    let mut checks: Vec<(usize, String)> = Vec::new();

    editor.open(&uri, &text);

    for (symbol, declared) in index.symbols.iter().enumerate() {
        let is_variable = matches!(
            declared.kind,
            AxolSymbolKind::Var | AxolSymbolKind::Const | AxolSymbolKind::Each
        );

        if !is_variable || declared.hint.is_some() || !index.is_in_function(symbol) {
            continue;
        }

        let start = places[declared.token].range.start;
        let answer = editor.request(
            "textDocument/hover",
            &format!(
                "{{\"textDocument\":{{\"uri\":{}}},\"position\":{{\"line\":{},\"character\":{}}}}}",
                axol::lsp::json::Json::string(uri.as_str()),
                start.line,
                start.character
            ),
        );

        let shown = answer.at(&["result", "contents", "value"]).unwrap();
        let mut lines = shown.as_str().unwrap().lines().skip(1);
        let shown = lines.next().unwrap();

        let name = &declared.name;
        let line = start.line + 1;
        let id = format!("{file}:{line} {name}");

        let Some((_, shown)) = shown.split_once(&format!("{name}: ")) else {
            // `const c = m:f;` shows both, and a function its parameters.
            let is_name = [Some(shown), lines.next()].iter().flatten().any(|line| {
                ["func", "oper", "type", "mod", "import"]
                    .iter()
                    .any(|word| line.starts_with(word) || line.contains(&format!("= {word}")))
            });

            if is_name {
                found.names += 1;
            } else {
                found.unknown.insert(id);
            }

            continue;
        };

        let shown = shown.split(" = ").next().unwrap();

        // Until it runs.
        found.not_checked.insert(format!("{id}: {shown}"));

        let Some(condition) = condition(name, shown) else {
            continue;
        };

        let check = format!(" _axol_checked(\"{id}: {shown}\", {condition});");

        let first = match index.each(symbol) {
            Some(each) => places[each.through.1].end,

            None => {
                let (start, _) = declared.tokens;

                let is_in_for = start >= 2
                    && matches!(index.token(start - 2), Some(FireToken::For))
                    && matches!(index.token(start - 1), Some(FireToken::LeftParenthesis));

                if is_in_for {
                    places[index.pair(start - 1).unwrap() + 1].end
                } else {
                    after_statement(&index, &places, declared.token)
                }
            }
        };

        checks.push((first, check.clone()));

        for assignment in index.assignments_to(symbol) {
            let end = after_statement(&index, &places, assignment.operator);

            checks.push((end, check.clone()));
        }
    }

    editor.close(&uri);

    checks.sort();
    let mut checked = text;

    for (at, check) in checks.into_iter().rev() {
        checked.insert_str(at, &check);
    }

    let log = log.to_string_lossy().replace('\\', "/");

    checked.push_str(&format!(
        "\nfunc _axol_checked(id, is_right) {{\n    \
         var said = \"wrong \";\n    \
         if is_right {{ said = \"right \"; }}\n    \
         import(\"fs\"):append(\"{log}\", said .. id .. \"\\n\");\n}}\n"
    ));

    checked
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();

    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let to = to.join(path.file_name().unwrap());

        if path.is_dir() {
            copy(&path, &to);
        } else {
            fs::copy(&path, &to).unwrap();
        }
    }
}

/// Runs a program, a file or a project of `root`, with and without the checks.
fn check(editor: &mut Editor, root: &Path, program: &str) -> Found {
    let mut found = Found::default();
    let path = root.join(program);
    let log = root.join(format!("{}.log", program.replace('/', "-")));

    let (files, commands, folder): (_, Vec<Vec<&str>>, _) = if path.is_dir() {
        (fire_files(&path), vec![vec!["run"], vec!["test"]], path)
    } else {
        (vec![path], vec![vec!["run", program]], root.to_path_buf())
    };

    let run = |commands: &[Vec<&str>]| -> Vec<Option<i32>> {
        let run = |args: &Vec<&str>| run_axol(args, &folder).status.code();

        commands.iter().map(run).collect()
    };

    let before = run(&commands);

    // The types come from the files as they were.
    let texts: Vec<(PathBuf, String)> = files
        .into_iter()
        .map(|path| {
            let file = path.strip_prefix(root).unwrap().to_string_lossy();
            let file = file.replace('\\', "/");
            let text = with_checks(editor, &path, &file, &log, &mut found);

            (path, text)
        })
        .collect();

    for (path, text) in texts {
        fs::write(path, text).unwrap();
    }

    assert_eq!(run(&commands), before, "{program}");

    for line in fs::read_to_string(&log).unwrap_or_default().lines() {
        let (said, id) = line.split_once(' ').unwrap();

        if said == "wrong" {
            found.wrong.insert(id.to_string());
        }

        *found.checked.entry(id.to_string()).or_default() += 1;
        found.not_checked.remove(id);
    }

    found
}

#[test]
fn variables_have_the_types_that_the_hover_shows() {
    let root = temp_dir("inferred");
    copy(&examples_dir(), &root);

    let rules = manifest_dir().join("tests/inferred").join(RULES);
    fs::copy(rules, root.join(RULES)).unwrap();

    let root = axol::project::canonicalize(&root).unwrap();

    // The files on their own, and the folders of projects.
    let mut programs: Vec<String> = Vec::new();

    for path in fire_files(&root) {
        let file = path.strip_prefix(&root).unwrap().to_string_lossy();
        let file = file.replace('\\', "/");

        let program = match file.find("/src/").or(file.find("/tests/")) {
            Some(end) => file[..end].to_string(),
            None => file,
        };

        if !programs.contains(&program) && !SKIPPED.contains(&program.as_str()) {
            programs.push(program);
        }
    }

    // One project uses the others, so they go one after the other.
    let (projects, files): (Vec<String>, Vec<String>) = programs
        .into_iter()
        .partition(|program| root.join(program).is_dir());

    let next = AtomicUsize::new(0);
    let all = Mutex::new(Vec::new());
    let workers = thread::available_parallelism().map_or(4, |count| count.get().min(8));

    thread::scope(|scope| {
        scope.spawn(|| {
            let mut editor = Editor::initialized();

            for program in &projects {
                let found = check(&mut editor, &root, program);
                all.lock().unwrap().push(found);
            }
        });

        for _ in 0..workers {
            scope.spawn(|| {
                let mut editor = Editor::initialized();

                while let Some(program) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let found = check(&mut editor, &root, program);
                    all.lock().unwrap().push(found);
                }
            });
        }
    });

    let all = all.into_inner().unwrap();
    let count = |of: &dyn Fn(&Found) -> usize| all.iter().map(of).sum::<usize>();

    let list = |of: &dyn Fn(&Found) -> &BTreeSet<String>| -> BTreeSet<String> {
        all.iter().flat_map(|found| of(found).clone()).collect()
    };

    let checked = count(&|found| found.checked.len());
    let unknown = list(&|found| &found.unknown);
    let not_checked = list(&|found| &found.not_checked);

    println!(
        "{checked} variables checked, {} times; {} with no type; {} not checked; {} other names",
        count(&|found| found.checked.values().sum()),
        unknown.len(),
        not_checked.len(),
        count(&|found| found.names),
    );
    println!("no type: {unknown:#?}\nnot checked: {not_checked:#?}");

    assert_eq!(list(&|found| &found.wrong), BTreeSet::new());
    assert!(checked > 150, "{checked}");

    // Nothing of the rules is left out: only one variable has a type that Fire has no
    // way to ask about, and those with none say so in their names.
    let of_rules = |found: &BTreeSet<String>| -> Vec<String> {
        found
            .iter()
            .filter_map(|id| Some(id.strip_prefix(RULES)?.split_once(' ')?.1.to_string()))
            .collect()
    };

    assert_eq!(of_rules(&not_checked), ["l: type"]);

    let unknown = of_rules(&unknown);
    assert!(
        unknown.iter().all(|name| name.starts_with("unknown")),
        "{unknown:?}"
    );
    assert_eq!(unknown.len(), 4);

    fs::remove_dir_all(&root).unwrap();
}
