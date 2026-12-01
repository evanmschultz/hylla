//! The nextest limits the gate relies on: `default` is capped and `gate` takes the whole
//! machine, the `timing` and `deadline` groups each run their members one at a time, and a test
//! that starts a language server or a compile takes two slots. `timing`, which no gate round
//! runs, holds the board cost and speed tests, the `hylla` program's three measures, and the
//! front-end API's link and picker scale measures; `deadline`, which every round runs, holds the
//! tests of behaviour with a time limit, the run service tests' helper deadline among them.
//!
//! nextest matches a filter that names a missing binary or test as nothing, with no warning, so a
//! renamed test would leave its group silently. Each exact name these overrides carry is checked
//! against the tree here.
//!
//! A test file is its own program, `binary(=foo)` for `tests/foo.rs`, or a module of a crate's
//! one program `it`, `binary(=it) & test(/^foo::/)` or `binary(=it) & test(=foo::name)` for
//! `tests/it/foo.rs`. Both forms are read here as the suite `foo`.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the repository")
        .to_path_buf()
}

fn config(rel: &str) -> toml::Value {
    let path = repo().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The overrides of `profile` in `config`, none when it declares none.
fn overrides<'a>(config: &'a toml::Value, profile: &str) -> Vec<&'a toml::Value> {
    config
        .get("profile")
        .and_then(|p| p.get(profile))
        .and_then(|p| p.get("overrides"))
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

fn default_overrides(config: &toml::Value) -> Vec<&toml::Value> {
    overrides(config, "default")
}

/// Each argument of `call` (`binary(=`, `package(=`, `test(=`) in `filter`, up to its `)`.
fn exact<'a>(filter: &'a str, call: &str) -> Vec<&'a str> {
    filter
        .match_indices(call)
        .map(|(at, _)| {
            let rest = &filter[at + call.len()..];
            &rest[..rest.find(')').expect("a closed call")]
        })
        .collect()
}

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The one program a crate's test files are modules of.
const ONE_PROGRAM: &str = "it";

/// What one filter selects by name: the programs it names, the test files it names (as programs,
/// or as modules of [`ONE_PROGRAM`]; [`ONE_PROGRAM`] itself when it selects all of it), which of
/// those are modules, which it selects whole (a `binary(=x)` with no `test(…)` after it, or a
/// `test(/^m::/)` of [`ONE_PROGRAM`]), its exact tests, and what it writes that this cannot read.
#[derive(Debug, Default, PartialEq)]
struct Selection {
    binaries: Vec<String>,
    suites: Vec<String>,
    modules: Vec<String>,
    whole: Vec<String>,
    tests: Vec<Exact>,
    problems: Vec<String>,
}

/// One exact test a filter names: the test file it sits in when the filter names one, whether
/// that file is a module of [`ONE_PROGRAM`], and its name inside that file.
#[derive(Debug, PartialEq)]
struct Exact {
    file: Option<String>,
    module: bool,
    name: String,
}

/// Adds the test file `name` to `s` once.
fn suite(s: &mut Selection, name: &str) {
    if !s.suites.iter().any(|x| x == name) {
        s.suites.push(name.to_owned());
    }
}

/// Adds the module `name` of [`ONE_PROGRAM`] to `s` once, as a test file too.
fn module(s: &mut Selection, name: &str) {
    suite(s, name);
    if !s.modules.iter().any(|x| x == name) {
        s.modules.push(name.to_owned());
    }
}

/// One piece of a filter: a call such as `binary(=x)` or `test(/^x::/)` with its argument, a
/// parenthesis, or a union.
#[derive(Debug, PartialEq)]
enum Token<'a> {
    Call(&'a str, &'a str),
    Open,
    Close,
    Or,
}

/// The filterset functions nextest knows. Any other word before a `(`, such as `not`, is an
/// operator before a group.
const PREDICATES: [&str; 11] = [
    "all",
    "binary",
    "binary_id",
    "default",
    "deps",
    "kind",
    "none",
    "package",
    "platform",
    "rdeps",
    "test",
];

/// `filter`'s calls, parentheses and unions in order. A regex argument runs to its closing `/)`,
/// so a group inside it splits nothing.
fn tokens(filter: &str) -> Vec<Token<'_>> {
    let bytes = filter.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &filter[start..i];
            if bytes.get(i) == Some(&b'(') && PREDICATES.contains(&word) {
                let rest = &filter[i + 1..];
                let len = if let Some(regex) = rest.strip_prefix('/') {
                    regex.find("/)").map(|n| n + 2)
                } else {
                    rest.find(')')
                }
                .expect("a closed call");
                out.push(Token::Call(word, &rest[..len]));
                i += len + 2;
            } else if word == "or" {
                out.push(Token::Or);
            }
            continue;
        }
        match c {
            b'(' => out.push(Token::Open),
            b')' => out.push(Token::Close),
            b'|' | b'+' => out.push(Token::Or),
            _ => {}
        }
        i += 1;
    }
    out
}

/// A module name as its file is named: `r#break` is `break.rs`.
fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Whether `name` is one plain Rust name, raw or not.
fn plain(name: &str) -> bool {
    let name = unraw(name);
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The plain names `first` stands for, each without its `r#`: itself, or for `prefix(a|b)`
/// `prefixa` and `prefixb`. `None` when one is no plain name.
fn group_names(first: &str) -> Option<Vec<String>> {
    let names: Vec<String> = match first.split_once('(') {
        Some((prefix, group)) => group
            .strip_suffix(')')?
            .split('|')
            .map(|alt| format!("{prefix}{alt}"))
            .collect(),
        None => vec![first.to_owned()],
    };
    names
        .iter()
        .all(|n| plain(n))
        .then(|| names.iter().map(|n| unraw(n).to_owned()).collect())
}

/// The programs a `/^…$/` regex of `binary(…)` names: `^x$` names `x`, and `^prefix(a|b)$`
/// names `prefixa` and `prefixb`. `None` for any other regex.
fn regex_programs(regex: &str) -> Option<Vec<String>> {
    group_names(regex.strip_prefix("/^")?.strip_suffix("$/")?)
}

/// The modules a `/^…::/` regex of [`ONE_PROGRAM`] names: `^m::` or `^m::inner::` names `m`,
/// and `^prefix(a|b)::` names `prefixa` and `prefixb`. `None` for any other regex.
fn regex_modules(regex: &str) -> Option<Vec<String>> {
    let body = regex
        .strip_prefix("/^")?
        .strip_suffix('/')?
        .strip_suffix("::")?;
    let (first, inner) = match body.find('(') {
        Some(open) => {
            let close = body[open..].find(')')? + open;
            let (first, rest) = body.split_at(close + 1);
            if !rest.is_empty() && !rest.starts_with("::") {
                return None;
            }
            (first, rest)
        }
        None => body.split_once("::").map_or((body, ""), |(f, r)| (f, r)),
    };
    let inner = inner.strip_prefix("::").unwrap_or(inner);
    if !inner.is_empty() && !inner.split("::").all(plain) {
        return None;
    }
    group_names(first)
}

/// The program the selectors after a `binary(…)` or `kind(…)` belong to: [`ONE_PROGRAM`], or
/// another program, named when the call names it exactly.
#[derive(Clone, Debug)]
enum Scope {
    One,
    Program(Option<String>),
}

/// Reads `filter`'s selector terms in the order it writes them. A `test(…)` belongs to the
/// program the nearest `binary(…)` or `kind(…)` before it names, until a `|` beside that call,
/// the end of the parentheses around it, or a `package(…)`: `binary(=it) & (test(=m::a) |
/// test(=m::b)) | binary(=x)`. A test of [`ONE_PROGRAM`] is always `module::name`, so a
/// `test(=…)` there without a module, or a regex there that names no module, is a problem; a
/// `binary(=it)` with no `test(…)` after it selects all of [`ONE_PROGRAM`]. A `binary(/…/)`
/// regex this cannot read, and a `binary_id(…)`, are problems too.
fn selection(filter: &str) -> Selection {
    let mut s = Selection::default();
    let mut depth = 0usize;
    // The open scope: its depth, its program, and whether a `test(…)` selected inside it.
    let mut scope: Option<(usize, Scope, bool)> = None;
    let end = |s: &mut Selection, scope: Option<(usize, Scope, bool)>| match scope {
        Some((_, Scope::One, false)) => suite(s, ONE_PROGRAM),
        Some((_, Scope::Program(Some(program)), false)) => s.whole.push(program),
        _ => {}
    };
    for token in tokens(filter) {
        match token {
            Token::Open => depth += 1,
            Token::Close => {
                depth = depth.saturating_sub(1);
                if scope.as_ref().is_some_and(|(d, ..)| depth < *d) {
                    end(&mut s, scope.take());
                }
            }
            Token::Or => {
                if scope.as_ref().is_some_and(|(d, ..)| depth == *d) {
                    end(&mut s, scope.take());
                }
            }
            Token::Call("package", _) => end(&mut s, scope.take()),
            Token::Call("binary", arg) => {
                end(&mut s, scope.take());
                let exact = arg.strip_prefix('=');
                let programs = match exact {
                    Some(binary) => vec![binary.to_owned()],
                    None if arg.starts_with('/') => regex_programs(arg).unwrap_or_else(|| {
                        s.problems.push(format!(
                            "`binary({arg})` names no program this reads: write `binary(=name)` \
                             or `binary(/^prefix(a|b)$/)`"
                        ));
                        Vec::new()
                    }),
                    None => Vec::new(),
                };
                for binary in programs {
                    if binary != ONE_PROGRAM {
                        suite(&mut s, &binary);
                    }
                    s.binaries.push(binary);
                }
                scope = Some((
                    depth,
                    match exact {
                        Some(ONE_PROGRAM) => Scope::One,
                        other => Scope::Program(other.map(str::to_owned)),
                    },
                    false,
                ));
            }
            Token::Call("binary_id", arg) => {
                end(&mut s, scope.take());
                s.problems.push(format!(
                    "`binary_id({arg})` is not read here: write `package(=…) & binary(=…)`"
                ));
                scope = Some((depth, Scope::Program(None), false));
            }
            Token::Call("kind", _) => {
                end(&mut s, scope.take());
                scope = Some((depth, Scope::Program(None), false));
            }
            Token::Call("test", arg) => {
                if let Some((_, _, selected)) = scope.as_mut() {
                    *selected = true;
                }
                match (scope.as_ref().map(|(_, s, _)| s), arg.strip_prefix('=')) {
                    (Some(Scope::One), Some(name)) => match name.split_once("::") {
                        Some((m, rest)) if plain(m) => {
                            module(&mut s, unraw(m));
                            s.tests.push(Exact {
                                file: Some(unraw(m).to_owned()),
                                module: true,
                                name: rest.to_owned(),
                            });
                        }
                        _ => s.problems.push(format!(
                            "`test(={name})` under `binary(={ONE_PROGRAM})` names no module; \
                             every test of `{ONE_PROGRAM}` is `module::name`"
                        )),
                    },
                    (Some(Scope::One), None) => match regex_modules(arg) {
                        Some(modules) => {
                            // `^m::` holds all of `m`; `^m::inner::` only a part.
                            let whole = arg
                                .strip_suffix("::/")
                                .is_some_and(|body| !body.contains("::"));
                            for m in modules {
                                module(&mut s, &m);
                                if whole {
                                    s.whole.push(m);
                                }
                            }
                        }
                        None => s.problems.push(format!(
                            "`test({arg})` under `binary(={ONE_PROGRAM})` names no module this reads: \
                             write `test(/^module::/)`, `test(/^prefix(a|b)::/)` or `test(=module::name)`"
                        )),
                    },
                    (Some(Scope::Program(program)), Some(name)) => s.tests.push(Exact {
                        file: program.clone(),
                        module: false,
                        name: name.to_owned(),
                    }),
                    (None, Some(name)) => s.tests.push(Exact {
                        file: None,
                        module: false,
                        name: name.to_owned(),
                    }),
                    (_, None) => {}
                }
            }
            Token::Call(..) => {}
        }
    }
    end(&mut s, scope.take());
    s
}

/// The test files `filter` names, as programs or as modules of [`ONE_PROGRAM`].
fn suites(filter: &str) -> Vec<String> {
    selection(filter).suites
}

/// `filter`'s exact tests, each named as it is inside its test file.
fn test_names(filter: &str) -> Vec<String> {
    selection(filter)
        .tests
        .into_iter()
        .map(|t| t.name)
        .collect()
}

/// `filter`'s exact tests, each with its test file, when the filter names one, and its name
/// inside that file: the same in either layout.
fn placed_tests(filter: &str) -> Vec<(Option<String>, String)> {
    selection(filter)
        .tests
        .into_iter()
        .map(|t| (t.file, t.name))
        .collect()
}

/// Whether `main`, the text of a `tests/it/main.rs`, declares the module `name`.
fn declares(main: &str, name: &str) -> bool {
    main.lines()
        .any(|line| declared_module(line).is_some_and(|m| unraw(m) == name))
}

/// The module one line declares, `mod x;`, after its attributes and its visibility and before a
/// trailing comment.
fn declared_module(line: &str) -> Option<&str> {
    let mut line = line.split("//").next()?.trim();
    while let Some(rest) = line.strip_prefix("#[") {
        let mut depth = 1usize;
        let close = rest.char_indices().find_map(|(at, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        })?;
        line = rest[close + 1..].trim_start();
    }
    if let Some(rest) = line.strip_prefix("pub") {
        line = match rest.strip_prefix('(') {
            Some(scoped) => scoped[scoped.find(')')? + 1..].trim_start(),
            None if rest.starts_with(char::is_whitespace) => rest.trim_start(),
            None => line,
        };
    }
    let rest = line.strip_prefix("mod")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let name = rest.trim().strip_suffix(';')?.trim_end();
    plain(name).then_some(name)
}

/// The test files directly in `one`, a crate's `tests/it`, that its `main.rs` does not
/// declare: cargo never compiles such a file, so its tests never run.
fn undeclared_modules(one: &Path) -> Vec<String> {
    let main = std::fs::read_to_string(one.join("main.rs"))
        .unwrap_or_else(|e| panic!("{}: {e}", one.join("main.rs").display()));
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(one).unwrap_or_else(|e| panic!("{}: {e}", one.display())) {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let module = match name.strip_suffix(".rs") {
            Some("main") => continue,
            Some(stem) if path.is_file() => stem.to_owned(),
            None if path.join("mod.rs").is_file() => name,
            _ => continue,
        };
        if !declares(&main, &module) {
            problems.push(format!(
                "{} is not declared in {}: no `mod {module};`",
                path.display(),
                one.join("main.rs").display()
            ));
        }
    }
    problems.sort();
    problems
}

/// What is wrong with the exact names one weighted override carries, for a package at `dir`. A
/// program must be `tests/<name>.rs` or `tests/<name>/main.rs`; a module of [`ONE_PROGRAM`] must
/// be `tests/it/<name>.rs` or `tests/it/<name>/mod.rs`, declared in `tests/it/main.rs`, and its
/// exact tests must be declared in it.
fn missing_names(dir: &Path, filter: &str) -> Vec<String> {
    let tests = dir.join("tests");
    let one = tests.join(ONE_PROGRAM);
    let s = selection(filter);
    let mut problems = s.problems.clone();
    for binary in &s.binaries {
        if !tests.join(format!("{binary}.rs")).is_file()
            && !tests.join(binary).join("main.rs").is_file()
        {
            problems.push(format!("no test target `{binary}` in {}", tests.display()));
        }
    }
    let main = std::fs::read_to_string(one.join("main.rs")).unwrap_or_default();
    for module in &s.modules {
        if !one.join(format!("{module}.rs")).is_file() && !one.join(module).join("mod.rs").is_file()
        {
            problems.push(format!("no test module `{module}` in {}", one.display()));
        } else if !declares(&main, module) {
            problems.push(format!(
                "test module `{module}` is not declared in {}: no `mod {module};`",
                one.join("main.rs").display()
            ));
        }
    }
    let read = |files: &[PathBuf]| -> Vec<String> {
        files
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap())
            .collect()
    };
    let mut files = Vec::new();
    sources(dir, &mut files);
    let text = read(&files);
    for test in &s.tests {
        let name = test.name.rsplit("::").next().unwrap();
        let declared = format!("fn {name}(");
        let module = test.file.as_ref().filter(|_| test.module);
        let found = match module {
            Some(module) => {
                let mut files = Vec::new();
                if one.join(module).is_dir() {
                    sources(&one.join(module), &mut files);
                }
                files.push(one.join(format!("{module}.rs")));
                files.retain(|f| f.is_file());
                read(&files).iter().any(|t| t.contains(&declared))
            }
            None => text.iter().any(|t| t.contains(&declared)),
        };
        if !found {
            let place = module.map_or_else(
                || dir.display().to_string(),
                |m| format!("test module `{m}` of {}", one.display()),
            );
            problems.push(format!("no `{declared}` in {place}"));
        }
    }
    problems
}

/// The overrides of `config` that put a test in `timing` or `deadline`, or weigh it at two slots.
fn weighted(config: &toml::Value) -> Vec<String> {
    default_overrides(config)
        .into_iter()
        .filter(|o| {
            matches!(
                o.get("test-group").and_then(toml::Value::as_str),
                Some("timing" | "deadline")
            ) || o.get("threads-required").and_then(toml::Value::as_integer) == Some(2)
        })
        .map(|o| o["filter"].as_str().expect("a filter").to_owned())
        .collect()
}

fn group_threads(config: &toml::Value, group: &str) -> Option<i64> {
    config
        .get("test-groups")?
        .get(group)?
        .get("max-threads")?
        .as_integer()
}

fn timing_group(config: &toml::Value) -> Option<i64> {
    group_threads(config, "timing")
}

/// The filters of the overrides that put a test in `group`.
fn members(config: &toml::Value, group: &str) -> Vec<String> {
    default_overrides(config)
        .into_iter()
        .filter(|o| o.get("test-group").and_then(toml::Value::as_str) == Some(group))
        .map(|o| o["filter"].as_str().expect("a filter").to_owned())
        .collect()
}

/// The deadline behaviours the developer kept in every round, each with its test file when it
/// has one and its name inside that file: the session daemon's open time limits, a dead daemon's
/// typed error, the agent start deadline and stop, the land-forward retry wait, and the search
/// that answers while work.db is held (a whole test target). The run service tests' helper
/// deadline joins them: it measures no cost, so it stays in the round too. A test file is the same
/// suite as its own program or as a module of [`ONE_PROGRAM`].
const DEADLINE_TESTS: [(Option<&str>, &str); 8] = [
    (
        Some("hardening"),
        "a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout",
    ),
    (
        Some("hardening"),
        "a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout",
    ),
    (
        Some("daemon"),
        "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang",
    ),
    (
        None,
        "agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process",
    ),
    (
        None,
        "agent_start::tests::a_stop_through_the_handle_ends_the_agent_and_leaves_no_process",
    ),
    (
        None,
        "tests::land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared",
    ),
    (
        Some("heavy_queue_service"),
        "a_child_that_writes_nothing_before_the_deadline_fails_as_no_output_before_deadline",
    ),
    (
        Some("heavy_queue_service"),
        "a_child_that_writes_and_then_hangs_fails_as_client_did_not_finish",
    ),
];
const DEADLINE_BINARY: &str = "board_search_held_lock";

/// The `hylla` program's three measures, which leave the round with the board cost tests.
const HYLLA_MEASURES: [&str; 3] = [
    "ingest_mcp_measure",
    "ingest_row_measure",
    "serve_start_measure",
];

/// What breaks the split the developer ruled in `config`: `deadline` holds exactly the deadline
/// behaviours and runs one at a time; `timing` holds none of them and holds the three measures.
/// Tests and suites compare by test file and by name inside it, so either layout reads the same.
fn deadline_split_problems(config: &toml::Value) -> Vec<String> {
    let mut problems = Vec::new();
    if group_threads(config, "deadline") != Some(1) {
        problems.push("[test-groups] deadline is not one thread".to_owned());
    }
    let deadline = members(config, "deadline");
    let mut tests: Vec<(Option<String>, String)> =
        deadline.iter().flat_map(|f| placed_tests(f)).collect();
    tests.sort_unstable();
    let mut want: Vec<(Option<String>, String)> = DEADLINE_TESTS
        .iter()
        .map(|(file, name)| (file.map(str::to_owned), (*name).to_owned()))
        .collect();
    want.sort_unstable();
    if tests != want {
        problems.push(format!(
            "the deadline group's tests: {tests:?}, want {want:?}"
        ));
    }
    for filter in &deadline {
        problems.extend(
            selection(filter)
                .problems
                .iter()
                .map(|p| format!("{p}: {filter}")),
        );
    }
    let whole: Vec<String> = deadline
        .iter()
        .filter(|f| test_names(f).is_empty())
        .flat_map(|f| suites(f))
        .collect();
    if whole != [DEADLINE_BINARY] {
        problems.push(format!(
            "the deadline group's whole targets: {whole:?}, want [{DEADLINE_BINARY:?}]"
        ));
    }
    let deadline_packages: Vec<&str> = deadline
        .iter()
        .flat_map(|f| exact(f, "package(="))
        .collect();
    let timing = members(config, "timing");
    for filter in &timing {
        let s = selection(filter);
        problems.extend(s.problems.iter().map(|p| format!("{p}: {filter}")));
        // By name only, so a filter that names no program or names it loosely is read too; a
        // module's test also by its whole name `module::name`.
        for test in &s.tests {
            let whole = test
                .file
                .as_ref()
                .filter(|_| test.module)
                .map(|m| format!("{m}::{}", test.name));
            if DEADLINE_TESTS
                .iter()
                .any(|(_, t)| *t == test.name || whole.as_deref() == Some(*t))
            {
                problems.push(format!("{} is in timing: {filter}", test.name));
            }
        }
        if s.suites.iter().any(|s| s == DEADLINE_BINARY) {
            problems.push(format!("{DEADLINE_BINARY} is in timing: {filter}"));
        }
        // A whole test file, or a whole `it` of a package with deadline tests, takes them too.
        for file in &s.whole {
            if DEADLINE_TESTS
                .iter()
                .any(|(f, _)| *f == Some(file.as_str()))
            {
                problems.push(format!(
                    "{file} holds a deadline test and is in timing: {filter}"
                ));
            }
        }
        if s.suites.iter().any(|s| s == ONE_PROGRAM) {
            let packages = exact(filter, "package(=");
            if packages.is_empty() || packages.iter().any(|p| deadline_packages.contains(p)) {
                problems.push(format!(
                    "the whole `{ONE_PROGRAM}` of {packages:?}, a package with deadline tests, is in timing: {filter}"
                ));
            }
        }
    }
    let timing_suites: Vec<String> = timing
        .iter()
        .filter(|f| exact(f, "package(=") == ["hylla-cli"])
        .flat_map(|f| suites(f))
        .collect();
    for measure in HYLLA_MEASURES {
        if !timing_suites.iter().any(|s| s == measure) {
            problems.push(format!("{measure} is not in timing: {timing_suites:?}"));
        }
    }
    problems
}

/// The split the developer ruled holds in the workspace config. A deadline test moved back into
/// `timing` would leave every round, and this fails.
#[test]
fn the_deadline_tests_are_their_own_group_and_the_measures_are_timing() {
    let config = config(".config/nextest.toml");
    let problems = deadline_split_problems(&config);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The workspace config's text with `hylla-cli`, `hylla-sessions` and `hylla-work`'s test files
/// written as modules of [`ONE_PROGRAM`], as their moves write them. Each rewrite must find its
/// text, so a changed config fails here rather than proving nothing.
fn moved_config() -> String {
    let path = repo().join(".config/nextest.toml");
    let mut text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    for (from, to) in [
        (
            "binary(=ingest_mcp_measure) | binary(=ingest_row_measure) | binary(=serve_start_measure)",
            "binary(=it) & (test(/^ingest_mcp_measure::/) | test(/^ingest_row_measure::/) \
             | test(/^serve_start_measure::/))",
        ),
        ("binary(=hardening) & (", "binary(=it) & ("),
        (
            "test(=a_connection_that_never_sends",
            "test(=hardening::a_connection_that_never_sends",
        ),
        (
            "test(=a_first_frame_trickled",
            "test(=hardening::a_first_frame_trickled",
        ),
        (
            "binary(=daemon) & test(=a_dead_daemon",
            "binary(=it) & test(=daemon::a_dead_daemon",
        ),
        (
            "binary(=board_search_held_lock)",
            "binary(=it) & test(/^board_search_held_lock::/)",
        ),
    ] {
        assert_eq!(
            text.matches(from).count(),
            1,
            "{from} in {}",
            path.display()
        );
        text = text.replacen(from, to, 1);
    }
    text
}

/// The same split reads the same after the crates' test files become modules of one program, and
/// a deadline test or target moved into `timing` in that form still fails it.
#[test]
fn the_deadline_split_reads_the_same_after_the_move() {
    let moved = moved_config();
    let config: toml::Value = toml::from_str(&moved).unwrap();
    let problems = deadline_split_problems(&config);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    for (from, to, why) in [
        (
            "binary(=it) & test(/^board_search_held_lock::/)",
            "binary(=it) & test(/^(board_search_held_lock|board_size_budget)::/)",
            "the deadline group's whole targets",
        ),
        (
            "test(/^serve_start_measure::/)",
            "test(/^(serve_start_measure|board_search_held_lock)::/)",
            "board_search_held_lock is in timing",
        ),
        (
            "test(/^serve_start_measure::/)",
            "test(=serve_start_measure::a) | test(=daemon::a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang)",
            "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang is in timing",
        ),
        (
            "test(=daemon::a_dead_daemon",
            "test(=a_dead_daemon",
            "names no module",
        ),
        (
            "binary(=it) & test(/^board_search_held_lock::/)",
            "binary(=it) & test(/^board_search_held_lock::/) | binary(=it)",
            "the deadline group's whole targets",
        ),
    ] {
        assert_eq!(moved.matches(from).count(), 1, "{from}");
        let config: toml::Value = toml::from_str(&moved.replacen(from, to, 1)).unwrap();
        let problems = deadline_split_problems(&config);
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{to}: {problems:?}"
        );
    }
}

/// `config` with one more `timing` override, for `filter`.
fn with_timing(mut config: toml::Value, filter: &str) -> toml::Value {
    let mut entry = toml::map::Map::new();
    entry.insert("filter".to_owned(), filter.into());
    entry.insert("test-group".to_owned(), "timing".into());
    config
        .get_mut("profile")
        .and_then(|p| p.get_mut("default"))
        .and_then(|p| p.get_mut("overrides"))
        .and_then(toml::Value::as_array_mut)
        .expect("[[profile.default.overrides]]")
        .push(toml::Value::Table(entry));
    config
}

/// A deadline test put in `timing` is named whatever the filter writes before it: no program, a
/// loose program, `kind(…)`, the wrong program, or its whole name under [`ONE_PROGRAM`]; and so
/// is a whole test file that holds one, or a whole [`ONE_PROGRAM`] of a package that has one. nextest
/// gives a test the group of the first override that matches it, so any of these, written first,
/// would take it out of every round.
#[test]
fn a_deadline_test_in_timing_is_named_however_its_program_is_written() {
    let path = repo().join(".config/nextest.toml");
    let plain =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    for text in [plain, moved_config()] {
        let config: toml::Value = toml::from_str(&text).unwrap();
        for (filter, why) in [
            (
                "package(=hylla-sessions) & test(=a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang)",
                "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang is in timing",
            ),
            (
                "package(=hylla-sessions) & kind(test) & test(=a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang)",
                "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang is in timing",
            ),
            (
                "package(=hylla-sessions) & binary(daemon) & test(=a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang)",
                "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang is in timing",
            ),
            (
                "package(=hylla-runtime) & binary(=hylla_runtime) & test(=agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process)",
                "agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process is in timing",
            ),
            (
                "package(=hylla-runtime) & binary(=it) & test(=agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process)",
                "tests::a_deadline_ends_the_agent_and_leaves_no_process is in timing",
            ),
            (
                "package(=hylla-sessions) & binary(=it) & test(/^daemon::/)",
                "daemon holds a deadline test and is in timing",
            ),
            (
                "package(=hylla-sessions) & binary(=hardening)",
                "hardening holds a deadline test and is in timing",
            ),
            (
                "package(=hylla-sessions) & binary(=it)",
                "a package with deadline tests, is in timing",
            ),
            ("binary(=it)", "a package with deadline tests, is in timing"),
        ] {
            let problems = deadline_split_problems(&with_timing(config.clone(), filter));
            assert!(
                problems.iter().any(|p| p.contains(why)),
                "{filter}: {problems:?}"
            );
        }
        // The controls: a part of a deadline test file, or the whole `it` of a package with no
        // deadline test, holds none of them.
        for filter in [
            "package(=hylla-sessions) & binary(=it) & test(/^daemon::inner::/)",
            "package(=hylla-sessions) & binary(=daemon) & test(=another_test)",
            "package(=hylla-cli) & binary(=it)",
        ] {
            let problems = deadline_split_problems(&with_timing(config.clone(), filter));
            assert!(problems.is_empty(), "{filter}: {problems:?}");
        }
    }
}

/// Where the package `name` of a root-workspace override lives: the tool crate sits at the top.
fn package_dir(name: &str) -> PathBuf {
    if name == "xtask" {
        repo().join(name)
    } else {
        repo().join("crates").join(name)
    }
}

/// The root workspace: one `timing` group of one thread, at least one member, at least one
/// two-slot override, and every exact name a member of `timing` or `deadline` or a two-slot
/// override carries is in the tree.
#[test]
fn the_workspace_timing_group_runs_alone_and_names_real_tests() {
    let config = config(".config/nextest.toml");
    assert_eq!(timing_group(&config), Some(1), "[test-groups] timing");
    let overrides = default_overrides(&config);
    assert!(
        overrides
            .iter()
            .any(|o| o.get("test-group").and_then(toml::Value::as_str) == Some("timing")),
        "no test is in the timing group"
    );
    assert!(
        overrides
            .iter()
            .any(|o| o.get("threads-required").and_then(toml::Value::as_integer) == Some(2)),
        "no test takes two slots"
    );
    let mut problems = Vec::new();
    for filter in weighted(&config) {
        let packages = exact(&filter, "package(=");
        assert_eq!(
            packages.len(),
            1,
            "one package per weighted filter: {filter}"
        );
        problems.extend(missing_names(&package_dir(packages[0]), &filter));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The Tauri crate's own config, which the root one never reaches: the app-serve probe is in its
/// `timing` group of one thread and takes two slots.
#[test]
fn the_tauri_timing_group_holds_the_app_serve_probe() {
    let config = config("app/src-tauri/.config/nextest.toml");
    assert_eq!(timing_group(&config), Some(1), "[test-groups] timing");
    let probe = default_overrides(&config)
        .into_iter()
        .find(|o| {
            o["filter"]
                .as_str()
                .is_some_and(|f| suites(f) == ["app_serve"])
        })
        .expect("an override for the app-serve probe");
    assert_eq!(probe["test-group"].as_str(), Some("timing"));
    assert_eq!(probe["threads-required"].as_integer(), Some(2));
    let mut problems = Vec::new();
    for filter in weighted(&config) {
        problems.extend(missing_names(&repo().join("app/src-tauri"), &filter));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A profile's `test-threads`, as the config writes it.
fn threads<'a>(config: &'a toml::Value, profile: &str) -> Option<&'a toml::Value> {
    config.get("profile")?.get(profile)?.get("test-threads")
}

/// Every nextest config xtask runs caps `default` at 6 tests, half of the 12-core reference
/// machine, so a run beside the gate leaves it the rest; `gate` inherits `default` and runs on
/// every core. A config without `gate` would refuse the gate's `--profile gate`. `ci`
/// keeps every core where it is declared, as it had before the cap.
#[test]
fn default_is_capped_and_gate_takes_the_whole_machine_in_every_config() {
    for rel in [
        ".config/nextest.toml",
        "app/src-tauri/.config/nextest.toml",
        "mobile/src-tauri/.config/nextest.toml",
    ] {
        let config = config(rel);
        assert_eq!(
            threads(&config, "default").and_then(toml::Value::as_integer),
            Some(6),
            "{rel}: [profile.default] test-threads"
        );
        assert_eq!(
            threads(&config, "gate").and_then(toml::Value::as_str),
            Some("num-cpus"),
            "{rel}: [profile.gate] test-threads"
        );
        let keys: Vec<&String> = config["profile"]["gate"]
            .as_table()
            .expect("a table")
            .keys()
            // The root config's gate also writes the JUnit report a gate round reads.
            .filter(|k| !(rel == ".config/nextest.toml" && k.as_str() == "junit"))
            .collect();
        assert_eq!(
            keys,
            ["test-threads"],
            "{rel}: `gate` differs from `default` only in its thread count"
        );
        if config["profile"].get("ci").is_some() {
            assert_eq!(
                threads(&config, "ci").and_then(toml::Value::as_str),
                Some("num-cpus"),
                "{rel}: [profile.ci] test-threads"
            );
        }
    }
}

/// The name check on a filter whose names are gone: the control on the two checks above.
#[test]
fn a_filter_naming_a_missing_binary_or_test_is_named() {
    let dir = repo().join("crates/hylla-work");
    let problems = missing_names(
        &dir,
        "binary(=no_such_binary) & test(=module::no_such_test_anywhere)",
    );
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("no_such_binary"), "{problems:?}");
    assert!(
        problems[1].contains("fn no_such_test_anywhere("),
        "{problems:?}"
    );
    assert!(missing_names(&dir, "binary(=board_size_budget)").is_empty());
}

/// Both forms of a filter name the same suite and the same tests; a test under `kind(lib)` or a
/// program of its own keeps its whole name.
#[test]
fn both_filter_forms_read_as_the_same_suites_and_tests() {
    let file = selection(
        "package(=p) & ((binary(=hardening) & test(=a)) | binary(=measure) \
         | (kind(lib) & test(=m::tests::b)))",
    );
    let module = selection(
        "package(=p) & ((binary(=it) & test(=hardening::a)) | (binary(=it) & test(/^measure::/)) \
         | (kind(lib) & test(=m::tests::b)))",
    );
    assert_eq!(file.suites, ["hardening", "measure"]);
    assert_eq!(module.suites, file.suites);
    assert_eq!(module.binaries, ["it", "it"]);
    let names = |s: &Selection| s.tests.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&file), ["a", "m::tests::b"]);
    assert_eq!(names(&module), names(&file));
    assert_eq!(
        module.tests[0],
        Exact {
            file: Some("hardening".to_owned()),
            module: true,
            name: "a".to_owned()
        }
    );
    assert_eq!(module.tests[1].file, None);
    // A regex that is no module prefix names no suite.
    assert!(suites("package(=p) & kind(lib) & test(/^lsp::pool::tests::/)").is_empty());
    assert!(suites("package(=p) & binary(=it) & test(/measure/)").is_empty());
}

/// A crate whose test files are modules of one program: a module or a test the filter names that
/// is not there is named, a misspelled module too, and a filter left in the program form after
/// its file became a module is named as well.
#[test]
fn a_filter_naming_a_missing_module_of_the_one_program_is_named() {
    let crate_dir = tempfile::tempdir().unwrap();
    let one = crate_dir.path().join("tests/it");
    std::fs::create_dir_all(one.join("nested")).unwrap();
    std::fs::write(one.join("main.rs"), "mod flat;\nmod nested;\n").unwrap();
    std::fs::write(one.join("flat.rs"), "#[test]\nfn a_flat_test() {}\n").unwrap();
    std::fs::write(
        one.join("nested/mod.rs"),
        "#[test]\nfn a_nested_test() {}\n",
    )
    .unwrap();
    let dir = crate_dir.path();
    for good in [
        "package(=p) & binary(=it) & test(/^flat::/)",
        "package(=p) & binary(=it) & test(/^nested::/)",
        "package(=p) & binary(=it) & (test(=flat::a_flat_test) | test(=nested::a_nested_test))",
    ] {
        assert_eq!(missing_names(dir, good), Vec::<String>::new(), "{good}");
    }
    for (bad, why) in [
        (
            "package(=p) & binary(=it) & test(/^flta::/)",
            "no test module `flta`",
        ),
        (
            "package(=p) & binary(=it) & test(=flta::a_flat_test)",
            "no test module `flta`",
        ),
        (
            "package(=p) & binary(=it) & test(=flat::a_nested_test)",
            "no `fn a_nested_test(` in test module `flat`",
        ),
        ("package(=p) & binary(=flat)", "no test target `flat`"),
    ] {
        let problems = missing_names(dir, bad);
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{bad}: {problems:?}"
        );
    }
    // A crate with no one program refuses a filter that names it.
    let problems = missing_names(
        &repo().join("crates/hylla-work"),
        "binary(=it) & test(/^board_size_budget::/)",
    );
    assert!(
        problems.iter().any(|p| p.contains("no test target `it`")),
        "{problems:?}"
    );
}

/// A module a filter names must be declared in `tests/it/main.rs` as well as be there: a file
/// no `mod` line names is never compiled. A raw name is the file of its plain name, and a group
/// regex names each of its modules.
#[test]
fn a_module_of_the_one_program_must_be_declared() {
    let crate_dir = tempfile::tempdir().unwrap();
    let dir = crate_dir.path();
    let one = dir.join("tests/it");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::write(one.join("main.rs"), "mod flat;\nmod r#break;\n").unwrap();
    for file in ["flat.rs", "break.rs", "stray.rs"] {
        std::fs::write(one.join(file), "#[test]\nfn a_test() {}\n").unwrap();
    }
    for good in [
        "binary(=it) & test(/^flat::/)",
        "binary(=it) & test(/^(flat|break)::/)",
        "binary(=it) & test(/^r#break::/)",
        "binary(=it) & test(=r#break::a_test)",
        "binary(=it) & test(=break::a_test)",
    ] {
        assert_eq!(missing_names(dir, good), Vec::<String>::new(), "{good}");
    }
    for bad in [
        "binary(=it) & test(/^stray::/)",
        "binary(=it) & test(/^(flat|stray)::/)",
        "binary(=it) & test(=stray::a_test)",
    ] {
        let problems = missing_names(dir, bad);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("test module `stray` is not declared")),
            "{bad}: {problems:?}"
        );
    }
    assert_eq!(undeclared_modules(&one).len(), 1);
    assert!(undeclared_modules(&one)[0].contains("stray.rs"));
}

/// A filter of the one program this cannot read is a problem, never a filter that names nothing:
/// a test with no module, a group regex with a missing module, a regex that is no module prefix,
/// and an `it` scope read past its own parentheses or package.
#[test]
fn a_one_program_filter_this_cannot_read_is_named() {
    let s = selection("binary(=it) & test(=a_test)");
    assert!(s.tests.is_empty(), "{s:?}");
    assert!(s.problems[0].contains("names no module"), "{s:?}");
    for unread in [
        "binary(=it) & test(/measure/)",
        "binary(=it) & test(/^.*::/)",
        "binary(=it) & test(/^(a|b c)::/)",
        "binary(=it) & test(/^(a|b)x::/)",
    ] {
        let s = selection(unread);
        assert!(
            s.suites.is_empty() && s.problems.len() == 1,
            "{unread}: {s:?}"
        );
    }
    let group = selection("binary(=it) & test(/^(ingest_mcp_measure|board_search_held_lock)::/)");
    assert_eq!(
        group.suites,
        ["ingest_mcp_measure", "board_search_held_lock"]
    );
    assert!(group.problems.is_empty());
    let nested = selection("binary(=it) & test(/^prefix_(a|b)::inner::/)");
    assert_eq!(nested.suites, ["prefix_a", "prefix_b"]);
    // The `it` scope ends with its parentheses, a `|` beside it, and a new package.
    for filter in [
        "(binary(=it) & test(=m::a)) | test(=x::b)",
        "binary(=it) & test(=m::a) | test(=x::b)",
        "package(=p) & binary(=it) & test(=m::a) | package(=q) & test(=x::b)",
    ] {
        let s = selection(filter);
        assert_eq!(
            placed_tests(filter),
            [
                (Some("m".to_owned()), "a".to_owned()),
                (None, "x::b".to_owned())
            ],
            "{filter}"
        );
        assert_eq!(s.modules, ["m"], "{filter}");
    }
    let inside = selection("binary(=it) & (test(=m::a) | test(=n::b))");
    assert_eq!(inside.modules, ["m", "n"]);
}

/// An operator before a group, such as `not(`, opens a group and keeps the program around it,
/// so a test after the group still belongs to that program; a `binary_id(…)` is named.
#[test]
fn an_operator_before_a_group_keeps_its_program() {
    assert_eq!(
        placed_tests("(binary(=it) & not(test(=m::a)) & test(=m::b))"),
        [
            (Some("m".to_owned()), "a".to_owned()),
            (Some("m".to_owned()), "b".to_owned())
        ]
    );
    let s = selection("package(=p) & binary_id(p::it) & test(=m::a)");
    assert!(
        s.problems.iter().any(|p| p.contains("binary_id(p::it)")),
        "{s:?}"
    );
}

/// A program `x` and a module `x` of the one program in one filter: each test is looked for
/// where its own layout puts it.
#[test]
fn a_program_and_a_module_of_one_name_are_each_read_in_their_layout() {
    let crate_dir = tempfile::tempdir().unwrap();
    let tests = crate_dir.path().join("tests");
    std::fs::create_dir_all(tests.join("it")).unwrap();
    std::fs::write(tests.join("x.rs"), "#[test]\nfn t() {}\n").unwrap();
    std::fs::write(tests.join("it/main.rs"), "mod x;\n").unwrap();
    std::fs::write(tests.join("it/x.rs"), "#[test]\nfn u() {}\n").unwrap();
    let filter = "binary(=x) & test(=t) | binary(=it) & test(=x::u)";
    assert_eq!(
        missing_names(crate_dir.path(), filter),
        Vec::<String>::new()
    );
    let problems = missing_names(crate_dir.path(), "binary(=it) & test(=x::t)");
    assert!(
        problems
            .iter()
            .any(|p| p.contains("no `fn t(` in test module `x`")),
        "{problems:?}"
    );
}

/// A `mod` line with attributes before it, a visibility, or a comment after it declares its
/// module; a commented-out line, another name or an inline module does not.
#[test]
fn a_module_line_with_attributes_visibility_or_a_comment_declares_it() {
    for line in [
        "mod x;",
        "  pub mod x;",
        "pub(crate) mod x;",
        "pub(super) mod x;",
        "pub(in crate::a) mod x;",
        "#[cfg(target_os = \"macos\")] mod x;",
        "#[cfg(all(unix, not(test)))] #[path = \"../x/mod.rs\"] pub(crate) mod x;",
        "mod x; // a note",
        "mod r#x;",
    ] {
        assert!(declares(line, "x"), "{line}");
    }
    for line in [
        "// mod x;",
        "mod xy;",
        "mod x {",
        "modx;",
        "pubmod x;",
        "#[cfg(test)]",
    ] {
        assert!(!declares(line, "x"), "{line}");
    }
}

/// What is wrong with the `real-app-window` group of a crate config, for the crate at `dir`: it
/// runs one test at a time, `default` and `ci` put the same filters in it, each filter names a
/// suite this reads, and every suite it names is there in the form it writes: a program
/// `tests/x.rs`, or a module `tests/it/x.rs` declared in `tests/it/main.rs`.
fn real_app_window_problems(config: &toml::Value, dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    if group_threads(config, "real-app-window") != Some(1) {
        problems.push("[test-groups] real-app-window is not one thread".to_owned());
    }
    let filters = |profile: &str| -> Vec<String> {
        overrides(config, profile)
            .into_iter()
            .filter(|o| {
                o.get("test-group").and_then(toml::Value::as_str) == Some("real-app-window")
            })
            .map(|o| o["filter"].as_str().expect("a filter").to_owned())
            .collect()
    };
    let (default, ci) = (filters("default"), filters("ci"));
    if default.is_empty() {
        problems.push("no override puts a test in real-app-window".to_owned());
    }
    if default != ci {
        problems.push(format!(
            "`default` and `ci` put different filters in real-app-window: {default:?}, {ci:?}"
        ));
    }
    for filter in &default {
        if selection(filter).suites.is_empty() {
            problems.push(format!("real-app-window's filter names no suite: {filter}"));
        }
        problems.extend(
            missing_names(dir, filter)
                .into_iter()
                .map(|p| format!("{p}: {filter}")),
        );
    }
    problems
}

/// The Tauri crate's painting real-app tests run one at a time: every suite its
/// `real-app-window` group names is there, in the form the filter writes, in both profiles.
#[test]
fn the_real_app_window_group_names_real_suites() {
    let rel = "app/src-tauri/.config/nextest.toml";
    let dir = repo().join("app/src-tauri");
    let config = config(rel);
    let problems = real_app_window_problems(&config, &dir);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // The same group in the other layout's form: this reads it, and names each suite it misses.
    let text = std::fs::read_to_string(repo().join(rel)).unwrap();
    let flip = |text: &str, from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 2, "{from} in {rel}");
        text.replace(from, to)
    };
    let (from, to) = if text.contains("binary(=real_app_board_specs) | binary(/^real_app_(") {
        (
            "binary(=real_app_board_specs) | binary(/^real_app_(",
            "package(=hylla-app) & binary(=it) & test(/^real_app_(board_specs|",
        )
    } else {
        (
            "package(=hylla-app) & binary(=it) & test(/^real_app_(board_specs|",
            "binary(=real_app_board_specs) | binary(/^real_app_(",
        )
    };
    let mut flipped = flip(&text, from, to);
    flipped = if from.starts_with("binary") {
        flip(
            &flipped,
            "update_keeps_shells)$/)",
            "update_keeps_shells)::/)",
        )
    } else {
        flip(
            &flipped,
            "update_keeps_shells)::/)",
            "update_keeps_shells)$/)",
        )
    };
    let problems = real_app_window_problems(&toml::from_str(&flipped).unwrap(), &dir);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("no test target") || p.contains("no test module")),
        "{problems:?}"
    );
}

/// The control on the guard above: a suite in the wrong form, a missing one, a filter that names
/// nothing this reads, and two profiles that differ are each named.
#[test]
fn a_real_app_window_suite_missing_or_in_the_wrong_form_is_named() {
    let crate_dir = tempfile::tempdir().unwrap();
    let dir = crate_dir.path();
    let tests = dir.join("tests");
    std::fs::create_dir_all(tests.join("it")).unwrap();
    std::fs::write(tests.join("real_app_a.rs"), "").unwrap();
    std::fs::write(
        tests.join("it/main.rs"),
        "#[cfg(target_os = \"macos\")]\nmod real_app_b;\n",
    )
    .unwrap();
    std::fs::write(tests.join("it/real_app_b.rs"), "").unwrap();
    let config = |default: &str, ci: &str| -> toml::Value {
        toml::from_str(&format!(
            "[test-groups]\nreal-app-window = {{ max-threads = 1 }}\n\
             [[profile.default.overrides]]\nfilter = '{default}'\ntest-group = \"real-app-window\"\n\
             [[profile.ci.overrides]]\nfilter = '{ci}'\ntest-group = \"real-app-window\"\n"
        ))
        .unwrap()
    };
    let good = "binary(=real_app_a) | package(=hylla-app) & binary(=it) & test(/^real_app_b::/)";
    assert_eq!(
        real_app_window_problems(&config(good, good), dir),
        Vec::<String>::new()
    );
    for (default, ci, why) in [
        (
            "binary(/^real_app_(a|b)$/)",
            "binary(/^real_app_(a|b)$/)",
            "no test target `real_app_b`",
        ),
        (
            "binary(=it) & test(/^real_app_(a|b)::/)",
            "binary(=it) & test(/^real_app_(a|b)::/)",
            "no test module `real_app_a`",
        ),
        (
            "binary(/^real_app_(a|gone)$/)",
            "binary(/^real_app_(a|gone)$/)",
            "no test target `real_app_gone`",
        ),
        (
            "binary(/real_app/)",
            "binary(/real_app/)",
            "names no program this reads",
        ),
        (good, "binary(=real_app_a)", "different filters"),
    ] {
        let problems = real_app_window_problems(&config(default, ci), dir);
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{default}: {problems:?}"
        );
    }
}

/// Every crate whose tests are modules of one program, `tests/it/main.rs`, declares each test
/// file directly in `tests/it`: cargo never compiles a file no `mod` line names.
#[test]
fn every_test_file_of_the_one_program_is_declared() {
    let root = repo();
    let mut crates: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    crates.extend(["xtask", "app/src-tauri", "mobile/src-tauri"].map(|c| root.join(c)));
    let mut problems = Vec::new();
    for dir in crates {
        let one = dir.join("tests").join(ONE_PROGRAM);
        if one.join("main.rs").is_file() {
            problems.extend(undeclared_modules(&one));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
