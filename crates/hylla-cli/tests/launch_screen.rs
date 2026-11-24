//! The launch screen's plain way, run as a person pipes it: the built `hylla` with no type and
//! no name, its answers on standard input, a data root under a temporary root the test removes,
//! and a stand-in `claude` the test writes as a small shell script. The child's search path is
//! the stand-in's folder alone.
//!
//! The board entry's mint probes a real serve, so the data root holds a corpus node and an
//! embedding route.

#![cfg(unix)]

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Output, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{DATA_DIR_VAR, TEST_NO_REAL_DATA_DIR_VAR};
use hylla_settings::{AgentState, ProfileName, SettingsDb, StartEntry};

mod settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/launch-screen-fixture";

/// The first prompt each test writes: two lines, 17 bytes.
const PROMPT: &str = "line one\nline two";

/// A temporary root that is removed when this is dropped. It holds the data root, the home
/// folder, the start folder, the stand-in's folder and the folder the stand-in writes into.
struct Root {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Root {
    /// A data root with one corpus node and an embedding route, so a serve starts; the shipped
    /// agent types and start rows; a stand-in that writes its arguments; and the empty folders
    /// of this root.
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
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
        root.recording_stand_in();
        root
    }

    fn data_dir(&self) -> PathBuf {
        self.base.join("state")
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }

    /// The folder `hylla` runs in, so the folder a launch of a type starts in.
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

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(
            Utf8PathBuf::from_path_buf(self.data_dir().join("settings.db")).expect("utf8"),
        )
        .await
        .expect("settings")
    }

    /// A stand-in `claude` that writes its arguments with a NUL after each into the out
    /// folder, then exits 0. It runs only shell builtins: its search path holds nothing else.
    fn recording_stand_in(&self) {
        let program = self.bin().join("claude");
        let out = self.out().display().to_string();
        std::fs::write(
            &program,
            format!("#!/bin/sh\nprintf '%s\\0' \"$@\" > '{out}/args'\nexit 0\n"),
        )
        .expect("the stand-in");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in's mode");
    }

    /// The arguments the stand-in got, or `None` when it never ran.
    fn args(&self) -> Option<Vec<String>> {
        let got = std::fs::read_to_string(self.out().join("args")).ok()?;
        Some(got.split_terminator('\0').map(str::to_owned).collect())
    }

    /// The number the plain way lists the stored agent type `name` under: its place among the
    /// types ordered by name, from 1.
    async fn number_of(&self, name: &str) -> usize {
        let types = self
            .settings()
            .await
            .agent_type_list(None)
            .await
            .expect("the types")
            .items;
        types
            .iter()
            .position(|row| row.declaration.name == name)
            .unwrap_or_else(|| panic!("the shipped type {name}"))
            + 1
    }

    /// Stores a copy of the shipped `builder` type as `name`, with a new start profile that
    /// holds only the program, so it has no place for a first prompt.
    async fn add_type_with_no_prompt_place(&self, name: &str) {
        let settings = self.settings().await;
        let profile = ProfileName::parse("no-prompt").expect("a name");
        let only_program = StartEntry {
            component: ProfileName::parse("claude-program").expect("a name"),
            optional: false,
        };
        settings
            .start_profile_create(&profile, "", &[only_program])
            .await
            .expect("the profile");
        let builder = settings
            .agent_type_get_by_name("builder")
            .await
            .expect("the builder")
            .expect("the builder is stored");
        let mut declared = builder.declaration;
        declared.name = name.to_owned();
        declared.profile = profile.as_str().to_owned();
        settings
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("the type is stored");
    }

    /// How many short ids this data root has given.
    async fn given(&self) -> usize {
        self.settings()
            .await
            .agent_short_ids_given()
            .await
            .expect("the ids")
            .len()
    }

    /// `hylla launch` with no type and no name, in the start folder, with this root's data
    /// root, home folder and search path only, and `input` on its standard input. Its output is
    /// piped, so it runs the plain way.
    fn launch(&self, input: &str) -> Output {
        let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .arg("launch")
            .current_dir(self.start())
            .env(DATA_DIR_VAR, self.data_dir())
            .env(TEST_NO_REAL_DATA_DIR_VAR, "1")
            .env("HOME", self.home())
            .env("PATH", self.bin())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start hylla");
        let mut stdin = child.stdin.take().expect("its input");
        // WHY ignored: a launch that stops early closes its input before all of it is written.
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        child.wait_with_output().expect("the launch's end")
    }
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Asserts a stop: exit 1, a `hylla launch: ` line that goes on with `words` on stderr, no
/// short id given and no program started.
async fn assert_stopped(root: &Root, launched: &Output, words: &str) {
    let stderr = stderr_of(launched);
    assert_eq!(launched.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("hylla launch: {words}")),
        "{words:?} in:\n{stderr}"
    );
    assert_eq!(root.given().await, 0, "no record was saved");
    assert_eq!(root.args(), None, "nothing started");
}

/// The plain way end to end: the type picked by its number, a prompt of two lines, one extra
/// word, an empty name line, the call shown word by word with its sources on stdout, and "y".
/// The stand-in gets the prompt as one argument and the extra word, and the one record ends
/// ended, with the name the naming rule drew.
///
/// Red: in `read_until_dot` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `lines.join("\n")` to `lines.join(" ")`, so the prompt's line break is lost.
#[tokio::test(flavor = "multi_thread")]
async fn the_plain_way_starts_the_picked_type_with_the_prompt_as_one_argument() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n{PROMPT}\n.\n--extra-one\n.\n\ny\n"));
    let stdout = stdout_of(&launched);
    assert_eq!(
        launched.status.code(),
        Some(0),
        "{}\n{stdout}",
        stderr_of(&launched)
    );
    for line in [
        "hylla launch, 4 of 5: the agent's name",
        "Name (empty: drawn by the rule {type}{n}): ",
        "hylla launch, 5 of 5: the whole call",
        "agent type builder",
        "the name and the short id are made when you start it",
        "before: ",
        "claude-program: claude",
        "claude-name: {name} (made when you start it)",
        "yours: --extra-one",
        "claude-first-prompt: line one … (2 lines, 17 bytes)",
    ] {
        assert!(stdout.contains(line), "{line:?} in:\n{stdout}");
    }
    assert!(!stdout.contains("line two"), "{stdout}");
    let got = root.args().expect("the stand-in ran");
    assert_eq!(
        got.iter().filter(|word| *word == PROMPT).count(),
        1,
        "{got:?}"
    );
    assert!(got.iter().any(|word| word == "--extra-one"), "{got:?}");
    let settings = root.settings().await;
    let given = settings.agent_short_ids_given().await.expect("the ids");
    assert_eq!(given.len(), 1, "one record in all");
    let record = settings
        .agent_record_get(given.first().expect("one short id"))
        .await
        .expect("a record")
        .expect("the record is kept");
    assert_eq!(record.state, AgentState::Ended, "{record:?}");
    assert_eq!(record.agent.name, "builder1", "{record:?}");
}

/// "n" at the last question stops with nothing saved or started.
///
/// Red: in `plain_call` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `if matches!(answer.as_deref().map(str::trim), Some("y" | "yes")) {` to `if true {`.
#[tokio::test(flavor = "multi_thread")]
async fn no_at_the_last_question_stops_and_saves_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n{PROMPT}\n.\n.\n\nn\n"));
    assert!(
        stdout_of(&launched).contains("claude-program: claude"),
        "the call was shown first"
    );
    assert_stopped(&root, &launched, "stopped: not started; nothing was saved").await;
}

/// Input that ends inside the first prompt stops with nothing saved or started.
///
/// Red: in `read_until_dot` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `None => return Ok(None),` to `None => return Ok(Some(lines.join("\n"))),`, so the prompt
/// is taken and the stop comes later, in other words.
#[tokio::test(flavor = "multi_thread")]
async fn input_that_ends_inside_the_prompt_stops_and_saves_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\nline one\n"));
    assert_stopped(
        &root,
        &launched,
        "stopped: the input ended inside the first prompt",
    )
    .await;
}

/// Picking a type with no start profile stops at the pick, in the core's words, before the
/// prompt is asked, with nothing saved or started.
///
/// Red: in `Screen::on_answer` in `crates/hylla-cli/src/cmd/launch_screen.rs`, in the
/// `Answer::Refused(words)` arm of the pick step, replace its body with
/// `self.step = Step::Prompt;`, so the prompt is asked.
#[tokio::test(flavor = "multi_thread")]
async fn picking_a_type_with_no_start_profile_stops_and_saves_nothing() {
    let root = Root::new().await;
    let orch = root.number_of("orch").await;
    let launched = root.launch(&format!("{orch}\n{PROMPT}\n.\n.\n\ny\n"));
    let stdout = stdout_of(&launched);
    assert!(
        !stdout.contains("2 of 5"),
        "the prompt was not asked:\n{stdout}"
    );
    assert_stopped(&root, &launched, "stopped at the start line: ").await;
}

/// A type whose start profile has no place for a first prompt skips the prompt step and says
/// why in the core's words; the call is shown with no prompt word.
///
/// Red: in `Screen::on_answer` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `self.prompt_skipped = call.no_prompt_place();` to `self.prompt_skipped = None;`, so the
/// prompt is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_with_no_place_for_a_prompt_skips_the_prompt_step() {
    let root = Root::new().await;
    root.add_type_with_no_prompt_place("quiet").await;
    let quiet = root.number_of("quiet").await;
    let launched = root.launch(&format!("{quiet}\n.\n\nn\n"));
    let stdout = stdout_of(&launched);
    for line in [
        "The first prompt is skipped: ",
        "no place for a first prompt",
        "hylla launch, 3 of 5: extra words",
        "hylla launch, 5 of 5: the whole call",
        "claude-program: claude",
    ] {
        assert!(stdout.contains(line), "{line:?} in:\n{stdout}");
    }
    assert!(
        !stdout.contains("2 of 5"),
        "the prompt was not asked:\n{stdout}"
    );
    assert_stopped(&root, &launched, "stopped: not started; nothing was saved").await;
}

/// A written name line names the new agent: the call shows the core's line for it, the
/// stand-in gets it, and the record holds it.
///
/// Red: in `plain_name` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `screen.name.set(text);` to `screen.name.set(String::new());`, so the rule draws the name.
#[tokio::test(flavor = "multi_thread")]
async fn a_written_name_line_names_the_new_agent() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n{PROMPT}\n.\n.\nana\ny\n"));
    let stdout = stdout_of(&launched);
    assert_eq!(
        launched.status.code(),
        Some(0),
        "{}\n{stdout}",
        stderr_of(&launched)
    );
    assert!(stdout.contains("name ana, given"), "{stdout}");
    let got = root.args().expect("the stand-in ran");
    assert!(got.iter().any(|word| word == "ana"), "{got:?}");
    let settings = root.settings().await;
    let given = settings.agent_short_ids_given().await.expect("the ids");
    let record = settings
        .agent_record_get(given.first().expect("one short id"))
        .await
        .expect("a record")
        .expect("the record is kept");
    assert_eq!(record.agent.name, "ana", "{record:?}");
}

/// Input written before the name step, one line short, starts nothing: its "y" is read as the
/// name, and the input ends at the last question, which stops with nothing saved or started.
///
/// Red: in `plain_name` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `let Some(text) = ask_line(&question)? else {` to
/// `let Some(text) = Some(String::new()) else {`, so the "y" is read as the start answer.
#[tokio::test(flavor = "multi_thread")]
async fn input_one_line_short_starts_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n{PROMPT}\n.\n--extra-one\n.\ny\n"));
    assert!(
        stdout_of(&launched).contains("name y, given"),
        "the y was read as the name"
    );
    assert_stopped(&root, &launched, "stopped: not started; nothing was saved").await;
}

/// Input that ends before the name line stops with nothing saved or started.
///
/// Red: in `plain_name` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `let Some(text) = ask_line(&question)? else {` to
/// `let Some(text) = Some(String::new()) else {`, so the call is shown and asked.
#[tokio::test(flavor = "multi_thread")]
async fn input_that_ends_before_the_name_stops_and_saves_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n{PROMPT}\n.\n.\n"));
    assert_stopped(&root, &launched, "stopped: the input ended before the name").await;
}
