//! The launch of an agent in a terminal tab of its own, against a real session daemon.
//!
//! The daemon runs in a copy of this test binary, bound on its own socket in a temporary folder,
//! and is killed when its check leaves. The launched program is a stand-in named `hylla`: a small
//! shell script that writes down each of its words, the prompt it read and the prompt file's mode
//! as it read it. The agents' records are a test double that writes down each call in order. No
//! test sleeps to pass time: each wait is bounded and names what it waited for.

#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use hylla_core::{
    AgentStarts, Launch, LaunchRequest, PROMPT_FOLDER, Reason, Receipt, Refusal, Removal,
    RemovalFailed, SaveRefused, Saved, StartRefused, Terminal, Undone, Unstarted, WordFault,
    launch_in_tab,
};
use hylla_sessions::proto::{self, Tag};
use hylla_sessions::{
    Client, ClientError, Config, Daemon, Event, Listed, Open, Watch, list, watch,
};
use hylla_settings::LaunchCall;
use hylla_settings::launcher_arguments::VALUE_LIMIT;

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
/// The bound a call gets where the daemon is expected to answer.
const CALL: Duration = Duration::from_secs(5);
/// The daemon's own bound on each client.
const DAEMON_BOUND: Duration = Duration::from_millis(2000);
/// The test that a copy of this binary runs to be a daemon.
const DAEMON_TEST: &str = "a_copy_of_this_binary_runs_a_daemon_here";
/// Marks a copy of this binary as a daemon; the socket follows.
const ROLE: &str = "launch-in-tab-daemon";
/// The line the daemon writes once it is bound.
const BOUND_LINE: &str = "launch-in-tab daemon bound";
/// The terminal session every launch asks for.
const SESSION: &str = "agent-tab-1";
/// The name of the prompt file a launch for [`SESSION`] writes.
const PROMPT_FILE: &str = "hylla-prompt-agent-tab-1.txt";
/// The space every launch opens its tab in.
const SPACE: &str = "space-7";
/// The agent type every launch starts.
const AGENT_TYPE: &str = "coder";
/// The name a workflow declares.
const NAME: &str = "fable-9";
/// The name the test double draws when none is declared.
const DRAWN: &str = "drawn-4";
/// The short id the test double saves every record under.
const SHORT_ID: &str = "a1b2c3";
/// A prompt of several lines, with both quotes, a backslash, a history mark, a command
/// substitution and letters outside ASCII.
const PROMPT: &str = "line one\nhe said \"two\" and 'three'\na \\ backslash, !! and $(touch x)\n\
                      n\u{e5}me caf\u{e9} \u{65e5}\u{672c}\n";
/// What a file someone else put at the prompt file's name holds.
const OTHER_FILE: &str = "someone else's file";
/// The extra words every launch passes, each plain but each one a shell would read as syntax.
const WORDS: [&str; 4] = ["--model", "it's $HOME", "!!", r"back\slash"];

/// Not a check of its own: a copy of this binary that a check below starts, with [`ROLE`] among
/// its arguments, runs a daemon here. Run plainly, it returns at once.
#[test]
fn a_copy_of_this_binary_runs_a_daemon_here() {
    let args: Vec<String> = std::env::args().collect();
    let Some(at) = args.iter().position(|a| a == ROLE) else {
        return;
    };
    let daemon = Daemon::bind(Config {
        socket: PathBuf::from(&args[at + 1]),
        client_write_timeout: DAEMON_BOUND,
        open_timeout: DAEMON_BOUND,
        input_timeout: DAEMON_BOUND,
        relaunch: None,
    })
    .unwrap_or_else(|e| panic!("bind the daemon: {e}"));
    // The check waits on this line; a lost line fails it.
    let _ = writeln!(io::stderr(), "{BOUND_LINE}");
    let _ = daemon.serve();
    // A daemon whose serving returns did not serve.
    std::process::exit(3);
}

/// A daemon a check started from a copy of this binary. Killed when the check leaves, however
/// it leaves; its shells end with it.
struct Started {
    child: Child,
}

impl Started {
    fn new(socket: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("this binary's path"))
            .args(["--exact", DAEMON_TEST, "--nocapture", "--", ROLE])
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start a copy of this binary as the daemon");
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, lines) = mpsc::channel();
        // Reads the log to its end, so the daemon never waits on a full pipe.
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // The receiver is gone once the check has what it waited for.
                let _ = tx.send(line);
            }
        });
        let started = Self { child };
        let deadline = Instant::now() + BOUND;
        let mut seen = Vec::new();
        loop {
            match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) if line.starts_with(BOUND_LINE) => return started,
                Ok(line) => seen.push(line),
                Err(e) => panic!("waited {BOUND:?} for the daemon to bind ({e}): {seen:#?}"),
            }
        }
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The temporary folder of one check, and what it holds.
struct Place {
    /// Removed when the check leaves.
    dir: tempfile::TempDir,
    /// The folder's real path. The stand-in program writes what it saw here.
    folder: PathBuf,
    /// The folder the shell starts in.
    start: PathBuf,
    /// The folder the launch makes its private prompt folder in. It is open to others, as an
    /// agent's start folder often is.
    prompts: PathBuf,
    /// The stand-in program, named `hylla`.
    hylla: PathBuf,
}

impl Place {
    fn new() -> Self {
        // Short: a unix socket path is capped near 104 bytes on macOS.
        let dir = tempfile::Builder::new()
            .prefix("lt")
            .tempdir()
            .expect("tempdir");
        let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
        let start = folder.join("start");
        let prompts = folder.join("prompts");
        let bin = folder.join("bin");
        for made in [&start, &prompts, &bin] {
            fs::create_dir(made).expect("make a folder");
        }
        fs::set_permissions(&prompts, fs::Permissions::from_mode(0o755))
            .expect("open the prompt folder to others");
        let hylla = bin.join("hylla");
        let out = folder.display();
        let script = format!(
            r#"#!/bin/sh
for word in "$@"; do
  printf '%s\n' "$word" >> '{out}/args'
done
for word in "$@"; do
  case "$word" in
    --prompt-file=*)
      file="${{word#--prompt-file=}}"
      /bin/ls -l "$file" | /usr/bin/cut -c1-10 > '{out}/mode'
      /bin/cp "$file" '{out}/prompt'
      ;;
  esac
done
"#
        );
        fs::write(&hylla, script).expect("write the stand-in program");
        fs::set_permissions(&hylla, fs::Permissions::from_mode(0o755))
            .expect("make the stand-in program runnable");
        Self {
            dir,
            folder,
            start,
            prompts,
            hylla,
        }
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("s.sock")
    }

    /// A launch of [`WORDS`] and [`PROMPT`] into [`SESSION`], under `name`.
    fn request(&self, name: Option<&str>) -> LaunchRequest {
        LaunchRequest {
            socket: self.socket(),
            session: SESSION.into(),
            space: SPACE.into(),
            requested_space: Some(SPACE.into()),
            agent_type: AGENT_TYPE.into(),
            name: name.map(str::to_owned),
            start_folder: self.start.clone(),
            prompt_folder: self.prompts.clone(),
            hylla: self.hylla.clone(),
            prompt: PROMPT.into(),
            extra_words: Vec::from(WORDS.map(str::to_owned)),
            call: LaunchCall::default(),
            within: CALL,
            terminal: terminal(&self.folder),
        }
    }

    /// What the stand-in program wrote to the file `name` in the folder.
    fn told(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name))
            .unwrap_or_else(|e| panic!("the program wrote no {name}: {e}"))
    }

    /// The private prompt folder the launch makes.
    fn private(&self) -> PathBuf {
        self.prompts.join(PROMPT_FOLDER)
    }

    /// The prompt file a launch for [`SESSION`] writes.
    fn prompt_file(&self) -> PathBuf {
        self.private().join(PROMPT_FILE)
    }

    /// Makes the private prompt folder as the launch would, so a test can put something in it
    /// first.
    fn make_private(&self) {
        let made = fs::DirBuilder::new().mode(0o700).create(self.private());
        match made {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("make the private prompt folder: {e}"),
        }
    }

    /// It fails when the prompt folder holds anything, the private prompt folder too: for a
    /// launch refused before the step that makes it.
    fn nothing_made(&self) {
        let around = names(&self.prompts);
        assert!(around.is_empty(), "the prompt folder holds {around:?}");
    }

    /// It fails when the prompt folder holds anything but the private prompt folder, or when
    /// that holds anything.
    fn no_prompt_file(&self) {
        let around = names(&self.prompts);
        assert!(
            around.iter().all(|name| name == PROMPT_FOLDER),
            "the prompt folder holds {around:?}"
        );
        let left = names(&self.private());
        assert!(left.is_empty(), "the private prompt folder holds {left:?}");
    }
}

/// The names of what `folder` holds, or none when it is missing.
fn names(folder: &Path) -> Vec<OsString> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("read {}: {e}", folder.display()),
    };
    entries.map(|e| e.expect("an entry").file_name()).collect()
}

/// A shell with its home in `folder`, so it reads and writes nothing outside the temporary folder.
/// Its terminal type is the one a launch tells its shell, whose line editor wraps a long line
/// where the proof of the typed line can read it.
fn terminal(folder: &Path) -> Terminal {
    let folder = folder.to_str().expect("a utf-8 folder");
    Terminal {
        argv: vec!["/bin/sh".into()],
        env: vec![
            ("PS1".into(), "$ ".into()),
            ("TERM".into(), "xterm-256color".into()),
            ("HOME".into(), folder.into()),
            ("HISTFILE".into(), "/dev/null".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        name_max_chars: 64,
    }
}

/// One call the agents' records got.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Check {
        agent_type: String,
        prompt: String,
        extra_words: Vec<String>,
    },
    Save {
        name: Option<String>,
        session: String,
    },
    Remove(String),
}

/// What the test double's check of a start does.
enum Check {
    Passes,
    Refuses(StartRefused),
}

/// What the test double's save does.
enum Save {
    /// Saves under [`SHORT_ID`], with the declared name or the drawn one.
    Saves,
    NameTaken,
    /// Refuses with this reason.
    Refuses(SaveRefused),
    Panics,
}

/// What the test double's removal of a start that never began does.
enum Remove {
    Removes,
    Fails,
    Panics,
    /// Puts a file of its own in place of the prompt file at this path, then removes the record.
    Swaps(PathBuf),
}

/// The agents' records, as a test double that writes down each call in order.
struct Records {
    calls: Mutex<Vec<Call>>,
    check: Check,
    save: Save,
    /// The name the save draws when none is declared.
    drawn: String,
    remove: Remove,
}

impl Records {
    fn new(check: Check, save: Save) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            check,
            save,
            drawn: DRAWN.into(),
            remove: Remove::Removes,
        }
    }

    /// The calls so far. A panic in a call poisons nothing a check needs.
    fn held(&self) -> MutexGuard<'_, Vec<Call>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, call: Call) {
        self.held().push(call);
    }

    fn calls(&self) -> Vec<Call> {
        self.held().clone()
    }
}

impl AgentStarts for Records {
    fn check_start(
        &self,
        agent_type: &str,
        prompt: &str,
        extra_words: &[String],
        _call: &LaunchCall,
    ) -> Result<(), StartRefused> {
        self.record(Call::Check {
            agent_type: agent_type.into(),
            prompt: prompt.into(),
            extra_words: extra_words.to_vec(),
        });
        match self.check {
            Check::Passes => Ok(()),
            Check::Refuses(ref why) => Err(why.clone()),
        }
    }

    fn save_starting(&self, name: Option<&str>, session: &str) -> Result<Saved, SaveRefused> {
        self.record(Call::Save {
            name: name.map(str::to_owned),
            session: session.into(),
        });
        match self.save {
            Save::Saves => Ok(Saved {
                short_id: SHORT_ID.into(),
                name: name.unwrap_or(&self.drawn).into(),
            }),
            Save::NameTaken => Err(SaveRefused::NameTaken("held".into())),
            Save::Refuses(ref why) => Err(why.clone()),
            Save::Panics => panic!("the save panics"),
        }
    }

    fn remove_unstarted(&self, short_id: &str) -> Result<Removal, RemovalFailed> {
        self.record(Call::Remove(short_id.into()));
        match &self.remove {
            Remove::Removes => Ok(Removal::Removed),
            Remove::Fails => Err(RemovalFailed),
            Remove::Panics => panic!("the removal panics"),
            Remove::Swaps(at) => {
                // Made while the prompt file still holds its inode, so the two never share one.
                let other = at.with_extension("other");
                fs::write(&other, OTHER_FILE).expect("write another file");
                fs::rename(&other, at).expect("put it in the prompt file's place");
                Ok(Removal::Removed)
            }
        }
    }
}

/// The check of a start of [`PROMPT`] with `words`.
fn check_call(words: &[&str]) -> Call {
    Call::Check {
        agent_type: AGENT_TYPE.into(),
        prompt: PROMPT.into(),
        extra_words: words.iter().map(|word| (*word).to_owned()).collect(),
    }
}

/// The save of a record under `name` for [`SESSION`].
fn save_call(name: Option<&str>) -> Call {
    Call::Save {
        name: name.map(str::to_owned),
        session: SESSION.into(),
    }
}

/// The calls of a launch that checked its start and saved under `name`.
fn saved_calls(name: Option<&str>) -> Vec<Call> {
    vec![check_call(&WORDS), save_call(name)]
}

/// The calls of a launch that saved under `name` and then took the record back.
fn undo_calls(name: Option<&str>) -> Vec<Call> {
    vec![
        check_call(&WORDS),
        save_call(name),
        Call::Remove(SHORT_ID.into()),
    ]
}

/// The receipt of a launch whose record was saved under `name`.
fn receipt(name: &str) -> Receipt {
    Receipt {
        short_id: SHORT_ID.into(),
        name: name.into(),
        session: SESSION.into(),
    }
}

/// The record taken back, and the prompt file removed, for `why`.
fn undone(why: Unstarted) -> Launch {
    Launch::Undone(Undone {
        why,
        receipt: receipt(NAME),
        removal: Ok(Removal::Removed),
        prompt_file_removed: true,
    })
}

/// No text `launch` gives holds the prompt or an extra word.
fn says_nothing_secret(launch: &Launch) {
    for text in [
        format!("{launch:?}"),
        format!("{launch:#?}"),
        launch.to_string(),
    ] {
        for secret in ["line one", "$(touch x)", "it's $HOME", r"back\slash"] {
            assert!(!text.contains(secret), "{secret:?} is in {text:?}");
        }
    }
}

/// The words the stand-in program wrote down when the line named `name` and the prompt file
/// at `path`, each on its own line.
fn words_of_the_line(name: &str, path: &Path) -> String {
    let mut words = vec![
        "launch".to_owned(),
        format!("--saved={name}"),
        format!("--prompt-file={}", path.display()),
        "--".to_owned(),
    ];
    words.extend(WORDS.map(str::to_owned));
    words.iter().map(|word| format!("{word}\n")).collect()
}

/// It fails when the daemon holds a session named `session`, listed or not yet listed.
fn no_session(socket: &Path, session: &str) {
    let listed = list(socket, CALL).expect("list the sessions");
    assert!(listed.iter().all(|s| s.session != session), "{listed:#?}");
    match Client::attach(socket, session, CALL) {
        Err(ClientError::NoSession(_)) => {}
        Err(e) => panic!("attaching to {session}: {e}"),
        Ok(_) => panic!("the daemon holds a session {session}"),
    }
}

/// The next session `watching` hears of, which must come within the bound.
fn news(watching: &mut Watch) -> Listed {
    match watching.next_opened(BOUND) {
        Ok(Some(news)) => news,
        other => panic!("waited {BOUND:?} for news of a session: {other:?}"),
    }
}

/// Reads until `needle` appears in the live output. The shell echoes the typed command too, so
/// a needle is what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + BOUND;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to print {needle:?}; it printed {text:?}"
        );
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(exit)) => panic!("the shell ended ({exit:?}) before {needle:?}"),
            Ok(dropped @ Event::InputDropped { .. }) => {
                panic!("waiting for {needle:?}: {dropped:?}")
            }
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for {needle:?}: {e}"),
        }
    }
}

/// Has the shell `client` is attached to print a mark. The shell takes its input in order, so
/// everything typed before this has run once the mark is read.
fn has_run_what_it_got(client: &mut Client) {
    client
        .send(b"printf 'end-%s\\n' $((40+2))\r")
        .expect("type the mark");
    read_until(client, "end-42");
}

/// Ends the shell `client` is attached to, so no shell outlives its check.
fn end_shell(mut client: Client) {
    client.close().expect("ask the daemon to end the shell");
    let deadline = Instant::now() + BOUND;
    loop {
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to end"
        );
        match client.next_event() {
            Ok(Event::Exit(_)) => return,
            Ok(_) | Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for the shell to end: {e}"),
        }
    }
}

/// Waits for the tab a typed launch made to show, checks its name and space, and waits until
/// its shell has run the launch line.
fn the_tab_ran_its_line(place: &Place, watching: &mut Watch, name: &str) -> Client {
    let heard = news(watching);
    assert_eq!(
        (
            heard.session.as_str(),
            heard.name.as_deref(),
            heard.space.as_deref()
        ),
        (SESSION, Some(name), Some(SPACE))
    );
    let mut client = Client::attach(&place.socket(), SESSION, CALL)
        .unwrap_or_else(|e| panic!("a second client could not attach to {SESSION}: {e}"));
    has_run_what_it_got(&mut client);
    client
}

/// The red. It fails when the line typed is not exactly the program, `launch`, the declared name,
/// the prompt file and the extra words; when the program does not run once; when the prompt it
/// reads is not the prompt byte for byte; when the file was ever readable by anyone but the user;
/// when the records were not checked and saved once each, in that order; or when the receipt is
/// not the saved record's.
#[test]
fn a_launch_with_a_declared_name_types_its_line_once_and_the_program_reads_the_prompt() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    let prompt_file = place.prompt_file();
    let mode = fs::symlink_metadata(&prompt_file)
        .expect("the prompt file stays for the program")
        .permissions()
        .mode();
    assert_eq!(launch, Launch::Typed(receipt(NAME)));
    says_nothing_secret(&launch);
    assert_eq!(mode & 0o777, 0o600, "the prompt file's mode is {mode:o}");
    assert_eq!(records.calls(), saved_calls(Some(NAME)));

    let client = the_tab_ran_its_line(&place, &mut watching, NAME);
    assert_eq!(place.told("args"), words_of_the_line(NAME, &prompt_file));
    let read = fs::read(place.folder.join("prompt")).expect("the program copied the prompt");
    assert_eq!(read, PROMPT.as_bytes(), "the prompt the program read");
    assert_eq!(
        place.told("mode"),
        "-rw-------\n",
        "the mode the program saw"
    );
    assert!(
        !place.start.join("x").exists() && !place.folder.join("x").exists(),
        "the prompt ran as a command"
    );
    end_shell(client);
}

/// It fails when a launch with no declared name puts another name than the drawn one on the
/// line or on the tab.
#[test]
fn a_launch_with_no_declared_name_puts_the_drawn_name_on_the_line_and_the_tab() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(None), &records);
    assert_eq!(launch, Launch::Typed(receipt(DRAWN)));
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), saved_calls(None));

    let client = the_tab_ran_its_line(&place, &mut watching, DRAWN);
    let prompt_file = place.prompt_file();
    assert_eq!(place.told("args"), words_of_the_line(DRAWN, &prompt_file));
    end_shell(client);
}

/// It fails when a start the check refuses saves, writes or opens anything, or when the
/// launch tells another cause than the one the check gave.
#[test]
fn a_start_the_check_refuses_saves_writes_and_opens_nothing() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let causes = [
        StartRefused::NoSuchType,
        StartRefused::NoStartLine,
        StartRefused::NoPromptPlace,
        StartRefused::LineNotFilled,
        StartRefused::NoProgram,
    ];
    for cause in causes {
        let records = Records::new(Check::Refuses(cause.clone()), Save::Saves);

        let launch = launch_in_tab(place.request(Some(NAME)), &records);
        assert_eq!(launch, Launch::Refused(Refusal::Start(cause.clone())));
        assert!(launch.to_string().contains(&cause.to_string()), "{launch}");
        says_nothing_secret(&launch);
        assert_eq!(records.calls(), [check_call(&WORDS)]);
        place.nothing_made();
        no_session(&socket, SESSION);
    }
}

/// It fails when a declared name the save finds is no board name, or starts with a hyphen, is
/// told as a plain refused save or as a taken name, when its prompt file stays, or when a
/// record is taken back that was never saved.
#[test]
fn a_declared_name_the_save_refuses_is_told_by_its_own_kind_and_leaves_no_file() {
    let place = Place::new();
    let cases = [
        (SaveRefused::GivenNameInvalid, Refusal::GivenNameInvalid),
        (SaveRefused::GivenNameHyphen, Refusal::GivenNameHyphen),
        (SaveRefused::Other, Refusal::SaveRefused),
    ];
    for (refused, told) in cases {
        let records = Records::new(Check::Passes, Save::Refuses(refused.clone()));

        let launch = launch_in_tab(place.request(Some(NAME)), &records);
        assert_eq!(launch, Launch::Refused(told), "{refused:?}");
        says_nothing_secret(&launch);
        assert_eq!(records.calls(), saved_calls(Some(NAME)), "{refused:?}");
        place.no_prompt_file();
    }
}

/// It fails when a prompt longer than the launched command reads from its prompt file is not
/// refused before the check, or when anything is written for it. Control: a prompt of exactly
/// that size gets past this refusal to the check.
#[test]
fn a_prompt_longer_than_the_launched_command_reads_is_refused_before_anything_is_written() {
    let place = Place::new();
    let records = Records::new(Check::Refuses(StartRefused::NoSuchType), Save::Saves);
    let mut request = place.request(Some(NAME));
    request.prompt = "a".repeat(VALUE_LIMIT + 1);

    let launch = launch_in_tab(request, &records);
    assert_eq!(launch, Launch::Refused(Refusal::PromptTooLarge));
    assert!(records.calls().is_empty(), "{:?}", records.calls());
    place.nothing_made();

    let mut request = place.request(Some(NAME));
    request.prompt = "a".repeat(VALUE_LIMIT);
    let launch = launch_in_tab(request, &records);
    assert_eq!(
        launch,
        Launch::Refused(Refusal::Start(StartRefused::NoSuchType)),
        "control: a prompt of the most bytes reaches the check"
    );
    place.nothing_made();
}

/// It fails when an extra word with a letter outside ASCII, or an empty one, is not refused by
/// its number among the extra words, or when anything is saved, written or opened for it. The
/// check of the start comes first and sees the words: the line is proven only after it, as the
/// launch's order says, so a check that refuses such a word refuses before the line builder.
/// A file put at the prompt file's name first proves the line is built before the file is
/// written: a launch that wrote first would be refused for that file instead.
#[test]
fn an_extra_word_that_is_not_plain_or_is_empty_is_refused_by_its_number() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let cases: [(&[&str], usize, WordFault); 2] = [
        (&["ok", "caf\u{e9}"], 2, WordFault::NotPlain),
        (&["", "ok"], 1, WordFault::Empty),
    ];
    for (words, at, fault) in cases {
        let records = Records::new(Check::Passes, Save::Saves);
        let mut request = place.request(Some(NAME));
        request.extra_words = words.iter().map(|word| (*word).to_owned()).collect();
        place.make_private();
        let at_name = place.prompt_file();
        fs::write(&at_name, "already here").expect("put a file at the name");

        let launch = launch_in_tab(request, &records);
        assert_eq!(
            launch,
            Launch::Refused(Refusal::ExtraWord { at, fault }),
            "{words:?}"
        );
        assert!(!launch.to_string().contains("caf"), "{launch}");
        assert_eq!(records.calls(), [check_call(words)]);
        assert_eq!(
            fs::read_to_string(&at_name).expect("the file is still there"),
            "already here"
        );
        fs::remove_file(&at_name).expect("take the test's own file away");
        no_session(&socket, SESSION);
    }
}

/// It fails when a name the save says is taken is told as anything else, leaves the prompt file,
/// opens a tab, or takes back a record the launch never saved.
#[test]
fn a_name_already_taken_is_told_and_leaves_no_file_and_no_tab() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let records = Records::new(Check::Passes, Save::NameTaken);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::NameTaken("held".into()));
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), saved_calls(Some(NAME)));
    place.no_prompt_file();
    no_session(&socket, SESSION);
}

/// It fails when a launch with no daemon at the socket keeps its record or its prompt file.
#[test]
fn a_launch_with_no_daemon_takes_back_its_record_and_its_file() {
    let place = Place::new();
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert!(
        matches!(
            &launch,
            Launch::Undone(Undone {
                why: Unstarted::NotCreated(Reason::NoDaemon(_)),
                removal: Ok(Removal::Removed),
                prompt_file_removed: true,
                ..
            })
        ),
        "{launch:?}"
    );
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    place.no_prompt_file();
}

/// It fails when a launch into a session name already in use types into that session, keeps its
/// record, or keeps its prompt file.
#[test]
fn a_session_name_in_use_gets_nothing_typed_and_the_launch_is_taken_back() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let terminal = terminal(&place.folder);
    let open = Open {
        session: SESSION.into(),
        argv: terminal.argv,
        cwd: Some(place.start.display().to_string()),
        env: terminal.env,
        cols: terminal.cols,
        rows: terminal.rows,
        ring_bytes: terminal.ring_bytes,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    };
    let mut first = Client::open(&socket, &open, CALL).expect("open the first");
    assert!(first.attached().created);
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, undone(Unstarted::SessionInUse));
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    place.no_prompt_file();

    has_run_what_it_got(&mut first);
    assert!(
        !place.folder.join("args").exists(),
        "the session in use ran the launch line"
    );
    end_shell(first);
}

/// One change a test makes to a whole request before it launches.
type Change = fn(&mut LaunchRequest);

/// It fails when a program that is not named `hylla` or not absolute, or a start or prompt folder
/// that is not absolute, gets as far as the check of the start.
#[test]
fn a_wrong_program_or_folder_is_refused_before_the_check() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let cases: [(Change, Refusal); 6] = [
        (
            |r| r.hylla = PathBuf::from("/bin/sh"),
            Refusal::ProgramNotHylla,
        ),
        (
            |r| r.hylla = r.hylla.with_file_name("hylla-old"),
            Refusal::ProgramNotHylla,
        ),
        (
            |r| r.hylla = PathBuf::from("bin/hylla"),
            Refusal::ProgramNotAbsolute,
        ),
        (
            |r| r.hylla = PathBuf::from("hylla"),
            Refusal::ProgramNotAbsolute,
        ),
        (
            |r| r.start_folder = PathBuf::from("start"),
            Refusal::StartFolderNotAbsolute,
        ),
        (
            |r| r.prompt_folder = PathBuf::from("prompts"),
            Refusal::PromptFolderNotAbsolute,
        ),
    ];
    for (change, refusal) in cases {
        let records = Records::new(Check::Passes, Save::Saves);
        let mut request = place.request(Some(NAME));
        change(&mut request);

        let launch = launch_in_tab(request, &records);
        assert_eq!(launch, Launch::Refused(refusal.clone()));
        assert!(
            records.calls().is_empty(),
            "{refusal}: {:?}",
            records.calls()
        );
        place.nothing_made();
        no_session(&socket, SESSION);
    }
}

/// It fails when a program path that names a folder, or a terminal or a bound the daemon would
/// refuse only after the open is sent, gets as far as the check of the start.
#[test]
fn what_the_daemon_would_refuse_after_the_open_is_refused_before_the_check() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut slash = place.request(Some(NAME));
    slash.hylla = PathBuf::from("/bin/hylla/");
    let mut dot = place.request(Some(NAME));
    dot.hylla = PathBuf::from("/bin/hylla/.");
    let mut zero = place.request(Some(NAME));
    zero.within = Duration::ZERO;
    let mut no_shell = place.request(Some(NAME));
    no_shell.terminal.argv.clear();
    let mut no_ring = place.request(Some(NAME));
    no_ring.terminal.ring_bytes = 0;
    let mut empty_space = place.request(Some(NAME));
    empty_space.space.clear();
    let mut tab_space = place.request(Some(NAME));
    tab_space.space = "space\t7".into();
    let cases = [
        (slash, Refusal::ProgramNotHylla),
        (dot, Refusal::ProgramNotHylla),
        (zero, Refusal::NoTime),
        (no_shell, Refusal::NoShell),
        (no_ring, Refusal::NoOutputKept),
        (empty_space, Refusal::SpaceNotOneLine),
        (tab_space, Refusal::SpaceNotOneLine),
    ];
    for (request, refusal) in cases {
        let records = Records::new(Check::Passes, Save::Saves);

        let launch = launch_in_tab(request, &records);
        assert_eq!(launch, Launch::Refused(refusal.clone()));
        assert!(
            records.calls().is_empty(),
            "{refusal}: {:?}",
            records.calls()
        );
        place.nothing_made();
        no_session(&socket, SESSION);
    }
}

/// It fails when a declared name that cannot go on the line, or that the daemon would refuse as
/// the tab's name, gets past the line's proof: the check of the start runs, and nothing is
/// saved, written or opened.
#[test]
fn a_declared_name_that_cannot_go_on_the_line_is_refused_before_anything_is_written() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let long = "x".repeat(65);
    let cases = [
        ("n\u{e9}", WordFault::NotPlain),
        ("", WordFault::Empty),
        ("   ", WordFault::OnlySpaces),
        (long.as_str(), WordFault::TooLong),
    ];
    for (name, fault) in cases {
        let records = Records::new(Check::Passes, Save::Saves);

        let launch = launch_in_tab(place.request(Some(name)), &records);
        assert_eq!(launch, Launch::Refused(Refusal::Name(fault)), "{name:?}");
        assert_eq!(records.calls(), [check_call(&WORDS)]);
        place.nothing_made();
        no_session(&socket, SESSION);
    }
}

/// It fails when a drawn name that cannot go on the line, or that the daemon would refuse as the
/// tab's name, opens a tab, keeps its record or keeps its prompt file.
#[test]
fn a_drawn_name_that_cannot_go_on_the_line_takes_back_the_record_and_the_file() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let long = "x".repeat(65);
    let cases = [
        ("caf\u{e9}", WordFault::NotPlain),
        ("   ", WordFault::OnlySpaces),
        (long.as_str(), WordFault::TooLong),
    ];
    for (drawn, fault) in cases {
        let mut records = Records::new(Check::Passes, Save::Saves);
        records.drawn = drawn.to_owned();

        let launch = launch_in_tab(place.request(None), &records);
        let want = Launch::Undone(Undone {
            why: Unstarted::LineNotBuilt(Refusal::Name(fault)),
            receipt: receipt(drawn),
            removal: Ok(Removal::Removed),
            prompt_file_removed: true,
        });
        assert_eq!(launch, want, "{drawn:?}");
        assert_eq!(records.calls(), undo_calls(None));
        place.no_prompt_file();
        no_session(&socket, SESSION);
    }
}

/// It fails when a launch whose open has an unknown outcome takes back its record or removes its
/// prompt file, which the launched program may still read. The stand-in daemon reads the open
/// and closes the connection with no answer.
#[test]
fn a_launch_whose_open_is_unknown_keeps_its_record_and_its_file() {
    let place = Place::new();
    let socket = place.socket();
    let listener = UnixListener::bind(&socket).expect("bind the stand-in");
    let stand_in = thread::spawn(move || {
        let (mut watch, _) = listener.accept().expect("accept publication watch");
        watch.set_read_timeout(Some(BOUND)).expect("bound watch");
        for wanted in [Tag::Hello, Tag::Watch] {
            let frame = proto::read_frame(&mut watch).expect("watch frame");
            assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
        }
        proto::write_frame(&mut watch, Tag::Watching, &[]).expect("watching");
        let (mut stream, _) = listener.accept().expect("accept the open");
        stream
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        for wanted in [Tag::Hello, Tag::Create] {
            let frame = proto::read_frame(&mut stream).expect("read a frame");
            assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
        }
        // The connection closes here, with the open unanswered.
    });
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    stand_in.join().expect("the stand-in read the open");
    let Launch::Unknown(kept, _) = &launch else {
        panic!("the open's outcome is not unknown: {launch:?}");
    };
    assert_eq!(*kept, receipt(NAME));
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), saved_calls(Some(NAME)));
    let prompt_file = place.prompt_file();
    let mode = fs::symlink_metadata(&prompt_file)
        .expect("the prompt file stays for the program")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the prompt file's mode is {mode:o}");
    let read = fs::read(&prompt_file).expect("read the prompt file");
    assert_eq!(read, PROMPT.as_bytes(), "the prompt file's bytes");
}

/// It fails when a removal that fails is told as done, or when what the launch says leaves out
/// the record's short id, which a person needs to find it.
#[test]
fn a_removal_that_fails_is_told_with_the_record_s_short_id() {
    let place = Place::new();
    let mut records = Records::new(Check::Passes, Save::Saves);
    records.remove = Remove::Fails;

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    let Launch::Undone(undone) = &launch else {
        panic!("the launch was not taken back: {launch:?}");
    };
    assert!(undone.removal.is_err(), "{launch:?}");
    assert!(undone.prompt_file_removed, "{launch:?}");
    assert_eq!(undone.receipt, receipt(NAME));
    assert!(launch.to_string().contains(SHORT_ID), "{launch}");
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    place.no_prompt_file();
}

/// It fails when a removal that panics leaves the prompt file behind.
#[test]
fn a_removal_that_panics_leaves_no_prompt_file() {
    let place = Place::new();
    let mut records = Records::new(Check::Passes, Save::Saves);
    records.remove = Remove::Panics;

    let launched = panic::catch_unwind(AssertUnwindSafe(|| {
        launch_in_tab(place.request(Some(NAME)), &records)
    }));
    assert!(launched.is_err(), "the removal did not panic");
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    place.no_prompt_file();
}

/// It fails when a save that panics leaves the prompt file behind.
#[test]
fn a_save_that_panics_leaves_no_prompt_file() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let records = Records::new(Check::Passes, Save::Panics);

    let launched = panic::catch_unwind(AssertUnwindSafe(|| {
        launch_in_tab(place.request(Some(NAME)), &records)
    }));
    assert!(launched.is_err(), "the save did not panic");
    assert_eq!(records.calls(), saved_calls(Some(NAME)));
    place.no_prompt_file();
    no_session(&socket, SESSION);
}

/// It fails when a file or a link already at the prompt file's name is written over, written
/// through, removed, or saved for.
#[test]
fn a_file_or_a_link_at_the_prompt_file_s_name_is_refused_and_left_as_it_is() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    place.make_private();
    let at = place.prompt_file();
    let target = place.folder.join("target");

    fs::write(&at, "already here").expect("put a file at the name");
    let records = Records::new(Check::Passes, Save::Saves);
    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::Refused(Refusal::PromptFileExists));
    assert_eq!(
        fs::read_to_string(&at).expect("the file is still there"),
        "already here"
    );
    assert_eq!(records.calls(), [check_call(&WORDS)]);

    fs::remove_file(&at).expect("take the test's own file away");
    symlink(&target, &at).expect("put a link at the name");
    let records = Records::new(Check::Passes, Save::Saves);
    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::Refused(Refusal::PromptFileExists));
    assert!(
        fs::symlink_metadata(&at)
            .expect("the link is still there")
            .file_type()
            .is_symlink()
    );
    assert!(!target.exists(), "the launch wrote through the link");
    assert_eq!(records.calls(), [check_call(&WORDS)]);
    no_session(&socket, SESSION);
}

/// It fails when a launch whose start folder is missing, so that the daemon cannot start the
/// shell, is told as anything but not created; when it keeps its record or its prompt file or
/// leaves a session; or when a second launch of the same session right after it is refused for
/// a file the first left.
#[test]
fn a_start_folder_the_daemon_cannot_start_in_takes_back_the_launch_and_a_second_runs() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let records = Records::new(Check::Passes, Save::Saves);
    let mut request = place.request(Some(NAME));
    request.start_folder = place.folder.join("missing");

    let launch = launch_in_tab(request, &records);
    assert_eq!(
        launch,
        undone(Unstarted::NotCreated(Reason::TerminalNotStarted))
    );
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    place.no_prompt_file();
    no_session(&socket, SESSION);

    let again = Records::new(Check::Passes, Save::Saves);
    let launch = launch_in_tab(place.request(Some(NAME)), &again);
    assert_eq!(launch, Launch::Typed(receipt(NAME)));
    let client = the_tab_ran_its_line(&place, &mut watching, NAME);
    end_shell(client);
}

/// It fails when the private prompt folder is not made inside a prompt folder open to others,
/// is made open to anyone but its owner, or belongs to another user, or when the prompt file
/// does not land in it. Whether the mode is given at the making or set just after it is not
/// seen: telling them apart needs a change of the process's umask, which tests that run side by
/// side share.
#[test]
fn the_private_prompt_folder_is_made_0700_and_the_prompt_file_lands_in_it() {
    let place = Place::new();
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let records = Records::new(Check::Passes, Save::Saves);
    assert!(!place.private().exists(), "already there");

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::Typed(receipt(NAME)));
    let folder = fs::symlink_metadata(place.private()).expect("the private folder was made");
    assert!(folder.is_dir(), "{folder:?}");
    let mode = folder.mode() & 0o777;
    assert_eq!(mode, 0o700, "the private folder's mode is {mode:o}");
    let mine = fs::metadata(&place.folder).expect("the test's own folder");
    assert_eq!(folder.uid(), mine.uid(), "the private folder's owner");
    let file = fs::symlink_metadata(place.prompt_file()).expect("the prompt file is in it");
    assert_eq!(file.mode() & 0o777, 0o600, "the prompt file's mode");

    let client = the_tab_ran_its_line(&place, &mut watching, NAME);
    assert_eq!(
        place.told("args"),
        words_of_the_line(NAME, &place.prompt_file())
    );
    end_shell(client);
}

/// It fails when a private prompt folder that lets its group or others in is used, changed, or
/// saved for. A folder of another user's cannot be made in a test, so that refusal is not run
/// here.
#[test]
fn a_private_prompt_folder_open_to_its_group_or_others_is_refused_and_left_as_it_is() {
    let place = Place::new();
    place.make_private();
    // In 0o577 and 0o507 the owner cannot write: a launch that wrote before its check would be
    // refused for the file instead.
    for mode in [0o750, 0o705, 0o701, 0o710, 0o577, 0o507, 0o777] {
        fs::set_permissions(place.private(), fs::Permissions::from_mode(mode))
            .expect("open the private folder");
        let records = Records::new(Check::Passes, Save::Saves);

        let launch = launch_in_tab(place.request(Some(NAME)), &records);
        assert_eq!(
            launch,
            Launch::Refused(Refusal::PromptFolderNotPrivate),
            "{mode:o}"
        );
        assert_eq!(records.calls(), [check_call(&WORDS)], "{mode:o}");
        let now = fs::symlink_metadata(place.private()).expect("the folder is still there");
        assert_eq!(now.mode() & 0o777, mode, "the folder's mode changed");
        let held = names(&place.private());
        assert!(held.is_empty(), "the private folder holds {held:?}");
    }
}

/// It fails when a private prompt folder its owner cannot write, read or enter is used, changed
/// or saved for. A launch that wrote before its check would be refused for the file instead.
#[test]
fn a_private_prompt_folder_its_owner_cannot_use_is_refused_and_left_as_it_is() {
    let place = Place::new();
    place.make_private();
    for mode in [0o500, 0o600, 0o400] {
        fs::set_permissions(place.private(), fs::Permissions::from_mode(mode))
            .expect("take the owner's bits away");
        let records = Records::new(Check::Passes, Save::Saves);

        let launch = launch_in_tab(place.request(Some(NAME)), &records);
        assert_eq!(
            launch,
            Launch::Refused(Refusal::PromptFolderLocked),
            "{mode:o}"
        );
        assert_eq!(records.calls(), [check_call(&WORDS)], "{mode:o}");
        let now = fs::symlink_metadata(place.private()).expect("the folder is still there");
        assert_eq!(now.mode() & 0o777, mode, "the folder's mode changed");
        let held = names(&place.private());
        assert!(held.is_empty(), "the private folder holds {held:?}");
    }
    fs::set_permissions(place.private(), fs::Permissions::from_mode(0o700))
        .expect("give the private folder back to its owner");
}

/// It fails when a prompt folder its group or others can write, with no sticky bit, has the
/// private prompt folder made in it or is saved for, or when one with the sticky bit is refused.
/// A prompt folder another user owns cannot be made in a test, so that refusal is not run here.
#[test]
fn a_prompt_folder_others_can_change_is_refused_before_anything_is_made() {
    let place = Place::new();
    for mode in [0o777, 0o775, 0o757] {
        fs::set_permissions(&place.prompts, fs::Permissions::from_mode(mode))
            .expect("open the prompt folder to writers");
        let records = Records::new(Check::Passes, Save::Saves);

        let launch = launch_in_tab(place.request(Some(NAME)), &records);
        assert_eq!(
            launch,
            Launch::Refused(Refusal::PromptFolderParentOpen),
            "{mode:o}"
        );
        assert_eq!(records.calls(), [check_call(&WORDS)], "{mode:o}");
        place.nothing_made();
    }

    // With the sticky bit, nobody else can move the private folder: the launch goes on, and with
    // no daemon at the socket it is taken back.
    fs::set_permissions(&place.prompts, fs::Permissions::from_mode(0o1777))
        .expect("make the prompt folder sticky");
    let records = Records::new(Check::Passes, Save::Saves);
    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert!(
        matches!(
            &launch,
            Launch::Undone(Undone {
                why: Unstarted::NotCreated(Reason::NoDaemon(_)),
                removal: Ok(Removal::Removed),
                prompt_file_removed: true,
                ..
            })
        ),
        "{launch:?}"
    );
    place.no_prompt_file();
    fs::set_permissions(&place.prompts, fs::Permissions::from_mode(0o755))
        .expect("close the prompt folder again");
}

/// It fails when a link or a file at the private prompt folder's name is used, written through,
/// removed, or saved for. The link's target is a folder its owner cannot write, so a launch that
/// followed the link, or wrote before its check, is refused for another reason.
#[test]
fn a_link_or_a_file_at_the_private_prompt_folder_s_name_is_refused_and_left_as_it_is() {
    let place = Place::new();
    let target = place.folder.join("elsewhere");
    let made = fs::DirBuilder::new().mode(0o700).create(&target);
    made.expect("make the link's target");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o500))
        .expect("take the owner's write away from the link's target");
    symlink(&target, place.private()).expect("put a link at the private folder's name");
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::Refused(Refusal::PromptFolderIsLink));
    assert_eq!(records.calls(), [check_call(&WORDS)]);
    let link = fs::symlink_metadata(place.private()).expect("the link is still there");
    assert!(link.file_type().is_symlink(), "{link:?}");
    let through = names(&target);
    assert!(through.is_empty(), "written through: {through:?}");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o700))
        .expect("give the link's target back to its owner");

    fs::remove_file(place.private()).expect("take the test's own link away");
    fs::write(place.private(), "a file").expect("put a file at the private folder's name");
    let records = Records::new(Check::Passes, Save::Saves);
    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    assert_eq!(launch, Launch::Refused(Refusal::PromptFolderNotFolder));
    assert_eq!(records.calls(), [check_call(&WORDS)]);
    assert_eq!(
        fs::read_to_string(place.private()).expect("the file is still there"),
        "a file"
    );
}

/// It fails when a prompt folder that is missing is made, or when the launch saves for it.
#[test]
fn a_missing_prompt_folder_is_refused_and_not_made() {
    let place = Place::new();
    let missing = place.folder.join("missing");
    let mut request = place.request(Some(NAME));
    request.prompt_folder = missing.clone();
    let records = Records::new(Check::Passes, Save::Saves);

    let launch = launch_in_tab(request, &records);
    assert_eq!(
        launch,
        Launch::Refused(Refusal::PromptFolderNotMade(io::ErrorKind::NotFound))
    );
    assert_eq!(records.calls(), [check_call(&WORDS)]);
    assert!(!missing.exists(), "the missing folder was made");
}

/// It fails when the stand-in name that proves the line before the save is held to the limit on
/// a tab's name, so that a small limit refuses a launch for a name nobody gave.
#[test]
fn a_small_tab_name_limit_does_not_refuse_a_launch_with_no_declared_name() {
    let place = Place::new();
    let mut records = Records::new(Check::Passes, Save::Saves);
    records.drawn = "ab".into();
    let mut request = place.request(None);
    request.terminal.name_max_chars = 3;

    let launch = launch_in_tab(request, &records);
    assert!(
        matches!(
            &launch,
            Launch::Undone(Undone {
                why: Unstarted::NotCreated(Reason::NoDaemon(_)),
                removal: Ok(Removal::Removed),
                prompt_file_removed: true,
                ..
            })
        ),
        "{launch:?}"
    );
    assert_eq!(records.calls(), undo_calls(None));
    place.no_prompt_file();
}

/// It fails when the removal guard removes a file someone else put in the prompt file's place
/// before the undo, or when the launch then says nothing is left at the prompt file's name.
#[test]
fn a_file_put_in_the_prompt_file_s_place_is_left_and_the_launch_says_so() {
    let place = Place::new();
    let mut records = Records::new(Check::Passes, Save::Saves);
    records.remove = Remove::Swaps(place.prompt_file());

    let launch = launch_in_tab(place.request(Some(NAME)), &records);
    let Launch::Undone(undone) = &launch else {
        panic!("the launch was not taken back: {launch:?}");
    };
    assert!(undone.removal.is_ok(), "{launch:?}");
    assert!(!undone.prompt_file_removed, "{launch:?}");
    assert!(
        launch.to_string().contains("prompt file's name"),
        "{launch}"
    );
    says_nothing_secret(&launch);
    assert_eq!(records.calls(), undo_calls(Some(NAME)));
    assert_eq!(
        fs::read_to_string(place.prompt_file()).expect("the other file is still there"),
        OTHER_FILE
    );
}
