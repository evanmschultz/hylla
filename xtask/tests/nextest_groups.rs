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

fn default_overrides(config: &toml::Value) -> Vec<&toml::Value> {
    config["profile"]["default"]
        .get("overrides")
        .and_then(toml::Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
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

/// The modules a `test(/^name::/)` or `test(/^(a|b)::/)` call names: whole files of a test
/// program that holds one module per file.
fn modules(filter: &str) -> Vec<&str> {
    filter
        .match_indices("test(/^")
        .flat_map(|(at, call)| {
            let rest = &filter[at + call.len()..];
            let names = &rest[..rest.find("::/)").expect("a closed module pattern")];
            names
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split('|')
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

/// What is wrong with the exact names one weighted override carries, for a package at `dir`.
fn missing_names(dir: &Path, filter: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let binaries = exact(filter, "binary(=");
    let tests = dir.join("tests");
    for binary in &binaries {
        if !tests.join(format!("{binary}.rs")).is_file()
            && !tests.join(binary).join("main.rs").is_file()
        {
            problems.push(format!("no test target `{binary}` in {}", tests.display()));
        }
    }
    if let [binary] = binaries[..] {
        for module in modules(filter) {
            let file = tests.join(binary).join(format!("{module}.rs"));
            if !file.is_file() {
                problems.push(format!("no module `{module}` at {}", file.display()));
            }
        }
    }
    let mut files = Vec::new();
    sources(dir, &mut files);
    let text: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    for test in exact(filter, "test(=") {
        let name = test.rsplit("::").next().unwrap();
        let declared = format!("fn {name}(");
        if !text.iter().any(|t| t.contains(&declared)) {
            problems.push(format!("no `{declared}` under {}", dir.display()));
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

/// The deadline behaviours the developer kept in every round: the session daemon's open time
/// limits, a dead daemon's typed error, the agent start deadline and stop, the land-forward retry
/// wait, and the search that answers while work.db is held (a whole test file). The run service
/// tests' helper deadline joins them: it measures no cost, so it stays in the round too.
const DEADLINE_TESTS: [&str; 8] = [
    "a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout",
    "a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout",
    "a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang",
    "agent_start::tests::a_deadline_ends_the_agent_and_leaves_no_process",
    "agent_start::tests::a_stop_through_the_handle_ends_the_agent_and_leaves_no_process",
    "tests::land_forward_retries_for_the_declared_wait_and_not_at_all_undeclared",
    "a_child_that_writes_nothing_before_the_deadline_fails_as_no_output_before_deadline",
    "a_child_that_writes_and_then_hangs_fails_as_client_did_not_finish",
];
const DEADLINE_MODULE: &str = "board_search_held_lock";

/// The `hylla` program's three measures, which leave the round with the board cost tests.
const HYLLA_MEASURES: [&str; 3] = [
    "ingest_mcp_measure",
    "ingest_row_measure",
    "serve_start_measure",
];

/// The split the developer ruled: `deadline` holds exactly the deadline behaviours and runs one at
/// a time; `timing` holds none of them and holds the three measures. A deadline test moved back
/// into `timing` would leave every round, and this fails.
#[test]
fn the_deadline_tests_are_their_own_group_and_the_measures_are_timing() {
    let config = config(".config/nextest.toml");
    assert_eq!(
        group_threads(&config, "deadline"),
        Some(1),
        "[test-groups] deadline"
    );
    let deadline = members(&config, "deadline");
    let mut tests: Vec<&str> = deadline.iter().flat_map(|f| exact(f, "test(=")).collect();
    tests.sort_unstable();
    let mut want = DEADLINE_TESTS.to_vec();
    want.sort_unstable();
    assert_eq!(tests, want, "the deadline group's tests");
    let whole: Vec<&str> = deadline
        .iter()
        .filter(|f| exact(f, "test(=").is_empty())
        .flat_map(|f| modules(f))
        .collect();
    assert_eq!(whole, [DEADLINE_MODULE], "the deadline group's whole files");
    let timing = members(&config, "timing");
    for filter in &timing {
        for test in exact(filter, "test(=") {
            assert!(
                !DEADLINE_TESTS.contains(&test),
                "{test} is in timing: {filter}"
            );
        }
        assert!(
            !modules(filter).contains(&DEADLINE_MODULE),
            "{DEADLINE_MODULE} is in timing: {filter}"
        );
    }
    let timing_binaries: Vec<&str> = timing
        .iter()
        .filter(|f| exact(f, "package(=") == ["hylla-cli"])
        .flat_map(|f| exact(f, "binary(="))
        .collect();
    for measure in HYLLA_MEASURES {
        assert!(
            timing_binaries.contains(&measure),
            "{measure} is not in timing: {timing_binaries:?}"
        );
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
                .is_some_and(|f| exact(f, "binary(=") == ["app_serve"])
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
    let module = missing_names(
        &dir,
        "binary(=it) & test(/^(board_size_budget|no_such_module)::/)",
    );
    assert_eq!(module.len(), 1, "{module:?}");
    assert!(module[0].contains("no_such_module"), "{module:?}");
    assert!(missing_names(&dir, "binary(=it) & test(/^board_size_budget::/)").is_empty());
}
