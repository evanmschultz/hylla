//! The nextest limits the gate relies on: `default` is capped and `gate` takes the whole
//! machine, the `timing` and `deadline` groups each run their members one at a time, and a test
//! that starts a language server or a compile takes two slots. `timing`, which no gate round
//! runs, holds the board cost and speed tests, the `hylla` program's three measures, and the
//! front-end API's link and picker scale measures; the nightly `deadline` group holds the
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

/// nextest accepts group() only on the command line. Keep the profile's copy of
/// each selector in override order so a changed mark cannot silently drift.
#[test]
fn default_excludes_exactly_the_nightly_groups() {
    let config = config(".config/nextest.toml");
    let filters: Vec<_> = default_overrides(&config)
        .into_iter()
        .filter(|entry| entry.get("test-group").is_some())
        .map(|entry| entry["filter"].as_str().unwrap())
        .collect();
    assert_eq!(filters.first(), Some(&"package(hylla-foundation)"));
    let groups: std::collections::BTreeSet<_> = default_overrides(&config)
        .into_iter()
        .filter_map(|entry| entry.get("test-group")?.as_str())
        .collect();
    assert_eq!(
        groups,
        ["deadline", "real-program", "real-server", "timing"]
            .into_iter()
            .collect()
    );
    let expected = format!("not (\n{}\n)", filters.join("\n| "));
    let profiles = &config["profile"];
    assert_eq!(
        profiles["default"]["default-filter"].as_str(),
        Some(expected.as_str())
    );
    for name in ["ci", "gate"] {
        assert!(
            profiles[name].get("default-filter").is_none(),
            "{name} must inherit default"
        );
    }
}

const LANDING_MODULES: &[&str] = &[
    "gate_map",
    "gate_proof",
    "gate_stamp::tests",
    "ci_job::tests",
    "gate_checkout::tests",
    "gate_flakes::tests",
    "gate_run::tests",
    "gate_scope",
    "fmt_gate::tests",
];

/// The PR filter inherits the grouped exclusions checked above. Only the service
/// binary has a separate xtask deadline; the landing guards live in bin/xtask and it.
#[test]
fn landing_guards_stay_in_the_pull_request_round() {
    let exception = format!("/^({})::/", LANDING_MODULES.join("|"));
    let config = config(".config/nextest.toml");
    for entry in default_overrides(&config) {
        let Some(group) = entry.get("test-group") else {
            continue;
        };
        let filter = entry["filter"].as_str().unwrap();
        let expr = parse(&tokens(filter)).expect("grouped filter");
        for term in terms(&expr, false) {
            if term
                .iter()
                .any(|lit| lit.name == "package" && lit.arg == "=xtask")
            {
                assert!(
                    term.iter()
                        .any(|lit| !lit.negated && lit.name == "test" && lit.arg.starts_with('=')),
                    "xtask nightly marks must name individual tests: {term:?}"
                );
            }
            let safe = term.iter().any(|lit| match (lit.name, lit.negated) {
                ("package", false) => {
                    lit.arg == "hylla-foundation" || lit.arg.starts_with('=') && lit.arg != "=xtask"
                }
                ("binary", false) => lit.arg == "=heavy_queue_service",
                ("test", true) => lit.arg == exception,
                _ => false,
            });
            assert!(safe, "{group} could take landing guards off PRs: {term:?}");
        }
    }
}

/// A group lost here is lost from the only run left to it. Build-only
/// commands and the separate Tauri workspaces do not run root tests.
#[test]
fn nightly_runs_the_groups_outside_the_default_filter() {
    let nightly = std::fs::read_to_string(repo().join(".github/workflows/nightly.yml")).unwrap();
    let commands = nightly.replace("\\\n", " ");
    let runs: Vec<_> = commands
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("cargo nextest run ") && !line.contains("--no-run"))
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
    for run in &runs {
        assert!(
            run.split_whitespace()
                .any(|word| word == "--ignore-default-filter"),
            "{run}"
        );
    }
    assert!(
        runs.iter()
            .any(|run| run.contains("--exclude hylla-foundation")
                && run.contains(
                    "-E 'group(=deadline) | group(=real-server) | group(=real-program)'"
                ))
    );
    assert!(runs.iter().any(|run| run.contains("$PACKAGES")
        && run.contains("-E 'not group(=timing) & not package(=hylla-foundation)'")));
    assert!(commands.contains("run: cargo xtask ci-job timing"));
    let (_, real) = commands
        .split_once("- name: Real programs, servers and deadlines")
        .unwrap();
    assert_eq!(
        real.trim_start().lines().next(),
        Some("if: ${{ !cancelled() }}")
    );
    let ci = std::fs::read_to_string(repo().join("xtask/src/ci_job.rs")).unwrap();
    let timing = ci
        .split_once("fn timing_steps(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    assert!(timing.contains("\"--ignore-default-filter\""));
    assert!(timing.contains("foundation_in_workspace"));
}

// A launch takes precedence when a test or its helpers both launch and wait.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Edge {
    Wait,
    Launch,
}

/// This catches direct calls and common process fixtures, not arbitrary call chains.
/// Constructing a Command or calculating a Duration alone is not a real edge.
fn real_edge(body: &str) -> Option<Edge> {
    if [
        "warm_up::admit(",
        "build_recording_lsp_server(",
        "spawn_fixture_server(",
        "spawn_scripted_chat_server(",
        "spawn_echo_embeddings_server(",
        "spawn_recording_fixture_server(",
        "spawn_silent_server(",
    ]
    .iter()
    .any(|call| body.contains(call))
        || (body.contains("Command::new(")
            && [".spawn(", ".output(", ".status("]
                .iter()
                .any(|call| body.contains(call)))
    {
        return Some(Edge::Launch);
    }
    ([
        "thread::sleep(",
        "time::sleep(",
        "thread::park_timeout(",
        // Both loopback responders run on a thread in the test process.
        "spawn_bag_of_words_embeddings_server(",
        "spawn_bag_of_words_embeddings_server_holding(",
    ]
    .iter()
    .any(|call| body.contains(call))
        || body.split("time::timeout(").skip(1).any(|tail| {
            let expression = tail.split(';').next().unwrap_or_default();
            expression.contains(".is_err()") || expression.contains(".expect_err(")
        }))
    .then_some(Edge::Wait)
}

#[test]
fn the_edge_lint_distinguishes_launching_and_waiting_from_building_commands() {
    let source = concat!(
        "#[test]\nfn plan() {\n    let _ = Command::new(\"tool\");\n    // thread::sleep(delay);\n}\n",
        "#[test]\nfn launch() {\n    Command::new(\"tool\").output().unwrap();\n}\n",
        "#[tokio::test(flavor = \"multi_thread\")]\nasync fn bounded() {\n",
        "    assert!(tokio::time::timeout(limit, work).await.is_err());\n}\n",
        "#[tokio::test]\nasync fn backstop() {\n    tokio::time::timeout(limit, work).await.unwrap();\n}\n",
        "#[test]\nfn served() {\n    spawn_scripted_chat_server(replies);\n}\n",
        "#[test]\nfn via_helper() {\n    arrange();\n}\n",
        "fn arrange() {\n    start_child();\n}\n",
        "fn start_child() {\n    Command::new(\"git\").status().unwrap();\n}\n",
    );
    assert_eq!(
        direct_edges(source)
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>(),
        ["launch", "bounded", "served", "via_helper"]
    );
    let siblings = concat!(
        "mod real_program {\n    #[test]\n    fn launch() { Command::new(\"tool\").output(); }\n}\n",
        "mod not_real_program {\n    #[test]\n    fn launch() { Command::new(\"tool\").output(); }\n}\n",
    );
    assert_eq!(
        unmarked_edges(direct_edges(siblings)),
        ["not_real_program::launch"]
    );
    let waits = concat!(
        "mod real_wait {\n",
        "    #[test]\n    fn pause() { thread::sleep(delay); }\n",
        "    #[test]\n    fn socket() { spawn_bag_of_words_embeddings_server(); }\n",
        "    #[test]\n    fn held() { spawn_bag_of_words_embeddings_server_holding(); }\n",
        "    #[test]\n    fn launch() { Command::new(\"tool\").output(); }\n",
        "    #[test]\n    fn both() { thread::sleep(delay); arrange(); }\n",
        "    fn arrange() { start_child(); }\n",
        "    fn start_child() { Command::new(\"git\").status(); }\n",
        "}\n",
    );
    let edges = direct_edges(waits);
    assert!(edges.contains(&("real_wait::socket".to_owned(), Edge::Wait)));
    assert!(edges.contains(&("real_wait::held".to_owned(), Edge::Wait)));
    assert_eq!(
        unmarked_edges(edges),
        ["real_wait::launch", "real_wait::both"]
    );
}

fn in_real_wait(path: &str) -> bool {
    path.rsplit("::").skip(1).any(|m| m == "real_wait")
}

/// Only an enclosing module counts, not a test name or a sibling's mark.
fn unmarked_edges(edges: Vec<(String, Edge)>) -> Vec<String> {
    edges
        .into_iter()
        .filter_map(|(path, edge)| {
            let marked = if in_real_wait(&path) {
                edge == Edge::Wait
            } else {
                path.rsplit("::").skip(1).any(|m| m == "real_program")
            };
            let landing = LANDING_MODULES
                .iter()
                .any(|m| path.starts_with(&format!("{m}::")));
            (!marked || landing).then_some(path)
        })
        .collect()
}

/// Follow unqualified calls to same-file helpers, including helpers defined later.
/// This is a source lint: it does not resolve trait dispatch or imports.
fn direct_edges(source: &str) -> Vec<(String, Edge)> {
    let test_file = !source.contains("#[cfg(test)]");
    let mut functions = Vec::new();
    let mut modules = Vec::new();
    let mut test = false;
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let text = line.trim();
        if text.is_empty() || text.starts_with("//") || text.starts_with('#') {
            test |=
                matches!(text, "#[test]" | "#[tokio::test]") || text.starts_with("#[tokio::test(");
            continue;
        }
        let is_test = std::mem::take(&mut test);
        let indent = line.len() - line.trim_start().len();
        // Unindented lines inside a raw fixture string do not close a module.
        if text != "}" && !text.contains("fn ") && !text.contains("mod ") {
            continue;
        }
        while modules.last().is_some_and(|(level, _)| *level >= indent) {
            modules.pop();
        }
        if let Some((_, name, true)) = module_item(text) {
            modules.push((indent, name));
        }
        let Some((_, rest)) = text.split_once("fn ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once('(') else {
            continue;
        };
        if !plain(name) || text.ends_with(';') || text.starts_with('"') {
            continue;
        }
        let mut body = text
            .split_once('{')
            .map_or(String::new(), |(_, tail)| tail.to_owned());
        if !text.ends_with('}') {
            for line in lines.by_ref() {
                if line.trim() == "}" && line.len() == indent + 1 {
                    break;
                }
                if !line.trim_start().starts_with("//") && !line.trim_start().starts_with('"') {
                    body.push(' ');
                    body.push_str(line);
                }
            }
        }
        // Production code can refuse before a launch or use a fake clock. Only
        // propagate calls through helpers in test modules or test-only files.
        let free_function = indent == modules.last().map_or(0, |(level, _)| level + 4);
        if is_test
            || free_function
                && (modules
                    .iter()
                    .any(|(_, name)| name.starts_with("test") || name.ends_with("_tests"))
                    || test_file)
        {
            // Ignore string literals, including examples of process calls in the lint itself.
            let code = body.split('"').step_by(2).collect::<Vec<_>>().join(" ");
            let path = modules
                .iter()
                .map(|(_, item)| *item)
                .chain([name])
                .collect::<Vec<_>>()
                .join("::");
            functions.push((name, path, is_test, code));
        }
    }
    let mut helpers = std::collections::BTreeMap::new();
    loop {
        let mut changed = false;
        let mut found = Vec::new();
        for (name, path, test, body) in &functions {
            let indirect = body
                .split(|c: char| !c.is_ascii_alphanumeric() && !"_.:(".contains(c))
                .filter_map(|word| word.split_once('(').map(|(call, _)| call))
                .filter_map(|call| helpers.get(call).copied())
                .max();
            if let Some(edge) = real_edge(body).max(indirect) {
                if *test {
                    found.push((path.clone(), edge));
                } else if helpers.get(name).is_none_or(|previous| *previous < edge) {
                    helpers.insert(*name, edge);
                    changed = true;
                }
            }
        }
        if !changed {
            return found;
        }
    }
}

/// Match the workspace's Rust module paths, including the two #[path] fixtures.
fn xtask_scope(path: &Path) -> (String, String) {
    let path = path.with_extension("");
    let (binary, module) = match path.to_str().unwrap() {
        "src/main" | "src/lib" => ("xtask", ""),
        name if name.starts_with("src/bin/") => (&name[8..], ""),
        name if name.starts_with("src/") => ("xtask", &name[4..]),
        name => name[6..].split_once('/').unwrap_or((&name[6..], "")),
    };
    let module = module.strip_suffix("/mod").unwrap_or(module);
    let prefix = if matches!(module, "" | "main") {
        String::new()
    } else {
        format!("{}::", module.replace('/', "::"))
    };
    (binary.to_owned(), prefix)
}

/// A source lint, not a second nextest interpreter. Require the test, its module or
/// its integration binary to be named in that package's grouped selectors.
#[test]
fn direct_real_edges_have_a_nightly_mark() {
    let config = config(".config/nextest.toml");
    let root = repo();
    let mut crates = vec![root.join("xtask"), root.join(".hylla/launcher")];
    crates.extend(
        std::fs::read_dir(root.join("crates"))
            .unwrap()
            .map(|entry| entry.unwrap().path()),
    );
    let mut marks = std::collections::BTreeSet::new();
    for entry in default_overrides(&config) {
        let filter = entry["filter"].as_str().unwrap();
        if entry.get("test-group").is_some() && filter.starts_with("package(=xtask)") {
            for term in terms(&parse(&tokens(filter)).unwrap(), false) {
                let exact = |key| {
                    term.iter()
                        .find(|lit| !lit.negated && lit.name == key)
                        .unwrap()
                        .arg
                        .trim_start_matches('=')
                        .to_owned()
                };
                marks.insert((exact("binary"), exact("test")));
            }
        }
    }
    let mut missing = Vec::new();
    for dir in crates {
        let package = match dir.file_name().unwrap().to_str().unwrap() {
            "hylla-foundation" => continue, // whole package, under the known-red ratchet
            "launcher" => "hylla-agent-launch",
            name => name,
        };
        let prefix = format!("package(={package})");
        let filters = default_overrides(&config)
            .into_iter()
            .filter(|entry| entry.get("test-group").is_some())
            .filter_map(|entry| entry["filter"].as_str())
            .filter(|filter| filter.starts_with(&prefix))
            .collect::<Vec<_>>()
            .join("\n");
        let modules = filters
            .lines()
            .filter(|line| line.contains("test(/") || line.contains("binary("))
            .collect::<Vec<_>>()
            .join("\n");
        let names: std::collections::BTreeSet<_> = modules
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect();
        let mut files = Vec::new();
        for tree in [dir.join("src"), dir.join("tests")] {
            if tree.is_dir() {
                sources(&tree, &mut files);
            }
        }
        for path in files {
            let module = path.file_stem().unwrap().to_str().unwrap();
            // A legacy package or binary mark cannot excuse a launch under real_wait.
            let source = std::fs::read_to_string(&path).unwrap();
            let edges = direct_edges(&source);
            if let Some((name, _)) = edges
                .iter()
                .find(|(name, edge)| *edge == Edge::Launch && in_real_wait(name))
            {
                missing.push(format!("{}: launch in {name}", path.display()));
                continue;
            }
            if package == "xtask" {
                let relative = path.strip_prefix(&dir).unwrap();
                if matches!(
                    relative.to_str().unwrap(),
                    "tests/heavy_queue_fixture.rs"
                        | "tests/heavy_serve_fixture.rs"
                        | "tests/heavy_queue_restart.rs"
                ) {
                    continue;
                }
                let (binary, prefix) = xtask_scope(relative);
                for (name, _) in edges {
                    let full = format!("{prefix}{name}");
                    if LANDING_MODULES.iter().any(|module| {
                        full.strip_prefix(module)
                            .is_some_and(|rest| rest.starts_with("::"))
                    }) {
                        continue;
                    }
                    if !marks.contains(&(binary.clone(), full.clone())) {
                        missing.push(format!("{}: {full}", path.display()));
                    }
                }
                continue;
            }
            // Unit tests in lib.rs can live directly in `tests`; tests.rs can be
            // the out-of-line tests module of a nested production module.
            let unit = match module {
                "lib" => Some("tests".to_owned()),
                "tests" => path
                    .strip_prefix(dir.join("src"))
                    .ok()
                    .map(|p| p.with_extension("").to_string_lossy().replace('/', "::")),
                _ => None,
            };
            if unit.is_some_and(|name| filters.contains(&format!("test(/^{name}::[^:]+$/)"))) {
                continue;
            }
            let program = path
                .strip_prefix(dir.join("tests"))
                .ok()
                .and_then(|p| p.iter().next())
                .and_then(|s| s.to_str());
            if program == Some("it") && filters.contains("binary(=it)\n") {
                continue;
            }
            if module
                .strip_prefix("workflow_")
                .is_some_and(|suffix| names.contains(suffix) && filters.contains("workflow_("))
                || names.contains(module) && !matches!(module, "main" | "lib" | "tests" | "mod")
                || module
                    .strip_suffix("_tests")
                    .is_some_and(|stem| names.contains(stem) && filters.contains(")_tests::"))
                || ["serve_", "ingest_", "devserver_"]
                    .iter()
                    .any(|p| module.starts_with(p) && filters.contains(&format!("{p}[a-z_]+")))
                || path.starts_with(dir.join("src/fixture_server"))
                    && filters.contains("^fixture_server::")
            {
                continue;
            }
            for name in unmarked_edges(edges) {
                let name = name.rsplit("::").next().unwrap();
                if !filters.contains(&format!("::{name})"))
                    && !filters.contains(&format!("test(={name})"))
                {
                    missing.push(format!("{}: {name}", path.display()));
                }
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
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

#[path = "../src/module_lines.rs"]
mod module_lines;

use module_lines::{attributes, declares, module_item, plain, unraw};

/// The one program a crate's test files are modules of.
const ONE_PROGRAM: &str = "it";

/// What one filter selects by name: the programs it names, the test files it names (as programs,
/// or as modules of [`ONE_PROGRAM`]; [`ONE_PROGRAM`] itself when it selects all of it), which of
/// those are modules, what it selects whole, its exact tests, and what it writes that this cannot
/// read.
#[derive(Debug, Default, PartialEq)]
struct Selection {
    binaries: Vec<String>,
    suites: Vec<String>,
    modules: Vec<String>,
    wholes: Vec<Whole>,
    tests: Vec<Exact>,
    loose: Vec<Loose>,
    problems: Vec<String>,
}

/// One exact test a filter names: the test file it sits in when the filter names one, whether
/// that file is a module of [`ONE_PROGRAM`], its name inside that file, and whether a `not`
/// stands before it, so that it leaves the test out rather than selecting it.
#[derive(Debug, PartialEq)]
struct Exact {
    file: Option<String>,
    module: bool,
    name: String,
    left_out: bool,
}

/// What one `|` term of a filter selects whole, as no `test(…)` without a `not` narrows it: the
/// packages the term names exactly, and the tests it leaves out by their exact names.
#[derive(Debug, PartialEq)]
struct Whole {
    target: Target,
    packages: Vec<String>,
    left_out: Vec<String>,
}

/// One `test(…)` without a `not` that names no exact test, outside [`ONE_PROGRAM`]: its argument,
/// the programs its term names (none when it names none it reads), and its term's exact packages.
/// It takes every test its argument matches in those programs and packages.
#[derive(Debug, PartialEq)]
struct Loose {
    arg: String,
    programs: Vec<String>,
    packages: Vec<String>,
}

/// What a whole term takes: one test file (a program, or a module of [`ONE_PROGRAM`] by
/// `test(/^m::/)`), all of [`ONE_PROGRAM`], or every program of its packages, which it names by
/// none (`kind(…)` or `package(…)` alone).
#[derive(Debug, PartialEq)]
enum Target {
    File(String),
    One,
    Unnamed,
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
/// parenthesis, or an operator.
#[derive(Debug, PartialEq)]
enum Token<'a> {
    Call(&'a str, &'a str),
    Open,
    Close,
    Or,
    And,
    Minus,
    Not,
}

/// The filterset functions nextest knows. Any other word before a `(` is no call.
const PREDICATES: [&str; 12] = [
    "all",
    "binary",
    "binary_id",
    "default",
    "deps",
    "group",
    "kind",
    "none",
    "package",
    "platform",
    "rdeps",
    "test",
];

/// `filter`'s calls, parentheses and operators in order: `|`, `+` and `or`; `&` and `and`; `-`;
/// `not` and `!`. A regex argument runs to its closing `/)`, so a group inside it splits nothing.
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
            } else {
                match word {
                    "or" => out.push(Token::Or),
                    "and" => out.push(Token::And),
                    "not" => out.push(Token::Not),
                    _ => {}
                }
            }
            continue;
        }
        match c {
            b'(' => out.push(Token::Open),
            b')' => out.push(Token::Close),
            b'|' | b'+' => out.push(Token::Or),
            b'&' => out.push(Token::And),
            b'-' => out.push(Token::Minus),
            b'!' => out.push(Token::Not),
            _ => {}
        }
        i += 1;
    }
    out
}

/// A filter as nextest reads it. A call keeps its place among the tokens, so a call that one
/// term shares with another is read once.
#[derive(Debug)]
enum Expr<'a> {
    Call(usize, &'a str, &'a str),
    Not(Box<Expr<'a>>),
    And(Box<Expr<'a>>, Box<Expr<'a>>),
    Or(Box<Expr<'a>>, Box<Expr<'a>>),
}

/// Reads tokens by nextest's operator order, tightest first: parentheses, `not`, then `&` and
/// `-`, then `|`; each from left to right.
struct Parser<'t, 'a> {
    tokens: &'t [Token<'a>],
    at: usize,
}

impl<'a> Parser<'_, 'a> {
    fn eat(&mut self, want: &Token<'_>) -> bool {
        let found = self.tokens.get(self.at) == Some(want);
        if found {
            self.at += 1;
        }
        found
    }

    fn or(&mut self) -> Option<Expr<'a>> {
        let mut left = self.and()?;
        while self.eat(&Token::Or) {
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Some(left)
    }

    fn and(&mut self) -> Option<Expr<'a>> {
        let mut left = self.not()?;
        loop {
            if self.eat(&Token::And) {
                left = Expr::And(Box::new(left), Box::new(self.not()?));
            } else if self.eat(&Token::Minus) {
                let right = Expr::Not(Box::new(self.not()?));
                left = Expr::And(Box::new(left), Box::new(right));
            } else {
                return Some(left);
            }
        }
    }

    fn not(&mut self) -> Option<Expr<'a>> {
        if self.eat(&Token::Not) {
            return Some(Expr::Not(Box::new(self.not()?)));
        }
        match self.tokens.get(self.at)? {
            Token::Open => {
                self.at += 1;
                let inner = self.or()?;
                self.eat(&Token::Close).then_some(inner)
            }
            Token::Call(name, arg) => {
                self.at += 1;
                Some(Expr::Call(self.at - 1, name, arg))
            }
            _ => None,
        }
    }
}

/// `tokens` as one filter, or `None` when its parentheses or operators do not close.
fn parse<'a>(tokens: &[Token<'a>]) -> Option<Expr<'a>> {
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.or()?;
    (parser.at == tokens.len()).then_some(expr)
}

/// One call of a term: its place among the tokens, its function and argument, and whether a
/// `not` stands before it.
#[derive(Clone, Copy, Debug)]
struct Literal<'a> {
    at: usize,
    name: &'a str,
    arg: &'a str,
    negated: bool,
}

/// `expr` as the `|` terms nextest unions, each the calls it intersects, with every `not` pushed
/// down to a call; in written order.
fn terms<'a>(expr: &Expr<'a>, negated: bool) -> Vec<Vec<Literal<'a>>> {
    match expr {
        Expr::Call(at, name, arg) => vec![vec![Literal {
            at: *at,
            name,
            arg,
            negated,
        }]],
        Expr::Not(inner) => terms(inner, !negated),
        Expr::And(a, b) | Expr::Or(a, b) => {
            let (a, b) = (terms(a, negated), terms(b, negated));
            if matches!(expr, Expr::And(..)) == negated {
                return a.into_iter().chain(b).collect();
            }
            a.iter()
                .flat_map(|x| b.iter().map(move |y| x.iter().chain(y).copied().collect()))
                .collect()
        }
    }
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

/// The names a `binary(…)` or `package(…)` argument stands for: `=x`, or `x` and `#x` (nextest's
/// default glob, with no wildcard), or a `/^…$/` regex [`regex_programs`] reads. `None` for a
/// wildcard, a `~` contains or any other regex.
fn exact_names(arg: &str) -> Option<Vec<String>> {
    if let Some(name) = arg.strip_prefix('=') {
        return Some(vec![name.to_owned()]);
    }
    if arg.starts_with('/') {
        return regex_programs(arg);
    }
    let name = arg.strip_prefix('#').unwrap_or(arg);
    (!name.is_empty() && !name.contains(['*', '?', '[', '{', '~'])).then(|| vec![name.to_owned()])
}

/// The program the tests of one term belong to: [`ONE_PROGRAM`], the programs its `binary(…)`
/// names (none when it names them in a way this cannot read), or no program, when only
/// `kind(…)`, `package(…)` or nothing chooses them.
#[derive(Debug)]
enum Scope {
    One,
    Programs(Vec<String>),
    Unnamed,
}

/// Reads `filter` as nextest does, operator order and all, one `|` term at a time ([`terms`]). A
/// term's tests belong to the program its first `binary(…)` names; a test of [`ONE_PROGRAM`] is
/// always `module::name`, so a `test(=…)` there without a module, or a regex there that names no
/// module, is a problem. A term whose every `test(…)` stands after a `not` selects its program
/// whole: `binary(=x) & not test(=a)` takes every test of `x` but `a`. A `binary(…)` this cannot read,
/// a `binary_id(…)`, and a filter whose parentheses do not close, are problems too.
fn selection(filter: &str) -> Selection {
    let mut s = Selection::default();
    let tokens = tokens(filter);
    let Some(expr) = parse(&tokens) else {
        s.problems.push(format!(
            "`{filter}` is no filter this reads: its parentheses or operators do not close"
        ));
        return s;
    };
    let mut read = Vec::new();
    for term in terms(&expr, false) {
        read_term(&mut s, &term, &mut read);
    }
    s
}

/// Whether the call at `at` is read for the first time; a call several terms share is named once.
fn first(read: &mut Vec<usize>, at: usize) -> bool {
    let new = !read.contains(&at);
    if new {
        read.push(at);
    }
    new
}

/// Adds what one term of a filter selects to `s` ([`selection`]).
fn read_term(s: &mut Selection, term: &[Literal<'_>], read: &mut Vec<usize>) {
    let mut scope = None;
    let mut packages = Vec::new();
    for lit in term.iter().filter(|l| !l.negated && l.name != "test") {
        let new = first(read, lit.at);
        match lit.name {
            "package" => packages.extend(exact_names(lit.arg).unwrap_or_default()),
            "binary" => {
                let programs = exact_names(lit.arg).unwrap_or_else(|| {
                    if new {
                        s.problems.push(format!(
                            "`binary({})` names no program this reads: write `binary(=name)` \
                             or `binary(/^prefix(a|b)$/)`",
                            lit.arg
                        ));
                    }
                    Vec::new()
                });
                if new {
                    for binary in &programs {
                        if binary != ONE_PROGRAM {
                            suite(s, binary);
                        }
                        s.binaries.push(binary.clone());
                    }
                }
                if !matches!(scope, Some(Scope::One | Scope::Programs(_))) {
                    scope = Some(if programs == [ONE_PROGRAM] {
                        Scope::One
                    } else {
                        Scope::Programs(programs)
                    });
                }
            }
            "binary_id" => {
                if new {
                    s.problems.push(format!(
                        "`binary_id({})` is not read here: write `package(=…) & binary(=…)`",
                        lit.arg
                    ));
                }
                if scope.is_none() {
                    scope = Some(Scope::Programs(Vec::new()));
                }
            }
            _ => {}
        }
    }
    let scope = scope.unwrap_or(Scope::Unnamed);
    let program = match &scope {
        Scope::Programs(programs) if programs.len() == 1 => Some(programs[0].clone()),
        _ => None,
    };
    let mut narrowed = false;
    let mut whole_modules = Vec::new();
    for lit in term.iter().filter(|l| l.name == "test") {
        narrowed |= !lit.negated;
        let new = first(read, lit.at);
        let exact = |s: &mut Selection, file: Option<String>, module: bool, name: &str| {
            let test = Exact {
                file,
                module,
                name: name.to_owned(),
                left_out: lit.negated,
            };
            if !s.tests.contains(&test) {
                s.tests.push(test);
            }
        };
        match (&scope, lit.arg.strip_prefix('=')) {
            (Scope::One, Some(name)) => match name.split_once("::") {
                Some((m, rest)) if plain(m) => {
                    module(s, unraw(m));
                    exact(s, Some(unraw(m).to_owned()), true, rest);
                }
                _ if new => s.problems.push(format!(
                    "`test(={name})` under `binary(={ONE_PROGRAM})` names no module; \
                     every test of `{ONE_PROGRAM}` is `module::name`"
                )),
                _ => {}
            },
            (Scope::One, None) => match regex_modules(lit.arg) {
                Some(modules) => {
                    // `^m::` holds all of `m`; `^m::inner::` only a part.
                    let whole = !lit.negated
                        && lit
                            .arg
                            .strip_suffix("::/")
                            .is_some_and(|body| !body.contains("::"));
                    for m in modules {
                        module(s, &m);
                        if whole {
                            whole_modules.push(m);
                        }
                    }
                }
                None if new => s.problems.push(format!(
                    "`test({})` under `binary(={ONE_PROGRAM})` names no module this reads: \
                     write `test(/^module::/)`, `test(/^prefix(a|b)::/)` or `test(=module::name)`",
                    lit.arg
                )),
                None => {}
            },
            (_, Some(name)) => exact(s, program.clone(), false, name),
            (_, None) if !lit.negated => {
                let loose = Loose {
                    arg: lit.arg.to_owned(),
                    programs: match &scope {
                        Scope::Programs(programs) => programs.clone(),
                        _ => Vec::new(),
                    },
                    packages: packages.clone(),
                };
                if !s.loose.contains(&loose) {
                    s.loose.push(loose);
                }
            }
            (_, None) => {}
        }
    }
    let left_out = |file: &str, module: bool| -> Vec<String> {
        term.iter()
            .filter(|l| l.negated && l.name == "test")
            .filter_map(|l| l.arg.strip_prefix('='))
            .filter_map(|name| {
                if module {
                    let (m, rest) = name.split_once("::")?;
                    (unraw(m) == file).then(|| rest.to_owned())
                } else {
                    Some(name.to_owned())
                }
            })
            .collect()
    };
    let whole = |s: &mut Selection, target: Target, left_out: Vec<String>| {
        let whole = Whole {
            target,
            packages: packages.clone(),
            left_out,
        };
        if !s.wholes.contains(&whole) {
            s.wholes.push(whole);
        }
    };
    for m in whole_modules {
        let out = left_out(&m, true);
        whole(s, Target::File(m), out);
    }
    if narrowed {
        return;
    }
    match scope {
        Scope::One => {
            suite(s, ONE_PROGRAM);
            whole(s, Target::One, Vec::new());
        }
        Scope::Programs(programs) => {
            for program in programs {
                let out = left_out(&program, false);
                whole(s, Target::File(program), out);
            }
        }
        Scope::Unnamed => whole(s, Target::Unnamed, Vec::new()),
    }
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

/// Where a module is declared: inline in its parent's file, or in a file of its own, at the path
/// its `#[path = "…"]` names when it has one.
enum Declared {
    Inline,
    File(Option<String>),
}

/// How `text`, a Rust file, declares its child module `name`: attributes on the lines before
/// the `mod` line count as its own. `None` when it does not declare it.
fn declaration(text: &str, name: &str) -> Option<Declared> {
    let mut pending: Vec<&str> = Vec::new();
    for line in text.lines() {
        let Some((attrs, rest)) = attributes(line) else {
            pending.clear();
            continue;
        };
        if rest.is_empty() {
            pending.extend(attrs);
            continue;
        }
        if let Some((attrs, found, inline)) = module_item(line)
            && unraw(found) == unraw(name)
        {
            if inline {
                return Some(Declared::Inline);
            }
            pending.extend(attrs);
            let path = pending.iter().find_map(|a| {
                let value = a
                    .trim()
                    .strip_prefix("path")?
                    .trim_start()
                    .strip_prefix('=')?;
                Some(
                    value
                        .trim()
                        .strip_prefix('"')?
                        .strip_suffix('"')?
                        .to_owned(),
                )
            });
            return Some(Declared::File(path));
        }
        pending.clear();
    }
    None
}

/// The text of the module that holds the test `name` (`b::c::t` is `t` in module `c` of
/// module `b`) inside the module `top` of [`ONE_PROGRAM`] at `one`, found as rustc finds each
/// file: `mod b;` in `a.rs` is `a/b.rs` or `a/b/mod.rs`; in a `mod.rs`, `main.rs` or a file a
/// `#[path]` loaded it is beside that file; a `#[path = "…"]` is from the declaring file's folder.
/// An inline `mod b { … }` keeps the file it is in. The error names the first module not
/// declared or not there.
fn nested_module_text(one: &Path, top: &str, name: &str) -> Result<String, String> {
    let (mut file, mut children) = if one.join(format!("{top}.rs")).is_file() {
        (one.join(format!("{top}.rs")), one.join(top))
    } else {
        (one.join(top).join("mod.rs"), one.join(top))
    };
    let mut text =
        std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut label = top.to_owned();
    let mut parts: Vec<&str> = name.split("::").collect();
    parts.pop();
    for part in parts {
        let plain_part = unraw(part);
        label = format!("{label}::{plain_part}");
        let next = match declaration(&text, part) {
            None => {
                return Err(format!(
                    "module `{label}` is not declared in {}: no `mod {plain_part};`",
                    file.display()
                ));
            }
            Some(Declared::Inline) => {
                children = children.join(plain_part);
                continue;
            }
            Some(Declared::File(Some(path))) => {
                let at = file.parent().unwrap().join(&path);
                children = at.parent().unwrap().to_path_buf();
                at
            }
            Some(Declared::File(None)) => {
                let flat = children.join(format!("{plain_part}.rs"));
                children = children.join(plain_part);
                if flat.is_file() {
                    flat
                } else {
                    children.join("mod.rs")
                }
            }
        };
        text = std::fs::read_to_string(&next).map_err(|e| {
            format!(
                "no file for module `{label}` declared in {}: {}: {e}",
                file.display(),
                next.display()
            )
        })?;
        file = next;
    }
    Ok(text)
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
        // A test in a module nested inside a module of the one program: `m::inner::t`.
        let nested = test.name.rsplit_once("::").map(|(path, _)| path);
        let found = match (module, nested) {
            (Some(module), Some(_)) => match nested_module_text(&one, module, &test.name) {
                Ok(text) => text.contains(&declared),
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            },
            (Some(module), None) => {
                let mut files = Vec::new();
                if one.join(module).is_dir() {
                    sources(&one.join(module), &mut files);
                }
                files.push(one.join(format!("{module}.rs")));
                files.retain(|f| f.is_file());
                read(&files).iter().any(|t| t.contains(&declared))
            }
            (None, _) => text.iter().any(|t| t.contains(&declared)),
        };
        if !found {
            let place = module.map_or_else(
                || dir.display().to_string(),
                |m| {
                    let path = nested.map_or_else(|| m.clone(), |n| format!("{m}::{n}"));
                    format!("test module `{path}` of {}", one.display())
                },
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

/// How a `test(…)` argument that names no exact test matches a test's name.
#[derive(Debug)]
enum Matcher {
    /// nextest's default for `test(…)`, and `~`: the name holds the text.
    Contains(String),
    /// `/^text/`: the name starts with the text.
    Prefix(String),
    /// `/^x$/` or `/^prefix(a|b)$/`: the name is one of these.
    Names(Vec<String>),
}

impl Matcher {
    /// `arg` as a matcher, or `None` when it is a glob or a regex that is more than a literal of
    /// letters, digits, `_` and `:` after an optional `^`, other than the forms [`regex_programs`]
    /// reads. Every other regex sign (`$`, `|`, `(`, `.`, `\`, `[`, `*`, `+`, `?`, `{`) is
    /// refused, so no anchor, alternation or flag can widen what a judged regex matches.
    fn read(arg: &str) -> Option<Self> {
        if let Some(body) = arg.strip_prefix('/') {
            if let Some(names) = regex_programs(arg) {
                return Some(Self::Names(names));
            }
            let body = body.strip_suffix('/')?;
            let (anchored, text) = body
                .strip_prefix('^')
                .map_or((false, body), |rest| (true, rest));
            let literal = !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':');
            return literal.then(|| {
                if anchored {
                    Self::Prefix(text.to_owned())
                } else {
                    Self::Contains(text.to_owned())
                }
            });
        }
        if arg.starts_with('#') {
            return None;
        }
        let text = arg.strip_prefix('~').unwrap_or(arg);
        (!text.is_empty()).then(|| Self::Contains(text.to_owned()))
    }

    fn takes(&self, name: &str) -> bool {
        match self {
            Self::Contains(text) => name.contains(text.as_str()),
            Self::Prefix(text) => name.starts_with(text.as_str()),
            Self::Names(names) => names.iter().any(|n| n == name),
        }
    }
}

/// What in the `timing` filters `timing` takes one of the tests `wanted`, each with its test file
/// when it has one and its name inside that file, of a package in `packages`; `kind` names them
/// in the problems. A filter takes a test by its name (by name only, so a filter that names no
/// program or names it loosely is read too; a module's test also by its whole name
/// `module::name`), by its whole test file unless it leaves the test out by name after a `not`,
/// or by a whole `it` or every program of a package that may hold it. A loose `test(…)` of a
/// package that may hold one takes each test whose name, or whole name `file::name`, it matches
/// in the programs and packages its term names, a test's package by `homes` (each test's name and
/// its package) when it is there; one this cannot judge ([`Matcher::read`]) is a problem.
fn timing_takes(
    timing: &[String],
    wanted: &[(Option<&str>, &str)],
    packages: &[&str],
    homes: &[(String, String)],
    kind: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for filter in timing {
        let s = selection(filter);
        for test in s.tests.iter().filter(|t| !t.left_out) {
            let whole = test
                .file
                .as_ref()
                .filter(|_| test.module)
                .map(|m| format!("{m}::{}", test.name));
            if wanted
                .iter()
                .any(|(_, t)| *t == test.name || whole.as_deref() == Some(*t))
            {
                problems.push(format!("{} is in timing: {filter}", test.name));
            }
        }
        for loose in &s.loose {
            if !loose.packages.is_empty()
                && !loose
                    .packages
                    .iter()
                    .any(|p| packages.contains(&p.as_str()))
            {
                continue;
            }
            let Some(matcher) = Matcher::read(&loose.arg) else {
                problems.push(format!(
                    "`test({})` cannot be judged against the {kind} tests: write it as a literal, \
                     `test(text)`, `test(/text/)` or `test(/^text/)`, or `test(=name)`: {filter}",
                    loose.arg
                ));
                continue;
            };
            for (file, t) in wanted {
                let in_package = loose.packages.is_empty()
                    || homes
                        .iter()
                        .find(|(name, _)| name == t)
                        .is_none_or(|(_, home)| loose.packages.contains(home));
                let in_programs = loose.programs.is_empty()
                    || file
                        .is_none_or(|f| loose.programs.iter().any(|p| p == f || p == ONE_PROGRAM));
                let whole = file.map(|f| format!("{f}::{t}"));
                if in_package
                    && in_programs
                    && (matcher.takes(t) || whole.as_deref().is_some_and(|w| matcher.takes(w)))
                {
                    problems.push(format!(
                        "{t} is in timing by `test({})`: {filter}",
                        loose.arg
                    ));
                }
            }
        }
        for whole in &s.wholes {
            let what = match &whole.target {
                Target::File(file) => {
                    if wanted.iter().any(|(f, t)| {
                        *f == Some(file.as_str()) && !whole.left_out.iter().any(|l| l == t)
                    }) {
                        problems.push(format!(
                            "{file} holds a {kind} test and is in timing: {filter}"
                        ));
                    }
                    continue;
                }
                Target::One => format!("the whole `{ONE_PROGRAM}`"),
                Target::Unnamed => "every program".to_owned(),
            };
            if whole.packages.is_empty()
                || whole
                    .packages
                    .iter()
                    .any(|p| packages.contains(&p.as_str()))
            {
                problems.push(format!(
                    "{what} of {:?}, a package with {kind} tests, is in timing: {filter}",
                    whole.packages
                ));
            }
        }
    }
    problems
}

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
    let homes: Vec<(String, String)> = deadline
        .iter()
        .filter_map(|f| match exact(f, "package(=")[..] {
            [package] => Some((package, f)),
            _ => None,
        })
        .flat_map(|(package, f)| {
            placed_tests(f)
                .into_iter()
                .map(move |(_, name)| (name, package.to_owned()))
        })
        .collect();
    let timing = members(config, "timing");
    for filter in &timing {
        let s = selection(filter);
        problems.extend(s.problems.iter().map(|p| format!("{p}: {filter}")));
        if s.suites.iter().any(|s| s == DEADLINE_BINARY) {
            problems.push(format!("{DEADLINE_BINARY} is in timing: {filter}"));
        }
    }
    problems.extend(timing_takes(
        &timing,
        &DEADLINE_TESTS,
        &deadline_packages,
        &homes,
        "deadline",
    ));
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

/// The cheap ratchets on what a board write stores, each with its test file and its name inside
/// it. A widened index or a new stored row fails one of them, so they run in every round that
/// reaches their crate; the read budgets beside them in the same file stay in `timing`.
const ROUND_RATCHETS: [(Option<&str>, &str); 3] = [
    (
        Some("board_size_budget"),
        "each_board_write_stays_within_its_byte_and_row_budget",
    ),
    (
        Some("board_size_budget"),
        "each_compact_write_costs_its_index_no_more_than_legacy",
    ),
    (
        Some("board_size_budget"),
        "the_compact_index_holds_less_per_row_than_the_legacy_index",
    ),
];

/// The package that holds [`ROUND_RATCHETS`].
const ROUND_RATCHET_PACKAGE: &str = "hylla-work";

/// What in `config`'s `timing` group takes a ratchet of [`ROUND_RATCHETS`] out of every round.
fn round_ratchet_problems(config: &toml::Value) -> Vec<String> {
    timing_takes(
        &members(config, "timing"),
        &ROUND_RATCHETS,
        &[ROUND_RATCHET_PACKAGE],
        &ROUND_RATCHETS.map(|(_, name)| (name.to_owned(), ROUND_RATCHET_PACKAGE.to_owned())),
        "round ratchet",
    )
}

/// No `timing` filter takes a board write ratchet, so a change that makes a write store more fails
/// its round. The controls: the whole program, as it was written before, and every other way a
/// filter could take one, are each named.
#[test]
fn the_board_write_ratchets_run_in_every_round() {
    let config = config(".config/nextest.toml");
    let problems = round_ratchet_problems(&config);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    for filter in [
        "package(=hylla-work) & binary(=board_size_budget)",
        "package(=hylla-work) & binary(=board_size_budget) \
         & not test(=each_hot_read_stays_within_its_row_budget_at_500_cards)",
        "package(=hylla-work) & test(=each_board_write_stays_within_its_byte_and_row_budget)",
        "package(=hylla-work) & binary(=it) & test(/^board_size_budget::/)",
        "package(=hylla-work) & binary(=it) \
         & test(=board_size_budget::each_board_write_stays_within_its_byte_and_row_budget)",
        "package(=hylla-work) & kind(test)",
        "binary(=it)",
        "package(=hylla-work) & test(/each_board_write/)",
    ] {
        let problems = round_ratchet_problems(&with_timing(config.clone(), filter));
        assert!(
            problems.iter().any(|p| p.contains("is in timing")),
            "{filter}: {problems:?}"
        );
    }
}

/// A `timing` filter that takes a deadline test with its whole program is named however it is
/// written: a test after `not` or `-` narrows nothing; a program named by nextest's default glob
/// or a group regex is that program; `kind(…)` or `package(…)` alone takes every program of its
/// packages; and each `|` term is read by nextest's operator order with its own packages. The
/// controls take no deadline test.
#[test]
fn a_whole_program_in_timing_is_named_however_it_is_written() {
    let config: toml::Value = toml::from_str(&workspace_config_text()).unwrap();
    let whole_it = "the whole `it` of [], a package with deadline tests";
    for (filter, why) in [
        // A negated test hides no file.
        (
            "package(=hylla-sessions) & binary(=hardening) & not test(=x)",
            "hardening holds a deadline test",
        ),
        (
            "package(=hylla-sessions) & binary(=hardening) - test(=x)",
            "hardening holds a deadline test",
        ),
        (
            "package(=hylla-sessions) & !test(=x) & binary(=hardening)",
            "hardening holds a deadline test",
        ),
        (
            "package(=hylla-sessions) & binary(=hardening) \
             & not test(=a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout)",
            "hardening holds a deadline test",
        ),
        (
            "package(=hylla-sessions) & binary(=it) & test(/^hardening::/) & not test(=hardening::x)",
            "hardening holds a deadline test",
        ),
        (
            "package(=hylla-sessions) & binary(=it) & not test(=m::x)",
            "the whole `it` of [\"hylla-sessions\"], a package with deadline tests",
        ),
        // A loose program name is that program; no program name is every program.
        (
            "package(=hylla-sessions) & binary(daemon)",
            "daemon holds a deadline test",
        ),
        (
            "binary(/^heavy_queue_(service)$/)",
            "heavy_queue_service holds a deadline test",
        ),
        (
            "kind(test)",
            "every program of [], a package with deadline tests",
        ),
        (
            "package(=hylla-sessions)",
            "every program of [\"hylla-sessions\"], a package with deadline tests",
        ),
        (
            "package(=hylla-runtime) & kind(lib)",
            "every program of [\"hylla-runtime\"], a package with deadline tests",
        ),
        // Each term with its own packages.
        ("package(=hylla-cli) & binary(=x) | binary(=it)", whole_it),
        ("binary(=it) | package(=hylla-cli) & binary(=x)", whole_it),
        // Operator order: the `|` ends the first term, so its `not` narrows nothing.
        (
            "binary(=hardening) & not test(=a) | test(=b)",
            "hardening holds a deadline test",
        ),
        // A loose `test(…)` takes every name it matches: a regex holds its text, `^` starts it.
        (
            "package(=hylla-work) & kind(lib) & test(/tests::/)",
            "tests::land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared is in timing",
        ),
        (
            "package(=hylla-runtime) & kind(lib) & test(/^agent_start::tests::a_stop/)",
            "a_stop_through_the_handle_ends_the_agent_and_leaves_no_process is in timing",
        ),
        // nextest's default `test(text)` and `~text` hold the text too.
        (
            "package(=hylla-work) & kind(lib) & test(land_forward)",
            "land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared is in timing",
        ),
        (
            "package(=xtask) & test(~writes_nothing_before)",
            "a_child_that_writes_nothing_before_the_deadline_fails_as_no_output_before_deadline is in timing",
        ),
        // A whole regex name, read as `binary(…)` reads one.
        (
            "package(=hylla-sessions) & binary(=daemon) \
             & test(/^a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang$/)",
            "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang is in timing",
        ),
        // A test of a module of `it` matched by its whole name, with no program named.
        (
            "package(=hylla-sessions) & test(/^hardening::a_first/)",
            "a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout is in timing",
        ),
        // A regex with more than a literal, or a glob, cannot be judged, whatever it matches.
        (
            "package(=hylla-work) & kind(lib) & test(/^(cost|tests)::/)",
            "cannot be judged",
        ),
        ("kind(lib) & test(/cost_tests::.*/)", "cannot be judged"),
        ("kind(lib) & test(/cost_tests::$/)", "cannot be judged"),
        ("package(=hylla-work) & test(#*cost*)", "cannot be judged"),
    ] {
        let problems = deadline_split_problems(&with_timing(config.clone(), filter));
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{filter}: {problems:?}"
        );
    }
    for filter in [
        "package(=hylla-sessions) & binary(=hardening) & test(=x) & not test(=y)",
        "package(=hylla-sessions) & binary(=hardening) \
         & not test(=a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout) \
         & not test(=a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout)",
        "package(=hylla-cli) & (binary(=x) | binary(=it))",
        "package(=hylla-cli) & kind(test)",
        "binary(=hardening) & (test(=a) | test(=b))",
        // Two live loose forms: one in a package with no deadline test, one in a package with
        // one that it does not match.
        "package(=hylla-fe-api) & kind(lib) & (test(/cost_tests::/) | test(/phone_check_measure::/))",
        "package(=hylla-work) & kind(lib) & test(/write_cost_tests::/)",
        // A loose test matches only the deadline tests of its own package.
        "package(=hylla-work) & kind(lib) & test(/agent_start::tests::/)",
        // A regex no judge reads, in a package with no deadline test.
        "package(=hylla-mcp) & kind(lib) & test(/^(a|b)::/)",
        // A loose test in a program that holds no deadline test of a test file.
        "package(=hylla-sessions) & binary(=daemon) & test(/open_timeout/)",
        // A loose test after `not` takes nothing.
        "package(=hylla-sessions) & binary(=hardening) & test(=x) & not test(/open_timeout/)",
    ] {
        let problems = deadline_split_problems(&with_timing(config.clone(), filter));
        assert!(problems.is_empty(), "{filter}: {problems:?}");
    }
}

/// The test files each crate's move writes as modules of [`ONE_PROGRAM`]: the crate, then each
/// text of the workspace config in the program form and what it reads in the module form.
const MOVES: [(&str, &[(&str, &str)]); 3] = [
    (
        "hylla-cli",
        &[(
            "binary(=ingest_mcp_measure) | binary(=ingest_row_measure) | binary(=serve_start_measure)",
            "binary(=it) & (test(/^ingest_mcp_measure::/) | test(/^ingest_row_measure::/) \
             | test(/^serve_start_measure::/))",
        )],
    ),
    (
        "hylla-sessions",
        &[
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
        ],
    ),
    (
        "hylla-work",
        &[(
            "binary(=board_search_held_lock)",
            "binary(=it) & test(/^board_search_held_lock::/)",
        )],
    ),
];

/// `text` with every crate of [`MOVES`] in the module form. A crate whose override already
/// names `package(=<crate>) & binary(=it)` has moved and must hold none of its program-form texts;
/// any other must hold each exactly once. So a changed config fails here rather than proving
/// nothing, whichever crates have moved.
fn moved(text: &str) -> String {
    let mut text = text.to_owned();
    for (krate, rewrites) in MOVES {
        let done = text.contains(&format!("package(={krate}) & binary(=it)"));
        for (from, to) in rewrites {
            assert_eq!(
                text.matches(from).count(),
                usize::from(!done),
                "{from}: {krate} has moved: {done}"
            );
            text = text.replacen(from, to, 1);
        }
    }
    text
}

fn workspace_config_text() -> String {
    let path = repo().join(".config/nextest.toml");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The deadline overrides no crate move rewrites, and the groups.
const SPLIT_COMMON: &str = r#"
[test-groups]
timing = { max-threads = 1 }
deadline = { max-threads = 1 }

[[profile.default.overrides]]
filter = '''package(=xtask) & binary(=heavy_queue_service) & (
    test(=a_child_that_writes_nothing_before_the_deadline_fails_as_no_output_before_deadline)
    | test(=a_child_that_writes_and_then_hangs_fails_as_client_did_not_finish)
)'''
test-group = 'deadline'

[[profile.default.overrides]]
filter = 'package(=hylla-work) & kind(lib) & test(=tests::land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared)'
test-group = 'deadline'

[[profile.default.overrides]]
filter = '''package(=hylla-runtime) & kind(lib) & (
    test(=agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process)
    | test(=agent_start::tests::a_stop_through_the_handle_ends_the_agent_and_leaves_no_process)
)'''
test-group = 'deadline'
"#;

/// The overrides each crate's move rewrites: the crate, then the block in the program form and in
/// the module form its move writes.
const SPLIT_BLOCKS: [(&str, &str, &str); 3] = [
    (
        "hylla-cli",
        r#"
[[profile.default.overrides]]
filter = '''package(=hylla-cli) & (
    binary(=ingest_mcp_measure) | binary(=ingest_row_measure) | binary(=serve_start_measure)
)'''
test-group = 'timing'
"#,
        r#"
[[profile.default.overrides]]
filter = '''package(=hylla-cli) & binary(=it) & (
    test(/^ingest_mcp_measure::/) | test(/^ingest_row_measure::/) | test(/^serve_start_measure::/)
)'''
test-group = 'timing'
"#,
    ),
    (
        "hylla-sessions",
        r#"
[[profile.default.overrides]]
filter = '''package(=hylla-sessions) & (
    (binary(=hardening) & (
        test(=a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout)
        | test(=a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout)
    ))
    | (binary(=daemon) & test(=a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang))
)'''
test-group = 'deadline'
"#,
        r#"
[[profile.default.overrides]]
filter = '''package(=hylla-sessions) & binary(=it) & (
    test(=hardening::a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout)
    | test(=hardening::a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout)
    | test(=daemon::a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang)
)'''
test-group = 'deadline'
"#,
    ),
    (
        "hylla-work",
        r#"
[[profile.default.overrides]]
filter = 'package(=hylla-work) & binary(=board_search_held_lock)'
test-group = 'deadline'
"#,
        r#"
[[profile.default.overrides]]
filter = 'package(=hylla-work) & binary(=it) & test(/^board_search_held_lock::/)'
test-group = 'deadline'
"#,
    ),
];

/// [`SPLIT_COMMON`] with each crate's block in the module form when `moved` names the crate.
fn split_text(moved: &[&str]) -> String {
    let mut text = SPLIT_COMMON.to_owned();
    for (krate, program, module) in SPLIT_BLOCKS {
        let block = if moved.contains(&krate) {
            module
        } else {
            program
        };
        text.push_str(block);
    }
    text
}

/// `text`, in the module form, holds the split, and a deadline test or target moved into `timing` in
/// that form still fails it. Each mutation must find its text, so none proves nothing.
fn the_split_and_its_controls_hold(text: &str) {
    let config: toml::Value = toml::from_str(text).unwrap();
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
        assert_eq!(text.matches(from).count(), 1, "{from}");
        let config: toml::Value = toml::from_str(&text.replacen(from, to, 1)).unwrap();
        let problems = deadline_split_problems(&config);
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{to}: {problems:?}"
        );
    }
}

/// The workspace config holds the split once every crate's test files are modules of
/// [`ONE_PROGRAM`], and the controls fail the split in the fully moved form.
#[test]
fn the_deadline_split_reads_the_same_after_the_move() {
    let config: toml::Value = toml::from_str(&moved(&workspace_config_text())).unwrap();
    let problems = deadline_split_problems(&config);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    the_split_and_its_controls_hold(&split_text(&["hylla-cli", "hylla-sessions", "hylla-work"]));
}

/// The crates move one at a time in any order, so the config passes through every mix of program
/// and module forms: each holds the split as it is and once `moved` has written the rest, and the
/// controls still fail it. A crate's block that is neither form fails `moved` loudly.
#[test]
fn every_mix_of_moved_crates_holds_the_split() {
    let crates = SPLIT_BLOCKS.map(|(krate, _, _)| krate);
    for mask in 0..1_u8 << crates.len() {
        let done: Vec<&str> = (0..crates.len())
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| crates[i])
            .collect();
        let text = split_text(&done);
        let config: toml::Value = toml::from_str(&text).unwrap();
        let problems = deadline_split_problems(&config);
        assert!(
            problems.is_empty(),
            "moved {done:?}: {}",
            problems.join("\n")
        );
        the_split_and_its_controls_hold(&moved(&text));
    }
    for (case, text) in [
        ("a block missing", SPLIT_COMMON.to_owned()),
        (
            "a moved block beside its program form",
            split_text(&["hylla-work"]) + SPLIT_BLOCKS[2].1,
        ),
    ] {
        let result = std::panic::catch_unwind(|| moved(&text));
        assert!(result.is_err(), "{case}: moved read it");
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
    let plain = workspace_config_text();
    for text in [moved(&plain), plain] {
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

/// A crate at a new temporary folder with `files`, each a path under it and its text.
fn test_crate(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// Collect test declarations independently of the host cfg. Follow the modules
/// from each target, so neither a helper nor a test in a sibling module counts.
fn declared_tests(
    file: &Path,
    children: &Path,
    prefix: &str,
    names: &mut std::collections::BTreeSet<String>,
) {
    let Ok(source) = std::fs::read_to_string(file) else {
        return;
    };
    let mut modules: Vec<(usize, &str)> = Vec::new();
    let mut pending = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some((attrs, text)) = attributes(line) else {
            // A multiline cfg_attr after #[test] still decorates that same item.
            if line.trim_start().starts_with("#[tokio::test(") {
                pending.push("tokio::test");
            }
            lines.find(|part| part.trim_end().ends_with(']'));
            continue;
        };
        pending.extend(attrs);
        if text.is_empty() {
            continue;
        }
        let attrs = std::mem::take(&mut pending);
        let indent = line.len() - line.trim_start().len();
        if text == "}" {
            while modules.last().is_some_and(|(level, _)| *level >= indent) {
                modules.pop();
            }
            continue;
        }
        let module = module_item(text);
        let test = attrs
            .iter()
            .any(|a| *a == "test" || *a == "tokio::test" || a.starts_with("tokio::test("));
        if module.is_none() && !test {
            continue;
        }
        let mut dir = children.to_owned();
        let mut scope = prefix.to_owned();
        for (_, part) in &modules {
            dir.push(unraw(part));
            scope.push_str(part);
            scope.push_str("::");
        }
        if let Some((_, part, inline)) = module {
            if inline {
                modules.push((indent, part));
                continue;
            }
            let path = attrs.iter().find_map(|attr| {
                let (key, value) = attr.split_once('=')?;
                (key.trim() == "path").then(|| value.trim().trim_matches('"'))
            });
            let (next, subdir) = if let Some(path) = path {
                let base = if modules.is_empty() {
                    file.parent().unwrap()
                } else {
                    &dir
                };
                let next = base.join(path);
                let subdir = next.parent().unwrap().to_owned();
                (next, subdir)
            } else {
                let subdir = dir.join(unraw(part));
                let flat = subdir.with_extension("rs");
                (
                    if flat.is_file() {
                        flat
                    } else {
                        subdir.join("mod.rs")
                    },
                    subdir,
                )
            };
            declared_tests(&next, &subdir, &format!("{scope}{part}::"), names);
        } else if let Some((_, rest)) = text.split_once("fn ")
            && let Some((name, _)) = rest.split_once('(')
        {
            names.insert(format!("{scope}{name}"));
        }
    }
}

fn missing_real_program_names(dir: &Path, filter: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let src = dir.join("src");
    let mut roots = vec![src.join("lib.rs"), src.join("main.rs")];
    for root in [src.join("bin"), dir.join("tests")] {
        if root.is_dir() {
            roots.extend(
                std::fs::read_dir(root)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        }
    }
    for path in roots {
        let binary = if path.parent() == Some(&src) {
            dir.file_name().unwrap()
        } else {
            path.file_stem().unwrap()
        };
        let file = if path.is_dir() {
            path.join("main.rs")
        } else {
            path.clone()
        };
        if file.extension().is_some_and(|e| e == "rs") && file.is_file() {
            let mut names = std::collections::BTreeSet::new();
            declared_tests(&file, file.parent().unwrap(), "", &mut names);
            targets.push((binary.to_string_lossy().into_owned(), names));
        }
    }
    let mut problems = std::collections::BTreeSet::new();
    for term in terms(&parse(&tokens(filter)).unwrap(), false) {
        let binary = term
            .iter()
            .find(|l| l.name == "binary" && !l.negated)
            .and_then(|l| l.arg.strip_prefix('='));
        for name in term
            .iter()
            .filter(|l| l.name == "test")
            .filter_map(|l| l.arg.strip_prefix('='))
        {
            if !targets.iter().any(|(b, tests)| {
                binary.is_none_or(|expected| expected == b) && tests.contains(name)
            }) {
                problems.insert(format!("{}: no test `{name}` in {binary:?}", dir.display()));
            }
        }
    }
    problems.into_iter().collect()
}

#[test]
fn real_program_exact_names_exist() {
    let config = config(".config/nextest.toml");
    let mut problems = Vec::new();
    let filters = members(&config, "real-program");
    let shared = format!(
        "test(/(^|::)(real_program|real_wait)::/) & not test(/^({})::/)",
        LANDING_MODULES.join("|")
    );
    assert!(
        filters.contains(&shared),
        "missing shared real_program / real_wait module rule"
    );
    for filter in filters.into_iter().filter(|f| *f != shared) {
        let package = exact(&filter, "package(=")[0];
        let dir = if package == "hylla-agent-launch" {
            repo().join(".hylla/launcher")
        } else {
            package_dir(package)
        };
        problems.extend(missing_real_program_names(&dir, &filter));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn real_program_marks_and_exceptions_must_name_tests_not_helpers() {
    let dir = test_crate(&[(
        "src/lib.rs",
        concat!(
            "mod pipeline {\n    #[test]\n    #[cfg_attr(\n        coverage, ignore\n    )]\n",
            "    fn present() {}\n    fn helper() {}\n}\n",
            "mod other {\n    #[test]\n    fn renamed() {}\n}\n",
        ),
    )]);
    let filter = "package(=example) & (test(=pipeline::present) | test(=pipeline::helper) | (test(/^pipeline::/) & not test(=pipeline::renamed)))";
    let problems = missing_real_program_names(dir.path(), filter);
    assert_eq!(problems.len(), 2, "{problems:?}");
    for name in ["pipeline::helper", "pipeline::renamed"] {
        assert!(
            problems.iter().any(|problem| problem.contains(name)),
            "{problems:?}"
        );
    }
}

/// The name check on a filter whose names are gone, in both layouts: the control on the two
/// checks above. A nested module the program form names is read in any file, as before.
#[test]
fn a_filter_naming_a_missing_binary_or_test_is_named() {
    let budget = "#[path = \"support/timed.rs\"]\nmod timed;\n#[test]\nfn a_budget() {}\n";
    let timed = "#[test]\nfn a_timed_budget() {}\n";
    let program = test_crate(&[
        ("tests/budget.rs", budget),
        ("tests/support/timed.rs", timed),
    ]);
    let module = test_crate(&[
        ("tests/it/main.rs", "mod budget;\n"),
        (
            "tests/it/budget.rs",
            &budget.replace("support/", "../support/"),
        ),
        ("tests/support/timed.rs", timed),
    ]);
    let (program, module) = (program.path(), module.path());
    let cases: [(&Path, &str, &[&str]); 10] = [
        (program, "binary(=budget)", &[]),
        (program, "binary(=budget) & test(=a_budget)", &[]),
        (
            program,
            "binary(=budget) & test(=timed::a_timed_budget)",
            &[],
        ),
        (
            program,
            "binary(=no_such_binary) & test(=module::no_such_test_anywhere)",
            &[
                "no test target `no_such_binary`",
                "fn no_such_test_anywhere(",
            ],
        ),
        (
            program,
            "binary(=it) & test(/^budget::/)",
            &["no test target `it`", "no test module `budget`"],
        ),
        (module, "binary(=it) & test(/^budget::/)", &[]),
        (module, "binary(=it) & test(=budget::a_budget)", &[]),
        (
            module,
            "binary(=it) & test(=budget::timed::a_timed_budget)",
            &[],
        ),
        (
            module,
            "binary(=no_such_binary) | binary(=it) & test(=budget::no_such_test_anywhere)",
            &[
                "no test target `no_such_binary`",
                "no `fn no_such_test_anywhere(` in test module `budget`",
            ],
        ),
        (module, "binary(=budget)", &["no test target `budget`"]),
    ];
    for (dir, filter, want) in cases {
        let problems = missing_names(dir, filter);
        assert_eq!(problems.len(), want.len(), "{filter}: {problems:?}");
        for (problem, want) in problems.iter().zip(want) {
            assert!(problem.contains(want), "{filter}: {problems:?}");
        }
    }
    // A real crate's own names, in the layout it has today; a layout this does not know fails.
    let work = repo().join("crates/hylla-work/tests");
    let filter = if work.join("it/board_size_budget.rs").is_file() {
        "binary(=it) & test(/^board_size_budget::/)"
    } else if work.join("board_size_budget.rs").is_file() {
        "binary(=board_size_budget)"
    } else {
        panic!(
            "board_size_budget is neither a program nor a module in {}",
            work.display()
        )
    };
    assert_eq!(
        missing_names(work.parent().unwrap(), filter),
        Vec::<String>::new(),
        "{filter}"
    );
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
            name: "a".to_owned(),
            left_out: false,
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
    std::fs::write(
        one.join("flat.rs"),
        "#[path = \"../support/flat_timing.rs\"]\nmod flat_timing;\nmod inner;\nmod gone;\n\
         mod tests {\n    #[test]\n    fn an_inline_test() {}\n}\n#[test]\nfn a_flat_test() {}\n",
    )
    .unwrap();
    std::fs::write(
        one.join("nested/mod.rs"),
        "mod deeper;\n#[test]\nfn a_nested_test() {}\n",
    )
    .unwrap();
    std::fs::create_dir_all(one.join("flat")).unwrap();
    std::fs::create_dir_all(crate_dir.path().join("tests/support")).unwrap();
    for (file, test) in [
        ("tests/support/flat_timing.rs", "a_timed_test"),
        ("tests/it/flat/inner.rs", "an_inner_test"),
        ("tests/it/nested/deeper.rs", "a_deeper_test"),
    ] {
        std::fs::write(
            crate_dir.path().join(file),
            format!("#[test]\nfn {test}() {{}}\n"),
        )
        .unwrap();
    }
    let dir = crate_dir.path();
    for good in [
        "package(=p) & binary(=it) & test(/^flat::/)",
        "package(=p) & binary(=it) & test(/^nested::/)",
        "package(=p) & binary(=it) & (test(=flat::a_flat_test) | test(=nested::a_nested_test))",
        // A nested module: by `#[path]`, beside a file that is no `mod.rs`, in a `mod.rs`, inline.
        "package(=p) & binary(=it) & test(=flat::flat_timing::a_timed_test)",
        "package(=p) & binary(=it) & test(=flat::inner::an_inner_test)",
        "package(=p) & binary(=it) & test(=nested::deeper::a_deeper_test)",
        "package(=p) & binary(=it) & test(=flat::tests::an_inline_test)",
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
        (
            "package(=p) & binary(=it) & test(=flat::undeclared::a_timed_test)",
            "module `flat::undeclared` is not declared",
        ),
        (
            "package(=p) & binary(=it) & test(=nested::flat_timing::a_timed_test)",
            "module `nested::flat_timing` is not declared",
        ),
        (
            "package(=p) & binary(=it) & test(=flat::gone::a_timed_test)",
            "no file for module `flat::gone`",
        ),
        (
            "package(=p) & binary(=it) & test(=flat::flat_timing::a_flat_test)",
            "no `fn a_flat_test(` in test module `flat::flat_timing`",
        ),
        (
            "package(=p) & binary(=it) & test(=flat::inner::a_timed_test)",
            "no `fn a_timed_test(` in test module `flat::inner`",
        ),
    ] {
        let problems = missing_names(dir, bad);
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{bad}: {problems:?}"
        );
    }
    // A crate with no one program refuses a filter that names it.
    let program = test_crate(&[("tests/flat.rs", "#[test]\nfn a_flat_test() {}\n")]);
    let problems = missing_names(program.path(), "binary(=it) & test(/^flat::/)");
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
