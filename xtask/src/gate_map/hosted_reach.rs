//! Holds the xtask files [`super::RULES`] narrows to xtask alone, or marks local tools, to the code
//! the hosted jobs run. A hosted workflow starts xtask only as `cargo xtask <command>`. Each such
//! command's module, and every module its code names through `crate::`, `xtask::` or a top-level
//! `super::`, is the gate's own code: none of its files may be narrowed or local. Test code is left
//! out, since it runs only in xtask's own suite, which a narrowed change still runs. The run service
//! is the one module the gate's code names by item: [`RUN_SERVICE_ITEMS`] lists what it takes.
//! Every other top-level module is a local tool ([`LOCAL_TOOL_MODULES`]) or test code, and the
//! hosted gate's Plan step names every file the gate's code is built from.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{
    Effect, MacRule, Packages, Pat, READS, RULES, RootDelta, Target, github_output,
    hosted_mac_paths, is_local_package, is_local_tool, job_selection, mac_rule, plan, plan_with,
    rule_for, test_packages,
};

/// Each `cargo xtask` command a hosted workflow starts, and the module `main.rs` hands it to.
const HOSTED_COMMANDS: [(&str, &str); 3] = [
    ("build-trim", "build_trim"),
    ("ci-job", "ci_job"),
    ("gate-plan", "gate_map"),
];

/// The top-level xtask modules that are local tools: no hosted command reaches them, and each of
/// their files is a local tool in [`RULES`], but the run service's files the gate takes items
/// from ([`RUN_SERVICE_ITEMS`], and the start-time read their process table calls). `bin` is the folder of xtask's other programs.
const LOCAL_TOOL_MODULES: [&str; 16] = [
    "bin",
    "board_db_report",
    "build_empty",
    "check_mine",
    "coverage",
    "doc_counts",
    "doc_foundation",
    "doctor",
    "feature_checks",
    "gate_proof",
    "heavy_queue",
    "heavy_run",
    "mutant_watch",
    "reclaim",
    "scratch",
    "size",
];

/// The run service's module. The gate's code names a few of its items, never the module whole.
const RUN_SERVICE: &str = "heavy_queue";

/// The run service's items the gate's code names, each with the file under
/// `xtask/src/heavy_queue/` that defines it. Those files run every job. The items take nothing
/// else of the run service: the constants are literals, and the process table's start-time read
/// is `hylla_harness`'s, which `fixture_runner.rs` re-exports.
const RUN_SERVICE_ITEMS: [(&str, &str); 6] = [
    (
        "heavy_queue::config::DEFAULT_GATE_MARKER_LIMIT_SECS",
        "config.rs",
    ),
    (
        "heavy_queue::operator_job::HELD_LIMIT_SECS_MAX",
        "operator_job.rs",
    ),
    (
        "heavy_queue::operator_job::JOB_MARKER_ENV",
        "operator_job.rs",
    ),
    ("heavy_queue::operator_job::MAX_SECS_MAX", "operator_job.rs"),
    ("heavy_queue::service::ProcessTable", "service.rs"),
    ("heavy_queue::service::Processes", "service.rs"),
];

fn root() -> PathBuf {
    crate::workspace_root().expect("the test binary runs inside the workspace")
}

/// The path patterns of [`RULES`]: [`gate_map.rs`](super) names them to route a change, never to
/// read them.
fn rule_patterns() -> BTreeSet<&'static str> {
    RULES
        .iter()
        .map(|r| match r.pat {
            Pat::Under(p)
            | Pat::UnderExt(p, _)
            | Pat::UnderNotExt(p, _)
            | Pat::InExt(p, _)
            | Pat::File(p) => p,
        })
        .collect()
}

/// Whether a change to `path` runs every job: its rule says so, or no rule names it.
fn runs_everything(path: &str) -> bool {
    rule_for(path).is_none_or(|r| r.effects.iter().any(|e| matches!(e, Effect::Everything)))
}

/// The text with every inline `#[cfg(test)]` module and every comment line left out. rustfmt
/// puts such a module's closing brace alone at column 0.
fn without_tests(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < lines.len() {
        let opens_test_module = lines[i].trim_end() == "#[cfg(test)]"
            && lines.get(i + 1).is_some_and(|next| {
                let next = next.trim_end();
                next.ends_with('{')
                    && ["mod ", "pub mod ", "pub(crate) mod "]
                        .iter()
                        .any(|p| next.starts_with(p))
            });
        if opens_test_module {
            let end = (i + 2..lines.len())
                .find(|j| lines[*j] == "}")
                .unwrap_or_else(|| panic!("an inline test module at line {} never closes", i + 1));
            i = end + 1;
            continue;
        }
        if !lines[i].trim_start().starts_with("//") {
            out.push_str(lines[i]);
            out.push('\n');
        }
        i += 1;
    }
    out
}

/// The names of the modules `text` declares as test-only files (`#[cfg(test)] mod name;`).
fn test_module_files(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines
        .windows(2)
        .filter(|w| w[0] == "#[cfg(test)]")
        .filter_map(|w| {
            ["mod ", "pub mod ", "pub(crate) mod "]
                .iter()
                .find_map(|p| w[1].strip_prefix(p))
                .and_then(|rest| rest.strip_suffix(';'))
                .map(str::to_owned)
        })
        .collect()
}

/// Every `.rs` file under `dir`, repository-relative.
fn rust_files_under(root: &Path, dir: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
        return;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = format!("{dir}/{name}");
        if entry.file_type().unwrap().is_dir() {
            rust_files_under(root, &path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// The files of the top-level module `module` that are not test-only.
fn module_files(root: &Path, module: &str) -> Vec<String> {
    let mut files = Vec::new();
    let top = format!("xtask/src/{module}.rs");
    if root.join(&top).is_file() {
        files.push(top);
    }
    rust_files_under(root, &format!("xtask/src/{module}"), &mut files);
    let mut test_only: Vec<String> = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(root.join(f)).unwrap();
        let dir = match f.strip_suffix("/mod.rs") {
            Some(d) => d.to_owned(),
            None => f.strip_suffix(".rs").unwrap().to_owned(),
        };
        for name in test_module_files(&text) {
            test_only.push(format!("{dir}/{name}.rs"));
            test_only.push(format!("{dir}/{name}/"));
        }
    }
    files.retain(|f| {
        !test_only
            .iter()
            .any(|t| f == t || (t.ends_with('/') && f.starts_with(t.as_str())))
    });
    files.sort();
    files
}

fn skip_space(s: &[char], i: &mut usize) {
    while *i < s.len() && s[*i].is_whitespace() {
        *i += 1;
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The paths one path or use tree names, from `s[*i]` on, each after `prefix`:
/// `a::{b, c::d as _}` names `a::b` and `a::c::d`.
fn use_tree(s: &[char], i: &mut usize, prefix: &str, out: &mut Vec<String>) {
    let mut path = prefix.to_owned();
    loop {
        skip_space(s, i);
        if s.get(*i) == Some(&'{') {
            *i += 1;
            loop {
                skip_space(s, i);
                match s.get(*i) {
                    None => return,
                    Some('}') => {
                        *i += 1;
                        return;
                    }
                    Some(_) => {}
                }
                use_tree(s, i, &path, out);
                skip_space(s, i);
                match s.get(*i) {
                    Some(',') => *i += 1,
                    Some('}') => {
                        *i += 1;
                        return;
                    }
                    _ => return,
                }
            }
        }
        if s.get(*i) == Some(&'*') {
            *i += 1;
            break;
        }
        let start = *i;
        while *i < s.len() && is_ident(s[*i]) {
            *i += 1;
        }
        if start == *i {
            break;
        }
        let segment: String = s[start..*i].iter().collect();
        if segment != "self" {
            if !path.is_empty() {
                path.push_str("::");
            }
            path.push_str(&segment);
        }
        if s.get(*i) == Some(&':') && s.get(*i + 1) == Some(&':') {
            *i += 2;
            continue;
        }
        break;
    }
    skip_space(s, i);
    if s[*i..].starts_with(&['a', 's', ' ']) {
        *i += 3;
        skip_space(s, i);
        while *i < s.len() && is_ident(s[*i]) {
            *i += 1;
        }
    }
    if !path.is_empty() {
        out.push(path);
    }
}

/// Every crate path `text` names after `crate::` or `xtask::` (the library `main.rs`'s modules
/// share), and after `super::` too in a top-level module's own file, where it is the crate root.
fn crate_paths(text: &str, top_level_file: bool) -> Vec<String> {
    let s: Vec<char> = text.chars().collect();
    let mut prefixes: Vec<Vec<char>> =
        vec!["crate::".chars().collect(), "xtask::".chars().collect()];
    if top_level_file {
        prefixes.push("super::".chars().collect());
    }
    let mut out = Vec::new();
    for start in 0..s.len() {
        if start > 0 && (is_ident(s[start - 1]) || s[start - 1] == ':') {
            continue;
        }
        for p in &prefixes {
            if s[start..].starts_with(p) {
                let mut i = start + p.len();
                use_tree(&s, &mut i, "", &mut out);
            }
        }
    }
    out
}

/// Every path literal of `text`, the text of `file`, that names a file under `xtask/`: an
/// `"xtask/..."` string the code reads at run time, and what an `include_str!` or
/// `include_bytes!` compiles in.
fn xtask_literals(file: &str, text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|piece| piece.starts_with("xtask/"))
        .map(str::to_owned)
        .collect();
    for macro_name in ["include_str!(\"", "include_bytes!(\""] {
        for (at, _) in text.match_indices(macro_name) {
            let rest = &text[at + macro_name.len()..];
            let Some(end) = rest.find('"') else { continue };
            let mut parts: Vec<&str> = file.split('/').collect();
            parts.pop();
            for seg in rest[..end].split('/') {
                match seg {
                    ".." => {
                        parts.pop();
                    }
                    "." => {}
                    seg => parts.push(seg),
                }
            }
            let resolved = parts.join("/");
            if resolved.starts_with("xtask/") {
                out.push(resolved);
            }
        }
    }
    out
}

/// What the hosted commands reach: the top-level modules, their non-test files with their text,
/// and the run-service paths they name.
struct Reach {
    modules: BTreeSet<String>,
    files: Vec<(String, String)>,
    run_service_paths: BTreeSet<String>,
}

fn reach(root: &Path) -> Reach {
    let is_module = |m: &str| {
        root.join(format!("xtask/src/{m}.rs")).is_file()
            || root.join(format!("xtask/src/{m}/mod.rs")).is_file()
    };
    let mut modules: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<String> = HOSTED_COMMANDS
        .iter()
        .map(|(_, m)| (*m).to_owned())
        .collect();
    let mut files = Vec::new();
    let mut run_service_paths = BTreeSet::new();
    while let Some(module) = queue.pop() {
        if !modules.insert(module.clone()) {
            continue;
        }
        for f in module_files(root, &module) {
            let text = without_tests(&std::fs::read_to_string(root.join(&f)).unwrap());
            let top_level_file = !f["xtask/src/".len()..].contains('/');
            for path in crate_paths(&text, top_level_file) {
                let first = path.split("::").next().unwrap_or_default();
                if first == RUN_SERVICE {
                    run_service_paths.insert(path);
                } else if is_module(first) && !modules.contains(first) {
                    queue.push(first.to_owned());
                }
            }
            files.push((f, text));
        }
    }
    Reach {
        modules,
        files,
        run_service_paths,
    }
}

/// The `cargo xtask` commands the hosted workflows run, read line by line by
/// [`xtask_commands_in`]. A line it cannot read fails the check.
fn hosted_xtask_commands(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir(root.join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "yml" && e != "yaml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for line in text.lines() {
            match xtask_commands_in(line) {
                Ok(commands) => out.extend(commands),
                Err(why) => panic!(
                    "{}: {why}, which this check cannot trace: {line}",
                    path.display()
                ),
            }
        }
    }
    out
}

/// Cargo's own flags that take their value as the next word.
const CARGO_VALUE_FLAGS: [&str; 5] = ["--config", "--manifest-path", "-Z", "--color", "-C"];

/// The `cargo xtask` commands one workflow line runs, outside its comment. Words split at spaces
/// and at shell punctuation (`;`, `&`, `|`, `(`, `)`, `$`, a backtick, quotes), so
/// `$(cargo xtask x)` and `a&&cargo xtask x` read; cargo's own flags before `xtask` are skipped,
/// with the value of one in [`CARGO_VALUE_FLAGS`], or of an unknown flag that `xtask` follows.
/// `Err` names a form it cannot read: an xtask program started by its path or by `cargo run`,
/// or a call split over lines.
fn xtask_commands_in(line: &str) -> Result<Vec<String>, &'static str> {
    let code = line.split(" #").next().unwrap_or_default();
    if code.trim_start().starts_with('#') {
        return Ok(Vec::new());
    }
    let words: Vec<&str> = code
        .split(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '$' | '`' | '"' | '\'')
        })
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| {
        w.trim_end_matches(|c: char| !c.is_alphanumeric())
            .ends_with("/xtask")
    }) {
        return Err("a workflow starts an xtask program by its path");
    }
    let flag = |w: &str| w.starts_with('-') || w.starts_with('+');
    let mut out = Vec::new();
    for (at, _) in words.iter().enumerate().filter(|(_, w)| **w == "cargo") {
        let mut i = at + 1;
        while let Some(&w) = words.get(i).filter(|w| flag(w)) {
            i += if CARGO_VALUE_FLAGS.contains(&w) { 2 } else { 1 };
        }
        match words.get(i) {
            Some(&"xtask") => {}
            Some(&"run") => return Err("a workflow starts an xtask program through `cargo run`"),
            Some(&"\\") | None => return Err("a `cargo` call goes on past its line"),
            Some(_) if i > at + 1 && words.get(i + 1) == Some(&"xtask") => i += 1,
            Some(_) => continue,
        }
        match words[i + 1..].iter().find(|w| !flag(w)) {
            Some(&command) if command != "\\" => out.push(command.to_owned()),
            _ => return Err("a `cargo xtask` call names its command past its line"),
        }
    }
    Ok(out)
}

/// Each spelling of a workflow line [`xtask_commands_in`] reads, and each it refuses.
#[test]
fn a_workflow_line_names_its_xtask_commands_in_any_spelling() {
    // (case, line, the commands, or None when the line cannot be read)
    let cases: &[(&str, &str, Option<&[&str]>)] = &[
        ("plain", "run: cargo xtask ci-job lint", Some(&["ci-job"])),
        (
            "a cargo flag",
            "cargo --locked xtask gate-plan --x",
            Some(&["gate-plan"]),
        ),
        (
            "a command substitution",
            "x=$(cargo xtask build-trim t)",
            Some(&["build-trim"]),
        ),
        ("after &&", "make&&cargo xtask ci-job", Some(&["ci-job"])),
        ("after ;", "true;cargo xtask ci-job", Some(&["ci-job"])),
        ("after |", "yes |cargo xtask ci-job", Some(&["ci-job"])),
        (
            "in backticks",
            "echo `cargo xtask ci-job`",
            Some(&["ci-job"]),
        ),
        (
            "in quotes",
            "sh -c \"cargo xtask gate-plan\"",
            Some(&["gate-plan"]),
        ),
        (
            "in single quotes",
            "sh -c 'cargo xtask gate-plan'",
            Some(&["gate-plan"]),
        ),
        (
            "--config and its value",
            "cargo --config k=v xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "--config=",
            "cargo --config=k=v xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "-Z and its value",
            "cargo -Z flag xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "-C and its value",
            "cargo -C dir xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "--manifest-path",
            "cargo --manifest-path a/Cargo.toml xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "--color",
            "cargo --color always xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "an unknown flag's value",
            "cargo --odd v xtask ci-job",
            Some(&["ci-job"]),
        ),
        (
            "two calls",
            "cargo xtask a && cargo xtask b",
            Some(&["a", "b"]),
        ),
        ("another cargo command", "cargo build -p xtask", Some(&[])),
        ("a comment line", "  # cargo xtask nope", Some(&[])),
        (
            "a trailing comment",
            "cargo test # cargo xtask nope",
            Some(&[]),
        ),
        ("a program by its path", "./target/debug/xtask ci-job", None),
        ("a program path before ;", "./target/debug/xtask;", None),
        (
            "a program path in quotes",
            "\"target/debug/xtask\" ci-job",
            None,
        ),
        ("cargo run", "cargo run -p xtask -- ci-job", None),
        (
            "cargo run after a flag",
            "cargo --locked run -p xtask",
            None,
        ),
        ("cargo at the line's end", "cargo", None),
        ("cargo then a continuation", "cargo \\", None),
        ("the command past the line", "cargo xtask \\", None),
        (
            "the command past the line after a flag",
            "cargo xtask --x",
            None,
        ),
    ];
    for (case, line, want) in cases {
        let got = xtask_commands_in(line);
        let want = want.map(|w| w.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>());
        assert_eq!(got.ok(), want, "{case}: {line}");
    }
}

/// The hosted workflows start xtask only through the commands [`HOSTED_COMMANDS`] traces, and
/// `main.rs` hands each to the module named there. A new command in a workflow fails here until
/// its module is traced too.
#[test]
fn every_xtask_command_a_hosted_workflow_starts_is_traced() {
    let root = root();
    let traced: BTreeSet<String> = HOSTED_COMMANDS
        .iter()
        .map(|(c, _)| (*c).to_owned())
        .collect();
    assert_eq!(
        hosted_xtask_commands(&root),
        traced,
        "the hosted workflows' xtask commands"
    );
    let main = std::fs::read_to_string(root.join("xtask/src/main.rs")).unwrap();
    for (command, module) in HOSTED_COMMANDS {
        let dispatch = format!("Some(\"{command}\") => {module}::run(");
        assert!(
            main.contains(&dispatch),
            "main.rs no longer has `{dispatch}`"
        );
    }
}

/// No file a hosted command's code reaches is narrowed: each runs every job, and so does each
/// xtask file that code reads or compiles in by its path.
#[test]
fn no_hosted_job_reaches_a_narrowed_xtask_file() {
    let root = root();
    let reach = reach(&root);
    for (command, module) in HOSTED_COMMANDS {
        assert!(
            reach.modules.contains(module),
            "{command}: {module} was not read"
        );
    }
    let patterns = rule_patterns();
    let mut narrowed = Vec::new();
    for (file, text) in &reach.files {
        if !runs_everything(file) || is_local_tool(file) {
            narrowed.push(format!("{file}: the hosted jobs run it"));
        }
        for literal in xtask_literals(file, text) {
            let routes = file == "xtask/src/gate_map.rs" && patterns.contains(literal.as_str());
            if !routes && (!runs_everything(&literal) || is_local_tool(&literal)) {
                narrowed.push(format!("{literal}: {file} reads it"));
            }
        }
    }
    assert!(
        narrowed.is_empty(),
        "narrowed or a local tool in gate_map::RULES, yet a hosted job runs or reads it; give it \
         every job:\n{}",
        narrowed.join("\n")
    );
}

/// The gate's code names exactly the run-service items [`RUN_SERVICE_ITEMS`] lists; the files
/// defining them run every job; each constant among them is a literal; and the process table's
/// start-time read, the one call the gate makes on it, is `hylla_harness`'s.
#[test]
fn the_gate_takes_only_the_named_run_service_items() {
    let root = root();
    let reach = reach(&root);
    let listed: BTreeSet<String> = RUN_SERVICE_ITEMS
        .iter()
        .map(|(p, _)| (*p).to_owned())
        .collect();
    assert_eq!(
        reach.run_service_paths, listed,
        "the run-service items the gate's code names; a new one needs its own reading"
    );
    for (item, file) in RUN_SERVICE_ITEMS {
        let path = format!("xtask/src/heavy_queue/{file}");
        assert!(
            runs_everything(&path) && !is_local_tool(&path),
            "{path} defines {item}, yet it is narrowed or a local tool"
        );
        let name = item.rsplit("::").next().unwrap();
        if !name.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
            continue;
        }
        let text = std::fs::read_to_string(root.join(&path)).unwrap();
        let head = format!("pub const {name}: ");
        let line = text
            .lines()
            .find(|l| l.starts_with(&head))
            .unwrap_or_else(|| panic!("{path} no longer defines `{head}`"));
        let value = line.split_once(" = ").map(|(_, v)| v).unwrap_or_default();
        let value = value.strip_suffix(';').unwrap_or(value);
        let literal = (value.len() > 1
            && value.starts_with('"')
            && value.ends_with('"')
            && !value.contains('{'))
            || (!value.is_empty() && value.chars().all(|c| "0123456789_ *+".contains(c)));
        assert!(literal, "{path}: {name} is no longer a literal: {line}");
    }
    for (file, text) in &reach.files {
        for (at, _) in text.match_indices("ProcessTable.") {
            assert!(
                text[at + "ProcessTable.".len()..].starts_with("start_time("),
                "{file} calls the process table for more than its start-time read"
            );
        }
    }
    let service = std::fs::read_to_string(root.join("xtask/src/heavy_queue/service.rs")).unwrap();
    let table = service
        .split_once("impl Processes for ProcessTable {")
        .map(|(_, rest)| rest)
        .expect("service.rs implements Processes for ProcessTable");
    let start_time = table
        .split_once("fn start_time(")
        .map(|(_, rest)| rest.split("\n    fn ").next().unwrap_or_default())
        .expect("ProcessTable has its start-time read");
    assert_eq!(
        start_time.matches("super::").count(),
        1,
        "ProcessTable's start-time read names more of the run service: {start_time}"
    );
    assert!(
        start_time.contains("super::fixture_runner::read_proc_info(pid)"),
        "{start_time}"
    );
    let runner =
        std::fs::read_to_string(root.join("xtask/src/heavy_queue/fixture_runner.rs")).unwrap();
    assert!(
        runner.contains("pub(crate) use hylla_harness::proc_probe::{ProcInfo, read_proc_info};"),
        "fixture_runner.rs no longer re-exports hylla_harness's start-time read"
    );
}

/// A narrowed xtask file selects the jobs a leaf package's file selects (the build-folder
/// cleaner's), with xtask as the one test package. The gate's own files still run every job.
#[test]
fn a_narrowed_xtask_file_runs_xtask_alone() {
    let pkgs = Packages::load(&root()).expect("cargo metadata over the three graphs");
    let selected = |p: &super::Plan| -> Vec<&'static str> {
        job_selection(p)
            .into_iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(j, _)| j)
            .collect()
    };
    let leaf = plan(&pkgs, &[".hylla/build-clean/src/sweep.rs".to_owned()]);
    assert_eq!(test_packages(&pkgs, &leaf), "hylla-build-clean xtask");
    for (path, every_job) in [
        ("xtask/src/heavy_queue/request.rs", false),
        ("xtask/src/heavy_queue/mod.rs", false),
        ("xtask/src/heavy_run.rs", false),
        ("xtask/src/bin/heavy.rs", false),
        ("xtask/src/gate_proof.rs", false),
        ("xtask/tests/constitution.rs", false),
        ("xtask/src/heavy_queue/config.rs", true),
        ("xtask/src/heavy_queue/service.rs", true),
        ("xtask/src/gate_map.rs", true),
        ("xtask/src/ci_job.rs", true),
        ("xtask/src/pinned_python.rs", true),
        ("xtask/src/main.rs", true),
        ("xtask/src/lib.rs", true),
        ("xtask/Cargo.toml", true),
    ] {
        let p = plan(&pkgs, &[path.to_owned()]);
        assert_eq!(
            p.everything.is_some(),
            every_job,
            "{path}: {:?}",
            p.everything
        );
        if every_job {
            continue;
        }
        assert_eq!(test_packages(&pkgs, &p), "xtask", "{path}");
        assert_eq!(selected(&p), selected(&leaf), "{path}");
    }
}

/// The top-level modules under `xtask/src`: each `.rs` file and each folder, less the crate roots.
fn top_level_modules(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir(root.join("xtask/src")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type().unwrap().is_dir() {
            out.insert(name);
        } else if let Some(stem) = name.strip_suffix(".rs") {
            out.insert(stem.to_owned());
        }
    }
    out.remove("main");
    out.remove("lib");
    out
}

/// The top-level module a file under `xtask/src/` belongs to.
fn module_of(file: &str) -> &str {
    let rest = &file["xtask/src/".len()..];
    let first = rest.split('/').next().unwrap_or(rest);
    first.strip_suffix(".rs").unwrap_or(first)
}

/// Every top-level xtask module is the gate's own code (a hosted command reaches it), a local tool
/// ([`LOCAL_TOOL_MODULES`]) or test code (`#[cfg(test)] mod` in `main.rs`), and only one of the
/// three. [`RULES`] agrees: each file of a local module is a local tool, but the run service's
/// files the gate takes items from, and no other xtask source file is one.
#[test]
fn every_xtask_module_has_one_class() {
    let root = root();
    let reach = reach(&root);
    let local: BTreeSet<String> = LOCAL_TOOL_MODULES.iter().map(|m| (*m).to_owned()).collect();
    let main = std::fs::read_to_string(root.join("xtask/src/main.rs")).unwrap();
    let test_only: BTreeSet<String> = test_module_files(&main).into_iter().collect();
    let modules = top_level_modules(&root);
    let mut wrong = Vec::new();
    for m in &modules {
        let classes: Vec<&str> = [
            ("reached by a hosted command", reach.modules.contains(m)),
            ("a local tool", local.contains(m)),
            ("test code", test_only.contains(m)),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(class, _)| class)
        .collect();
        if classes.len() != 1 {
            wrong.push(format!("{m}: {classes:?}"));
        }
    }
    for m in &local {
        if !modules.contains(m) {
            wrong.push(format!(
                "{m}: LOCAL_TOOL_MODULES names it, yet xtask/src has no such module"
            ));
        }
    }
    // The files defining the items, and `fixture_runner.rs`, whose start-time read the process
    // table calls (`the_gate_takes_only_the_named_run_service_items`).
    let item_files: BTreeSet<String> = RUN_SERVICE_ITEMS
        .iter()
        .map(|(_, f)| *f)
        .chain(["fixture_runner.rs"])
        .map(|f| format!("xtask/src/{RUN_SERVICE}/{f}"))
        .collect();
    let mut files = Vec::new();
    rust_files_under(&root, "xtask/src", &mut files);
    for f in &files {
        let in_local = local.contains(module_of(f));
        let want = in_local && !item_files.contains(f);
        if is_local_tool(f) != want {
            wrong.push(format!(
                "{f}: a local tool in RULES is {}, its class says {want}",
                is_local_tool(f)
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "xtask's module classes:\n{}",
        wrong.join("\n")
    );
}

/// The pieces of the hosted gate's `plan_code`, the paths whose change runs every job and carries
/// nothing: its `plan_code='…'` and `plan_code+='…'` lines joined, the alternation split as
/// plain text, each piece unescaped. A file piece ends in `$`; a folder piece ends in `/`.
fn plan_guard(workflow: &str) -> Vec<String> {
    let code: String = workflow
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix("plan_code='")
                .or_else(|| l.strip_prefix("plan_code+='"))
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .collect();
    let alternation = code
        .strip_prefix("^(")
        .and_then(|c| c.strip_suffix(')'))
        .unwrap_or_else(|| panic!("plan_code is no ^(…) alternation: {code}"));
    alternation
        .split('|')
        .map(|piece| {
            assert!(
                piece.ends_with('$') || piece.ends_with('/'),
                "plan_code: {piece} is neither a whole file nor a folder"
            );
            piece.replace("\\.", ".").trim_end_matches('$').to_owned()
        })
        .collect()
}

/// The hosted gate's Plan step names every file the plan's code is built from: each file a hosted
/// command reaches, `main.rs`, `lib.rs` and xtask's manifest, beside the workflows and the
/// `cargo xtask` alias. A change to one runs every job and carries nothing.
#[test]
fn the_plan_guard_names_every_reached_file() {
    let root = root();
    let workflow = std::fs::read_to_string(root.join(super::HOSTED_GATE_WORKFLOW)).unwrap();
    let named: BTreeSet<String> = plan_guard(&workflow).into_iter().collect();
    let mut want: BTreeSet<String> = reach(&root).files.into_iter().map(|(f, _)| f).collect();
    want.extend(
        [
            ".github/",
            ".cargo/config.toml",
            "xtask/Cargo.toml",
            "xtask/src/main.rs",
            "xtask/src/lib.rs",
        ]
        .map(str::to_owned),
    );
    assert_eq!(
        named,
        want,
        "the plan_code of {}: missing {:?}, extra {:?}",
        super::HOSTED_GATE_WORKFLOW,
        want.difference(&named).collect::<Vec<_>>(),
        named.difference(&want).collect::<Vec<_>>()
    );
}

/// What the hosted plan selects for a change, against what the local plan selects.
enum Want {
    /// Only the hosted checks that still read a local tool (`super::hosted_local_effects`): lint,
    /// xtask's tests and the phone suite's team-id search, with xtask the one test package.
    LocalChecks,
    /// Every hosted job, every package.
    Every,
    /// The hosted output of these paths alone.
    SameAs(&'static [&'static str]),
    /// The hosted output equals the local plan's: nothing is left out.
    AsLocal,
    /// The local plan's test packages, as before local tools were marked.
    LocalTests(&'static str),
}

/// A local tool's change keeps on GitHub only the checks that still read it, and leaves the rest
/// of a mixed change as it is; the gate's own code and an unknown path still run every job; the
/// local plan keeps its effects.
#[test]
fn the_hosted_plan_leaves_out_local_tools() {
    let pkgs = Packages::load(&root()).expect("cargo metadata over the three graphs");
    let of = |paths: &[&str], target: Target| -> super::Plan {
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        plan_with(
            &pkgs,
            &paths,
            READS,
            &RootDelta::unknown("no base"),
            None,
            target,
        )
    };
    let out = |p: &super::Plan| github_output(&pkgs, p, &MacRule::Every);
    let local_checks = [
        "lint=true",
        "test=true",
        "tauri_suites=false",
        "frontend_static=false",
        "frontend_unit=true",
        "e2e=false",
        "deps_security=false",
        "test_packages=xtask",
    ];
    let cases: &[(&str, &[&str], Want)] = &[
        (
            "the git-write tool",
            &[".hylla/lane/src/lib.rs"],
            Want::LocalChecks,
        ),
        (
            "the build-folder cleaner",
            &[".hylla/build-clean/src/sweep.rs"],
            Want::LocalChecks,
        ),
        ("worktrunk's hooks", &[".config/wt.toml"], Want::LocalChecks),
        (
            "the run service",
            &["xtask/src/heavy_queue/request.rs"],
            Want::LocalChecks,
        ),
        (
            "the run service's tests",
            &["xtask/tests/heavy_queue_service.rs"],
            Want::LocalChecks,
        ),
        (
            "a contributor hook, which xtask's tests and lint's hook suites read",
            &[".claude/hooks/signal_guard.py"],
            Want::LocalChecks,
        ),
        (
            "a skill, which the case guard reads",
            &[".claude/skills/handoff/SKILL.md"],
            Want::LocalChecks,
        ),
        ("a git hook", &[".githooks/pre-commit"], Want::LocalChecks),
        (
            "check-mine, whose unit tests xtask's tests run",
            &["xtask/src/check_mine.rs"],
            Want::LocalChecks,
        ),
        (
            "build-empty",
            &["xtask/src/build_empty/at.rs"],
            Want::LocalChecks,
        ),
        (
            "gate-proof, which the gate's own tests call",
            &["xtask/src/gate_proof.rs"],
            Want::LocalChecks,
        ),
        (
            "the scratch check, whose marker the map's tests read",
            &["xtask/src/scratch.rs"],
            Want::LocalChecks,
        ),
        (
            "the tool check, which hosted lint compiles",
            &["xtask/src/doctor.rs"],
            Want::LocalChecks,
        ),
        (
            "a local tool beside a product crate",
            &[".hylla/lane/src/lib.rs", "crates/mapeq/src/lib.rs"],
            Want::SameAs(&["crates/mapeq/src/lib.rs"]),
        ),
        ("the map", &["xtask/src/gate_map.rs"], Want::Every),
        (
            "a run-service file the gate takes from",
            &["xtask/src/heavy_queue/config.rs"],
            Want::Every,
        ),
        ("an unknown path", &["some/new/file"], Want::Every),
        (
            "a local tool beside an unknown path",
            &[".hylla/lane/src/lib.rs", "some/new/file"],
            Want::Every,
        ),
        (
            "the agent launcher",
            &[".hylla/launcher/src/lib.rs"],
            Want::AsLocal,
        ),
        (
            "xtask's own tests",
            &["xtask/tests/it/gate_scope.rs"],
            Want::AsLocal,
        ),
        (
            "the git-write tool, planned locally",
            &[".hylla/lane/src/lib.rs"],
            Want::LocalTests("hylla-lane xtask"),
        ),
        (
            "the run service, planned locally",
            &["xtask/src/heavy_queue/request.rs"],
            Want::LocalTests("xtask"),
        ),
    ];
    for (case, paths, want) in cases {
        let hosted = of(paths, Target::Hosted);
        match want {
            Want::LocalChecks => {
                assert!(
                    hosted.everything.is_none(),
                    "{case}: {:?}",
                    hosted.everything
                );
                let lines = out(&hosted);
                for line in local_checks {
                    assert!(lines.iter().any(|l| l == line), "{case}: {line}: {lines:?}");
                }
                let reached: Vec<&str> = hosted
                    .workspace(&pkgs)
                    .iter()
                    .map(|p| p.name.as_str())
                    .filter(|n| *n != "xtask")
                    .collect();
                assert!(reached.is_empty(), "{case}: {reached:?}");
            }
            Want::Every => {
                assert!(hosted.everything.is_some(), "{case}");
                assert!(
                    job_selection(&hosted).iter().all(|(_, r)| r.is_ok()),
                    "{case}: {:?}",
                    job_selection(&hosted)
                );
                assert_eq!(test_packages(&pkgs, &hosted), "--workspace", "{case}");
            }
            Want::SameAs(alone) => {
                assert_eq!(out(&hosted), out(&of(alone, Target::Hosted)), "{case}");
            }
            Want::AsLocal => {
                assert_eq!(out(&hosted), out(&of(paths, Target::Local)), "{case}");
            }
            Want::LocalTests(names) => {
                assert_eq!(
                    test_packages(&pkgs, &of(paths, Target::Local)),
                    *names,
                    "{case}"
                );
            }
        }
    }
}

/// On GitHub a local xtask file that holds macOS code still brings the Mac job for xtask, whose
/// macOS modules only that job compiles; a local tool outside xtask never names the reason.
#[test]
fn a_local_tools_macos_code_reaches_the_mac_job_only_through_xtask() {
    let root = root();
    let pkgs = Packages::load(&root).expect("cargo metadata over the three graphs");
    let request = "xtask/src/heavy_queue/request.rs".to_owned();
    let changed = vec![request.clone()];
    let p = plan_with(
        &pkgs,
        &changed,
        READS,
        &RootDelta::unknown("no base"),
        None,
        Target::Hosted,
    );
    match mac_rule(&root, &pkgs, None, &p, &hosted_mac_paths(&changed)) {
        MacRule::Changed { reached, why } => {
            assert_eq!(reached, "xtask");
            assert_eq!(why.as_deref(), Some(request.as_str()));
        }
        MacRule::Every => panic!("a pull request's rule is never Every"),
    }
    let mixed: Vec<String> = [
        ".hylla/lane/src/lib.rs",
        ".claude/hooks/signal_guard.py",
        request.as_str(),
        "crates/hylla-sessions/src/lib.rs",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(
        hosted_mac_paths(&mixed),
        [
            request.clone(),
            "crates/hylla-sessions/src/lib.rs".to_owned()
        ]
    );
}

/// No package outside the local tools depends on one, so a hosted plan that leaves out a local
/// tool's change never leaves out a product package that would have been tested for it.
#[test]
fn no_product_package_depends_on_a_local_tool() {
    let pkgs = Packages::load(&root()).expect("cargo metadata over the three graphs");
    let local: BTreeSet<usize> = (0..pkgs.0.len())
        .filter(|i| is_local_package(&pkgs.0[*i]))
        .collect();
    let names: BTreeSet<&str> = local.iter().map(|i| pkgs.0[*i].name.as_str()).collect();
    assert_eq!(
        names,
        BTreeSet::from(["hylla-build-clean", "hylla-lane"]),
        "the local tools' packages"
    );
    for i in &local {
        let product: Vec<&str> = pkgs
            .dependents_closure(&BTreeSet::from([*i]))
            .into_iter()
            .filter(|j| !local.contains(j))
            .map(|j| pkgs.0[j].name.as_str())
            .collect();
        assert!(
            product.is_empty(),
            "{} is a local tool, yet {product:?} depend on it",
            pkgs.0[*i].name
        );
    }
}
