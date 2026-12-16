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

// Read the workflow's block-style env maps, not similarly named action or shell inputs.
// Keep the scope: moving a variable to a different step changes who receives it.
fn settings<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<(&'a str, &'a str)> {
    let mut vars = Vec::new();
    let mut scope = "";
    let mut env_indent = None;
    for line in lines {
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let indent = line.len() - text.len();
        if env_indent.is_some_and(|parent| indent > parent) {
            vars.push((scope, text));
            continue;
        }
        if let Some(step) = line.strip_prefix(STEP) {
            scope = step;
        }
        env_indent = None;
        if matches!(indent, 0 | 8 | 14) && text.starts_with("env:") {
            assert_eq!(text, "env:", "expected a block-style env map");
            env_indent = Some(indent);
        }
    }
    vars
}

#[test]
fn declared_environment_detects_drift_without_a_variable_name_list() {
    let fixture = "        env:\n            new_flag: enabled\n            MixedCase: enabled\n        steps:\n            - name: Compile\n              env:\n                  OTHER: value\n              with:\n                  ignored: input";
    let original = mac_settings(fixture.lines());
    assert_eq!(
        original,
        [
            ("", "new_flag: enabled"),
            ("", "MixedCase: enabled"),
            ("Compile", "OTHER: value")
        ]
    );
    for key in ["new_flag", "MixedCase", "OTHER"] {
        let drift = fixture.replace(key, "changed");
        assert_ne!(original, mac_settings(drift.lines()), "{key}");
    }
}

const GATE_SAVE: &str =
    "SAVE_CACHE: ${{ github.event_name == 'push' && github.ref == 'refs/heads/main' }}";
const DOC_PACKAGES: &str = "PACKAGES: ${{ github.event_name == 'push' && '--workspace' || needs.changes.outputs.test_packages }}";
const DOC_REPORT: &str = "DOC_REPORT_DIR: ${{ runner.temp }}/docs-report";

fn mac_settings<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<(&'a str, &'a str)> {
    settings(lines)
        .into_iter()
        .filter(|&(scope, var)| {
            !matches!(
                (scope, var),
                // Save policy, package selection, test partitioning and report probes differ by job.
                (
                    "",
                    GATE_SAVE | "SAVE_CACHE: ${{ github.ref == 'refs/heads/main' }}"
                ) | ("Plan", "EVENT: ${{ github.event_name }}")
                    | (
                        "Build" | "Tests" | "Cache contents",
                        "PACKAGES: ${{ steps.plan.outputs.mac_packages }}"
                    )
                    | (
                        "Why cargo rebuilds" | "Tests",
                        "PACKAGES: ${{ needs.changes.outputs.mac_packages }}"
                    )
                    | (
                        "Cache contents" | "Why cargo rebuilds",
                        "PROBES: aws-lc-sys libsqlite3-sys tokio"
                    )
                    | (
                        "Tests",
                        "PARTITIONS: 2"
                            | "HANDOVER: ${{ needs.changes.outputs.mac_handover }}"
                            | "HANDOVER_FILTER: ${{ needs.changes.outputs.mac_handover_filter }}"
                    )
            )
        })
        .collect()
}

#[test]
fn both_mac_cache_writers_set_up_the_readers_native_build_environment() {
    let gate = workflow("hosted-gate.yml");
    let reader = job_lines(&gate, "mac-crates");
    let inputs = |lines: &[&str], build, build_only: bool| {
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
                let node = step
                    .iter()
                    .any(|s| s.trim_start().starts_with("uses: actions/setup-node@"));
                let mut cache_paths = false;
                for line in step {
                    // The reader installs JS packages; the build-only writer needs only Node.
                    if node {
                        if cache_paths && line.starts_with("                      ") {
                            continue;
                        }
                        cache_paths = line.starts_with("                  cache-dependency-path:");
                        if cache_paths || line.starts_with("                  cache:") {
                            assert!(
                                !build_only,
                                "build-only writer must not cache a store: {line}"
                            );
                            continue;
                        }
                        if line.strip_prefix(STEP)
                            == Some("Install Node, with the pnpm store cache")
                        {
                            inputs.push(format!("{STEP}Install Node"));
                            continue;
                        }
                    }
                    inputs.push(line.split(" #").next().unwrap().to_string());
                }
            }
            inputs.extend(
                step.iter()
                    .filter(|s| {
                        s.contains("$GITHUB_PATH")
                            || (s.contains("$GITHUB_ENV")
                                // Only test execution loads the downloaded PDF library.
                                && s.trim() != r#"echo "PDFIUM_TEST_LIB_DIR=$dir/lib" >> "$GITHUB_ENV""#)
                    })
                    .map(ToString::to_string),
            );
        }
        inputs
    };
    fn global(yml: &str) -> Vec<(&str, &str)> {
        mac_settings(yml.split_once("\njobs:\n").unwrap().0.lines())
    }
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
            mac_settings(job.iter().copied()),
            mac_settings(reader.iter().copied()),
            "{file}: native build variables"
        );
        assert_eq!(
            inputs(&job, "Plan", file == "mac-cache.yml"),
            inputs(&reader, "Why cargo rebuilds", false),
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
                "timeout-minutes: ${{ github.event_name == 'push' && 80 || 50 }}",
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
        for (step, var) in settings(lines.iter().copied())
            .into_iter()
            .chain(settings(gate.split_once("\njobs:\n").unwrap().0.lines()))
        {
            // Only cache policy, package selection and the docs report destination vary.
            if matches!(
                (job, step, var),
                (_, "", GATE_SAVE)
                    | ("lint", "Lint", "EVENT: ${{ github.event_name }}")
                    | ("docs", "Rustdoc", DOC_PACKAGES)
                    | ("docs", "Rustdoc" | "Report docs checkpoints", DOC_REPORT)
                    | (
                        "rust-build",
                        "Build the test archive",
                        "PACKAGES: ${{ needs.changes.outputs.archive_packages }}"
                            | "TEST_PACKAGES: ${{ needs.changes.outputs.test_packages }}"
                    )
            ) {
                continue;
            }
            assert!(
                !var.contains("${{"),
                "{job}: {step}: variable can differ by event: {var}"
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
        .into_iter()
        .filter(|&(_, var)| name != "Rustdoc" || !matches!(var, DOC_PACKAGES | DOC_REPORT))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        step_settings("Rustdoc"),
        step_settings("Prepare docs cache at normalized times"),
        "main's normalized docs build must use the reader's build settings"
    );
}
