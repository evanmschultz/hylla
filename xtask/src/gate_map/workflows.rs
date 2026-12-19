//! Checks shared by the hosted, nightly and Mac cache workflows.

use std::collections::{BTreeMap, BTreeSet};

use super::HOSTED_GATE_WORKFLOW;

const NIGHTLY_WORKFLOW: &str = ".github/workflows/nightly.yml";
const MAC_CACHE_WORKFLOW: &str = ".github/workflows/mac-cache.yml";

/// Each top-level job of the workflow by id, with its lines up to the next job.
fn job_blocks(yml: &str) -> BTreeMap<String, String> {
    let jobs = &yml[yml.find("\njobs:\n").expect("the workflow has jobs")..];
    let mut blocks: BTreeMap<String, String> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in jobs.lines() {
        let header = line
            .strip_prefix("    ")
            .and_then(|l| l.strip_suffix(':'))
            .filter(|l| !l.is_empty() && !l.starts_with(' ') && !l.starts_with('#'));
        if let Some(id) = header {
            current = Some(id.to_owned());
            blocks.insert(id.to_owned(), String::new());
        } else if let Some(block) = current.as_ref().and_then(|id| blocks.get_mut(id)) {
            block.push_str(line);
            block.push('\n');
        }
    }
    blocks
}

/// The job ids one job's `needs:` names.
fn needs(block: &str) -> BTreeSet<String> {
    block
        .lines()
        .find_map(|l| l.trim().strip_prefix("needs:"))
        .map(|n| {
            n.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_hosted_gate_wires_the_plan_to_its_jobs() {
    let root = crate::workspace_root().unwrap();
    let yml = std::fs::read_to_string(root.join(HOSTED_GATE_WORKFLOW)).unwrap();
    let blocks = job_blocks(&yml);
    let gate_needs = needs(&blocks["gate"]);
    for (id, block) in &blocks {
        if id != "gate" {
            assert!(gate_needs.contains(id), "gate does not need {id}");
        }
        for n in needs(block) {
            assert!(blocks.contains_key(&n), "{id} needs {n}, no such job");
        }
    }
    for (id, name) in [
        ("lint", "lint"),
        ("rust-build", "rust build"),
        ("lsp-tools", "lsp tools"),
        (
            "rust-tests",
            "rust tests ${{ matrix.partition }}/${{ strategy.job-total }}",
        ),
        ("frontend", "frontend"),
    ] {
        assert!(blocks[id].contains(&format!("name: {name}\n")), "{id}");
    }
    for key in ["lint", "test", "frontend_static", "frontend_unit"] {
        let line = format!("{key}: ${{{{ steps.plan.outputs.{key} }}}}");
        assert!(
            blocks["changes"].contains(&line),
            "changes does not output {key}"
        );
    }
    assert!(blocks["frontend"].contains(concat!(
        "- name: Frontend static\n",
        "              if: ${{ needs.changes.outputs.frontend_static == 'true' }}"
    )));
    assert!(
        blocks["rust-tests"]
            .contains("partition: ${{ fromJSON(needs.changes.outputs.test_parts) }}")
    );
    assert!(blocks["changes"].contains("test_parts: ${{ steps.plan.outputs.test_parts }}"));
    assert!(
        blocks["rust-tests"].contains(r#"--partition "hash:$PARTITION/$PARTS""#),
        "the Tests step splits by the matrix's own size"
    );
    let changes = &blocks["changes"];
    assert!(changes.contains("frontend_selection: ${{ steps.plan.outputs.frontend_selection }}"));
    let own_guard = changes
        .split_once("if [ -n \"$own\" ]; then")
        .unwrap()
        .1
        .split_once("elif [ \"$EVENT\" = pull_request ]; then")
        .unwrap()
        .0;
    assert!(own_guard.contains(concat!(
            "if [[ \"$(grep '^frontend_selection=' \"$RUNNER_TEMP/plan\")\" != ",
            "'frontend_selection={\"app\":\"full\",\"mobile\":\"full\",\"real_programs\":true}' ]]; then\n",
            "                          echo \"::error::the full plan must run both frontend suites and real-programs\"\n",
            "                          exit 1"
        )));
    let unit_step = blocks["frontend"]
        .split("- name: Run selected frontend tests\n")
        .nth(1)
        .unwrap()
        .split("- name:")
        .next()
        .unwrap();
    for line in [
        "if: ${{ !cancelled() && needs.changes.outputs.frontend_unit == 'true' }}",
        "XTASK_CI_FRONTEND_SELECTION: ${{ needs.changes.outputs.frontend_selection }}",
        "run: cargo xtask ci-job frontend-unit",
    ] {
        assert!(unit_step.lines().any(|l| l.trim() == line), "{line}");
    }
}

/// Pushes and manual runs take the full plan. Only pull requests cancel older runs.
#[test]
fn the_hosted_gate_runs_every_job_on_push_and_cancels_only_pull_requests() {
    let root = crate::workspace_root().unwrap();
    let yml = std::fs::read_to_string(root.join(HOSTED_GATE_WORKFLOW)).unwrap();
    for line in [
        "group: hosted-gate-${{ github.event.pull_request.number || format('{0}-{1}', github.ref, github.event_name) }}",
        "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
        concat!(
            "elif [ \"$EVENT\" = pull_request ]; then\n",
            "                      bash scripts/ci/scope.sh <<< \"$changed\" > \"$RUNNER_TEMP/plan\"\n",
            "                  else\n",
            "                      cargo xtask gate-plan --github-output --event \"$EVENT\" > \"$RUNNER_TEMP/plan\"\n",
            "                  fi",
        ),
    ] {
        assert!(yml.contains(line), "hosted-gate.yml lacks: {line}");
    }
    let cancels: Vec<&str> = yml
        .lines()
        .filter(|l| l.trim_start().starts_with("cancel-in-progress:"))
        .collect();
    assert_eq!(cancels.len(), 1, "one concurrency rule: {cancels:?}");
}

/// A change to CI itself, or a failed diff, must run every job. Other pull requests
/// feed both sides of renames to the path script without narrowing its outputs.
#[test]
fn a_pull_request_that_changes_the_plans_own_code_runs_every_job() {
    let root = crate::workspace_root().unwrap();
    let yml = std::fs::read_to_string(root.join(HOSTED_GATE_WORKFLOW)).unwrap();
    let start = yml
        .find("            - name: Plan\n")
        .expect("the changes job's Plan step");
    let step = &yml[start..];
    let step = &step[..step[1..]
        .find("\n            - name: ")
        .map_or(step.len(), |i| i + 1)];
    let at = |text: &str| {
        step.find(text)
            .unwrap_or_else(|| panic!("the Plan step lacks: {text}"))
    };
    let pattern: String = step
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix("plan_code='")
                .or_else(|| l.strip_prefix("plan_code+='"))
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .collect();
    let read = at(
        "if mb=\"$(git merge-base \"$BASE_SHA\" HEAD)\" && changed=\"$(git diff --name-only --no-renames \"$mb\" HEAD)\"; then",
    );
    let unread = at("own=\"the pull request's changed paths, which git cannot read\"");
    let every = at(
        "cargo xtask gate-plan --github-output --event workflow_dispatch > \"$RUNNER_TEMP/plan\"",
    );
    let check = at("for job in lint test frontend_static frontend_unit deps_security; do");
    let scope = at(r#"bash scripts/ci/scope.sh <<< "$changed" > "$RUNNER_TEMP/plan""#);
    let written = at("cat \"$RUNNER_TEMP/plan\" >> \"$GITHUB_OUTPUT\"");
    assert!(at("plan_code='") < read && read < unread && unread < every);
    assert!(every < check && check < scope && scope < written);
    let guards = &step[step[check..].find("done\n").unwrap() + check + 5
        ..at("if [[ \"$(grep '^frontend_selection='")];
    let dir = tempfile::tempdir().unwrap();
    for (archive, filter, docs, accept) in [
        ("--workspace", "not group(=timing)", "--workspace", true),
        ("xtask", "not group(=timing)", "--workspace", false),
        ("--workspace", "package(=xtask)", "--workspace", false),
        (
            "--workspace\narchive_packages=xtask",
            "not group(=timing)",
            "--workspace",
            false,
        ),
        (
            "--workspace",
            "not group(=timing)\ntest_filter=package(=xtask)",
            "--workspace",
            false,
        ),
        (
            "--workspace",
            "not group(=timing)",
            "--workspace\ntest_packages=xtask",
            false,
        ),
    ] {
        let plan =
            format!("archive_packages={archive}\ntest_filter={filter}\ntest_packages={docs}\n");
        std::fs::write(dir.path().join("plan"), &plan).unwrap();
        let output = std::process::Command::new("bash")
            .args(["-eu", "-c", guards])
            .env("RUNNER_TEMP", dir.path())
            .output()
            .unwrap();
        assert_eq!(output.status.success(), accept, "{plan}");
    }
    let re = |path: &str| grep_finds(&pattern, path);
    for path in [
        ".github/workflows/hosted-gate.yml",
        "scripts/ci/scope.sh",
        "scripts/ci/test_scope.sh",
        ".github/gate-map.json",
    ] {
        assert!(re(path), "{path} is the plan's own code");
    }
    for path in [
        ".cargo/config.toml",
        "xtask/Cargo.toml",
        "xtask/src/gate_map.rs",
        "xtask/src/check_mine.rs",
        "xtask/src/heavy_run.rs",
        "xtask/src/heavy_queue/request.rs",
        "xtask/src/gate_map/hosted_reach.rs",
        "xtask/tests/it/main.rs",
        "xtask/src/gate_map_notes.md",
        "Cargo.lock",
        "docs/constitution/gate.md",
    ] {
        assert!(!re(path), "{path} is not the plan's own code");
    }
}

/// Whether `grep -E` finds `pattern` in `path`, as the step's grep does.
fn grep_finds(pattern: &str, path: &str) -> bool {
    use std::io::Write;
    let mut child = std::process::Command::new("grep")
        .args(["-E", "-q", pattern])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("grep runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{path}\n").as_bytes())
        .unwrap();
    child.wait().unwrap().success()
}

/// A job saves its build cache, and records the commit it was built on, only when its own
/// build or test step passed: a half build recorded as built on its commit makes "Source
/// times" give old times to sources the run never rebuilt, and cargo then tests stale code.
/// Mac-cache and nightly build every macOS package in their shared cache. Nightly can save
/// after a red suite because its build-only step still leaves a whole build.
#[test]
fn a_build_cache_is_saved_only_when_its_jobs_main_step_passed() {
    let root = crate::workspace_root().unwrap();
    // Each saving job, its main step's id, and, when its save runs after a red later step,
    // that step's id and the ids of the steps whose failure holds the save.
    type Saver = (
        &'static str,
        &'static str,
        Option<(&'static str, &'static [&'static str])>,
    );
    let cases: &[(&str, &[Saver])] = &[
        (
            HOSTED_GATE_WORKFLOW,
            &[
                ("changes", "plan", None),
                ("lint", "lint", None),
                ("docs", "rustdoc", None),
                ("rust-build", "build", None),
            ],
        ),
        (
            NIGHTLY_WORKFLOW,
            &[
                ("mac-crates", "build", Some(("tests", &["trim"]))),
                ("mac-tauri", "build", Some(("suites", &["drop", "trim"]))),
            ],
        ),
        (MAC_CACHE_WORKFLOW, &[("mac-crates", "build", None)]),
    ];
    for (workflow, expected) in cases {
        let yml = std::fs::read_to_string(root.join(workflow)).unwrap();
        let (_, jobs) = yml
            .split_once("\njobs:\n")
            .unwrap_or_else(|| panic!("{workflow} has a jobs: block"));
        let mut saving = Vec::new();
        let mut job = "";
        let mut steps: Vec<Vec<&str>> = Vec::new();
        let mut blocks = Vec::new();
        for line in jobs.lines() {
            if line.starts_with("    ") && !line.starts_with("     ") && line.ends_with(':') {
                blocks.push((job, std::mem::take(&mut steps)));
                job = line.trim().trim_end_matches(':');
            } else if line.trim_start().starts_with("- name: ") {
                steps.push(vec![line]);
            } else if let Some(step) = steps.last_mut() {
                step.push(line);
            }
        }
        blocks.push((job, steps));
        for (job, steps) in &blocks {
            let has = |step: &Vec<&str>, text: &str| step.iter().any(|l| l.contains(text));
            if !steps.iter().any(|s| has(s, "uses: actions/cache/save@")) {
                assert!(
                    !steps.iter().any(|s| has(s, "> target/.ci-cache-marker")),
                    "{workflow}: job {job} records a built commit and saves no cache"
                );
                continue;
            }
            saving.push(*job);
            let Some((_, id, after_red)) = expected.iter().find(|(j, _, _)| j == job) else {
                panic!("{workflow}: job {job} saves a cache and names no main step here");
            };
            assert!(
                steps.iter().any(|s| has(s, &format!("id: {id}"))),
                "{workflow}: job {job} has no step with id {id}"
            );
            if let Some((_, before_save)) = after_red {
                let main = steps.iter().find(|s| has(s, &format!("id: {id}"))).unwrap();
                let nextest: Vec<&&str> = main
                    .iter()
                    .filter(|l| l.contains("cargo nextest run"))
                    .collect();
                assert!(
                    !nextest.is_empty() && nextest.iter().all(|l| l.contains("--no-run")),
                    "{workflow}: job {job}'s step {id} must only build, so its success says \
                     nothing of the tests: {nextest:?}"
                );
                for before in *before_save {
                    assert!(
                        steps.iter().any(|s| has(s, &format!("id: {before}"))),
                        "{workflow}: job {job} has no step with id {before}"
                    );
                }
            }
            let (status, unfailed) = match after_red {
                Some((_, before_save)) => (
                    "!cancelled() && ",
                    before_save
                        .iter()
                        .map(|s| format!("steps.{s}.outcome != 'failure' && "))
                        .collect::<String>(),
                ),
                None => ("", String::new()),
            };
            for step in steps {
                // Downloads do not record any crate as built. Only target/ and its
                // commit marker need the whole-workspace guard.
                let build_state = step.iter().any(|line| line.trim() == "target/")
                    || has(step, "> target/.ci-cache-marker");
                let scope = if *job == "rust-build" && build_state {
                    "steps.build.outputs.workspace == 'true' && "
                } else {
                    ""
                };
                let id = if *job == "docs" && has(step, "uses: actions/cache/save@") {
                    "prepare_docs"
                } else {
                    id
                };
                let guard = format!(
                    "if: ${{{{ {status}steps.{id}.outcome == 'success' && {unfailed}{scope}env.SAVE_CACHE == 'true' }}}}"
                );
                if has(step, "uses: actions/cache/save@") || has(step, "> target/.ci-cache-marker")
                {
                    assert!(
                        has(step, &guard),
                        "{workflow}: job {job}, step {:?}, lacks: {guard}",
                        step[0].trim()
                    );
                    if let Some((tests, _)) = after_red {
                        assert!(
                            !has(step, &format!("steps.{tests}.")),
                            "{workflow}: job {job}, step {:?}, waits on the tests' outcome",
                            step[0].trim()
                        );
                    }
                }
            }
        }
        let named: Vec<&str> = expected.iter().map(|(j, _, _)| *j).collect();
        assert_eq!(
            saving, named,
            "{workflow}: the jobs that save a build cache"
        );
    }
}

/// The steps of `job` in `yml`, each as its lines from its `- name:` line on.
fn job_steps<'a>(yml: &'a str, job: &str) -> Vec<Vec<&'a str>> {
    let (_, rest) = yml
        .split_once(&format!("\n    {job}:\n"))
        .unwrap_or_else(|| panic!("no job {job}"));
    let mut steps: Vec<Vec<&str>> = Vec::new();
    for line in rest.lines() {
        if line.starts_with("    ") && !line.starts_with("     ") && line.ends_with(':') {
            break;
        }
        if line.trim_start().starts_with("- name: ") {
            steps.push(vec![line]);
        } else if let Some(step) = steps.last_mut() {
            step.push(line);
        }
    }
    steps
}

/// When the nightly `mac-tauri` job's suites did not pass, it drops, before the save, what
/// they build at run time and its Build step does not, so no half-run build is recorded as
/// built on the commit: the pty daemon tests' `protocol-test` folder. The step runs after a red
/// suite only, and removes exactly that folder.
#[test]
fn the_nightly_mac_tauri_job_drops_what_its_suites_build_before_a_save() {
    let root = crate::workspace_root().unwrap();
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    assert!(
        read("app/src-tauri/src/modules/pty/daemon.rs").contains("target.join(\"protocol-test\")"),
        "the pty daemon tests build somewhere else than protocol-test"
    );
    let nightly = read(NIGHTLY_WORKFLOW);
    let steps = job_steps(&nightly, "mac-tauri");
    let drops: Vec<&Vec<&str>> = steps
        .iter()
        .filter(|s| s.iter().any(|l| l.trim() == "id: drop"))
        .collect();
    assert_eq!(drops.len(), 1, "mac-tauri: one drop step");
    let lines: Vec<&str> = drops[0].iter().map(|l| l.trim()).collect();
    let guard = "if: ${{ !cancelled() && steps.build.outcome == 'success' && \
                 steps.suites.outcome != 'success' && env.SAVE_CACHE == 'true' }}";
    assert!(lines.contains(&guard), "mac-tauri: {lines:?} lacks {guard}");
    let run = "run: rm -rf app/src-tauri/target/protocol-test";
    assert!(lines.contains(&run), "mac-tauri: {lines:?} lacks {run}");
    let at = |id: &str| {
        steps
            .iter()
            .position(|s| s.iter().any(|l| l.trim() == format!("id: {id}")))
            .unwrap_or_else(|| panic!("mac-tauri: no step {id}"))
    };
    let save = steps
        .iter()
        .position(|s| s.iter().any(|l| l.contains("uses: actions/cache/save@")))
        .unwrap();
    assert!(
        at("suites") < at("drop") && at("drop") < save,
        "mac-tauri: the drop runs after the suites and before the save"
    );
}

/// Each stand-in program is a found binary (`src/bin/<name>.rs`) of exactly one package under
/// `crates/`, and that package keeps integration tests of its own (`tests/it/main.rs`) with
/// neither `autobins = false` nor `autotests = false` in its manifest. Cargo builds a
/// package's binaries only for that package's own integration tests, so this is why the hosted
/// gate's nextest archive holds each stand-in, which a partition under `TEST_PROGRAMS_PREBUILT`
/// takes from it as it is.
#[test]
fn every_stand_in_is_a_binary_of_one_package_whose_own_tests_put_it_in_the_archive() {
    let root = crate::workspace_root().unwrap();
    let crates: Vec<std::path::PathBuf> = std::fs::read_dir(root.join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("Cargo.toml").is_file())
        .collect();
    for name in hylla_test_support::STAND_INS {
        let holders: Vec<&std::path::PathBuf> = crates
            .iter()
            .filter(|p| p.join(format!("src/bin/{name}.rs")).is_file())
            .collect();
        assert_eq!(
            holders.len(),
            1,
            "stand-in {name}: {holders:?} hold src/bin/{name}.rs; exactly one package must, \
             or the hosted archive holds no single program by that name"
        );
        let package = holders[0].strip_prefix(&root).unwrap().display();
        assert!(
            holders[0].join("tests/it/main.rs").is_file(),
            "stand-in {name}: {package} has no tests/it/main.rs, so cargo builds none of its \
             binaries for the hosted archive and a partition finds no {name}"
        );
        let manifest = std::fs::read_to_string(holders[0].join("Cargo.toml")).unwrap();
        let flat: String = manifest.chars().filter(|c| !c.is_whitespace()).collect();
        for key in ["autobins", "autotests"] {
            assert!(
                !flat.contains(&format!("{key}=false")),
                "stand-in {name}: {package}/Cargo.toml sets {key} = false, so cargo does not \
                 find its binaries or its tests by their folders and the hosted archive \
                 lacks {name}"
            );
        }
    }
}

/// Build the stand-ins before tests so the cache holds them and tests need not compile them.
#[test]
fn nightly_mac_crates_builds_the_stand_ins_before_the_tests() {
    let root = crate::workspace_root().unwrap();
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    let has_id = |s: &Vec<&str>, id: &str| s.iter().any(|l| l.trim() == format!("id: {id}"));

    let nightly = read(NIGHTLY_WORKFLOW);
    let steps = job_steps(&nightly, "mac-crates");
    assert!(
        !steps.iter().any(|s| has_id(s, "drop")),
        "nightly mac-crates: no drop step"
    );
    let build = steps
        .iter()
        .find(|s| has_id(s, "build"))
        .expect("nightly mac-crates: a Build step");
    let at = |want: &dyn Fn(&str) -> bool| {
        build
            .iter()
            .position(|l| want(l.trim()))
            .unwrap_or_else(|| panic!("nightly mac-crates: its Build step lacks a line: {build:?}"))
    };
    let tests_built = at(&|l| {
        l.starts_with("cargo nextest run --locked --all-features") && l.ends_with("--no-run")
    });
    let stand_ins_built = at(&|l| l == "cargo xtask stand-ins");
    assert!(
        build
            .iter()
            .any(|l| l.contains("PACKAGES: ${{ steps.plan.outputs.mac_packages }}"))
            && tests_built < stand_ins_built,
        "nightly mac-crates: the Build step builds the plan's macOS packages' tests, then the \
         stand-ins: {build:?}"
    );
}

/// Mac-cache and nightly can reuse each other's builds only when they use the same package
/// list, cache steps and Cargo settings.
#[test]
fn the_push_saver_of_the_mac_crates_cache_builds_and_saves_as_the_nightly_does() {
    let root = crate::workspace_root().unwrap();
    let read = |w: &str| std::fs::read_to_string(root.join(w)).unwrap();
    let (nightly, push) = (read(NIGHTLY_WORKFLOW), read(MAC_CACHE_WORKFLOW));
    let body = |yml: &str, workflow: &str, name: &str| -> Vec<String> {
        let steps = job_steps(yml, "mac-crates");
        let step = steps
            .iter()
            .find(|s| s[0].trim() == format!("- name: {name}"))
            .unwrap_or_else(|| panic!("{workflow}'s mac-crates has no step {name:?}"));
        step[1..]
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("if: "))
            .map(str::to_owned)
            .collect()
    };
    for name in [
        "Restore the build cache",
        "Source times",
        "Build",
        "Trim before the save",
        "Record the built commit",
        "Save the build cache",
    ] {
        assert_eq!(
            body(&push, MAC_CACHE_WORKFLOW, name),
            body(&nightly, NIGHTLY_WORKFLOW, name),
            "step {name:?} differs between mac-cache.yml and the nightly"
        );
    }
    assert!(
        body(&push, MAC_CACHE_WORKFLOW, "Plan").contains(
            &"cargo xtask gate-plan --github-output --event workflow_dispatch > \"$RUNNER_TEMP/plan\""
                .to_owned()
        ),
        "mac-cache.yml plans every macOS package, as a run by hand does"
    );
    let cargo_env = |yml: &str| -> Vec<String> {
        let (_, rest) = yml.split_once("\nenv:\n").expect("a workflow env block");
        let (block, _) = rest.split_once("\njobs:\n").expect("a jobs block");
        block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("SAVE_CACHE:"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        cargo_env(&push),
        cargo_env(&nightly),
        "mac-cache.yml's env differs from nightly.yml's"
    );
}
