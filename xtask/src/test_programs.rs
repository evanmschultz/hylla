//! A crate has one integration test program: `tests/it/main.rs`, with each test file a module of
//! it. Cargo links every `.rs` file directly in `tests/`, and every `tests/<dir>/main.rs`, as a
//! program of its own, with no warning, and linking is slow. This check walks every package of the
//! tree that has a `tests/` folder and fails on a new program beside `tests/it`. A folder program
//! is named `<dir>/main.rs`, in the messages and in [`KEPT_PROGRAMS`].
//!
//! [`KEPT_PROGRAMS`] names the files that stay their own program, each with its reason; every
//! entry's file must exist, whether or not its package has moved. [`NOT_YET_MOVED`] names the
//! packages still in the old layout; any other package with two or more programs must have
//! `tests/it/main.rs`.

use std::path::Path;

/// The path of this file, for the messages that send a reader here.
const THIS_FILE: &str = "xtask/src/test_programs.rs";

/// Test files that stay their own program beside `tests/it`: (package folder, file, why). One
/// row a line, so the table reads as one.
#[rustfmt::skip]
const KEPT_PROGRAMS: &[(&str, &str, &str)] = &[
    ("app/src-tauri", "app_serve.rs", "runs a copy of its own binary"),
    ("app/src-tauri", "background_exit.rs", "launches the real app through launchd"),
    ("app/src-tauri", "background_launch.rs", "scans and runs its own binary"),
    ("app/src-tauri", "fs_protected_cmd.rs", "installs a process-wide declaration"),
    ("crates/hylla-cli", "hg_orch_only_predeser.rs", "runs a copy of its own binary"),
    ("crates/hylla-cli", "lagom_compat.rs", "drives the real serve binary's handshake"),
    ("crates/hylla-cli", "policy_mint_board.rs", "drives the real binary's gate"),
    ("crates/hylla-cli", "serve_board_ask.rs", "runs a copy of its own binary"),
    ("crates/hylla-cli", "serve_fixture_guard.rs", "runs a copy of its own binary"),
    ("crates/hylla-core", "entry.rs", "a copy of its binary is the daemon"),
    ("crates/hylla-core", "launch_in_tab.rs", "a copy of its binary is the daemon"),
    ("crates/hylla-core", "open_and_type.rs", "a copy of its binary is the daemon"),
    ("crates/hylla-core", "settings_starts.rs", "a copy of its binary is the daemon"),
    ("crates/hylla-llm", "token_counter_lazy.rs", "the vocabulary is built once per process"),
    ("crates/hylla-mcp", "question_notify.rs", "sets process environment"),
    ("crates/hylla-runtime", "terminal_signal_before_launch.rs", "sends a real hangup to its process"),
    ("crates/hylla-runtime", "terminal_signals.rs", "sends a real hangup to its process"),
    ("crates/hylla-sessions", "frame_alloc.rs", "counts every allocation of the process"),
    ("crates/hylla-sessions", "race.rs", "a spawned daemon inherits open listeners"),
    ("crates/hylla-sqlite", "admission.rs", "runs a copy of its own binary"),
    ("crates/hylla-work", "queue_move_cost.rs", "counts the bytes of the whole process"),
    ("crates/hylla-work", "selection_writes.rs", "counts the bytes of the whole process"),
    ("crates/hylla-workflow", "e2e_golden.rs", "runs a copy of its own binary"),
    ("crates/mapeq", "determinism.rs", "compares output across processes"),
    ("xtask", "constitution.rs", "drives the built binary"),
    ("xtask", "heavy_queue_fixture.rs", "fixture program, test = false"),
    ("xtask", "heavy_queue_restart.rs", "fixture program, test = false"),
    ("xtask", "heavy_queue_service.rs", "the service through its real socket"),
    ("xtask", "heavy_serve_fixture.rs", "fixture program, test = false"),
    ("xtask", "nextest_groups.rs", "reads the nextest config by program"),
];

/// The packages that still hold several test files directly in `tests/`, with no
/// `tests/it/main.rs`. A moved package on this list is fine; remove it when its move lands.
const NOT_YET_MOVED: &[&str] = &[
    ".hylla/build-clean",
    ".hylla/lane",
    ".hylla/launcher",
    "app/src-tauri",
    "crates/hylla-audit",
    "crates/hylla-board-embed",
    "crates/hylla-checks",
    "crates/hylla-cli",
    "crates/hylla-concept",
    "crates/hylla-config",
    "crates/hylla-core",
    "crates/hylla-doc",
    "crates/hylla-enrich",
    "crates/hylla-fe-api",
    "crates/hylla-findings",
    "crates/hylla-foundation",
    "crates/hylla-gdd",
    "crates/hylla-harness",
    "crates/hylla-ingest",
    "crates/hylla-llm",
    "crates/hylla-mcp",
    "crates/hylla-remote-link",
    "crates/hylla-runtime",
    "crates/hylla-search",
    "crates/hylla-sessions",
    "crates/hylla-settings",
    "crates/hylla-sqlite",
    "crates/hylla-storage-sqlite",
    "crates/hylla-test-support",
    "crates/hylla-work",
    "crates/hylla-workflow",
    "crates/mapeq",
    "mobile/src-tauri",
    "xtask",
];

/// The test programs cargo builds from `tests`, sorted: each `.rs` file directly in it, by its
/// name, and each folder other than `it` that holds `main.rs`, as `<dir>/main.rs`.
fn programs(tests: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(tests)
        .unwrap_or_else(|e| panic!("{}: {e}", tests.display()))
        .filter_map(|e| {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                Some(name)
            } else if path.is_dir() && name != "it" && path.join("main.rs").is_file() {
                Some(format!("{name}/main.rs"))
            } else {
                None
            }
        })
        .collect();
    names.sort();
    names
}

/// `path` under `root`, with `/` between its parts.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// What breaks the one-program layout under `root`, one message each; empty when nothing does.
fn problems(root: &Path, kept: &[(&str, &str, &str)], not_yet_moved: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let manifests = crate::test_doubles_guard::manifests(root)
        .unwrap_or_else(|e| panic!("walking {}: {e:#}", root.display()));
    for manifest in manifests {
        let dir = manifest.parent().expect("a manifest sits in a folder");
        let tests = dir.join("tests");
        if !tests.is_dir() {
            continue;
        }
        let package = relative(root, dir);
        let shown = relative(root, &tests);
        let files = programs(&tests);
        if tests.join("it/main.rs").is_file() {
            for file in &files {
                if kept.iter().any(|(p, f, _)| *p == package && f == file) {
                    continue;
                }
                let (name, target) = match file.strip_suffix("/main.rs") {
                    Some(dir) => (dir, format!("tests/it/{dir}/mod.rs")),
                    None => {
                        let name = file.trim_end_matches(".rs");
                        (name, format!("tests/it/{name}.rs"))
                    }
                };
                out.push(format!(
                    "{shown}/{file} is a test program of its own beside tests/it: move it to \
                     {target} and add 'mod {name};' to tests/it/main.rs, or, if it must be its \
                     own process, add it to KEPT_PROGRAMS in {THIS_FILE} with the reason"
                ));
            }
        } else if files.len() >= 2 && !not_yet_moved.contains(&package.as_str()) {
            out.push(format!(
                "{shown} holds {} test programs and no tests/it/main.rs: make tests/it/main.rs \
                 the one program and each test file a module of it; only the packages in \
                 NOT_YET_MOVED in {THIS_FILE} keep the old layout",
                files.len()
            ));
        }
    }
    for (package, file, _) in kept {
        if !root.join(package).join("tests").join(file).is_file() {
            out.push(format!(
                "KEPT_PROGRAMS in {THIS_FILE} names {package}/tests/{file}, which does not exist: \
                 remove the stale entry"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// This tree keeps the one-program layout.
    #[test]
    fn the_tree_keeps_one_test_program_per_package() {
        let root = Path::new(crate::test_package_dir())
            .parent()
            .expect("xtask sits in the repository");
        let found = problems(root, KEPT_PROGRAMS, NOT_YET_MOVED);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    /// Each kept entry names a package once per file, with a reason.
    #[test]
    fn each_kept_entry_is_named_once_with_a_reason() {
        let mut seen = BTreeSet::new();
        for (package, file, why) in KEPT_PROGRAMS {
            assert!(
                seen.insert((package, file)),
                "{package}/tests/{file} is kept twice"
            );
            assert!(
                !why.trim().is_empty(),
                "{package}/tests/{file} is kept with no reason"
            );
        }
    }

    /// The check against small trees: each case names its files, its two tables, and the words
    /// each expected message holds, one entry per message.
    #[test]
    fn the_check_fails_what_breaks_the_layout_and_nothing_else() {
        type Case = (
            &'static str,
            &'static [&'static str],
            &'static [(&'static str, &'static str, &'static str)],
            &'static [&'static str],
            &'static [&'static [&'static str]],
        );
        let cases: &[Case] = &[
            (
                "a moved package with a stray file fails and names it",
                &["crates/a/tests/it/main.rs", "crates/a/tests/stray.rs"],
                &[],
                &[],
                &[&[
                    "crates/a/tests/stray.rs",
                    "move it to tests/it/stray.rs and add 'mod stray;' to tests/it/main.rs",
                    "KEPT_PROGRAMS",
                ]],
            ),
            (
                "a moved package with a kept file passes",
                &["crates/a/tests/it/main.rs", "crates/a/tests/own.rs"],
                &[("crates/a", "own.rs", "its own process")],
                &[],
                &[],
            ),
            (
                "a stale kept entry of a moved package fails",
                &["crates/a/tests/it/main.rs"],
                &[("crates/a", "gone.rs", "its own process")],
                &[],
                &[&["crates/a/tests/gone.rs", "remove the stale entry"]],
            ),
            (
                "a stale kept entry of a package not moved yet fails",
                &["crates/a/tests/one.rs", "crates/a/tests/two.rs"],
                &[("crates/a", "gone.rs", "its own process")],
                &["crates/a"],
                &[&["crates/a/tests/gone.rs", "remove the stale entry"]],
            ),
            (
                "a moved package with a folder program fails and names it",
                &["crates/a/tests/it/main.rs", "crates/a/tests/foo/main.rs"],
                &[],
                &[],
                &[&[
                    "crates/a/tests/foo/main.rs",
                    "move it to tests/it/foo/mod.rs and add 'mod foo;' to tests/it/main.rs",
                    "KEPT_PROGRAMS",
                ]],
            ),
            (
                "a moved package with a kept folder program passes",
                &["crates/a/tests/it/main.rs", "crates/a/tests/foo/main.rs"],
                &[("crates/a", "foo/main.rs", "its own process")],
                &[],
                &[],
            ),
            (
                "an unmoved package off the list with one file and a folder program fails",
                &["crates/a/tests/one.rs", "crates/a/tests/x/main.rs"],
                &[],
                &[],
                &[&["crates/a/tests holds 2 test programs", "NOT_YET_MOVED"]],
            ),
            (
                "helper folders without main.rs are no programs",
                &[
                    "crates/a/tests/one.rs",
                    "crates/a/tests/support/mod.rs",
                    "crates/a/tests/fixtures/data.txt",
                ],
                &[],
                &[],
                &[],
            ),
            (
                "helper folders beside tests/it pass",
                &[
                    "crates/a/tests/it/main.rs",
                    "crates/a/tests/support/mod.rs",
                    "crates/a/tests/fixtures/data.txt",
                ],
                &[],
                &[],
                &[],
            ),
            (
                "an unmoved package on the list passes",
                &["crates/a/tests/one.rs", "crates/a/tests/two.rs"],
                &[],
                &["crates/a"],
                &[],
            ),
            (
                "an unmoved package off the list with two files fails",
                &["crates/a/tests/one.rs", "crates/a/tests/two.rs"],
                &[],
                &[],
                &[&["crates/a/tests holds 2 test programs", "NOT_YET_MOVED"]],
            ),
            (
                "a package with one file and no tests/it passes",
                &["crates/a/tests/one.rs"],
                &[],
                &[],
                &[],
            ),
            (
                "a moved package on the list passes",
                &["crates/a/tests/it/main.rs", "crates/a/tests/it/one.rs"],
                &[],
                &["crates/a"],
                &[],
            ),
        ];
        for (name, files, kept, not_yet_moved, expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
            std::fs::create_dir_all(root.join("crates/a")).unwrap();
            std::fs::write(root.join("crates/a/Cargo.toml"), "[package]\n").unwrap();
            for file in *files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "").unwrap();
            }
            let found = problems(root, kept, not_yet_moved);
            assert_eq!(found.len(), expected.len(), "{name}: {found:#?}");
            for (message, words) in found.iter().zip(expected.iter()) {
                for word in *words {
                    assert!(message.contains(word), "{name}: {message:?} lacks {word:?}");
                }
            }
        }
    }
}
