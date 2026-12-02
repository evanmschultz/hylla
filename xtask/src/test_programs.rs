//! A crate has one integration test program: `tests/it/main.rs`, with each test file a module of
//! it. Cargo links every `.rs` file directly in `tests/`, and every `tests/<dir>/main.rs`, as a
//! program of its own, with no warning, and linking is slow. This check walks every package of the
//! tree that has a `tests/` folder and fails on a new program beside `tests/it`. A folder program
//! is named `<dir>/main.rs`, in the messages and in [`KEPT_PROGRAMS`].
//!
//! [`KEPT_PROGRAMS`] names the files that stay their own program, each with its reason, and
//! every entry's file must exist. Beside `tests/it/main.rs`, every other program must be a
//! [`KEPT_PROGRAMS`] row. A package with no `tests/it/main.rs` may hold one program, which is
//! then its one program; two or more fail, kept rows counted too.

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
fn problems(root: &Path, kept: &[(&str, &str, &str)]) -> Vec<String> {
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
        } else if files.len() >= 2 {
            out.push(format!(
                "{shown} holds {} test programs and no tests/it/main.rs: make tests/it/main.rs \
                 the one program and each test file a module of it, or, if a file must be its \
                 own process, add it to KEPT_PROGRAMS in {THIS_FILE} with the reason",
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
        let found = problems(root, KEPT_PROGRAMS);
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

    /// The check against small trees: each case names its files, its kept table, and the words
    /// each expected message holds, one entry per message.
    #[test]
    fn the_check_fails_what_breaks_the_layout_and_nothing_else() {
        type Case = (
            &'static str,
            &'static [&'static str],
            &'static [(&'static str, &'static str, &'static str)],
            &'static [&'static [&'static str]],
        );
        let cases: &[Case] = &[
            (
                "a stray file beside tests/it fails and names it",
                &["crates/a/tests/it/main.rs", "crates/a/tests/stray.rs"],
                &[],
                &[&[
                    "crates/a/tests/stray.rs",
                    "move it to tests/it/stray.rs and add 'mod stray;' to tests/it/main.rs",
                    "KEPT_PROGRAMS",
                    THIS_FILE,
                ]],
            ),
            (
                "each stray file beside tests/it fails on its own",
                &[
                    "crates/a/tests/it/main.rs",
                    "crates/a/tests/one.rs",
                    "crates/a/tests/two.rs",
                ],
                &[],
                &[&["crates/a/tests/one.rs"], &["crates/a/tests/two.rs"]],
            ),
            (
                "a kept file beside tests/it passes",
                &["crates/a/tests/it/main.rs", "crates/a/tests/own.rs"],
                &[("crates/a", "own.rs", "its own process")],
                &[],
            ),
            (
                "a file kept for another package still fails",
                &["crates/a/tests/it/main.rs", "crates/a/tests/own.rs"],
                &[("crates/b", "own.rs", "its own process")],
                &[
                    &["crates/a/tests/own.rs", "KEPT_PROGRAMS"],
                    &["crates/b/tests/own.rs", "remove the stale entry"],
                ],
            ),
            (
                "a stale kept entry fails",
                &["crates/a/tests/it/main.rs"],
                &[("crates/a", "gone.rs", "its own process")],
                &[&[
                    "crates/a/tests/gone.rs",
                    "remove the stale entry",
                    THIS_FILE,
                ]],
            ),
            (
                "a stale kept entry of a package with no tests folder fails",
                &[],
                &[("crates/a", "gone.rs", "its own process")],
                &[&["crates/a/tests/gone.rs", "remove the stale entry"]],
            ),
            (
                "a folder program beside tests/it fails and names it",
                &["crates/a/tests/it/main.rs", "crates/a/tests/foo/main.rs"],
                &[],
                &[&[
                    "crates/a/tests/foo/main.rs",
                    "move it to tests/it/foo/mod.rs and add 'mod foo;' to tests/it/main.rs",
                    "KEPT_PROGRAMS",
                ]],
            ),
            (
                "a kept folder program beside tests/it passes",
                &["crates/a/tests/it/main.rs", "crates/a/tests/foo/main.rs"],
                &[("crates/a", "foo/main.rs", "its own process")],
                &[],
            ),
            (
                "two files and no tests/it fail",
                &["crates/a/tests/one.rs", "crates/a/tests/two.rs"],
                &[],
                &[&[
                    "crates/a/tests holds 2 test programs",
                    "make tests/it/main.rs the one program",
                    THIS_FILE,
                ]],
            ),
            (
                "one file and a folder program with no tests/it fail",
                &["crates/a/tests/one.rs", "crates/a/tests/x/main.rs"],
                &[],
                &[&["crates/a/tests holds 2 test programs"]],
            ),
            (
                "a kept file still counts when there is no tests/it",
                &["crates/a/tests/one.rs", "crates/a/tests/own.rs"],
                &[("crates/a", "own.rs", "its own process")],
                &[&["crates/a/tests holds 2 test programs"]],
            ),
            (
                "one file and no tests/it is the one program and passes",
                &["crates/a/tests/one.rs"],
                &[],
                &[],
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
            ),
            (
                "helper folders and modules beside tests/it pass",
                &[
                    "crates/a/tests/it/main.rs",
                    "crates/a/tests/it/one.rs",
                    "crates/a/tests/support/mod.rs",
                    "crates/a/tests/fixtures/data.txt",
                ],
                &[],
                &[],
            ),
        ];
        for (name, files, kept, expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            std::fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
            for package in ["crates/a", "crates/b"] {
                std::fs::create_dir_all(root.join(package)).unwrap();
                std::fs::write(root.join(package).join("Cargo.toml"), "[package]\n").unwrap();
            }
            for file in *files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "").unwrap();
            }
            let found = problems(root, kept);
            assert_eq!(found.len(), expected.len(), "{name}: {found:#?}");
            for (message, words) in found.iter().zip(expected.iter()) {
                for word in *words {
                    assert!(message.contains(word), "{name}: {message:?} lacks {word:?}");
                }
            }
        }
    }
}
