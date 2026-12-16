//! `hylla launch` run as a person runs it: the built `hylla`, a data root under a temporary root
//! the test removes, and a stand-in `claude` the test writes as a small shell script. The child's
//! search path is the stand-in's folder alone, never the person's own.
//!
//! The board entry's mint probes a real serve, so the data root holds a corpus node and an
//! embedding route.

use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
#[cfg(target_os = "macos")]
use hylla_config::{Cascade, DataDirs, Layer, resolve_data_dirs};
use hylla_config::{DATA_DIR_VAR, TEST_NO_REAL_DATA_DIR_VAR};
use hylla_runtime::{AGENT_NAME_VAR, AGENT_TYPE_VAR};
#[cfg(target_os = "macos")]
use hylla_runtime::{DrawAgent, board_admission, draw_agent};
#[cfg(target_os = "macos")]
use hylla_settings::{
    AgentHostMark, AgentState, HostLockIdentity, NewAgentRecord, ShortId, StartEntry,
};
use hylla_settings::{AgentRecord, ProfileName, SettingsDb, StartPart};
use serde_json::Value;

use crate::settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/launch-fixture";

#[tokio::test]
async fn terminal_start_preserves_words_and_reports_same_name_terminals() {
    use std::os::unix::net::{UnixListener, UnixStream};

    use hylla_sessions::proto::{self, Tag, TerminalStartAnswer, TerminalStartAsk};

    let root = tempfile::tempdir().expect("private data root");
    let folder = root.path().join("start here");
    std::fs::create_dir(&folder).expect("start folder");
    let db = Utf8PathBuf::from_path_buf(root.path().join("settings.db")).unwrap();
    let settings = SettingsDb::open(db).await.expect("fixture settings");
    settings.seed_default_terminal_sessions().await.unwrap();
    let socket = root.path().join(hylla_config::TERMINAL_SESSIONS_SOCKET);
    let listener = UnixListener::bind(&socket).expect("private terminal service");
    let (stop, stopped) = std::sync::mpsc::channel();
    let host = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        if stopped.try_recv().is_ok() {
            return None;
        }
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (hello, _) = proto::read_frame(&mut stream).unwrap()?;
        assert_eq!(hello, Tag::Hello);
        let (tag, body) = proto::read_frame(&mut stream)
            .unwrap()
            .expect("start request");
        assert_eq!(tag, Tag::TerminalStart);
        let ask: TerminalStartAsk = proto::parse(tag, &body).unwrap();
        let reply = TerminalStartAnswer::Opened {
            terminal: 57,
            other_same_name: vec![12, 31],
        };
        proto::write_json(&mut stream, Tag::TerminalStarted, &reply).unwrap();
        Some(ask)
    });

    let output = settings_rows::hylla(root.path())
        .env(TEST_NO_REAL_DATA_DIR_VAR, "1")
        .env(AGENT_NAME_VAR, "not-the-cli-asker")
        .args(["--json", "terminal", "start"])
        .args(["--name", "build log", "--folder"])
        .arg(&folder)
        .args(["--space", "work", "--"])
        .args(["printf", "<%s>", "two words", "", "$HOME", "it's"])
        .output()
        .expect("run hylla");
    // Release accept even when the CLI exits before it sends a request.
    let _ = stop.send(());
    let _ = UnixStream::connect(&socket);
    let ask = host.join().expect("fixture host");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let ask = ask.expect("the CLI asked the private service");
    assert_eq!(ask.name, "build log");
    assert_eq!(ask.folder, folder.to_str().unwrap());
    assert_eq!(ask.space.as_deref(), Some("work"));
    assert_eq!(ask.asker, None);

    assert_eq!(
        serde_json::to_value(&ask.command).expect("command on the wire"),
        serde_json::json!(["printf", "<%s>", "two words", "", "$HOME", "it's"]),
        "only the core renders command words for the login shell"
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("terminal report");
    assert_eq!(report["terminal"], 57, "{report}");
    assert_eq!(
        report["other_same_name"],
        serde_json::json!([12, 31]),
        "{report}"
    );
}

/// The prompt the first test sends: spaces, both quote signs and a line break.
#[cfg(target_os = "macos")]
const PROMPT: &str = "a b \"c\" 'd'\ne";

/// The longest the interrupt test waits for the stand-in. The board entry's mint starts a real
/// serve first.
#[cfg(target_os = "macos")]
const READY_CEILING: Duration = Duration::from_secs(120);

/// The longest the interrupt test waits for the launch to end once the program got the
/// interrupt.
#[cfg(target_os = "macos")]
const END_CEILING: Duration = Duration::from_secs(60);

/// How often the interrupt test looks again.
const POLL: Duration = Duration::from_millis(50);

/// A temporary root that is removed when this is dropped. It holds the data root, the home
/// folder, the start folder, the stand-in's folder and the folder the stand-in writes into.
struct Root {
    /// One handle for the whole test, dropped before the folder. `draw_agent` leaves its
    /// detached owner holding a clone, and a last close of the file checkpoints it under a lock
    /// that a fresh `SettingsDb::open`, which does not wait, is refused by. While this handle
    /// is open no other close is the last.
    settings: SettingsDb,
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
        let data_dir = base.join("state");
        std::fs::create_dir_all(&data_dir).expect("the data root");
        let settings = SettingsDb::open(
            Utf8PathBuf::from_path_buf(data_dir.join("settings.db")).expect("utf8"),
        )
        .await
        .expect("settings");
        let root = Self {
            settings,
            _dir: dir,
            base,
        };
        for folder in [root.home(), root.start(), root.bin(), root.out()] {
            std::fs::create_dir_all(&folder).expect("a folder of the root");
        }
        let db = root.base.join("hylla.sqlite3");
        settings_rows::declare_serve(
            &root.data_dir(),
            db.to_str().expect("utf8"),
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );
        settings_rows::seed_corpus_node(&db, ARTIFACT, "main").await;
        let settings = root.settings();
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

    fn settings(&self) -> SettingsDb {
        self.settings.clone()
    }

    #[cfg(target_os = "macos")]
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
        let settings = self.settings();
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
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
    fn written(&self, name: &str) -> String {
        std::fs::read_to_string(self.out().join(name)).expect("the stand-in wrote it")
    }

    /// The stored row of the shipped `builder` type.
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
    async fn draw(&self, name: &str, start_folder: &Path) {
        let settings = self.settings();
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
            take_over: None,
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
#[cfg(target_os = "macos")]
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

// The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
/// The prompt reaches the program as one argument, byte for byte. The program gets exactly the
/// previewed words, the extra words where the core puts them, in the start folder, with the
/// record's name and the type's name in its two variables. The record ends ended.
///
/// Red: in `child_spec` in `crates/hylla-runtime/src/launch.rs`, change
/// `let mut args: Vec<String> = after.iter().map(|word| word.text.clone()).collect();` to
/// `let mut args: Vec<String> = after.iter().flat_map(|word| word.text.split(' ').map(str::to_owned).collect::<Vec<_>>()).collect();`,
/// which splits the prompt into several arguments. Also red: in `preview` in
/// `crates/hylla-cli/src/cmd/launch.rs`, change
/// `PreviewProgram::Found(path) => (Some(path), Vec::new(), None),` to
/// `PreviewProgram::Found(_path) => (None, Vec::new(), None),`.
#[cfg(target_os = "macos")]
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
    let program = root.bin().join("claude");
    let program = program.to_str().expect("a text path");
    assert_eq!(report["program"], program, "{report}");
    assert!(report["no_program"].is_null(), "{report}");
    assert!(report["takes_back"].is_null(), "{report}");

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

/// `--saved` with the name of a saved start binds that record and makes no other: one record
/// in all, ended. The program runs in the record's start folder, not in the folder `hylla` was
/// run from.
///
/// Red: in `launch_watched` in `crates/hylla-runtime/src/launch.rs`, change
/// `Box::pin(saved_start(&context, &mut watch, prompt, &name)).await?` to
/// `Box::pin(new_start(&context, &mut watch, prompt, "builder", Path::new("/"))).await?`,
/// which draws a new record on the name path. And in `command_of` there, delete the line
/// `.current_dir(folder)`, so the program runs in `hylla`'s own folder.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_start_is_bound_and_no_new_record_is_made() {
    const NAME: &str = "builder-saved";
    let root = Root::new().await;
    root.recording_stand_in();
    let saved = root.base.join("saved");
    std::fs::create_dir_all(&saved).expect("the saved start folder");
    root.draw(NAME, &saved).await;
    let launched = root.run(&["launch", &format!("--saved={NAME}")]);
    assert_eq!(launched.status.code(), Some(0), "{}", stderr_of(&launched));
    let record = root.the_one_ended_record().await;
    assert_eq!(record.agent.name, NAME);
    assert_eq!(root.written("name"), NAME);
    assert_eq!(
        root.written("folder").trim_end(),
        saved.to_str().expect("utf8")
    );
}

/// A saved name that starts with a hyphen, given in the `=` form, reaches the core as the name.
/// No record holds it, so the core stops loudly and names it.
///
/// Red: in `ask_with` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `(None, Some(name)) => LaunchWho::Saved { name },` to
/// `(None, Some(name)) => LaunchWho::Saved { name: name.trim_start_matches('-').to_owned() },`.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_name_that_starts_with_a_hyphen_is_read_as_the_name() {
    let root = Root::new().await;
    root.recording_stand_in();
    let launched = root.run(&["launch", "--saved=-x"]);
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

/// A type and `--name` start a new agent under the name given: its record holds the name, and
/// the program reads it in its variable.
///
/// Red: in `ask_with` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `agent_name: args.name,` to `agent_name: None,`, so the name is drawn by the naming rule.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_type_and_a_name_start_a_new_agent_under_that_name() {
    let root = Root::new().await;
    root.recording_stand_in();
    let launched = root.run(&["launch", "builder", "--name=ana"]);
    assert_eq!(launched.status.code(), Some(0), "{}", stderr_of(&launched));
    let record = root.the_one_ended_record().await;
    assert_eq!(record.agent.name, "ana");
    assert_eq!(root.written("name"), "ana");
    assert_eq!(root.written("type"), "builder");
}

/// A type and `--name` take the name over from a living record of an earlier boot of this Mac:
/// the command prints the core's line that the old conversation was lost, the old record is
/// ended and kept under its short id, and a new record under a new short id ran and ended.
///
/// Red: in `print_starting` in `crates/hylla-cli/src/cmd/launch.rs`, drop the
/// `if let Some(took_over) = &starting.took_over {` block.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_name_held_by_a_record_of_an_earlier_boot_is_taken_over_and_said() {
    let root = Root::new().await;
    root.recording_stand_in();
    let old = root.living_record_of_an_earlier_boot("ana").await;
    let launched = root.run(&["launch", "builder", "--name=ana"]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "hylla launch: took over the name ana from agent record aaaaaa, of an earlier boot \
             of this Mac: that record is ended, and its conversation was lost."
        ),
        "{stderr}"
    );
    let (given, kept) = root.records().await;
    assert_eq!((given, kept.len()), (2, 2), "{kept:?}");
    for record in &kept {
        assert_eq!(record.state, AgentState::Ended, "{record:?}");
        assert_eq!(record.agent.name, "ana", "{record:?}");
    }
    assert!(kept.iter().any(|record| record.agent.short_id == old));
    assert_eq!(root.written("name"), "ana");
}

#[cfg(target_os = "macos")]
impl Root {
    /// Saves a living record `aaaaaa` of the shipped `builder` type that holds `name` and
    /// starts in the start folder, as a host of an earlier boot saved it, and its short id.
    async fn living_record_of_an_earlier_boot(&self, name: &str) -> ShortId {
        self.living_record_of_an_earlier_boot_in(name, &self.start())
            .await
    }

    /// [`Self::living_record_of_an_earlier_boot`] with `start_folder` as the folder its record
    /// keeps.
    async fn living_record_of_an_earlier_boot_in(
        &self,
        name: &str,
        start_folder: &Path,
    ) -> ShortId {
        self.living_record_with_mark(
            name,
            start_folder,
            AgentHostMark {
                id: "1-2-3".to_owned(),
                lock: HostLockIdentity { dev: 1, ino: 2 },
                boot: Some("00000000-0000-4000-8000-000000000000".to_owned()),
            },
        )
        .await
    }

    async fn living_record_with_mark(
        &self,
        name: &str,
        start_folder: &Path,
        mark: AgentHostMark,
    ) -> ShortId {
        let settings = self.settings();
        let old = ShortId::parse("aaaaaa").expect("a short id");
        settings
            .agent_record_save(&NewAgentRecord {
                short_id: old.clone(),
                name: name.to_owned(),
                type_id: Root::builder(&settings).await.id,
                terminal: None,
                start_folder: start_folder.to_str().expect("utf8").into(),
                hylla_made_start_folder: false,
                working_folder: None,
                started_at: std::time::SystemTime::now().into(),
                host: Some(mark),
            })
            .await
            .expect("the record of an earlier boot");
        settings
            .agent_record_mark_living(&old)
            .await
            .expect("living");
        old
    }
}

/// A remount can change the device number. The boot, held lock and inode guards apply
/// to both launch forms, including after the startup pass has marked the holder lost.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn both_launch_forms_check_the_lock_after_a_remount() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Earlier,
        Lost,
        ThisBoot,
        Held,
        OtherInode,
        ReplacedFile,
    }
    for args in [
        &["launch", "builder", "--name=ana"][..],
        &["launch", "--saved=ana"][..],
    ] {
        for case in [
            Case::Earlier,
            Case::Lost,
            Case::ThisBoot,
            Case::Held,
            Case::OtherInode,
            Case::ReplacedFile,
        ] {
            let root = Root::new().await;
            root.recording_stand_in();
            let hosts = root.dirs().agent_hosts().path;
            let host = hylla_settings::AgentHost::claim(hosts.as_std_path()).unwrap();
            let mut mark = host.mark().unwrap();
            assert!(mark.boot.is_some());
            if case != Case::ThisBoot {
                mark.boot = Some("00000000-0000-4000-8000-000000000000".into());
            }
            mark.lock.dev ^= 1;
            if case == Case::OtherInode {
                mark.lock.ino ^= 1;
            }
            let old = root
                .living_record_with_mark("ana", &root.start(), mark)
                .await;
            if case == Case::ReplacedFile {
                let lock = hosts.join(format!("host-{}/lock", host.id()));
                let replacement = lock.with_extension("replacement");
                std::fs::write(&replacement, []).expect("create a distinct file");
                std::fs::rename(replacement, lock).expect("replace the published lock");
            }
            let _held = (case == Case::Held).then_some(host);
            if case == Case::Lost {
                let pass = root
                    .settings()
                    .agent_records_lost_pass(hosts.as_std_path(), None)
                    .await
                    .unwrap();
                assert_eq!(pass.marked_lost.as_slice(), std::slice::from_ref(&old));
            }
            let launched = root.run(args);
            let allowed = matches!(case, Case::Earlier | Case::Lost);
            assert_eq!(
                launched.status.success(),
                allowed,
                "{args:?} {case:?}: {}",
                stderr_of(&launched)
            );
            let (given, records) = root.records().await;
            if allowed {
                assert_eq!(given, 2);
                assert!(
                    records
                        .iter()
                        .any(|r| r.agent.short_id == old && r.state == AgentState::Ended)
                );
                assert_eq!(root.written("name"), "ana");
            } else {
                assert_eq!(given, 1);
                assert!(records[0].holds_name);
                assert_eq!(records[0].state, AgentState::Living);
                assert!(!root.out().join("args").exists());
            }
        }
    }
}

/// `--saved` takes the name over from a living record of an earlier boot of this Mac: the
/// command prints the core's line that the old conversation was lost, the old record is ended
/// and kept under its short id, and a new record of the same type under a new short id ran in
/// the same start folder and ended.
///
/// Red: in `saved_found` in `crates/hylla-runtime/src/launch.rs`, change
/// `if earlier.as_ref() == Some(&record.agent.short_id) {` to `if false {`: the launch is
/// refused as not starting.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_start_of_a_record_of_an_earlier_boot_takes_it_over_and_says_so() {
    let root = Root::new().await;
    root.recording_stand_in();
    let old = root.living_record_of_an_earlier_boot("ana").await;
    let launched = root.run(&["launch", "--saved=ana"]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(0), "{stderr}");
    assert!(
        stderr.contains(
            "hylla launch: took over the name ana from agent record aaaaaa, of an earlier boot \
             of this Mac: that record is ended, and its conversation was lost."
        ),
        "{stderr}"
    );
    let (given, kept) = root.records().await;
    assert_eq!((given, kept.len()), (2, 2), "{kept:?}");
    for record in &kept {
        assert_eq!(record.state, AgentState::Ended, "{record:?}");
        assert_eq!(record.agent.name, "ana", "{record:?}");
    }
    assert!(kept.iter().any(|record| record.agent.short_id == old));
    assert_eq!(root.written("name"), "ana");
    assert_eq!(root.written("type"), "builder");
    assert_eq!(
        root.written("folder").trim_end(),
        root.start().to_str().expect("utf8")
    );
}

/// `--saved` of a name held by a living record of an earlier boot of this Mac: `--preview`
/// shows the take-over and changes no record; a save of the edited call with `--start` saves
/// the call, then takes the name over as the launch alone does, and the program gets the
/// edited call in the record's start folder.
///
/// Red: in `save_call` in `crates/hylla-runtime/src/launch.rs`, change
/// `SavedFound::Starting(record) | SavedFound::OfAnEarlierBoot(record) => record,` to
/// `SavedFound::Starting(record) => record,` and
/// `SavedFound::OfAnEarlierBoot(record) => starting_only(record, name)?,`: the save is refused
/// as not starting. Also red: in `launch_preview` there, change
/// `SavedFound::OfAnEarlierBoot(record) => (record, true),` to
/// `SavedFound::OfAnEarlierBoot(record) => (starting_only(record, name)?, false),`. Also red: in
/// `preview` in `crates/hylla-cli/src/cmd/launch.rs`, set `takes_back: None`: the JSON preview
/// lacks the take-back.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_record_of_an_earlier_boot_is_previewed_and_its_call_saved_then_started() {
    let root = Root::new().await;
    root.recording_stand_in();
    let old = root.living_record_of_an_earlier_boot("ana").await;
    let previewed = root.run(&["launch", "--saved=ana", "--preview"]);
    assert_eq!(
        previewed.status.code(),
        Some(0),
        "{}",
        stderr_of(&previewed)
    );
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    let take_back = format!(
        "name ana is held by agent record aaaaaa, of an earlier boot of this Mac: the start takes \
         the name back, ends that record and keeps it, and its conversation is lost. It starts a \
         new agent with a new short id, of type builder, in {}, with the call shown below",
        root.start().display()
    );
    assert!(shown.contains(&take_back), "{shown}");
    let previewed = root.run(&["--json", "launch", "--saved=ana", "--preview"]);
    assert_eq!(
        previewed.status.code(),
        Some(0),
        "{}",
        stderr_of(&previewed)
    );
    let report: Value = serde_json::from_slice(&previewed.stdout).expect("the preview is JSON");
    assert_eq!(
        report["takes_back"],
        serde_json::json!({
            "name": "ana",
            "from": "aaaaaa",
            "start_folder": root.start().to_str().expect("utf8"),
        }),
        "{report}"
    );
    let (given, kept) = root.records().await;
    assert_eq!((given, kept.len()), (1, 1), "{kept:?}");
    assert_eq!(
        (kept[0].state, kept[0].holds_name),
        (AgentState::Living, true)
    );

    let launched = root.run(&[
        "launch",
        "--saved=ana",
        "--word=6.2=plan",
        "--save-profile=mine",
        "--start",
    ]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(0), "{stderr}");
    let profile = format!(
        "hylla launch: saved start profile \"mine\" for project {}\n",
        project_of(&root)
    );
    let took_over = "hylla launch: took over the name ana from agent record aaaaaa, of an earlier \
                     boot of this Mac: that record is ended, and its conversation was lost.";
    let at = |line: &str| {
        stderr
            .find(line)
            .unwrap_or_else(|| panic!("{line:?} in {stderr}"))
    };
    assert!(
        at(&profile) < at(took_over),
        "the save is said first: {stderr}"
    );
    let (given, kept) = root.records().await;
    assert_eq!((given, kept.len()), (2, 2), "{kept:?}");
    for record in &kept {
        assert_eq!(record.state, AgentState::Ended, "{record:?}");
        assert_eq!(record.agent.name, "ana", "{record:?}");
    }
    assert!(kept.iter().any(|record| record.agent.short_id == old));
    let got: Vec<String> = root
        .written("args")
        .split_terminator('\0')
        .map(str::to_owned)
        .collect();
    let mode = got
        .iter()
        .position(|word| word == "--permission-mode")
        .expect("the permission mode flag");
    assert_eq!(
        got.get(mode + 1).map(String::as_str),
        Some("plan"),
        "{got:?}"
    );
    assert_eq!(
        root.written("folder").trim_end(),
        root.start().to_str().expect("utf8")
    );
}

/// A launch that took the name over and then stopped prints, with the stop, the core's line
/// that the record of the earlier boot stays ended and the name is free: here the prompt file
/// is refused, after the save.
///
/// Red: in `stopped` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `took_over: err.took_over_line(),` to `took_over: None,`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_launch_that_took_a_name_over_and_stopped_says_the_name_is_free() {
    let root = Root::new().await;
    root.recording_stand_in();
    let old = root.living_record_of_an_earlier_boot("ana").await;
    let prompt = root.base.join("prompt");
    std::fs::write(&prompt, "hello").expect("the prompt file");
    std::fs::set_permissions(&prompt, std::fs::Permissions::from_mode(0o644))
        .expect("a prompt file others may read");
    let prompt_file = format!("--prompt-file={}", prompt.display());
    let launched = root.run(&["launch", "builder", "--name=ana", &prompt_file]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("record: removed"), "{stderr}");
    assert!(
        stderr.contains(
            "hylla launch: this launch took over the name ana from agent record aaaaaa, of an \
             earlier boot of this Mac, before it stopped: that record is ended and stays ended, \
             and its conversation was lost. The name ana is free now."
        ),
        "{stderr}"
    );
    let (given, kept) = root.records().await;
    assert_eq!((given, kept.len()), (2, 1), "{kept:?}");
    assert_eq!(kept[0].agent.short_id, old);
    assert_eq!(kept[0].state, AgentState::Ended);
}

/// The refusal of `--name` with no type, as the command prints it.
const NAME_NEEDS_TYPE: &str = "hylla launch: --name names a new agent and needs its type: hylla \
                               launch <TYPE> --name=<NAME>. To start an agent a workflow saved, \
                               the word is --saved=<NAME>.";

/// `--name` with no type is refused in words that name both forms, with exit status 2, as for
/// clap's usage errors. This covers the line `--name=X --prompt-file=P -- extra`. Nothing is
/// saved, minted or started, and a prompt file is left unread.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `if args.name.is_some() && args.agent_type.is_none() {` to `if false {`, so the launch
/// screen opens instead. Also red: in the refusal there, change `exit: 2,` to `exit: 1,`.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_with_no_type_is_refused_and_nothing_is_saved() {
    let root = Root::new().await;
    root.recording_stand_in();
    let path = root.base.join("prompt.txt");
    std::fs::write(&path, "hello").expect("the prompt file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode 600");
    let flag = format!("--prompt-file={}", path.display());
    for args in [
        &["launch", "--name=ana"][..],
        &["launch", "--name=ana", flag.as_str(), "--", "extra"],
    ] {
        let launched = root.run(args);
        let stderr = stderr_of(&launched);
        assert_eq!(launched.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(NAME_NEEDS_TYPE), "{args:?}: {stderr}");
    }
    assert!(path.exists(), "the prompt file is left");
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "nothing was minted");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// A name another agent holds stops a new start at the record, in the core's words. Nothing of
/// this launch is saved, nothing starts, and the prompt file is left, since the draw comes
/// before the file is taken.
///
/// Red: in `ask_with` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `agent_name: args.name,` to `agent_name: None,`, so a name is drawn and the program starts.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_name_another_agent_holds_stops_loudly_and_leaves_the_prompt_file() {
    let root = Root::new().await;
    root.recording_stand_in();
    root.draw("ana", &root.start()).await;
    let path = root.base.join("prompt.txt");
    std::fs::write(&path, "hello").expect("the prompt file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode 600");
    let flag = format!("--prompt-file={}", path.display());
    let launched = root.run(&["launch", "builder", "--name=ana", &flag]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(
            "hylla launch: stopped at the agent record: the name ana is held by another agent \
             Hylla started"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("record: none saved"), "{stderr}");
    assert!(path.exists(), "the prompt file is left");
    assert!(!root.out().join("args").exists(), "nothing started");
    let (given, kept) = root.records().await;
    assert_eq!(
        (given, kept.len()),
        (1, 1),
        "only the held record: {kept:?}"
    );
    assert_eq!(kept[0].agent.name, "ana");
}

/// The board can stop after saving a starting record but before running the saved command.
/// A new launcher can still run that same record after the lost pass.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_start_after_restart_claims_the_board_record() {
    let root = Root::new().await;
    root.recording_stand_in();
    root.draw("ana", &root.start()).await;
    let (_, before) = root.records().await;
    let [starting] = before.as_slice() else {
        panic!("{before:?}")
    };
    assert_eq!(starting.state, AgentState::Starting);
    assert!(starting.agent.host.is_none());
    root.settings()
        .agent_records_lost_pass(root.dirs().agent_hosts().path.as_std_path(), None)
        .await
        .expect("restart pass");
    let launched = root.run(&["launch", "--saved=ana"]);
    assert!(launched.status.success(), "{}", stderr_of(&launched));
    let ended = root.the_one_ended_record().await;
    assert_eq!(ended.agent.short_id, starting.agent.short_id);
    assert_eq!(root.written("name"), "ana");
    assert!(
        ended.agent.host.and_then(|mark| mark.boot).is_some(),
        "the saved launch must record its boot"
    );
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
#[cfg(target_os = "macos")]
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

/// A prompt file others may read stops the launch loudly, and the file is left. The file is
/// taken after the draw, so the stop removes the record drawn, and its short id stays given.
///
/// Red: in `private_file` in `crates/hylla-runtime/src/launch.rs`, change
/// `if meta.mode() & 0o077 != 0 {` to `if meta.mode() & 0o000 != 0 {`.
#[cfg(target_os = "macos")]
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
    assert!(stderr.contains("record: removed"), "{stderr}");
    assert!(path.exists(), "the refused file is left");
    let (given, kept) = root.records().await;
    assert_eq!(given, 1, "the draw gave one short id");
    assert!(kept.is_empty(), "no record is left: {kept:?}");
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
#[cfg(target_os = "macos")]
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

/// The longest the record-step test waits for each thing: the launch's host claim, the
/// stopping line, and the end once the test lets go of the settings store.
const STEP_CEILING: Duration = Duration::from_secs(60);

/// How long the record-step test watches the launch stay alive after its second interrupt.
const ALIVE_WATCH: Duration = Duration::from_millis(500);

/// The line a launch prints at once when an interrupt arrives while its record step runs.
const STOPPING_AT_RECORD: &str = "hylla launch: stopping after the agent record";

/// The start of the stop line of a launch an interrupt stopped at its record step.
const STOPPED_AT_RECORD: &str = "hylla launch: stopped at the agent record: interrupted";

/// Holds the write lock of `root`'s settings store through a connection of the test's own,
/// until that connection commits or is dropped. Every write to the store waits on it; reads go
/// on beside it, since the store keeps a write-ahead log.
fn hold_settings_writes(root: &Root) -> rusqlite::Connection {
    let held = rusqlite::Connection::open(root.data_dir().join("settings.db"))
        .expect("open the settings store");
    let mode: String = held
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("the journal mode");
    assert_eq!(mode, "wal", "reads go on beside the held lock only in WAL");
    held.execute_batch("BEGIN IMMEDIATE")
        .expect("take the settings store's write lock");
    held
}

/// Whether a launch has claimed its place as a host of agents in `root`: a published `host-`
/// folder is there.
fn host_claimed(root: &Root) -> bool {
    std::fs::read_dir(root.data_dir().join("agent-hosts")).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .any(|name| name.to_string_lossy().starts_with("host-"))
    })
}

/// Reads `stderr` line by line on a thread of its own, so the test can wait for one line while
/// the launch still runs. The thread ends when the stream closes.
fn stderr_lines(stderr: std::process::ChildStderr) -> std::sync::mpsc::Receiver<String> {
    use std::io::BufRead as _;

    let (send, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if send.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

/// Moves every line `lines` holds now into `seen`.
fn drain(lines: &std::sync::mpsc::Receiver<String>, seen: &mut Vec<String>) {
    seen.extend(lines.try_iter());
}

/// Ends the group `group` the test made, and fails the test with `what` and the launch's
/// stderr read so far.
fn give_up(child: &mut std::process::Child, group: &str, what: &str, seen: &[String]) -> ! {
    // WHY ignored: the panic below says what failed; these only end and reap the group.
    let _ = kill_group("-KILL", group);
    let _ = child.wait();
    panic!("{what}:\n{}", seen.join("\n"));
}

/// Sends an interrupt to the group `group` the test made, or fails the test.
fn send_interrupt(
    child: &mut std::process::Child,
    group: &str,
    lines: &std::sync::mpsc::Receiver<String>,
    seen: &mut Vec<String>,
) {
    if !kill_group("-INT", group).is_ok_and(|sent| sent.success()) {
        drain(lines, seen);
        give_up(child, group, "the interrupt was not sent", seen);
    }
}

/// Waits up to `ceiling` for a line from `lines` that holds `want`, and keeps every line read
/// in `seen`.
async fn wait_for_line(
    lines: &std::sync::mpsc::Receiver<String>,
    seen: &mut Vec<String>,
    want: &str,
    ceiling: Duration,
) -> bool {
    let began = Instant::now();
    loop {
        for line in lines.try_iter() {
            let found = line.contains(want);
            seen.push(line);
            if found {
                return true;
            }
        }
        if began.elapsed() > ceiling {
            return false;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// A real interrupt while the record step runs, sent to the launch's own process group as a
/// terminal sends Ctrl-C, gets the stopping line on stderr at once, before the step ends. A
/// second interrupt changes nothing: the launch stays alive. When the step ends, the launch
/// stops with exit 130, its stop line says the record was removed, and no record, no run
/// folder and no sign of the program are left.
///
/// The test holds the record step open: it holds the settings store's write lock through its
/// own connection, so the draw's save waits until the test lets go. The launch's reads before
/// the save go on beside the lock: the store keeps a write-ahead log, and the seeds of a store
/// already seeded only read. The first interrupt goes once the launch has claimed its place as
/// a host of agents, which comes after the signal streams are made and right before the draw.
///
/// Red: in `crates/hylla-runtime/src/launch.rs`, make the signal streams after the record step.
/// In `launch_agent`, change the first statement and the call after it,
/// `let signals = Signals::take().map_err(|err| { ... })?;` and
/// `Box::pin(launch_watched(ask, calls, signals)).await`, to
/// `Box::pin(launch_watched(ask, calls, Late(None))).await`, and add a `Late(Option<Signals>)`
/// whose `arrived` makes the streams with `Signals::take()` when asked after
/// `LaunchStep::Record`, whose `next_signal` waits forever while it has none, and which
/// passes every call on to the streams once made. The interrupt during the draw then ends the
/// process by its default action: no stopping line and no exit 130. Also red: in
/// `print_stopping` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `"hylla launch: {words}"` to `"{words}"`, or to `"hylla launch: {words}."`.
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "off macOS the stopping line never comes and the cause is not read yet; runs on macOS; card 9751f582-d0d0-48a6-bf65-bfbf1a06cdda"
)]
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupt_during_the_record_step_says_so_at_once_and_ends_with_130() {
    let root = Root::new().await;
    let marker = root.out().join("started");
    Root::stand_in(&root.bin(), &format!(": > '{}'", marker.display()));
    let held = hold_settings_writes(&root);
    let mut command = root.hylla(&["launch", "builder"]);
    command
        .process_group(0)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start hylla");
    // The group this test made: its id is the id of the process the test started.
    let group = format!("-{}", child.id());
    let lines = stderr_lines(child.stderr.take().expect("the launch's stderr"));
    let mut seen = Vec::new();
    let began = Instant::now();
    while !host_claimed(&root) {
        let ended = child.try_wait().expect("the launch's state").is_some();
        if ended || began.elapsed() > STEP_CEILING {
            drain(&lines, &mut seen);
            give_up(
                &mut child,
                &group,
                "the launch never reached the draw",
                &seen,
            );
        }
        tokio::time::sleep(POLL).await;
    }
    send_interrupt(&mut child, &group, &lines, &mut seen);
    if !wait_for_line(&lines, &mut seen, STOPPING_AT_RECORD, STEP_CEILING).await {
        give_up(
            &mut child,
            &group,
            "no stopping line while the draw waited",
            &seen,
        );
    }
    send_interrupt(&mut child, &group, &lines, &mut seen);
    let watched = Instant::now();
    while watched.elapsed() < ALIVE_WATCH {
        if child.try_wait().expect("the launch's state").is_some() {
            drain(&lines, &mut seen);
            give_up(
                &mut child,
                &group,
                "the second interrupt ended the launch",
                &seen,
            );
        }
        tokio::time::sleep(POLL).await;
    }
    held.execute_batch("COMMIT")
        .expect("let go of the settings store");
    drop(held);
    let let_go = Instant::now();
    while child.try_wait().expect("the launch's state").is_none() {
        if let_go.elapsed() > STEP_CEILING {
            drain(&lines, &mut seen);
            give_up(
                &mut child,
                &group,
                "the launch did not end after the draw",
                &seen,
            );
        }
        tokio::time::sleep(POLL).await;
    }
    let status = child.wait().expect("the launch's end");
    // The process has ended. Read what its stderr still holds, up to the ceiling, since a process
    // it left behind could keep the stream open.
    let ended = Instant::now();
    let mut left = STEP_CEILING;
    while let Ok(line) = lines.recv_timeout(left) {
        seen.push(line);
        left = STEP_CEILING.saturating_sub(ended.elapsed());
    }
    let stderr = seen.join("\n");
    assert_eq!(status.code(), Some(130), "{stderr}");
    let stopping = seen
        .iter()
        .filter(|line| line.contains("stopping after"))
        .count();
    assert_eq!(stopping, 1, "one stopping line:\n{stderr}");
    // The whole line, as read with its line end dropped: the command's prefix and the core's
    // words, and nothing after them.
    let first = seen
        .iter()
        .position(|line| line == STOPPING_AT_RECORD)
        .unwrap_or_else(|| panic!("no stopping line:\n{stderr}"));
    let stop = seen
        .iter()
        .position(|line| line.starts_with(STOPPED_AT_RECORD))
        .unwrap_or_else(|| panic!("no stop line:\n{stderr}"));
    assert!(first < stop, "the stopping line came first:\n{stderr}");
    assert!(seen[stop].contains("record: removed"), "{stderr}");
    let (given, kept) = root.records().await;
    assert_eq!(given, 1, "the draw gave one short id");
    assert!(kept.is_empty(), "no record is left: {kept:?}");
    assert!(!root.has_run_folder(), "no run folder is left");
    assert!(!marker.exists(), "the program never ran");
}

/// A board name another serve holds stops the launch at the board entry, in words that say it
/// is already connected. The program never starts, and the saved record is removed.
///
/// Red: in `run_begun` in `crates/hylla-runtime/src/launch.rs`, change
/// `let minted = if begun.uses_board_config {` to `let minted = if false {`, so no claim is
/// made and the stop comes at the fill.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn another_serve_holding_the_name_shows_already_connected() {
    const NAME: &str = "builder-held";
    let root = Root::new().await;
    root.recording_stand_in();
    root.draw(NAME, &root.start()).await;
    let sessions = root.dirs().board_sessions().path.into_std_path_buf();
    let held = hylla_settings::claim_board_name(&sessions, NAME).expect("a live session");
    let launched = root.run(&["launch", &format!("--saved={NAME}")]);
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

/// The project a launch in the root's start folder runs in, by its real path.
fn project_of(root: &Root) -> String {
    std::fs::canonicalize(root.start())
        .expect("the real start folder")
        .to_str()
        .expect("utf8")
        .to_owned()
}

/// A preview shows every word of the line with the row it came from, the before text too, what
/// only the save makes, and the file that would start. It saves nothing, mints nothing and
/// starts nothing.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/launch.rs`, change `if preview {` to
/// `if false {`. Also red: in `LaunchReport::human` there, change
/// `Self::Preview { lines, .. } => format!("hylla launch: {}", lines.join("\n")),` to
/// `Self::Preview { lines, .. } => lines.join("\n"),`.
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
    let program = format!("program: {}", root.bin().join("claude").display());
    let rows = format!(
        "rows for project {}, repository file not read: start profile claude-code (the user's \
         rows); components claude-program (the user's rows), claude-board-connection (the user's \
         rows), claude-channels (the user's rows), claude-name (the user's rows), claude-model \
         (the user's rows), claude-permission-mode (the user's rows), claude-agent-type (the \
         user's rows), claude-first-prompt (the user's rows)",
        project_of(&root)
    );
    let lines = [
        "hylla launch: preview of agent type builder (naming rule {type}{n}). Nothing is saved or \
         started.",
        "start profile claude-code, the type's own",
        rows.as_str(),
        "before: \"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000\"",
        "claude-program: \"claude\"",
        "claude-board-connection: \"--mcp-config\"",
        "claude-board-connection: \"{board_config}\"",
        "claude-channels: \"--dangerously-load-development-channels\"",
        "claude-channels: \"server:hylla_board\"",
        "claude-name: \"--name\"",
        "claude-name: \"{name}\"",
        "claude-model: \"--model\"",
        "claude-model: \"claude-opus-5-5\"",
        "claude-permission-mode: \"--permission-mode\"",
        "claude-permission-mode: \"auto\"",
        "claude-agent-type: \"--append-system-prompt\"",
        "claude-agent-type: \"Your Hylla agent type is builder.\"",
        "claude-first-prompt: \"hello\"",
        "extra words go before word 12, \"--append-system-prompt\"",
        "made at the save: name, id, board_config",
        program.as_str(),
    ];
    assert_eq!(shown, format!("{}\n", lines.join("\n")));
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "nothing was minted");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// A preview of a type with `--name` shows the name given, in the text and in the JSON, and
/// saves nothing.
///
/// Red: in `preview` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `name: previewed.given_name,` to `name: None,`. Also red: in `ask_with` there, change
/// `agent_name: args.name,` to `agent_name: None,`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_of_a_type_with_a_name_shows_the_name() {
    let root = Root::new().await;
    root.recording_stand_in();
    let previewed = root.run(&["launch", "builder", "--name=ana", "--preview"]);
    assert_eq!(
        previewed.status.code(),
        Some(0),
        "{}",
        stderr_of(&previewed)
    );
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    assert!(
        shown.starts_with(
            "hylla launch: preview of agent type builder, named ana (given; the naming rule is \
             not used). Nothing is saved or started.\n"
        ),
        "{shown}"
    );
    assert!(shown.contains("\nclaude-name: \"ana\"\n"), "{shown}");

    let json = root.run(&["--json", "launch", "builder", "--name=ana", "--preview"]);
    assert_eq!(json.status.code(), Some(0), "{}", stderr_of(&json));
    let report: Value = serde_json::from_slice(&json.stdout).expect("the preview is JSON");
    assert_eq!(report["outcome"], "preview", "{report}");
    assert_eq!(report["name"], "ana", "{report}");
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "nothing was minted");
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_type_profile_settings_select_the_default_preview() {
    let root = Root::new().await;
    root.recording_stand_in();
    let set = root.run(&[
        "settings",
        "set",
        "agent_types/builder",
        r#"{"start_profile":"codex"}"#,
    ]);
    assert!(set.status.success(), "{}", stderr_of(&set));
    let out = root.run(&["--json", "launch", "builder", "--name=ana", "--preview"]);
    // The fixture provides claude, not codex. Selection still produces a preview.
    assert_eq!(out.status.code(), Some(1), "{}", stderr_of(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("preview JSON");
    assert_eq!(report["outcome"], "preview");
    assert_eq!(report["profile"], "codex");
    assert_eq!(report["type_profile"], "codex");
    assert_eq!(report["words"][0]["component"], "codex-program");
    assert_eq!(root.records().await.0, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_get_shows_the_type_profile_while_preview_uses_the_project_choice() {
    let root = Root::new().await;
    root.recording_stand_in();
    let set = root.run(&[
        "settings",
        "set",
        "agent_types/builder",
        r#"{"start_profile":"codex"}"#,
    ]);
    assert!(set.status.success(), "{}", stderr_of(&set));
    let builder = root
        .settings()
        .agent_type_get_by_name("builder")
        .await
        .unwrap()
        .unwrap();
    // No CLI command sets the project's choice of profile for a type.
    rusqlite::Connection::open(root.data_dir().join("settings.db"))
        .unwrap()
        .execute(
            "INSERT INTO project_type_profiles (project, agent_type, profile, updated_at)
             VALUES (?1, ?2, 'claude-code', '2026-01-01T00:00:00Z')",
            [project_of(&root), builder.id],
        )
        .unwrap();
    let get = root.run(&["--json", "settings", "get", "agent_types/builder"]);
    assert!(get.status.success(), "{}", stderr_of(&get));
    let got: Value = serde_json::from_slice(&get.stdout).unwrap();
    let profile = got["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["key"] == "agent_types/builder.start_profile")
        .unwrap();
    assert_eq!(profile["value"], "codex");
    let out = root.run(&["--json", "launch", "builder", "--name=ana", "--preview"]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["outcome"], "preview");
    assert_eq!(report["profile"], "claude-code");
    assert_eq!(report["type_profile"], "claude-code");
    assert_eq!(root.records().await.0, 0);
}

/// A preview with `--profile` shows the words of the profile named, says which it used in place
/// of the type's own, in the text and in the JSON, and saves nothing. The stand-in is only
/// `claude`, so the codex line finds no program and exits 1. A profile no row has stops the
/// launch with words that name it, and saves nothing.
///
/// Red: in `ask_with` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `profile: args.profile,` to `profile: None,`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_with_another_profile_shows_it_and_an_unknown_profile_is_refused() {
    let root = Root::new().await;
    root.recording_stand_in();
    let previewed = root.run(&["launch", "builder", "--profile=codex", "--preview"]);
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    assert_eq!(previewed.status.code(), Some(1), "{shown}");
    assert!(
        shown.contains(
            "\nstart profile codex, asked for this launch in place of the type's own \
             claude-code\n"
        ),
        "{shown}"
    );
    assert!(shown.contains("\ncodex-program: \"codex\"\n"), "{shown}");
    assert!(!shown.contains("claude-program"), "{shown}");

    let json = root.run(&[
        "--json",
        "launch",
        "builder",
        "--profile",
        "codex",
        "--preview",
    ]);
    let report: Value = serde_json::from_slice(&json.stdout).expect("the preview is JSON");
    assert_eq!(report["outcome"], "preview", "{report}");
    assert_eq!(report["profile"], "codex", "{report}");
    assert_eq!(report["type_profile"], "claude-code", "{report}");
    assert_eq!(report["words"][0]["component"], "codex-program", "{report}");
    assert_eq!(report["profile_home"], "user", "{report}");
    assert_eq!(report["project"], project_of(&root).as_str(), "{report}");
    assert_eq!(report["repo_file"], Value::Null, "{report}");
    assert_eq!(
        report["component_homes"][0],
        serde_json::json!({"component": "codex-program", "home": "user"}),
        "{report}"
    );

    let refused = root.run(&["launch", "builder", "--profile=no-such-profile"]);
    let stderr = stderr_of(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("no start profile named \"no-such-profile\""),
        "{stderr}"
    );
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// A preview with the launch's own model and changes shows each changed word tagged as changed
/// for this launch, in the text and in the JSON, and saves nothing. A change that does not fit
/// the profile stops the launch with its reason, and saves nothing.
///
/// Red: in `LaunchArgs::call` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `words: self.word.clone(),` to `words: Vec::new(),`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_with_changes_tags_each_changed_word_and_a_misfit_is_refused() {
    let root = Root::new().await;
    root.recording_stand_in();
    let previewed = root.run(&[
        "launch",
        "builder",
        "--model=claude-made-up-1",
        "--word",
        "6.2=plan",
        "--unset=CLAUDE_CODE_AUTO_COMPACT_WINDOW",
        "--preview",
    ]);
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    assert_eq!(previewed.status.code(), Some(0), "{shown}");
    for line in [
        "\nbefore (changed for this launch): \"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1\"\n",
        "\nclaude-model (changed for this launch): \"claude-made-up-1\"\n",
        "\nclaude-permission-mode (changed for this launch): \"plan\"\n",
        "\nclaude-permission-mode: \"--permission-mode\"\n",
    ] {
        assert!(shown.contains(line), "{line:?} in {shown}");
    }

    let json = root.run(&[
        "--json",
        "launch",
        "builder",
        "--word=6.2=plan",
        "--preview",
    ]);
    let report: Value = serde_json::from_slice(&json.stdout).expect("the preview is JSON");
    let changed: Vec<&Value> = report["words"]
        .as_array()
        .expect("the words")
        .iter()
        .filter(|word| word["changed"] == true)
        .collect();
    assert_eq!(changed.len(), 1, "{report}");
    assert_eq!(changed[0]["text"], "plan", "{report}");

    let refused = root.run(&["launch", "builder", "--drop=9"]);
    let stderr = stderr_of(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("--drop names place 9, and the start profile has 8"),
        "{stderr}"
    );
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// `--save-profile` saves the edited call as a new start profile and starts nothing; a preview
/// from it shows the changed word as stored. A taken name is refused with the way out, and
/// `--replace` replaces it. `--replace` with no save is a usage error.
///
/// Red: in `LaunchArgs::save` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `replace: self.replace,` to `replace: false,`.
#[tokio::test(flavor = "multi_thread")]
async fn save_profile_saves_the_edited_call_and_starts_nothing() {
    let root = Root::new().await;
    root.recording_stand_in();
    let saved = root.run(&[
        "launch",
        "builder",
        "--word=6.2=plan",
        "--save-profile=mine",
    ]);
    let shown = String::from_utf8(saved.stdout.clone()).expect("utf8");
    assert_eq!(saved.status.code(), Some(0), "{shown}{}", stderr_of(&saved));
    let project = project_of(&root);
    assert!(
        shown.contains(&format!(
            "hylla launch: saved start component \"mine-claude-permission-mode\" for project \
             {project}\n"
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "hylla launch: saved start profile \"mine\" for project {project}\n"
        )),
        "{shown}"
    );
    assert_eq!(root.records().await.0, 0, "a save starts nothing");
    assert!(!root.out().join("args").exists(), "nothing started");

    let previewed = root.run(&["launch", "builder", "--profile=mine", "--preview"]);
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    assert!(
        shown.contains("\nmine-claude-permission-mode: \"plan\"\n"),
        "{shown}"
    );

    let refused = root.run(&[
        "launch",
        "builder",
        "--word=6.2=plan",
        "--save-profile=mine",
    ]);
    let stderr = stderr_of(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--replace"), "{stderr}");

    let json = root.run(&[
        "--json",
        "launch",
        "builder",
        "--word=6.2=default",
        "--save-profile=mine",
        "--replace",
    ]);
    let report: Value = serde_json::from_slice(&json.stdout).expect("the save is JSON");
    assert_eq!(report["outcome"], "saved", "{report}");
    assert_eq!(report["profile"]["name"], "mine", "{report}");
    assert_eq!(report["profile"]["replaced"], true, "{report}");

    let usage = root.run(&["launch", "builder", "--replace"]);
    assert_eq!(usage.status.code(), Some(2), "{}", stderr_of(&usage));
}

/// `--save-profile` with `--start` saves the edited call, prints the saved lines on stderr
/// before the launch, and starts the edited call: one record, ended, and the program got the
/// changed word.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `let (preview, save, start) = (args.preview, args.save(), args.start);` to
/// `let (preview, save, start) = (args.preview, args.save(), false);`. Also red: in
/// `print_saved` in the same file, drop the `writeln!`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn save_profile_with_start_saves_then_starts_the_edited_call() {
    let root = Root::new().await;
    root.recording_stand_in();
    let launched = root.run(&[
        "launch",
        "builder",
        "--word=6.2=plan",
        "--save-profile=mine",
        "--start",
    ]);
    let stderr = stderr_of(&launched);
    assert_eq!(launched.status.code(), Some(0), "{stderr}");
    let project = project_of(&root);
    let component = format!(
        "hylla launch: saved start component \"mine-claude-permission-mode\" for project {project}\n"
    );
    let profile = format!("hylla launch: saved start profile \"mine\" for project {project}\n");
    let record = root.the_one_ended_record().await;
    let ended = format!("hylla launch: {} ended: exit 0", record.agent.name);
    let at = |line: &str| {
        stderr
            .find(line)
            .unwrap_or_else(|| panic!("{line:?} in {stderr}"))
    };
    assert!(at(&component) < at(&profile), "{stderr}");
    assert!(
        at(&profile) < at(&ended),
        "the save is said before the launch: {stderr}"
    );

    let got: Vec<String> = root
        .written("args")
        .split_terminator('\0')
        .map(str::to_owned)
        .collect();
    let mode = got
        .iter()
        .position(|word| word == "--permission-mode")
        .expect("the permission mode flag");
    assert_eq!(
        got.get(mode + 1).map(String::as_str),
        Some("plan"),
        "{got:?}"
    );
    assert!(
        root.settings()
            .start_profile_get(&ProfileName::parse("mine").expect("a name"))
            .await
            .is_err(),
        "the profile is saved for the project, not in the user's rows"
    );
}

/// `--save-profile` with `--start` saves nothing when the preview refuses the launch: the
/// command previews the launch first. One case each: no `claude` on the search path, and a
/// take-over of a name whose kept start folder is gone. Each stops as the plain launch stops: the
/// stop on stderr and nothing on stdout, `"outcome": "stopped"` under `--json`, exit 1. No
/// profile and no component is saved, no record is made or changed, no run folder is made, and
/// nothing starts.
///
/// Red: in `run` in `crates/hylla-cli/src/cmd/launch.rs`, change `if start {` before the save
/// to `if false {`: the rows are saved, and then the launch is refused.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn save_profile_with_start_saves_nothing_when_the_preview_refuses_the_launch() {
    #[derive(Debug, Clone, Copy)]
    enum Refused {
        NoProgram,
        KeptFolderGone,
    }
    for refused in [Refused::NoProgram, Refused::KeptFolderGone] {
        let case = format!("{refused:?}");
        let root = Root::new().await;
        let who = match refused {
            Refused::NoProgram => "builder".to_owned(),
            Refused::KeptFolderGone => {
                root.recording_stand_in();
                let gone = root.base.join("gone");
                root.living_record_of_an_earlier_boot_in("ana", &gone).await;
                "--saved=ana".to_owned()
            }
        };
        let before = root.records().await;
        let call = [
            "launch",
            &who,
            "--word=6.2=plan",
            "--save-profile=mine",
            "--user",
            "--start",
        ];
        let launched = root.run(&call);
        let shown = String::from_utf8(launched.stdout.clone()).expect("utf8");
        let stderr = stderr_of(&launched);
        assert_eq!(launched.status.code(), Some(1), "{case}: {shown}{stderr}");
        assert_eq!(shown, "", "{case}: the stop is not on stdout");
        let stop = match refused {
            Refused::NoProgram => {
                "hylla launch: stopped at the program search: no program \"claude\""
            }
            Refused::KeptFolderGone => {
                "hylla launch: stopped at the agent record: the start folder "
            }
        };
        assert!(stderr.contains(stop), "{case}: {stderr}");
        assert!(!stderr.contains("saved start"), "{case}: {stderr}");

        let json = root.run(&[&["--json"][..], &call[..]].concat());
        assert_eq!(json.status.code(), Some(1), "{case}: {}", stderr_of(&json));
        let report: Value = serde_json::from_slice(&json.stdout).expect("the stop is JSON");
        assert_eq!(report["outcome"], "stopped", "{case}: {report}");

        let settings = root.settings();
        let profile = ProfileName::parse("mine").expect("a name");
        assert!(
            settings.start_profile_get(&profile).await.is_err(),
            "{case}: no profile is saved"
        );
        let component = ProfileName::parse("mine-claude-permission-mode").expect("a name");
        assert!(
            settings.start_component_get(&component).await.is_err(),
            "{case}: no component is saved"
        );
        assert_eq!(
            root.records().await,
            before,
            "{case}: no record made or changed"
        );
        assert!(!root.has_run_folder(), "{case}: no run folder is left");
        if matches!(refused, Refused::KeptFolderGone) {
            assert!(!root.out().join("args").exists(), "{case}: nothing started");
        }
    }
}

/// `--save-component PLACE:NAME` with `--user` saves the edited words of that place as a new
/// start component in the user's rows and starts nothing. A save not in the `PLACE:NAME` form stops with the save's refusal, and a
/// `--save-profile` of a profile an agent type starts with is refused naming the type; neither
/// saves anything.
///
/// Red: in `LaunchArgs::save` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `components: self.save_component.clone(),` to `components: Vec::new(),`. Also red: change
/// `user: self.user,` to `user: false,` there.
#[tokio::test(flavor = "multi_thread")]
async fn save_component_saves_one_place_and_a_misfit_or_a_types_profile_is_refused() {
    let root = Root::new().await;
    root.recording_stand_in();
    let saved = root.run(&[
        "launch",
        "builder",
        "--word=6.2=plan",
        "--save-component=6:my-mode",
        "--user",
    ]);
    let shown = String::from_utf8(saved.stdout.clone()).expect("utf8");
    assert_eq!(saved.status.code(), Some(0), "{shown}{}", stderr_of(&saved));
    assert!(
        shown.contains("hylla launch: saved start component \"my-mode\" in the user's rows\n"),
        "{shown}"
    );
    let my_mode = ProfileName::parse("my-mode").expect("a name");
    let stored = root
        .settings()
        .start_component_get(&my_mode)
        .await
        .expect("the saved component");
    assert_eq!(
        stored.words,
        vec![
            vec![StartPart::Text("--permission-mode".to_owned())],
            vec![StartPart::Text("plan".to_owned())],
        ]
    );
    assert_eq!(root.records().await.0, 0, "a save starts nothing");
    assert!(!root.out().join("args").exists(), "nothing started");

    let misfit = root.run(&["launch", "builder", "--save-component=my-other-mode"]);
    let stderr = stderr_of(&misfit);
    assert_eq!(misfit.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(
            "this launch's save is refused: --save-component number 1 is not <place>:<name>"
        ),
        "{stderr}"
    );
    let other = ProfileName::parse("my-other-mode").expect("a name");
    assert!(root.settings().start_component_get(&other).await.is_err());

    let refused = root.run(&[
        "launch",
        "builder",
        "--word=6.2=plan",
        "--save-profile=claude-code",
    ]);
    let stderr = stderr_of(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("start profile \"claude-code\" already exists, and agent types "),
        "{stderr}"
    );
    assert!(stderr.contains("builder"), "{stderr}");
    assert!(stderr.contains("give --replace"), "{stderr}");
    let named = ProfileName::parse("claude-code-claude-permission-mode").expect("a name");
    assert!(
        root.settings().start_component_get(&named).await.is_err(),
        "a refused save writes no component"
    );
    assert_eq!(root.records().await.0, 0, "a refusal starts nothing");
    assert!(!root.out().join("args").exists(), "nothing started");
}

/// A saved start whose record keeps a place change counted against places that have changed
/// since is refused with the way out; `--reset-call` starts it from its type's own line, and
/// saves nothing in a preview. `--reset-call` without `--saved` is a usage error.
///
/// Red: in `LaunchArgs::call` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `reset: self.reset_call,` to `reset: false,`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn reset_call_starts_a_saved_agent_from_its_types_own_line() {
    const NAME: &str = "builder-kept";
    let root = Root::new().await;
    root.recording_stand_in();
    root.draw(NAME, &root.start()).await;
    let (_, kept) = root.records().await;
    let short_id = kept
        .first()
        .expect("the drawn record")
        .agent
        .short_id
        .clone();
    let stale = hylla_settings::KeptCall {
        call: hylla_settings::LaunchCall {
            words: vec!["6.2=plan".to_owned()],
            ..hylla_settings::LaunchCall::default()
        },
        layout: Some(hylla_settings::CallLayout::default()),
    };
    root.settings()
        .agent_record_set_launch_call(&short_id, &stale)
        .await
        .expect("a kept call");

    let refused = root.run(&["launch", &format!("--saved={NAME}"), "--preview"]);
    let stderr = stderr_of(&refused);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("--reset-call"), "{stderr}");

    let fresh = root.run(&[
        "launch",
        &format!("--saved={NAME}"),
        "--reset-call",
        "--preview",
    ]);
    let fresh_stderr = stderr_of(&fresh);
    let shown = String::from_utf8(fresh.stdout).expect("utf8");
    assert_eq!(fresh.status.code(), Some(0), "{shown}{fresh_stderr}");
    assert!(!shown.contains("changed for this launch"), "{shown}");
    assert!(!root.out().join("args").exists(), "nothing started");

    let usage = root.run(&["launch", "builder", "--reset-call", "--preview"]);
    let stderr = stderr_of(&usage);
    assert_eq!(usage.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("--saved"), "{stderr}");
}

/// A preview with no `claude` on the search path shows the core's words for the miss, in the
/// text and in the JSON, exits 1, and saves nothing.
///
/// Red: in `preview` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `let exit = previewed.exit_status();` to `let exit = 0;`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_with_no_program_on_the_search_path_says_so_and_exits_1() {
    let root = Root::new().await;
    let words = "no program \"claude\" was found on the search path given. Install it, or put its \
                 folder on PATH";
    let previewed = root.run(&["launch", "builder", "--preview"]);
    let shown = String::from_utf8(previewed.stdout).expect("utf8");
    assert_eq!(previewed.status.code(), Some(1), "{shown}");
    let line = format!("\nprogram: {words}\n");
    assert!(shown.ends_with(&line), "{line:?} at the end of:\n{shown}");

    let json = root.run(&["--json", "launch", "builder", "--preview"]);
    assert_eq!(json.status.code(), Some(1), "{}", stderr_of(&json));
    let report: Value = serde_json::from_slice(&json.stdout).expect("the preview is JSON");
    assert_eq!(report["outcome"], "preview", "{report}");
    assert!(report["program"].is_null(), "{report}");
    assert_eq!(report["no_program"], words, "{report}");
    assert_eq!(root.records().await.0, 0, "no short id was given");
    assert!(!root.has_run_folder(), "nothing was minted");
}

/// A before word that sets `PATH` does not change which program runs: the stand-in on the
/// caller's search path runs, and the one in the folder the before word names does not.
///
/// Red: in `program_path` in `crates/hylla-runtime/src/launch.rs`, change
/// `find_program(&spec.program, search_path).ok_or_else(|| LaunchFault::ProgramNotFound {`
/// to `find_program(&spec.program, spec.envs.iter().find(|(name, _)| name == "PATH").map(|(_, path)| path.as_os_str())).ok_or_else(|| LaunchFault::ProgramNotFound {`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_before_word_that_sets_path_does_not_change_which_program_runs() {
    let root = Root::new().await;
    let elsewhere = root.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("the other folder");
    let out = root.out().display().to_string();
    Root::stand_in(&root.bin(), &format!("printf caller > '{out}/ran'"));
    Root::stand_in(&elsewhere, &format!("printf elsewhere > '{out}/ran'"));
    let settings = root.settings();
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

/// The preview JSON of a wrapped line names the first wrapper as the file the launch starts,
/// in `program`, and lists in `handed_on` the words it is handed to run itself; an unwrapped
/// line hands on nothing. Nothing is saved.
///
/// Red: in `preview` in `crates/hylla-cli/src/cmd/launch.rs`, change
/// `PreviewProgram::Wrapped { wrapper, hands_on } => (Some(wrapper), hands_on, None),` to
/// `PreviewProgram::Wrapped { wrapper, .. } => (Some(wrapper), Vec::new(), None),`.
#[tokio::test(flavor = "multi_thread")]
async fn preview_json_of_a_wrapped_line_names_the_wrapper_and_what_it_hands_on() {
    let root = Root::new().await;
    root.recording_stand_in();
    let preview = |root: &Root| -> Value {
        let json = root.run(&["--json", "launch", "builder", "--preview"]);
        assert_eq!(json.status.code(), Some(0), "{}", stderr_of(&json));
        serde_json::from_slice(&json.stdout).expect("the preview is JSON")
    };
    let unwrapped = preview(&root);
    let claude = root.bin().join("claude");
    let claude = claude.to_str().expect("utf8");
    assert_eq!(unwrapped["program"], claude, "{unwrapped}");
    assert_eq!(unwrapped["handed_on"], serde_json::json!([]), "{unwrapped}");

    let ful = root.bin().join("ful");
    std::fs::write(&ful, "#!/bin/sh\nexit 0\n").expect("the stand-in wrapper");
    std::fs::set_permissions(&ful, std::fs::Permissions::from_mode(0o755))
        .expect("the stand-in wrapper's mode");
    let wrapped_words = [
        vec![StartPart::Text("ful".to_owned())],
        vec![StartPart::Text("claude".to_owned())],
    ];
    let program = ProfileName::parse("claude-program").expect("a name");
    let settings = root.settings();
    settings
        .start_component_update(&program, &wrapped_words)
        .await
        .expect("the wrapped component");
    drop(settings);
    let wrapped = preview(&root);
    let ful = ful.to_str().expect("utf8");
    assert_eq!(wrapped["program"], ful, "{wrapped}");
    assert_eq!(
        wrapped["handed_on"],
        serde_json::json!(["claude"]),
        "{wrapped}"
    );
    assert!(wrapped["no_program"].is_null(), "{wrapped}");
    assert_eq!(root.records().await.0, 0, "no short id was given");
}
