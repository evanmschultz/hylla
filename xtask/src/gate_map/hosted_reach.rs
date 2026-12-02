//! Holds the xtask files [`super::RULES`] narrows to xtask alone to the code the hosted jobs run.
//! A hosted workflow starts xtask only as `cargo xtask <command>`. Each such command's module, and
//! every module its code names through `crate::`, `xtask::` or a top-level `super::`, is the gate's
//! own code: none of its files may be narrowed. Test code is left out, since it runs only in
//! xtask's own suite, which a narrowed change still runs. The run service is the one module the
//! gate's code names by item: [`RUN_SERVICE_ITEMS`] lists what it takes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{Effect, Packages, Pat, RULES, job_selection, plan, rule_for, test_packages};

/// Each `cargo xtask` command a hosted workflow starts, and the module `main.rs` hands it to.
const HOSTED_COMMANDS: [(&str, &str); 3] = [
    ("build-trim", "build_trim"),
    ("ci-job", "ci_job"),
    ("gate-plan", "gate_map"),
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
        if !runs_everything(file) {
            narrowed.push(format!("{file}: the hosted jobs run it"));
        }
        for literal in xtask_literals(file, text) {
            let routes = file == "xtask/src/gate_map.rs" && patterns.contains(literal.as_str());
            if !routes && !runs_everything(&literal) {
                narrowed.push(format!("{literal}: {file} reads it"));
            }
        }
    }
    assert!(
        narrowed.is_empty(),
        "narrowed in gate_map::RULES, yet a hosted job runs or reads it; give it every job:\n{}",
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
            runs_everything(&path),
            "{path} defines {item}, yet it is narrowed"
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
