//! Build-cache writers and PR readers must give native build scripts the same tool environment.

fn workflow(file: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.github/workflows")
            .join(file),
    )
    .unwrap()
}

// Keep indentation: an `if:` on an action and an `if` in its shell do different things.
fn job_lines<'a>(yml: &'a str, job: &str) -> Vec<&'a str> {
    yml.split_once(&format!("\n    {job}:\n"))
        .unwrap_or_else(|| panic!("missing job {job}"))
        .1
        .lines()
        .filter(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
        .take_while(|s| s.starts_with("        "))
        .collect()
}

const STEP: &str = "            - name: ";

fn before<'a>(lines: &'a [&'a str], step: &str) -> &'a [&'a str] {
    let end = lines
        .iter()
        .position(|s| s.strip_prefix(STEP) == Some(step))
        .unwrap_or_else(|| panic!("missing step {step}"));
    &lines[..end]
}

fn native_setting(name: &str) -> bool {
    name.starts_with("CARGO_")
        || name.starts_with("RUST")
        || name.starts_with("CMAKE_")
        || name.starts_with("PKG_CONFIG")
        || matches!(
            name,
            "PATH"
                | "CC"
                | "CXX"
                | "AR"
                | "CFLAGS"
                | "CXXFLAGS"
                | "SDKROOT"
                | "MACOSX_DEPLOYMENT_TARGET"
                | "LIBRARY_PATH"
                | "LD_LIBRARY_PATH"
        )
}

fn settings<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    lines
        .filter(|line| {
            line.trim().split_once(':').is_some_and(|(key, _)| {
                key.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                    && native_setting(key)
            })
        })
        .collect()
}

#[test]
fn both_mac_cache_writers_set_up_the_readers_native_build_environment() {
    let gate = workflow("hosted-gate.yml");
    let reader = job_lines(&gate, "mac-crates");
    let inputs = |lines: &[&str], build| {
        let mut inputs = Vec::new();
        let prefix = before(lines, build);
        for step in prefix.chunk_by(|_, b| !b.starts_with(STEP)) {
            if step.iter().any(|line| {
                [
                    "dtolnay/rust-toolchain@",
                    "taiki-e/install-action@",
                    "actions/setup-python@",
                    "actions/setup-node@",
                    "pnpm/action-setup@",
                ]
                .iter()
                .any(|action| {
                    line.trim_start()
                        .strip_prefix("uses: ")
                        .is_some_and(|v| v.starts_with(action))
                })
            }) || step
                .first()
                .is_some_and(|line| line.strip_prefix(STEP) == Some("Switch pnpm to its pin"))
            {
                inputs.extend(
                    step.iter()
                        .map(|line| line.split(" #").next().unwrap().to_string()),
                );
            }
            inputs.extend(
                step.iter()
                    .filter(|s| {
                        s.contains("$GITHUB_PATH")
                            || (s.contains("$GITHUB_ENV")
                                && !s.contains("PDFIUM_TEST_LIB_DIR=$dir/lib"))
                    })
                    .map(ToString::to_string),
            );
        }
        inputs
    };
    let global = |yml: &str| -> Vec<String> {
        settings(
            yml.split_once("\nenv:\n")
                .unwrap()
                .1
                .split_once("\njobs:\n")
                .unwrap()
                .0
                .lines(),
        )
        .into_iter()
        .map(str::to_owned)
        .collect()
    };
    for file in ["mac-cache.yml", "nightly.yml"] {
        let writer = workflow(file);
        let job = job_lines(&writer, "mac-crates");
        let runner = |lines: &[&str]| {
            lines
                .iter()
                .find(|s| s.trim_start().starts_with("runs-on:"))
                .unwrap()
                .to_string()
        };
        assert_eq!(runner(&job), runner(&reader), "{file}: runner image");
        assert_eq!(
            global(&writer),
            global(&gate),
            "{file}: workflow environment"
        );
        assert_eq!(
            settings(job.iter().copied()),
            settings(reader.iter().copied()),
            "{file}: native build variables"
        );
        assert_eq!(
            inputs(&job, "Plan"),
            inputs(&reader, "Why cargo rebuilds"),
            "{file}: native tool setup before the first Cargo build"
        );
    }
}

#[test]
fn linux_cache_writers_and_readers_share_setup_even_when_package_scope_differs() {
    let gate = workflow("hosted-gate.yml");
    // The jobs share one definition across events. An event guard in their setup would
    // silently give a main build a different environment from the PR which restores it.
    for (job, build) in [
        ("docs", "Rustdoc"),
        ("lint", "Lint"),
        ("rust-build", "Build the test archive"),
    ] {
        let lines = job_lines(&gate, job);
        let prefix = before(&lines, build);
        let (_, steps) = prefix.split_at(prefix.iter().position(|s| s.starts_with(STEP)).unwrap());
        for step in steps.chunk_by(|_, b| !b.starts_with(STEP)) {
            // The docs cache has an intentional PR-only fallback to lint's cache.
            for line in step.iter().filter(|s| {
                !s.trim_start()
                    .starts_with("${{ github.event_name == 'pull_request' && format('rust-v1-lint-")
            }) {
                assert!(
                    ![
                        "github.event",
                        "github.ref",
                        "GITHUB_EVENT",
                        "GITHUB_REF",
                        "SAVE_CACHE",
                        "needs.changes.outputs"
                    ]
                    .iter()
                    .any(|v| line.contains(v)),
                    "{job}: event-dependent setup: {line}"
                );
            }
        }
        // Selection and reporting may differ; a second event-dependent build flag may not.
        let build_step = lines[prefix.len() + 1..]
            .iter()
            .take_while(|s| !s.starts_with(STEP));
        let branches: Vec<_> = build_step
            .map(|line| line.trim())
            .filter(|line| {
                [
                    "github.event",
                    "github.ref",
                    "GITHUB_EVENT",
                    "GITHUB_REF",
                    "$EVENT",
                    "SAVE_CACHE",
                ]
                .iter()
                .any(|key| line.contains(key))
            })
            .collect();
        let allowed: &[&str] = match job {
            "docs" => &[
                "PACKAGES: ${{ github.event_name == 'push' && '--workspace' || needs.changes.outputs.test_packages }}",
            ],
            "lint" => &[
                "EVENT: ${{ github.event_name }}",
                "if [ \"$EVENT\" = pull_request ] || [ \"$SAVE_CACHE\" = true ]; then",
            ],
            "rust-build" => &["if [[ $SAVE_CACHE == true ]]; then PACKAGES=--workspace; fi"],
            _ => unreachable!(),
        };
        assert_eq!(branches, allowed, "{job}: event-dependent build inputs");
        for var in settings(
            lines
                .iter()
                .copied()
                .chain(gate.split_once("\njobs:\n").unwrap().0.lines()),
        ) {
            assert!(
                !var.contains("${{"),
                "{job}: variable can differ by event: {var}"
            );
        }
    }
    let docs = job_lines(&gate, "docs");
    let step_settings = |name: &str| {
        let at = before(&docs, name).len();
        settings(
            docs[at + 1..]
                .iter()
                .copied()
                .take_while(|s| !s.starts_with(STEP)),
        )
    };
    assert_eq!(
        step_settings("Rustdoc"),
        step_settings("Prepare docs cache at normalized times"),
        "main's normalized docs build must use the reader's build settings"
    );
}
