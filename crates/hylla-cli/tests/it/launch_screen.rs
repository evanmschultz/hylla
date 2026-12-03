//! The launch screen's plain way, run as a person pipes it: the built `hylla` with no type and
//! no name, its answers on standard input, a data root under a temporary root the test removes,
//! and a stand-in `claude` the test writes as a small shell script. The child's search path is
//! the stand-in's folder alone. The last tests run the screen itself in a pseudo-terminal the
//! test opens, and close that terminal as a person closes a window.
//!
//! The board entry's mint probes a real serve, so the data root holds a corpus node and an
//! embedding route.

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Output, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
#[cfg(target_os = "macos")]
use hylla_config::{Cascade, Layer, resolve_data_dirs};
use hylla_config::{DATA_DIR_VAR, TEST_NO_REAL_DATA_DIR_VAR};
#[cfg(target_os = "macos")]
use hylla_runtime::{DrawAgent, board_admission, draw_agent};
#[cfg(target_os = "macos")]
use hylla_settings::AgentState;
use hylla_settings::{ProfileName, SettingsDb, StartEntry};

use crate::settings_rows;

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

    /// Stores a copy of the shipped `builder` type as `name` that names no start profile and no
    /// model, so it has no start line.
    async fn add_type_with_no_start_profile(&self, name: &str) {
        let settings = self.settings().await;
        let mut declared = settings
            .agent_type_get_by_name("builder")
            .await
            .expect("the builder")
            .expect("the builder is stored")
            .declaration;
        declared.name = name.to_owned();
        declared.profile = String::new();
        declared.model = String::new();
        settings
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("the type is stored");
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

// The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
/// The plain way end to end: the type picked by its number, an empty line for the type's own
/// start profile, one own word added as a row of the call, a prompt of two lines, an empty name
/// line, the call shown word by word with its sources on stdout, and "y". The stand-in gets the
/// prompt as one argument and the own word, and the one record ends ended, with the name the
/// naming rule drew.
///
/// Red: in `read_until_dot` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `lines.join("\n")` to `lines.join(" ")`, so the prompt's line break is lost.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn the_plain_way_starts_the_picked_type_with_the_prompt_as_one_argument() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!(
        "{builder}\n\nextra --extra-one\n\n{PROMPT}\n.\n\ny\n"
    ));
    let stdout = stdout_of(&launched);
    assert_eq!(
        launched.status.code(),
        Some(0),
        "{}\n{stdout}",
        stderr_of(&launched)
    );
    for line in [
        "hylla launch, 2 of 5: pick a start profile",
        "1. claude-code, the type's own: the user's rows; components: 8",
        "hylla launch, 3 of 5: the call",
        "1. claude-program (the user's rows): claude",
        "9. your own words: --extra-one",
        "hylla launch, 4 of 5: the first prompt and the name",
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
    let launched = root.launch(&format!("{builder}\n\n\n{PROMPT}\n.\n\nn\n"));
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
    let launched = root.launch(&format!("{builder}\n\n\nline one\n"));
    assert_stopped(
        &root,
        &launched,
        "stopped: the input ended inside the first prompt",
    )
    .await;
}

/// Picking a type with no start profile stops at the pick, in the core's words, before the
/// start profile is asked, with nothing saved or started.
///
/// Red: in `Screen::on_answer` in `crates/hylla-cli/src/cmd/launch_screen.rs`, in the
/// `Answer::Refused(words)` arm of the pick step, replace its body with
/// `self.step = Step::Profile;`, so the start profile is asked.
#[tokio::test(flavor = "multi_thread")]
async fn picking_a_type_with_no_start_profile_stops_and_saves_nothing() {
    let root = Root::new().await;
    root.add_type_with_no_start_profile("no-line").await;
    let no_line = root.number_of("no-line").await;
    let launched = root.launch(&format!("{no_line}\n\n\n{PROMPT}\n.\n\ny\n"));
    let stdout = stdout_of(&launched);
    assert!(
        !stdout.contains("2 of 5"),
        "the start profile was not asked:\n{stdout}"
    );
    assert_stopped(&root, &launched, "stopped at the start line: ").await;
}

/// A type whose start profile has no place for a first prompt skips the prompt and says why in
/// the core's words; the call is shown with no prompt word.
///
/// Red: in `Screen::on_answer` in `crates/hylla-cli/src/cmd/launch_screen.rs`, in the profile
/// step, change `self.prompt_skipped = call.no_prompt_place();` to
/// `self.prompt_skipped = None;`, so the prompt is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_with_no_place_for_a_prompt_skips_the_prompt_step() {
    let root = Root::new().await;
    root.add_type_with_no_prompt_place("quiet").await;
    let quiet = root.number_of("quiet").await;
    let launched = root.launch(&format!("{quiet}\n\n\n\nn\n"));
    let stdout = stdout_of(&launched);
    for line in [
        "The first prompt is skipped: ",
        "no place for a first prompt",
        "hylla launch, 4 of 5: the first prompt and the name",
        "hylla launch, 5 of 5: the whole call",
        "claude-program: claude",
    ] {
        assert!(stdout.contains(line), "{line:?} in:\n{stdout}");
    }
    assert!(
        !stdout.contains("Write the first prompt"),
        "the prompt was not asked:\n{stdout}"
    );
    assert_stopped(&root, &launched, "stopped: not started; nothing was saved").await;
}

/// A written name line names the new agent: the call shows the core's line for it, the
/// stand-in gets it, and the record holds it.
///
/// Red: in `plain_prompt` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `screen.name.set(text);` to `screen.name.set(String::new());`, so the rule draws the name.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_written_name_line_names_the_new_agent() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n\n\n{PROMPT}\n.\nana\ny\n"));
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
/// Red: in `plain_prompt` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `let Some(text) = ask_line(&question)? else {` to
/// `let Some(text) = Some(String::new()) else {`, so the "y" is read as the start answer.
#[tokio::test(flavor = "multi_thread")]
async fn input_one_line_short_starts_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!(
        "{builder}\n\nextra --extra-one\n\n{PROMPT}\n.\ny\n"
    ));
    assert!(
        stdout_of(&launched).contains("name y, given"),
        "the y was read as the name"
    );
    assert_stopped(&root, &launched, "stopped: not started; nothing was saved").await;
}

/// Input that ends before the name line stops with nothing saved or started.
///
/// Red: in `plain_prompt` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `let Some(text) = ask_line(&question)? else {` to
/// `let Some(text) = Some(String::new()) else {`, so the call is shown and asked.
#[tokio::test(flavor = "multi_thread")]
async fn input_that_ends_before_the_name_stops_and_saves_nothing() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n\n\n{PROMPT}\n.\n"));
    assert_stopped(&root, &launched, "stopped: the input ended before the name").await;
}

/// A change at the call step is asked of the core and reaches the program: a word given in
/// place and a model. The call step shows each change, and the stand-in gets the new words.
///
/// Red: in `plain_change` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `screen.keep_line(LineFor::Word(at, word), second)` to `screen.preview()`, so the word is
/// not given.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_change_at_the_call_step_reaches_the_program() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!(
        "{builder}\n\nword 6.2 default\nmodel claude-sonnet-5\n\n{PROMPT}\n.\n\ny\n"
    ));
    let stdout = stdout_of(&launched);
    assert_eq!(
        launched.status.code(),
        Some(0),
        "{}\n{stdout}",
        stderr_of(&launched)
    );
    for line in [
        "6. claude-permission-mode (the user's rows): --permission-mode default (words changed \
         for this launch)",
        "model: claude-sonnet-5",
    ] {
        assert!(stdout.contains(line), "{line:?} in:\n{stdout}");
    }
    let got = root.args().expect("the stand-in ran");
    let mode = got
        .iter()
        .position(|word| word == "--permission-mode")
        .expect("the permission mode");
    assert_eq!(
        got.get(mode + 1).map(String::as_str),
        Some("default"),
        "{got:?}"
    );
    let model = got
        .iter()
        .position(|word| word == "--model")
        .expect("the model");
    assert_eq!(
        got.get(model + 1).map(String::as_str),
        Some("claude-sonnet-5"),
        "{got:?}"
    );
}

/// A change the core refuses shows the core's words at the call step and is not kept: the
/// call stays as the core last read it, so going on starts that call.
///
/// Red: in `Screen::on_answer` in `crates/hylla-cli/src/cmd/launch_screen.rs`, in the call
/// step, change `self.call = read;` to `{}`, so the refused change stays and is asked again.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_change_is_not_kept() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!("{builder}\n\nset 1BAD=x\n\n{PROMPT}\n.\n\ny\n"));
    let stdout = stdout_of(&launched);
    assert!(
        stdout.contains(
            "the core refuses that change, so the call stays as it was: stopped at the start \
             line: this launch's change to its start line is refused: --set number 1 is not \
             NAME=VALUE"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("before: 1BAD=x"), "{stdout}");
    assert!(stdout.contains("4 of 5"), "{stdout}");
    assert_eq!(
        launched.status.code(),
        Some(0),
        "{}\n{stdout}",
        stderr_of(&launched)
    );
    assert!(root.args().is_some(), "the stand-in ran");
}

/// The whole call is saved as a new start profile for the project the folder is in, and
/// nothing is started. A later launch in the same folder lists the profile as the project's.
///
/// Red: in `plain_save` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `["p", rest @ ..] => (SaveKind::Profile, rest),` to `["p", ..] => return None,`.
#[tokio::test(flavor = "multi_thread")]
async fn the_whole_call_is_saved_as_a_profile_of_the_project() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    let launched = root.launch(&format!(
        "{builder}\n\nword 6.2 default\n\n{PROMPT}\n.\n\np mine\nn\n"
    ));
    let stdout = stdout_of(&launched);
    let project = root.start();
    let project = project.to_str().expect("utf8");
    for line in [
        format!("saved start component \"mine-claude-permission-mode\" for project {project}"),
        format!("saved start profile \"mine\" for project {project}"),
    ] {
        assert!(stdout.contains(&line), "{line:?} in:\n{stdout}");
    }
    assert_stopped(
        &root,
        &launched,
        "stopped: not started; the rows saved are kept",
    )
    .await;

    let again = root.launch(&format!("{builder}\n"));
    let stdout = stdout_of(&again);
    assert!(
        stdout.contains("mine: this project's rows; components: 8"),
        "{stdout}"
    );
}

/// The longest a screen test waits for the screen to show something, or for `hylla` to end.
const SCREEN_CEILING: Duration = Duration::from_secs(60);

impl Root {
    /// Saves a starting record of the shipped `builder` type that holds `name`, through the core.
    #[cfg(target_os = "macos")]
    async fn draw(&self, name: &str) {
        let settings = self.settings().await;
        let builder = settings
            .agent_type_get_by_name("builder")
            .await
            .expect("the builder")
            .expect("the builder is stored");
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            self.data_dir().to_str().expect("utf8").to_owned(),
        ))));
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        draw_agent(DrawAgent {
            settings: settings.clone(),
            admission: board_admission(&dirs).expect("the sessions folder"),
            type_id: builder.id,
            name: Some(name.to_owned()),
            terminal: None,
            start_folder: self.start().to_str().expect("utf8").to_owned(),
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

/// `hylla launch` with no type and no name in a pseudo-terminal the test holds, so the screen
/// itself runs. Dropping it ends `hylla`, whatever state it is in.
struct Window {
    hylla: Child,
    /// The test's end of the pseudo-terminal; `None` once the window is closed.
    terminal: Option<File>,
    /// Everything the screen wrote, control sequences and all.
    wrote: Vec<u8>,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.hylla.kill();
        let _ = self.hylla.wait();
    }
}

impl Window {
    fn open(root: &Root) -> Self {
        let (mut terminal, mut inner) = (-1, -1);
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty fills the two descriptors; both are owned below.
        let opened = unsafe {
            libc::openpty(
                &mut terminal,
                &mut inner,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                // A raw pointer is accepted where libc takes `*mut` (macOS) or `*const` (Linux).
                std::ptr::addr_of_mut!(size),
            )
        };
        assert_eq!(opened, 0, "openpty");
        // SAFETY: the two descriptors are open and owned by nothing else.
        let (terminal, inner) =
            unsafe { (File::from_raw_fd(terminal), OwnedFd::from_raw_fd(inner)) };
        // SAFETY: fcntl on an owned descriptor. The test's end is not passed on to hylla, or
        // closing it here would close no window.
        unsafe {
            libc::fcntl(terminal.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK);
            libc::fcntl(terminal.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        }
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command
            .arg("launch")
            .current_dir(root.start())
            .env(DATA_DIR_VAR, root.data_dir())
            .env(TEST_NO_REAL_DATA_DIR_VAR, "1")
            .env("HOME", root.home())
            .env("PATH", root.bin())
            .env("TERM", "xterm-256color")
            .stdin(Stdio::from(inner.try_clone().expect("the terminal")))
            .stdout(Stdio::from(inner.try_clone().expect("the terminal")))
            .stderr(Stdio::from(inner));
        // SAFETY: setsid and ioctl are async-signal-safe; they make the test's terminal the
        // terminal hylla is in, so closing it hangs hylla up.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
                Ok(())
            });
        }
        Self {
            hylla: command.spawn().expect("start hylla"),
            terminal: Some(terminal),
            wrote: Vec::new(),
        }
    }

    fn read_some(&mut self) {
        let mut buffer = [0u8; 4096];
        if let Some(terminal) = self.terminal.as_mut()
            && let Ok(count) = terminal.read(&mut buffer)
        {
            self.wrote.extend_from_slice(&buffer[..count]);
        }
    }

    /// What the window shows now, row by row. The screen draws only the cells that changed,
    /// each at its place, so the words on it are read from the cells, not from what was written.
    /// It follows what this screen writes: text, a place for the cursor, and an erased screen.
    fn shows(&self) -> String {
        let mut rows = vec![vec![' '; 100]; 24];
        let (mut row, mut column) = (0_usize, 0_usize);
        let wrote = String::from_utf8_lossy(&self.wrote);
        let mut text = wrote.chars().peekable();
        while let Some(sign) = text.next() {
            match sign {
                '\x1b' if text.peek() == Some(&'[') => {
                    text.next();
                    let mut sequence = String::new();
                    for next in text.by_ref() {
                        sequence.push(next);
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                    let last = sequence.pop().unwrap_or(' ');
                    let mut numbers = sequence
                        .split(';')
                        .map(|number| number.parse().unwrap_or(1));
                    match last {
                        'H' | 'f' => {
                            row = numbers.next().unwrap_or(1_usize).saturating_sub(1).min(23);
                            column = numbers.next().unwrap_or(1).saturating_sub(1).min(99);
                        }
                        'J' => rows = vec![vec![' '; 100]; 24],
                        'h' | 'l' if sequence == "?1049" => rows = vec![vec![' '; 100]; 24],
                        _ => {}
                    }
                }
                '\x1b' => {}
                '\r' => column = 0,
                '\n' => row = (row + 1).min(23),
                sign if !sign.is_control() => {
                    if column < 100 {
                        rows[row][column] = sign;
                    }
                    column += 1;
                }
                _ => {}
            }
        }
        rows.iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Waits until the window shows `words`.
    fn until_shown(&mut self, words: &str) {
        let end = Instant::now() + SCREEN_CEILING;
        while !self.shows().contains(words) {
            assert!(
                Instant::now() < end,
                "never showed {words:?}; shows:\n{}",
                self.shows()
            );
            self.read_some();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(target_os = "macos")]
    fn keys(&mut self, keys: &str) {
        self.terminal
            .as_mut()
            .expect("the window is open")
            .write_all(keys.as_bytes())
            .expect("type the keys");
    }

    /// Closes the window: the terminal hangs up.
    fn close(&mut self) {
        self.terminal = None;
    }

    /// Waits for `hylla`'s end and gives its exit code.
    fn exit_code(&mut self) -> Option<i32> {
        let end = Instant::now() + SCREEN_CEILING;
        loop {
            self.read_some();
            if let Some(status) = self.hylla.try_wait().expect("ask for hylla's end") {
                return status.code();
            }
            assert!(
                Instant::now() < end,
                "hylla did not end; shows:\n{}",
                self.shows()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A window closed on the first screen ends `hylla` with the hangup's exit status, and nothing
/// is saved or started.
///
/// Red: in `leave_on_signal` in `crates/hylla-cli/src/cmd/launch_screen.rs`, remove the line
/// `std::process::exit(i32::from(signal.exit_status()));`, so the screen waits for a key that
/// never comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_closed_on_the_first_screen_ends_hylla() {
    let root = Root::new().await;
    let mut window = Window::open(&root);
    window.until_shown("pick an agent type");
    window.close();
    assert_eq!(window.exit_code(), Some(129), "{}", window.shows());
    assert_eq!(root.given().await, 0, "no record was saved");
    assert_eq!(root.args(), None, "nothing started");
}

/// A start the core stops for a taken name opens the screen again at the name, with the core's
/// words; a window closed there ends `hylla` too, though the start before it took the hangup
/// in for the whole process. Only the record that held the name is kept, and nothing started.
///
/// Red: in `full_screen` in `crates/hylla-cli/src/cmd/launch_screen.rs`, change
/// `let watch = leave_on_signal(signals);` to `let watch = tokio::spawn(async move { drop(signals) });`,
/// so nothing acts on the hangup after the start.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_window_closed_on_the_screen_that_opened_again_ends_hylla() {
    let root = Root::new().await;
    let builder = root.number_of("builder").await;
    root.draw("ana").await;
    let mut window = Window::open(&root);
    window.until_shown("pick an agent type");
    window.keys(&"\x1b[B".repeat(builder - 1));
    window.keys("\r");
    window.until_shown("2 of 5");
    window.keys("\r");
    window.until_shown("3 of 5");
    window.keys("\t");
    window.until_shown("4 of 5");
    window.keys("hello\tana\r");
    window.until_shown("5 of 5");
    window.keys("\r");
    window.until_shown("the name ana is held by another agent");
    window.close();
    assert_eq!(window.exit_code(), Some(129), "{}", window.shows());
    assert_eq!(root.given().await, 1, "only the record that held the name");
    assert_eq!(root.args(), None, "nothing started");
}
