//! A workflow COMMAND step, end to end: a real engine, real `settings.db` and `audit.db`, the real
//! spawn engine and step cache, and real tiny programs.
//!
//! Each test owns one data dir. The agent spawner below is never called: every definition here
//! holds command steps only, and a call to it fails the run loudly.

use std::path::Path;
use std::sync::Arc;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, DataDirs, Layer, resolve_data_dirs};
use hylla_runtime::RuntimeError;
use hylla_runtime::command_step::resolve_commands;
use hylla_settings::{CommandDefinition, CommandPolicy, SettingsDb};
use hylla_workflow::engine::RunAdmission;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, Arm, CancelToken,
    DEFINITION_SCHEMA_VERSION, Edge, Engine, EngineError, EventEmitter, Graph, Inputs,
    ItemExhausted, ItemRetry, Node, RetryPolicy, RunSpec, RunStart, RunStatus, Selector, StepCache,
    WorkflowDefinition,
};
use serde_json::Value;
use tempfile::TempDir;

const WF: &str = "wf-command-step-7d21";

/// Refuses every agent spawn: a definition of command steps never reaches it.
struct NoAgents;

impl AgentSpawner for NoAgents {
    async fn spawn(
        &self,
        req: AgentSpawnRequest,
        _cancel: CancelToken,
    ) -> Result<AgentOutcome, AgentSpawnError> {
        Err(AgentSpawnError::Spawn(format!(
            "step {:?} reached the agent spawner in a command-only definition",
            req.step_key
        )))
    }
}

struct Admitted {
    run_id: String,
    definition: WorkflowDefinition,
}

impl RunAdmission for Admitted {
    fn run_id(&self) -> &str {
        &self.run_id
    }
    fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }
    fn artifact_id(&self) -> &str {
        "github.com/hylla/command-step-artifact"
    }
    fn branch(&self) -> &str {
        "main"
    }
    fn snapshot(&self) -> i64 {
        1
    }
}

struct Fixture {
    tmp: TempDir,
    dirs: DataDirs,
    settings: SettingsDb,
    audit: AuditDb,
    emitter: Arc<EventEmitter>,
}

impl Fixture {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            tmp.path().join("data").to_str().expect("utf8").to_owned(),
        ))));
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("data root");
        let settings = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("settings.db");
        let audit = AuditDb::open(
            &dirs.audit_db().path,
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("audit.db");
        let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));
        Self {
            tmp,
            dirs,
            settings,
            audit,
            emitter,
        }
    }

    fn path(&self, name: &str) -> String {
        self.tmp
            .path()
            .join(name)
            .to_str()
            .expect("utf8")
            .to_owned()
    }

    async fn save(&self, id: &str, argv: &[&str]) {
        self.settings
            .command_def_upsert(&CommandDefinition {
                id: id.to_owned(),
                argv: argv.iter().map(|a| (*a).to_owned()).collect(),
                cwd: self.tmp.path().to_str().expect("utf8").into(),
                env_names: Vec::new(),
            })
            .await
            .expect("save the command");
    }

    /// Drives `definition` as `run_id` with the commands it names resolved from `settings.db`.
    async fn drive(&self, run_id: &str, definition: WorkflowDefinition) -> hylla_workflow::Driven {
        let commands = resolve_commands(
            &self.settings,
            &definition,
            self.audit.clone(),
            self.dirs.command_output().path.into_string(),
            2,
        )
        .await
        .expect("resolve commands")
        .expect("the definition names a command");
        let engine = Engine::new(
            NoAgents,
            StepCache::new(self.dirs.step_cache().path.into_std_path_buf()),
            self.emitter.clone(),
            4,
            // A run-wide retry the command step must NOT use.
            RetryPolicy {
                max_retries: 5,
                base_backoff_ms: 1,
                max_backoff_ms: 1,
            },
        )
        .with_commands(Arc::new(commands));
        let admitted = Admitted {
            run_id: run_id.to_owned(),
            definition,
        };
        engine
            .drive(RunSpec::admitted(&admitted, 7), CancelToken::new())
            .await
    }
}

fn command(id: &str, saved: &str, timeout_ms: u64, retry: Option<ItemRetry>) -> Node {
    Node::Command {
        id: id.to_owned(),
        command: saved.to_owned(),
        inputs: Inputs::new(),
        timeout_ms: Some(timeout_ms),
        retry,
    }
}

fn definition(nodes: Vec<Node>, edges: Vec<Edge>) -> WorkflowDefinition {
    WorkflowDefinition {
        id: WF.to_owned(),
        name: "Command step".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph { nodes, edges },
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
    }
}

/// `check` runs `saved`; a conditional then takes its pass arm when `check.passed` is true and
/// its default arm otherwise.
fn branch_on(saved: &str) -> WorkflowDefinition {
    let mut inputs = Inputs::new();
    inputs.insert(
        "p".to_owned(),
        Selector {
            step: "check".to_owned(),
            field: Some("passed".to_owned()),
        },
    );
    let arm = |predicate: Option<&str>, id: &str| Arm {
        predicate: predicate.map(str::to_owned),
        hook_kind: None,
        body: Graph {
            nodes: vec![command(id, "say", 10_000, None)],
            edges: Vec::new(),
        },
    };
    definition(
        vec![
            command("check", saved, 10_000, None),
            Node::Conditional {
                id: "branch".to_owned(),
                inputs,
                arms: vec![
                    arm(Some("hylla.input.p === true"), "on_pass"),
                    arm(None, "on_fail"),
                ],
            },
        ],
        vec![Edge {
            from: "check".to_owned(),
            to: "branch".to_owned(),
        }],
    )
}

fn lines(path: &str) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

#[tokio::test]
async fn a_non_zero_exit_completes_the_step_and_takes_the_fail_arm() {
    let f = Fixture::new().await;
    f.save("fails", &["/usr/bin/false"]).await;
    f.save("say", &["/bin/echo", "arm ran"]).await;

    let driven = f.drive("run-fail-arm", branch_on("fails")).await;
    let report = driven.result.expect("a non-zero exit is no engine error");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    let check = &report.output["check"];
    assert_eq!(check["passed"], Value::Bool(false));
    assert_eq!(check["exit_code"], Value::from(1));
    assert_eq!(check["timed_out"], Value::Bool(false));
    let branch = report.output["branch"].as_object().expect("arm output");
    assert!(branch.contains_key("on_fail"), "{branch:?}");
    assert!(!branch.contains_key("on_pass"), "{branch:?}");
}

#[tokio::test]
async fn a_zero_exit_passes_and_takes_the_pass_arm() {
    let f = Fixture::new().await;
    f.save("echoes", &["/bin/echo", "hello"]).await;
    f.save("say", &["/bin/echo", "arm ran"]).await;

    let report = f
        .drive("run-pass-arm", branch_on("echoes"))
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    let check = &report.output["check"];
    assert_eq!(check["passed"], Value::Bool(true));
    assert_eq!(check["exit_code"], Value::from(0));
    assert_eq!(check["stdout"]["bytes"], Value::from(6));
    let branch = report.output["branch"].as_object().expect("arm output");
    assert!(branch.contains_key("on_pass"), "{branch:?}");

    // The stdout file holds what the program wrote, under the command-output folder.
    let id = check["stdout"]["id"].as_str().expect("stdout id");
    let file = f.dirs.command_output().path.join(id);
    assert_eq!(
        std::fs::read(file.as_std_path()).expect("stdout file"),
        b"hello\n"
    );

    // One audit row per command run, as a command.
    let rows = f
        .audit
        .runs_by_workflow_run("run-pass-arm", None)
        .await
        .expect("audit read")
        .items;
    assert_eq!(rows.len(), 2, "check and its arm: {rows:?}");
    for row in &rows {
        assert_eq!(row.run_kind, "command");
        assert_eq!(row.workflow_id.as_deref(), Some(WF));
        assert!(
            row.applied_deny_json.is_some(),
            "the applied policy is recorded"
        );
    }
    let check_row = rows
        .iter()
        .find(|r| r.step_key.as_deref() == Some("check"))
        .expect("check row");
    assert_eq!(check_row.output_bytes, Some(6));
    assert_eq!(check_row.outcome, "ok");
    assert_eq!(
        check_row.transcript_xxh64,
        check["stdout"]["xxh64"].as_str().expect("hash")
    );
}

#[tokio::test]
async fn a_timeout_completes_the_step_as_timed_out() {
    let f = Fixture::new().await;
    f.save("sleeps", &["/bin/sleep", "5"]).await;

    let started = std::time::Instant::now();
    let report = f
        .drive(
            "run-timeout",
            definition(vec![command("nap", "sleeps", 200, None)], Vec::new()),
        )
        .await
        .result
        .expect("run");
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(report.output["nap"]["timed_out"], Value::Bool(true));
    assert_eq!(report.output["nap"]["passed"], Value::Bool(false));
    assert_eq!(report.output["nap"]["exit_code"], Value::Null);
}

#[tokio::test]
async fn a_resumed_run_does_not_run_a_completed_command_again() {
    let f = Fixture::new().await;
    let counter = f.path("counter.txt");
    f.save(
        "counts",
        &["/bin/sh", "-c", "echo ran >> \"$1\"", "sh", &counter],
    )
    .await;
    let def = definition(vec![command("count", "counts", 10_000, None)], Vec::new());

    let first = f
        .drive("run-resume", def.clone())
        .await
        .result
        .expect("first");
    assert_eq!(first.status, RunStatus::Completed, "{:?}", first.error);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let second = f.drive("run-resume", def).await.result.expect("second");
    assert_eq!(second.status, RunStatus::Completed, "{:?}", second.error);
    assert_eq!(lines(&counter), 1, "the cached step ran again");
    assert_eq!(first.output, second.output);
}

#[tokio::test]
async fn an_unsaved_command_is_refused_before_the_run_starts() {
    let f = Fixture::new().await;
    let def = definition(vec![command("x", "never-saved", 1000, None)], Vec::new());
    let err = resolve_commands(
        &f.settings,
        &def,
        f.audit.clone(),
        f.dirs.command_output().path.into_string(),
        1,
    )
    .await
    .err()
    .expect("an unsaved command is refused");
    assert!(
        matches!(&err, RuntimeError::UnsavedCommand { step, command }
            if step == "x" && command == "never-saved"),
        "{err:?}"
    );

    // An engine with no command runner refuses the run at its door, before `run_started`.
    let engine = Engine::new(
        NoAgents,
        StepCache::new(f.dirs.step_cache().path.into_std_path_buf()),
        f.emitter.clone(),
        1,
        RetryPolicy::none(),
    );
    let admitted = Admitted {
        run_id: "run-no-runner".to_owned(),
        definition: def,
    };
    let driven = engine
        .drive(RunSpec::admitted(&admitted, 7), CancelToken::new())
        .await;
    assert_eq!(driven.start, RunStart::NotStarted);
    assert!(
        matches!(&driven.result, Err(EngineError::NoCommandRunner { step }) if step == "x"),
        "{:?}",
        driven.result
    );
}

#[tokio::test]
async fn a_denied_program_is_refused_by_name() {
    let f = Fixture::new().await;
    f.save("fails", &["/usr/bin/false"]).await;
    f.settings
        .command_policy_set(&CommandPolicy {
            deny: vec!["false".to_owned()],
        })
        .await
        .expect("declare the policy");
    let def = definition(vec![command("x", "fails", 1000, None)], Vec::new());
    let err = resolve_commands(
        &f.settings,
        &def,
        f.audit.clone(),
        f.dirs.command_output().path.into_string(),
        1,
    )
    .await
    .err()
    .expect("a denied program is refused");
    assert!(
        matches!(&err, RuntimeError::CommandDenied { step, command, program }
            if step == "x" && command == "fails" && program == "/usr/bin/false"),
        "{err:?}"
    );
}

/// A command that writes one line per attempt, then fails.
async fn failing_counter(f: &Fixture, name: &str) -> String {
    let counter = f.path(name);
    f.save(
        name,
        &[
            "/bin/sh",
            "-c",
            "echo try >> \"$1\"; exit 3",
            "sh",
            &counter,
        ],
    )
    .await;
    counter
}

#[tokio::test]
async fn item_retry_governs_attempts_and_the_run_wide_policy_does_not() {
    let f = Fixture::new().await;

    // Absent: one attempt, and the step completes with passed:false.
    let once = failing_counter(&f, "once").await;
    let report = f
        .drive(
            "run-retry-absent",
            definition(vec![command("s", "once", 10_000, None)], Vec::new()),
        )
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(lines(&once), 1, "no declared retry is one attempt");
    assert_eq!(report.output["s"]["passed"], Value::Bool(false));

    // Release: every declared attempt, then the step completes with the last result.
    let released = failing_counter(&f, "released").await;
    let retry = ItemRetry {
        max_retries: 2,
        on_exhausted: ItemExhausted::Release,
    };
    let report = f
        .drive(
            "run-retry-release",
            definition(
                vec![command("s", "released", 10_000, Some(retry))],
                Vec::new(),
            ),
        )
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(lines(&released), 3);
    assert_eq!(report.output["s"]["exit_code"], Value::from(3));

    // Fail step: every declared attempt, then the step fails the run.
    let failed = failing_counter(&f, "failed").await;
    let retry = ItemRetry {
        max_retries: 1,
        on_exhausted: ItemExhausted::FailStep,
    };
    let report = f
        .drive(
            "run-retry-fail",
            definition(
                vec![command("s", "failed", 10_000, Some(retry))],
                Vec::new(),
            ),
        )
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Failed);
    assert_eq!(lines(&failed), 2);
    let error = report.error.expect("failure detail");
    assert!(
        error.contains('s') && error.contains("exit code 3"),
        "{error}"
    );
}

/// A pass after a retry is named, never silent: the step's result and the audit row of its last
/// attempt carry how many attempts ran and how each one ended.
#[tokio::test]
async fn a_pass_on_retry_names_every_attempt_in_the_result_and_the_audit() {
    let f = Fixture::new().await;
    // Fails while the marker is absent, leaving it behind; passes once it is there.
    let marker = f.path("flaky.marker");
    f.save(
        "flaky",
        &[
            "/bin/sh",
            "-c",
            "if [ -e \"$1\" ]; then exit 0; fi; : > \"$1\"; exit 4",
            "sh",
            &marker,
        ],
    )
    .await;
    let retry = ItemRetry {
        max_retries: 2,
        on_exhausted: ItemExhausted::FailStep,
    };
    let report = f
        .drive(
            "run-pass-on-retry",
            definition(vec![command("s", "flaky", 10_000, Some(retry))], Vec::new()),
        )
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    let step = &report.output["s"];
    assert_eq!(step["passed"], Value::Bool(true));
    assert_eq!(step["exit_code"], Value::from(0));
    assert_eq!(step["attempts"], Value::from(2), "{step}");
    let log = serde_json::json!([
        {"passed": false, "timed_out": false},
        {"passed": true, "timed_out": false},
    ]);
    assert_eq!(step["attempt_log"], log, "{step}");

    // One audit row per attempt; the last one names both.
    let rows = f
        .audit
        .runs_by_workflow_run("run-pass-on-retry", None)
        .await
        .expect("audit read")
        .items;
    assert_eq!(rows.len(), 2, "{rows:?}");
    let usages: Vec<Value> = rows
        .iter()
        .map(|r| serde_json::from_str(&r.usage_json).expect("usage json"))
        .collect();
    let first = usages
        .iter()
        .find(|u| u["attempts"] == 1)
        .expect("the first attempt's row");
    assert_eq!(first["attempt_log"], serde_json::json!([log[0].clone()]));
    assert_eq!(first["exit_code"], Value::from(4));
    let last = usages
        .iter()
        .find(|u| u["attempts"] == 2)
        .expect("the last attempt's row");
    assert_eq!(last["attempt_log"], log);
    assert_eq!(last["exit_code"], Value::from(0));
}

/// No byte of `needle` in `path` or its journal.
fn absent_from(path: &Path, needle: &str) {
    for file in [path.to_path_buf(), path.with_extension("db-wal")] {
        if let Ok(bytes) = std::fs::read(&file) {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{} holds the env value",
                file.display()
            );
        }
    }
}

/// Every regular file under `dir`, at any depth; an absent dir holds none.
fn files_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Env VALUES reach the program and nothing else: never the spawned argv, never `settings.db`,
/// never `audit.db`, never the output files or step cache, never the step's result.
#[tokio::test]
async fn an_env_value_never_lands_in_argv_or_audit() {
    // A process-wide variable only this test reads.
    const NAME: &str = "HYLLA_CMDSTEP_MARKER";
    const VALUE: &str = "cmdstep-env-value-9f3be17a";
    // SAFETY: nextest runs each test in its own process, and this one sets the variable before
    // it starts any thread of its own.
    unsafe { std::env::set_var(NAME, VALUE) };

    let f = Fixture::new().await;
    let seen = f.path("seen.txt");
    let spawned_argv = f.path("argv.txt");
    let spawned_env = f.path("env.txt");
    // The program records the argv and the environment it was really given, then writes one
    // line to each stream so both output files have bytes to search.
    let script = format!(
        "printf %s \"${NAME}\" > \"$1\"; printf '%s\\n' \"$0\" \"$@\" > \"$2\"; \
         env > \"$3\"; echo out; echo err >&2"
    );
    let argv = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        script,
        "sh".to_owned(),
        seen.clone(),
        spawned_argv.clone(),
        spawned_env.clone(),
    ];
    f.settings
        .command_def_upsert(&CommandDefinition {
            id: "uses-env".to_owned(),
            argv: argv.clone(),
            cwd: f.tmp.path().to_str().expect("utf8").into(),
            env_names: vec![NAME.to_owned()],
        })
        .await
        .expect("save");
    let report = f
        .drive(
            "run-env",
            definition(vec![command("e", "uses-env", 10_000, None)], Vec::new()),
        )
        .await
        .result
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(report.output["e"]["passed"], Value::Bool(true));
    // Control: the program did receive the value.
    assert_eq!(std::fs::read_to_string(&seen).expect("seen"), VALUE);

    // The argv the process really ran with is the saved argv, with no value spliced in.
    let ran_with: Vec<String> = std::fs::read_to_string(&spawned_argv)
        .expect("spawned argv")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(ran_with, argv[3..].to_vec(), "the spawned argv");
    assert!(ran_with.iter().all(|a| !a.contains(VALUE)));

    // The process environment holds the declared name with its value, and nothing inherited.
    let env = std::fs::read_to_string(&spawned_env).expect("spawned env");
    let marker = format!("{NAME}={VALUE}");
    assert_eq!(
        env.lines()
            .filter(|l| l.contains(VALUE))
            .collect::<Vec<_>>(),
        vec![marker.as_str()],
        "{env}"
    );
    assert!(
        std::env::var_os("HOME").is_some(),
        "control: HOME is set here"
    );
    assert!(
        !env.lines().any(|l| l.starts_with("HOME=")),
        "an undeclared variable was inherited: {env}"
    );

    let stored = f
        .settings
        .command_def_get("uses-env")
        .await
        .expect("read")
        .expect("saved");
    assert_eq!(stored.argv, argv);
    assert_eq!(stored.env_names, vec![NAME.to_owned()]);
    assert!(stored.argv.iter().all(|a| !a.contains(VALUE)));
    assert!(!report.output.to_string().contains(VALUE));

    // The output files hold what the program printed, and no value.
    let output = &report.output["e"];
    for (stream, want) in [("stdout", "out\n"), ("stderr", "err\n")] {
        let id = output[stream]["id"].as_str().expect("stream id");
        let file = f.dirs.command_output().path.join(id);
        assert_eq!(
            std::fs::read_to_string(file.as_std_path()).expect("stream file"),
            want,
            "{stream}"
        );
    }
    let mut written = Vec::new();
    files_under(f.dirs.command_output().path.as_std_path(), &mut written);
    files_under(f.dirs.step_cache().path.as_std_path(), &mut written);
    assert!(
        written.len() >= 2,
        "the output files were found: {written:?}"
    );
    for file in &written {
        absent_from(file, VALUE);
    }

    // The audit row records what ran and how it ended; it holds no argv, no env and no value.
    let rows = f
        .audit
        .runs_by_workflow_run("run-env", None)
        .await
        .expect("audit")
        .items;
    assert_eq!(rows.len(), 1);
    let row = format!("{rows:?}");
    assert_eq!(rows[0].run_kind, "command");
    assert_eq!(rows[0].outcome, "ok");
    assert_eq!(rows[0].output_bytes, Some(4));
    assert!(!row.contains(VALUE), "{row}");
    assert!(!row.contains(NAME), "the audit row names the env: {row}");
    assert!(
        !row.contains("printf"),
        "the audit row holds the argv: {row}"
    );
    drop(f.settings);
    drop(f.audit);
    absent_from(f.dirs.settings_db.path.as_std_path(), VALUE);
    absent_from(f.dirs.audit_db().path.as_std_path(), VALUE);
}
