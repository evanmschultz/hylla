//! `hylla launch` run as a person runs it: the built `hylla`, a data root under a temporary root
//! the test removes, and a stand-in `claude` the test writes as a small shell script. The child's
//! search path is the stand-in's folder alone, never the person's own.
//!
//! The board entry's mint probes a real serve, so the data root holds a corpus node and an
//! embedding route.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{
    Cascade, DATA_DIR_VAR, DataDirs, Layer, TEST_NO_REAL_DATA_DIR_VAR, resolve_data_dirs,
};
use hylla_runtime::{AGENT_NAME_VAR, AGENT_TYPE_VAR, DrawAgent, board_admission, draw_agent};
use hylla_settings::{AgentRecord, AgentState, ProfileName, SettingsDb, StartEntry};
use serde_json::Value;

mod settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/launch-fixture";

/// The prompt the first test sends: spaces, both quote signs and a line break.
const PROMPT: &str = "a b \"c\" 'd'\ne";

/// The longest the interrupt test waits for the stand-in. The board entry's mint starts a real
/// serve first.
const READY_CEILING: Duration = Duration::from_secs(120);

/// The longest the interrupt test waits for the launch to end once the program got the
/// interrupt.
const END_CEILING: Duration = Duration::from_secs(60);

/// How often the interrupt test looks again.
const POLL: Duration = Duration::from_millis(50);

/// A temporary root that is removed when this is dropped. It holds the data root, the home
/// folder, the start folder, the stand-in's folder and the folder the stand-in writes into.
struct Root {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Root {
    /// A data root with one corpus node and an embedding route, so a serve starts; the shipped
    /// agent types and start rows; and the empty folders of this root.
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        // The start folder is compared with what the program reads, which is the real path.
        let base = dir.path().canonicalize().expect("the root's real path");
        assert!(
            !base.to_string_lossy().contains('\''),
            "the stand-in's script quotes the root with single quotes: {}",
            base.display()
        );
        let root = Self { _dir: dir, base };
        for folder in [
            root.data_dir(),
            root.home(),
            root.start(),
            root.bin(),
            root.out(),
        ] {
            std::fs::create_dir_all(&folder).expect("a folder of the root");
        }
        let db = root.base.join("hylla.sqlite3");
        settings_rows::declare_serve(
            &root.data_dir(),
            db.to_str().expect("utf8"),
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );
        settings_rows::seed_corpus_node(&db, ARTIFACT, "main").await;
        let settings = root.settings().await;
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");
        settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        root
    }

    fn data_dir(&self) -> PathBuf {
        self.base.join("state")
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    /// The folder a launch of a type starts in.
    fn start(&self) -> PathBuf {
        self.base.join("start")
    }

    /// The stand-in's folder: the whole search path of a launch.
    fn bin(&self) -> PathBuf {
        self.base.join("bin")
    }

    /// The folder the stand-in writes what it got into.
    fn out(&self) -> PathBuf {
        self.base.join("out")
    }

    fn runs(&self) -> PathBuf {
        self.data_dir().join("agent-runs").join("runs")
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(
            Utf8PathBuf::from_path_buf(self.data_dir().join("settings.db")).expect("utf8"),
        )
        .await
        .expect("settings")
    }

    fn dirs(&self) -> DataDirs {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            self.data_dir().to_str().expect("utf8").to_owned(),
        ))));
        resolve_data_dirs(&cascade, None).expect("data dirs")
    }

    /// Writes an executable shell script named `claude` with `body` into `folder`.
    fn stand_in(folder: &Path, body: &str) {
        let program = folder.join("claude");
        std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// A stand-in that writes its arguments with a NUL after each, its real working folder,
    /// and the agent's two variables into the out folder, then exits 0. It runs only shell
    /// builtins: its search path holds nothing else.
    fn recording_stand_in(&self) {
        let out = self.out().display().to_string();
        Self::stand_in(
            &self.bin(),
            &format!(
                "printf '%s\\0' \"$@\" > '{out}/args'\n\
                 pwd -P > '{out}/folder'\n\
                 printf '%s' \"${AGENT_NAME_VAR}\" > '{out}/name'\n\
                 printf '%s' \"${AGENT_TYPE_VAR}\" > '{out}/type'\n\
                 exit 0"
            ),
        );
    }

    /// `hylla <args>` in the start folder, with this root's data root, home folder and search
    /// path only.
    fn hylla(&self, args: &[&str]) -> Command {
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command
            .args(args)
            .current_dir(self.start())
            .env(DATA_DIR_VAR, self.data_dir())
            .env(TEST_NO_REAL_DATA_DIR_VAR, "1")
            .env("HOME", self.home())
            .env("PATH", self.bin())
            .stdin(Stdio::null());
        command
    }

    /// Runs `hylla <args>` to its end.
    fn run(&self, args: &[&str]) -> Output {
        self.hylla(args).output().expect("run hylla")
    }

    /// How many short ids this data root has given, and the records still kept under them.
    async fn records(&self) -> (usize, Vec<AgentRecord>) {
        let settings = self.settings().await;
        let given = settings.agent_short_ids_given().await.expect("the ids");
        let mut kept = Vec::new();
        for short_id in &given {
            if let Some(record) = settings.agent_record_get(short_id).await.expect("a record") {
                kept.push(record);
            }
        }
        (given.len(), kept)
    }

    /// The one record this data root holds, which must be ended.
    async fn the_one_ended_record(&self) -> AgentRecord {
        let (given, mut kept) = self.records().await;
        assert_eq!((given, kept.len()), (1, 1), "one record in all: {kept:?}");
        let record = kept.remove(0);
        assert_eq!(record.state, AgentState::Ended, "{record:?}");
        record
    }

    /// Whether a run folder of any launch is left.
    fn has_run_folder(&self) -> bool {
        std::fs::read_dir(self.runs()).is_ok_and(|mut entries| entries.next().is_some())
    }

    /// What the stand-in wrote under `name` in the out folder.
    fn written(&self, name: &str) -> String {
        std::fs::read_to_string(self.out().join(name)).expect("the stand-in wrote it")
    }

    /// The stored row of the shipped `builder` type.
    async fn builder(settings: &SettingsDb) -> hylla_settings::AgentTypeRow {
        settings
            .agent_type_list(None)
            .await
            .expect("the types")
            .items
            .into_iter()
            .find(|row| row.declaration.name == "builder")
            .expect("the shipped builder")
    }

    /// Saves a starting record of the shipped `builder` type that holds `name`, through the
    /// core, with `start_folder` as its start folder.
    async fn draw(&self, name: &str, start_folder: &Path) {
        let settings = self.settings().await;
        let type_id = Self::builder(&settings).await.id;
        draw_agent(DrawAgent {
            settings: settings.clone(),
            admission: board_admission(&self.dirs()).expect("the sessions folder"),
            type_id,
            name: Some(name.to_owned()),
            terminal: None,
            start_folder: start_folder.to_str().expect("utf8").to_owned(),
            hylla_made_start_folder: false,
            working_folder: None,
            started_at: std::time::SystemTime::now(),
            host: None,
        })
        .await
        .expect("a saved start");
    }
}

/// Sends `signal` to the process group `group`, written `-<id>`, through the system's `kill`.
fn kill_group(signal: &str, group: &str) -> std::io::Result<std::process::ExitStatus> {
    Command::new("/bin/kill").args([signal, group]).status()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The arguments the preview `report` says the program gets: every word after the before text
/// and the program word, with `extra` at the place the core names, and each stand-in made the
/// record's value. The board entry's path stays `{board_config}`: only the mint makes it.
fn previewed_args(report: &Value, extra: &[&str], name: &str, short_id: &str) -> Vec<String> {
    let words = report["words"].as_array().expect("the words");
    let extra_at = report["extra_at"]
        .as_u64()
        .map(|at| usize::try_from(at).expect("an index"));
    let mut line = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if extra_at == Some(at) {
            line.extend(extra.iter().map(|word| (*word).to_owned()));
        }
        if word["component"].is_null() {
            continue;
        }
        let text = word["text"].as_str().expect("the text");
        line.push(match text {
            "{name}" => name.to_owned(),
            "{id}" => short_id.to_owned(),
            other => other.to_owned(),
        });
    }
    if extra_at.is_none() {
        line.extend(extra.iter().map(|word| (*word).to_owned()));
    }
    assert_eq!(line.first().map(String::as_str), Some("claude"), "{line:?}");
    line.remove(0);
    line
}

/// The prompt reaches the program as one argument, byte for byte. The program gets exactly the
/// previewed words, the extra words where the core puts them, in the start folder, with the
/// record's name and the type's name in its two variables. The record ends ended.
///
/// Red: in `child_spec` in `crates/hylla-runtime/src/launch.rs`, change
/// `let mut args: Vec<String> = after.iter().map(|word| word.text.clone()).collect();` to
/// `let mut args: Vec<String> = after.iter().flat_map(|word| word.text.split(' ').map(str::to_owned).collect::<Vec<_>>()).collect();`,
/// which splits the prompt into several arguments.
#[tokio::test(flavor = "multi_thread")]
async fn the_stand_in_gets_the_prompt_as_one_argument_in_the_start_folder() {
    let root = Root::new().await;
    root.recording_stand_in();
    let extra = ["--extra-one", "two"];
    let preview = root.run(&[
        "--json",
        "launch",
        "builder",
        "--preview",
        "--prompt",
        PROMPT,
        "--",
        extra[0],
        extra[1],
    ]);
    assert!(preview.status.success(), "{}", stderr_of(&preview));
    let report: Value = serde_json::from_slice(&preview.stdout).expect("the preview is JSON");
    assert_eq!(report["outcome"], "preview", "{report}");

    let launched = root.run(&[
        "launch", "builder", "--prompt", PROMPT, "--", extra[0], extra[1],
    ]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(0), "{stderr}");
    let record = root.the_one_ended_record().await;
    let name = record.agent.name.as_str();
    let short_id = record.agent.short_id.as_str();
    assert!(
        stderr.contains(&format!("hylla launch: {name} ended: exit 0")),
        "{stderr}"
    );

    let got: Vec<String> = root
        .written("args")
        .split_terminator('\0')
        .map(str::to_owned)
        .collect();
    let want = previewed_args(&report, &extra, name, short_id);
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (got, want) in got.iter().zip(&want) {
        if want == "{board_config}" {
            let suffix = format!("agent-runs/runs/agent-{short_id}/claude/board.json");
            assert!(got.ends_with(&suffix), "{got}");
            assert!(Path::new(got).is_file(), "the board entry is there: {got}");
        } else {
            assert_eq!(got, want);
        }
    }
    assert_eq!(
        got.iter().filter(|word| *word == PROMPT).count(),
        1,
        "{got:?}"
    );
    let start = root.start();
    let start = start.to_str().expect("utf8");
    assert_eq!(root.written("folder").trim_end(), start);
    assert_eq!(record.agent.start_folder.as_str(), start);
    assert_eq!(root.written("name"), name);
    assert_eq!(root.written("type"), "builder");
}

/// A launch by the name of a saved start binds that record and makes no other: one record in
/// all, ended. The program runs in the record's start folder, not in the folder `hylla` was
/// run from.
///
/// Red: in `launch_agent` in `crates/hylla-runtime/src/launch.rs`, change
/// `LaunchWho::Saved { name } => Box::pin(saved_start(&context, prompt, &name)).await?,` to
/// `LaunchWho::Saved { .. } => Box::pin(new_start(&context, prompt, "builder", Path::new("/"))).await?,`,
/// which draws a new record on the name path. And in `command_of` there, delete the line
/// `.current_dir(folder)`, so the program runs in `hylla`'s own folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_start_is_bound_and_no_new_record_is_made() {
    const NAME: &str = "builder-saved";
    let root = Root::new().await;
    root.recording_stand_in();
    let saved = root.base.join("saved");
    std::fs::create_dir_all(&saved).expect("the saved start folder");
    root.draw(NAME, &saved).await;
    let launched = root.run(&["launch", &format!("--name={NAME}")]);
    assert_eq!(launched.status.code(), Some(0), "{}", stderr_of(&launched));
    let record = root.the_one_ended_record().await;
    assert_eq!(record.agent.name, NAME);
    assert_eq!(root.written("name"), NAME);
    assert_eq!(
        root.written("folder").trim_end(),
        saved.to_str().expect("utf8")
    );
}

/// A name that starts with a hyphen, given in the `=` form, reaches the core as the name. No
/// record holds it, so the core stops loudly and names it.
///
/// Red: in `ask_with` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `(None, Some(name)) => LaunchWho::Saved { name },` to
/// `(None, Some(name)) => LaunchWho::Saved { name: name.trim_start_matches('-').to_owned() },`.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_starts_with_a_hyphen_is_read_as_the_name() {
    let root = Root::new().await;
    root.recording_stand_in();
    let launched = root.run(&["launch", "--name=-x"]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(
            "hylla launch: stopped at the agent record: no agent record holds the name \"-x\""
        ),
        "{stderr}"
    );
    assert!(stderr.contains("record: left as found"), "{stderr}");
}

/// With no `claude` on the search path, the launch stops at the program search before
/// anything is saved: no record, no short id given, no run folder.
///
/// Red: in `new_start` in `crates/hylla-runtime/src/launch.rs`, change
/// `context.check_program(&line).map_err(none)?;` to `let _ = &line;`, so the record is saved
/// and the stop comes after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_cannot_start_leaves_no_record_and_no_run_folder() {
    let root = Root::new().await;
    let launched = root.run(&["launch", "builder"]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("hylla launch: stopped at the program search: no program \"claude\""),
        "{stderr}"
    );
    assert!(stderr.contains("record: none saved"), "{stderr}");
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "no run folder is left");
}

/// A private prompt file is read and removed, and its text reaches the program as one
/// argument, line break and non-ASCII letter and all.
///
/// Red: in `take_prompt_file` in `crates/hylla-runtime/src/launch.rs`, change
/// `std::fs::remove_file(path).map_err(|err| fail(PromptFileFault::NotRemoved(err)))?;` to
/// `let _ = path;`.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_file_is_read_removed_and_its_text_is_the_prompt() {
    let root = Root::new().await;
    root.recording_stand_in();
    let text = "first line\nsecond: \u{fc}ber";
    let path = root.base.join("prompt.txt");
    std::fs::write(&path, text).expect("the prompt file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode 600");
    let flag = format!("--prompt-file={}", path.display());
    let launched = root.run(&["launch", "builder", &flag]);
    assert_eq!(launched.status.code(), Some(0), "{}", stderr_of(&launched));
    assert!(!path.exists(), "the prompt file is removed");
    let got = root.written("args");
    assert_eq!(
        got.split_terminator('\0')
            .filter(|word| *word == text)
            .count(),
        1,
        "{got:?}"
    );
    root.the_one_ended_record().await;
}

/// A prompt file others may read stops the launch loudly before anything is saved, and the
/// file is left.
///
/// Red: in `private_file` in `crates/hylla-runtime/src/launch.rs`, change
/// `if meta.mode() & 0o077 != 0 {` to `if meta.mode() & 0o000 != 0 {`.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_file_open_to_others_stops_the_launch() {
    let root = Root::new().await;
    root.recording_stand_in();
    let path = root.base.join("prompt.txt");
    std::fs::write(&path, "hello").expect("the prompt file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode 644");
    let flag = format!("--prompt-file={}", path.display());
    let launched = root.run(&["launch", "builder", &flag]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("hylla launch: stopped at the prompt file:"),
        "{stderr}"
    );
    assert!(stderr.contains("is open to others"), "{stderr}");
    assert!(stderr.contains("record: none saved"), "{stderr}");
    assert!(path.exists(), "the refused file is left");
    assert_eq!(root.records().await.0, 0, "no record was saved");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// An interrupt sent to the whole process group, as a terminal sends Ctrl-C, reaches the
/// program, which decides to end. The launch waits on, reports the program's own exit, and
/// marks the record ended.
///
/// Red: in `Signals::take` in `crates/hylla-runtime/src/launch.rs`, change
/// `interrupt: signal(SignalKind::interrupt())?,` to
/// `interrupt: signal(SignalKind::user_defined1())?,`, so the interrupt ends the parent and
/// the record stays living.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_reaches_the_program_not_only_the_parent() {
    let root = Root::new().await;
    let ready = root.out().join("ready");
    Root::stand_in(
        &root.bin(),
        &format!(
            "trap 'exit 7' INT\n\
             printf '%s' \"$$\" > '{}'\n\
             while :; do /bin/sleep 1; done",
            ready.display()
        ),
    );
    let mut command = root.hylla(&["launch", "builder"]);
    command
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start hylla");
    // The group this test made: its id is the id of the process the test started.
    let group = format!("-{}", child.id());
    let started = Instant::now();
    while !ready.exists() {
        if child.try_wait().expect("the launch's state").is_some() {
            let output = child.wait_with_output().expect("the launch's output");
            panic!(
                "the launch ended before the stand-in got ready: {}",
                stderr_of(&output)
            );
        }
        if started.elapsed() > READY_CEILING {
            // WHY ignored: the panic below says what failed; this only ends the group.
            let _ = kill_group("-KILL", &group);
            let output = child.wait_with_output().expect("the launch's output");
            panic!("the stand-in never got ready: {}", stderr_of(&output));
        }
        tokio::time::sleep(POLL).await;
    }
    let sent = kill_group("-INT", &group).expect("run /bin/kill");
    assert!(sent.success(), "the interrupt was sent to the group");
    let interrupted = Instant::now();
    while child.try_wait().expect("the launch's state").is_none() {
        if interrupted.elapsed() > END_CEILING {
            // WHY ignored: the panic below says what failed; this only ends the group.
            let _ = kill_group("-KILL", &group);
            let output = child.wait_with_output().expect("the launch's output");
            panic!(
                "the launch did not end after the interrupt: {}",
                stderr_of(&output)
            );
        }
        tokio::time::sleep(POLL).await;
    }
    let output = child.wait_with_output().expect("the launch's end");
    let stderr = stderr_of(&output);
    assert_eq!(output.status.code(), Some(7), "{stderr}");
    assert!(stderr.contains("ended: exit 7"), "{stderr}");
    root.the_one_ended_record().await;
}

/// A board name another serve holds stops the launch at the board entry, in words that say it
/// is already connected. The program never starts, and the saved record is removed.
///
/// Red: in `run_begun` in `crates/hylla-runtime/src/launch.rs`, change
/// `let minted = if begun.uses_board_config {` to `let minted = if false {`, so no claim is
/// made and the stop comes at the fill.
#[tokio::test(flavor = "multi_thread")]
async fn another_serve_holding_the_name_shows_already_connected() {
    const NAME: &str = "builder-held";
    let root = Root::new().await;
    root.recording_stand_in();
    root.draw(NAME, &root.start()).await;
    let sessions = root.dirs().board_sessions().path.into_std_path_buf();
    let held = hylla_settings::claim_board_name(&sessions, NAME).expect("a live session");
    let launched = root.run(&["launch", &format!("--name={NAME}")]);
    let stderr = stderr_of(&launched);
    assert_ne!(launched.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains("hylla launch: stopped at the board entry:"),
        "{stderr}"
    );
    assert!(stderr.contains("is already connected"), "{stderr}");
    assert!(
        !root.out().join("args").exists(),
        "the program never started"
    );
    assert!(root.records().await.1.is_empty(), "no record is left");
    drop(held);
}

/// A preview shows every word of the line with the row it came from, the before text too, and
/// what only the save makes. It saves nothing, mints nothing and starts nothing.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/launch.rs`, change `if preview {` to
/// `if false {`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_shows_every_word_with_its_component_and_saves_nothing() {
    let root = Root::new().await;
    root.recording_stand_in();
    let previewed = root.run(&["launch", "builder", "--preview", "--prompt", "hello"]);
    assert_eq!(
        previewed.status.code(),
        Some(0),
        "{}",
        stderr_of(&previewed)
    );
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    for line in [
        "hylla launch: preview of agent type builder (naming rule {type}{n}). Nothing is saved or \
         started.",
        "before: \"CLAUDE_CONFIG_DIR=$HOME/.claude-hylla CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 \
         CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000\"",
        "claude-program: \"claude\"",
        "claude-board-connection: \"--mcp-config\"",
        "claude-board-connection: \"{board_config}\"",
        "claude-name: \"--name\"",
        "claude-name: \"{name}\"",
        "claude-agent-type: \"--append-system-prompt\"",
        "claude-first-prompt: \"hello\"",
        "extra words go before word ",
        "made at the save: name, id, board_config",
    ] {
        assert!(shown.contains(line), "{line:?} in:\n{shown}");
    }
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "nothing was minted");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// A before word that sets `PATH` does not change which program runs: the stand-in on the
/// caller's search path runs, and the one in the folder the before word names does not.
///
/// Red: in `program_path` in `crates/hylla-runtime/src/launch.rs`, change
/// `find_program(&spec.program, search_path).ok_or_else(|| LaunchFault::ProgramNotFound {`
/// to `find_program(&spec.program, spec.envs.iter().find(|(name, _)| name == "PATH").map(|(_, path)| path.as_os_str())).ok_or_else(|| LaunchFault::ProgramNotFound {`.
#[tokio::test(flavor = "multi_thread")]
async fn a_before_word_that_sets_path_does_not_change_which_program_runs() {
    let root = Root::new().await;
    let elsewhere = root.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("the other folder");
    let out = root.out().display().to_string();
    Root::stand_in(&root.bin(), &format!("printf caller > '{out}/ran'"));
    Root::stand_in(&elsewhere, &format!("printf elsewhere > '{out}/ran'"));
    let settings = root.settings().await;
    let only_program = StartEntry {
        component: ProfileName::parse("claude-program").expect("a name"),
        optional: false,
    };
    settings
        .start_profile_create(
            &ProfileName::parse("path-before").expect("a name"),
            &format!("PATH={}", elsewhere.display()),
            &[only_program],
        )
        .await
        .expect("the profile");
    let mut declared = Root::builder(&settings).await.declaration;
    declared.name = "path-before".to_owned();
    declared.profile = "path-before".to_owned();
    settings
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("the type");
    let launched = root.run(&["launch", "path-before"]);
    assert_eq!(launched.status.code(), Some(0), "{}", stderr_of(&launched));
    assert_eq!(root.written("ran"), "caller");
}
