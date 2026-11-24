//! The nextest limits the gate relies on: `default` is capped and `gate` takes the whole
//! machine, the `timing` group runs its members one at a time, and a test that starts a language
//! server or a compile takes two slots.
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
    for binary in exact(filter, "binary(=") {
        let tests = dir.join("tests");
        if !tests.join(format!("{binary}.rs")).is_file()
            && !tests.join(binary).join("main.rs").is_file()
        {
            problems.push(format!("no test target `{binary}` in {}", tests.display()));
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

/// The overrides of `config` that put a test in `timing` or weigh it at two slots.
fn weighted(config: &toml::Value) -> Vec<String> {
    default_overrides(config)
        .into_iter()
        .filter(|o| {
            o.get("test-group").and_then(toml::Value::as_str) == Some("timing")
                || o.get("threads-required").and_then(toml::Value::as_integer) == Some(2)
        })
        .map(|o| o["filter"].as_str().expect("a filter").to_owned())
        .collect()
}

fn timing_group(config: &toml::Value) -> Option<i64> {
    config
        .get("test-groups")?
        .get("timing")?
        .get("max-threads")?
        .as_integer()
}

/// The root workspace: one `timing` group of one thread, at least one member, at least one
/// two-slot override, and every exact name a member or a two-slot override carries is in the tree.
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
        problems.extend(missing_names(
            &repo().join("crates").join(packages[0]),
            &filter,
        ));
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
    assert!(missing_names(&dir, "binary(=board_size_budget)").is_empty());
}
