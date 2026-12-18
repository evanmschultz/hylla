//! The records of a launch in a real settings database, saved and taken back through the
//! runtime's own draw, with each record job run by the core's real host.
//!
//! Where a check needs a tab, a real session daemon opens it: the daemon runs in a copy of this
//! test binary, bound on its own socket in a temporary folder, and is killed when its check
//! leaves. The launched program is a stand-in named `hylla` that does nothing. No test sleeps to
//! pass time: each wait is bounded and names what it waited for. Everything a check makes is in
//! its temporary folder, which is removed when it leaves.

#![cfg(unix)]

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::io::{self, Write};
#[cfg(target_os = "macos")]
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};
#[cfg(target_os = "macos")]
use std::time::{Instant, UNIX_EPOCH};

use hylla_config::{DataDirs, PathProvenance, ResolvedPath};
use hylla_core::{
    AgentStarts, Launch, LaunchRequest, OneStart, PreviewParts, RecordJob, Refusal, RunRecordJob,
    SettingsStarts, StartRefused, TellUnheard, Terminal, Unheard, launch_in_tab,
};
#[cfg(target_os = "macos")]
use hylla_core::{
    PROMPT_FOLDER, Reason, Receipt, Removal, RemovalFailed, SaveRefused, Undone, Unstarted,
};
use hylla_runtime::core_host::{
    CoreHost, CoreRegistry, ForkLock, HostConfig, HostLimits, HostReport, LEAST_ROUND_GAP,
    SystemClock,
};
use hylla_runtime::{GateProgram, board_admission};
#[cfg(target_os = "macos")]
use hylla_sessions::{Client, ClientError, Event, Listed, Watch, list, watch};
use hylla_sessions::{Config, Daemon};
#[cfg(target_os = "macos")]
use hylla_settings::claim_board_name;
#[cfg(target_os = "macos")]
use hylla_settings::{AgentHost, AgentRecord, AgentState};
use hylla_settings::{LaunchCall, ProfileName, SettingsDb, SettingsError, ShortId, StartEntry};

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
/// The bound a call gets where the daemon or the host is expected to answer.
const CALL: Duration = Duration::from_secs(5);
/// The bound of a record call whose job the test keeps back on purpose.
#[cfg(target_os = "macos")]
const SHORT_WAIT: Duration = Duration::from_millis(50);
/// The daemon's own bound on each client.
const DAEMON_BOUND: Duration = Duration::from_millis(2000);
/// The test that a copy of this binary runs to be a daemon.
#[cfg(target_os = "macos")]
const DAEMON_TEST: &str = "a_copy_of_this_binary_runs_a_daemon_here";
/// Marks a copy of this binary as a daemon; the socket follows.
const ROLE: &str = "settings-starts-daemon";
/// The line the daemon writes once it is bound.
const BOUND_LINE: &str = "settings-starts daemon bound";
/// The terminal session every launch asks for.
const SESSION: &str = "agent-tab-1";
/// Another terminal session, for a record saved outside the launch.
#[cfg(target_os = "macos")]
const OTHER_SESSION: &str = "agent-tab-0";
/// The space every launch opens its tab in.
const SPACE: &str = "space-7";
/// The name a workflow declares.
const NAME: &str = "fable-9";
/// Another name a workflow declares.
#[cfg(target_os = "macos")]
const OTHER_NAME: &str = "fable-10";
/// The stored agent type's name, which its naming rule starts drawn names with.
const TYPE_NAME: &str = "builder";
/// The prompt every launch passes.
const PROMPT: &str = "a prompt\n";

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
#[cfg(target_os = "macos")]
struct Started {
    child: Child,
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
impl Drop for Started {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The core's real host, with one tick piece that runs every job queued for it, in order.
struct Exec {
    host: Option<CoreHost>,
    queue: mpsc::Sender<RecordJob>,
}

impl Exec {
    fn new() -> Self {
        let (queue, queued) = mpsc::channel::<RecordJob>();
        let queued = Arc::new(Mutex::new(queued));
        let mut registry = CoreRegistry::new();
        registry.on_tick("record-jobs", move |now: SystemTime| {
            let ready = drain(&queued);
            async move {
                for job in ready {
                    job.await;
                }
                Ok::<_, Infallible>(now.checked_add(Duration::from_millis(1)))
            }
        });
        let host = CoreHost::spawn(
            registry,
            HostConfig {
                limits: HostLimits {
                    longest_sleep: LEAST_ROUND_GAP,
                    piece_limit: BOUND,
                    shutdown_limit: BOUND,
                },
                clock: Arc::new(SystemClock),
                report: Box::new(|_: HostReport| {}),
                fork_lock: ForkLock::new(),
            },
        )
        .expect("start the core's host");
        Self {
            host: Some(host),
            queue,
        }
    }

    /// Where a job is queued for the host.
    fn sender(&self) -> mpsc::Sender<RecordJob> {
        self.queue.clone()
    }

    /// A runner that queues each job for the host and returns at once.
    fn runner(&self) -> RunRecordJob {
        let queue = self.sender();
        Box::new(move |job: RecordJob| {
            // A host that has stopped drops the job, and the call refuses.
            let _ = queue.send(job);
        })
    }

    /// Runs `work` on the host and waits for its answer.
    fn block<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> T {
        let (answer, heard) = mpsc::channel();
        self.queue
            .send(Box::pin(async move {
                let _ = answer.send(work.await);
            }))
            .expect("the host takes jobs");
        heard
            .recv_timeout(BOUND)
            .unwrap_or_else(|e| panic!("waited {BOUND:?} for the host to run a job: {e}"))
    }

    /// Runs `job` on the host and waits until it has run to its end.
    fn run_to_end(&self, job: RecordJob) {
        let (ended, end) = mpsc::channel();
        self.queue
            .send(at_end(job, ended))
            .expect("the host takes jobs");
        end.recv_timeout(BOUND)
            .unwrap_or_else(|e| panic!("waited {BOUND:?} for a job to end: {e}"));
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            // A host that does not stop in time is left to end by itself.
            let _ = host.shutdown();
        }
    }
}

/// Every job queued so far.
fn drain(queued: &Mutex<mpsc::Receiver<RecordJob>>) -> Vec<RecordJob> {
    queued
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .try_iter()
        .collect()
}

/// `job`, which then says on `ended` that it has run to its end.
fn at_end(job: RecordJob, ended: mpsc::Sender<()>) -> RecordJob {
    Box::pin(async move {
        job.await;
        // The check has stopped listening only when it has already failed.
        let _ = ended.send(());
    })
}

/// The naming rule every check's type draws by.
const RULE: &str = "{type}-{n}";

/// Stores a copy of the shipped type `TYPE_NAME` as `name`, with the start profile `profile` when
/// one is given, drawing names by [`RULE`], and gives its id.
async fn shipped_as(
    settings: &SettingsDb,
    name: &str,
    profile: Option<&str>,
) -> Result<Option<String>, SettingsError> {
    let Some(row) = settings.agent_type_get_by_name(TYPE_NAME).await? else {
        return Ok(None);
    };
    let mut declared = row.declaration;
    let id = (declared.name == name).then_some(row.id);
    declared.name = name.to_owned();
    declared.naming_rule = RULE.to_owned();
    if let Some(profile) = profile {
        declared.profile = profile.to_owned();
    }
    let stored = settings
        .agent_type_upsert(id.as_deref(), &declared.stated())
        .await?;
    Ok(Some(stored.id))
}

/// A real settings database under the data root of one check, with the shipped start rows and
/// agent types, and the shipped `builder` type drawing names by [`RULE`].
struct Store {
    dirs: DataDirs,
    settings: SettingsDb,
    type_id: String,
    /// Each record a job took back, as the records were told of it.
    told: Arc<Mutex<Vec<Unheard>>>,
}

impl Store {
    fn new(exec: &Exec, root: &Path) -> Self {
        let root = root.to_str().expect("a utf-8 folder").to_owned();
        let under = |name: &str| ResolvedPath {
            path: format!("{root}/{name}").into(),
            provenance: PathProvenance::UnderRoot,
        };
        let dirs = DataDirs {
            root: ResolvedPath {
                path: root.clone().into(),
                provenance: PathProvenance::UnderRoot,
            },
            corpus_db: under("hylla.db"),
            settings_db: under("settings.db"),
            blobs: under("blobs"),
        };
        let path = dirs.settings_db.path.to_string();
        let settings = exec
            .block(async move { SettingsDb::open(path.as_str()).await })
            .expect("open the settings database");
        let typed = settings.clone();
        let type_id = exec
            .block(async move {
                typed.seed_default_start_rows().await?;
                typed.seed_default_agent_types().await?;
                shipped_as(&typed, TYPE_NAME, None).await
            })
            .expect("seed the shipped rows and store the builder type")
            .expect("the shipped builder type");
        Self {
            dirs,
            settings,
            type_id,
            told: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// A folder under the data root that holds a stand-in of the shipped start line's program,
    /// made on first use, so the check finds the program.
    fn program_folder(&self) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = PathBuf::from(self.dirs.root.path.as_str()).join("bin");
        let program = folder.join("claude");
        if !program.exists() {
            std::fs::create_dir_all(&folder).expect("make the program folder");
            std::fs::write(&program, "#!/bin/sh\n").expect("write the stand-in program");
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
                .expect("make the stand-in program runnable");
        }
        folder
    }

    /// What a launch's records take, with jobs going to `run`: a fresh admission read, no host,
    /// a start folder Hylla did not make, and no working folder.
    fn one(&self, run: RunRecordJob) -> OneStart {
        let told = Arc::clone(&self.told);
        let unheard: TellUnheard = Arc::new(move |unheard: &Unheard| {
            told.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(unheard.clone());
        });
        OneStart {
            settings: self.settings.clone(),
            admission: board_admission(&self.dirs).expect("the board sessions folder"),
            hylla_made_start_folder: false,
            working_folder: None,
            host: None,
            preview: PreviewParts {
                dirs: self.dirs.clone(),
                home: Some(PathBuf::from(self.dirs.root.path.as_str()).join("home")),
                program: GateProgram::new("/fixture/hylla").expect("an absolute program"),
                search_path: Some(self.program_folder().into_os_string()),
            },
            run,
            wait: CALL,
            unheard,
        }
    }

    /// Stores a type named `quiet` whose start line is the program word alone, so it has no
    /// place for a prompt, and gives its id.
    fn quiet_type(&self, exec: &Exec) -> String {
        let settings = self.settings.clone();
        exec.block(async move {
            let only_program = StartEntry {
                component: ProfileName::parse("claude-program").expect("a name"),
                optional: false,
            };
            settings
                .start_profile_create(
                    &ProfileName::parse("no-prompt").expect("a name"),
                    "",
                    &[only_program],
                )
                .await
                .expect("the profile with no place for a prompt");
            shipped_as(&settings, "quiet", Some("no-prompt")).await
        })
        .expect("store the quiet type")
        .expect("the shipped builder type")
    }

    /// The records of `request`, with jobs run by `exec`.
    fn starts(&self, exec: &Exec, request: &LaunchRequest) -> SettingsStarts {
        SettingsStarts::new(self.one(exec.runner()), request)
    }

    /// The names records hold now.
    fn held(&self, exec: &Exec) -> BTreeSet<String> {
        let settings = self.settings.clone();
        exec.block(async move { settings.agent_held_names().await })
            .expect("read the held names")
    }

    /// Every short id given so far, also those of removed records.
    fn given(&self, exec: &Exec) -> BTreeSet<ShortId> {
        let settings = self.settings.clone();
        exec.block(async move { settings.agent_short_ids_given().await })
            .expect("read the given short ids")
    }

    /// The record with `short_id`, if there is one.
    #[cfg(target_os = "macos")]
    fn record(&self, exec: &Exec, short_id: &str) -> Option<AgentRecord> {
        let settings = self.settings.clone();
        let short_id = ShortId::parse(short_id).expect("a short id");
        exec.block(async move { settings.agent_record_get(&short_id).await })
            .expect("read the record")
    }

    /// Each record a job took back so far.
    #[cfg(target_os = "macos")]
    fn told(&self) -> Vec<Unheard> {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The temporary folder of one check, and what it holds.
struct Place {
    /// Removed when the check leaves.
    dir: tempfile::TempDir,
    /// The folder's real path.
    folder: PathBuf,
    /// The folder the shell starts in.
    start: PathBuf,
    /// The folder the launch makes its private prompt folder in.
    prompts: PathBuf,
    /// The data root the settings database is in.
    data: PathBuf,
    /// The stand-in program, named `hylla`.
    hylla: PathBuf,
}

impl Place {
    fn new() -> Self {
        // Short: a unix socket path is capped near 104 bytes on macOS.
        let dir = tempfile::Builder::new()
            .prefix("ss")
            .tempdir()
            .expect("tempdir");
        let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
        let start = folder.join("start");
        let prompts = folder.join("prompts");
        let data = folder.join("data");
        let bin = folder.join("bin");
        for made in [&start, &prompts, &data, &bin] {
            fs::create_dir(made).expect("make a folder");
        }
        fs::set_permissions(&prompts, fs::Permissions::from_mode(0o755))
            .expect("open the prompt folder to others");
        let hylla = bin.join("hylla");
        fs::write(&hylla, "#!/bin/sh\nexit 0\n").expect("write the stand-in program");
        fs::set_permissions(&hylla, fs::Permissions::from_mode(0o755))
            .expect("make the stand-in program runnable");
        Self {
            dir,
            folder,
            start,
            prompts,
            data,
            hylla,
        }
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("s.sock")
    }

    /// A launch of an agent of `agent_type` into [`SESSION`], under `name`.
    fn request(&self, agent_type: &str, name: Option<&str>) -> LaunchRequest {
        LaunchRequest {
            socket: self.socket(),
            session: SESSION.into(),
            space: SPACE.into(),
            requested_space: Some(SPACE.into()),
            agent_type: agent_type.into(),
            name: name.map(str::to_owned),
            start_folder: self.start.clone(),
            prompt_folder: self.prompts.clone(),
            hylla: self.hylla.clone(),
            prompt: PROMPT.into(),
            extra_words: Vec::new(),
            call: LaunchCall::default(),
            within: CALL,
            terminal: terminal(&self.folder),
        }
    }

    /// It fails when the prompt folder holds anything, the private prompt folder too.
    fn nothing_made(&self) {
        let around = names(&self.prompts);
        assert!(around.is_empty(), "the prompt folder holds {around:?}");
    }

    /// It fails when the prompt folder holds anything but the private prompt folder, or when
    /// that holds anything.
    #[cfg(target_os = "macos")]
    fn no_prompt_file(&self) {
        let around = names(&self.prompts);
        assert!(
            around.iter().all(|name| name == PROMPT_FOLDER),
            "the prompt folder holds {around:?}"
        );
        let left = names(&self.prompts.join(PROMPT_FOLDER));
        assert!(left.is_empty(), "the private prompt folder holds {left:?}");
    }
}

/// The whole seconds from the unix epoch to `at`.
#[cfg(target_os = "macos")]
fn unix_seconds(at: SystemTime) -> i64 {
    let since = at
        .duration_since(UNIX_EPOCH)
        .expect("a time after the epoch");
    i64::try_from(since.as_secs()).expect("seconds that fit")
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
/// It is told the terminal type a launch tells its shell. On a dumb terminal the line editor
/// scrolls a long line sideways with backspaces, which the typed proof does not take, so a line
/// that reached the shell after its editor was up would end only at the bound.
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

/// The receipt of a launch that was typed. Any other end fails, with how long the launch took and
/// what the tab's terminal showed: a shell that showed nothing was slow, and a terminal that
/// showed the line in a way the typed proof does not take only ever ends at the bound.
#[cfg(target_os = "macos")]
fn typed_receipt(launch: Launch, took: Duration, socket: &Path) -> Receipt {
    let launch = match launch {
        Launch::Typed(receipt) => return receipt,
        other => other,
    };
    let shown = match Client::attach(socket, SESSION, CALL) {
        Ok(client) => client.replay().escape_ascii().to_string(),
        Err(e) => format!("(the tab could not be read: {e})"),
    };
    panic!("the launch was not typed after {took:?}: {launch:?}; the terminal showed: {shown}");
}

/// Runs the launch of `request` on a thread of its own, as a caller off the host's threads
/// does, and waits for its end.
fn launched(request: LaunchRequest, starts: SettingsStarts) -> Launch {
    let (done, ended) = mpsc::channel();
    thread::spawn(move || {
        // The check has stopped listening only when it has already failed.
        let _ = done.send(launch_in_tab(request, &starts));
    });
    let bound = BOUND.saturating_mul(2);
    ended
        .recv_timeout(bound)
        .unwrap_or_else(|e| panic!("waited {bound:?} for the launch to end: {e}"))
}

/// It fails when the daemon holds a session named `session`, listed or not yet listed.
#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
fn news(watching: &mut Watch) -> Listed {
    match watching.next_opened(BOUND) {
        Ok(Some(news)) => news,
        other => panic!("waited {BOUND:?} for news of a session: {other:?}"),
    }
}

/// Reads until `needle` appears in the live output. The shell echoes the typed command too, so
/// a needle is what only the shell's arithmetic prints.
#[cfg(target_os = "macos")]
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

/// Ends the shell `client` is attached to, so no shell outlives its check.
#[cfg(target_os = "macos")]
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
/// its shell has run what it got.
#[cfg(target_os = "macos")]
fn the_tab_ran_its_line(socket: &Path, watching: &mut Watch, name: &str) -> Client {
    let heard = news(watching);
    assert_eq!(
        (
            heard.session.as_str(),
            heard.name.as_deref(),
            heard.space.as_deref()
        ),
        (SESSION, Some(name), Some(SPACE))
    );
    let mut client = Client::attach(socket, SESSION, CALL)
        .unwrap_or_else(|e| panic!("a second client could not attach to {SESSION}: {e}"));
    client
        .send(b"printf 'end-%s\\n' $((40+2))\r")
        .expect("type the mark");
    read_until(&mut client, "end-42");
    client
}

// The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
/// It fails when a launch with a declared name is not typed, or when the record it leaves in
/// the store is not starting, holding the declared name, in the terminal's session, of the
/// request's type and start folder, with the host's claim, the working folder and the made mark
/// the maker gave, and a start time read during the call.
#[cfg(target_os = "macos")]
#[test]
fn a_launch_with_a_declared_name_saves_a_starting_record_with_the_name_and_the_session() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let host = Arc::new(
        AgentHost::claim(store.dirs.agent_hosts().path.as_std_path()).expect("a host claim"),
    );
    let request = place.request(&store.type_id, Some(NAME));
    let working = place
        .folder
        .join("work")
        .to_str()
        .expect("a utf-8 folder")
        .to_owned();
    let one = OneStart {
        host: Some(Arc::clone(&host)),
        hylla_made_start_folder: true,
        working_folder: Some(working.clone()),
        ..store.one(exec.runner())
    };
    let starts = SettingsStarts::new(one, &request);

    let before = unix_seconds(SystemTime::now());
    let at = Instant::now();
    let launch = launched(request, starts);
    let after = unix_seconds(SystemTime::now());
    let receipt = typed_receipt(launch, at.elapsed(), &socket);
    assert_eq!(
        (receipt.name.as_str(), receipt.session.as_str()),
        (NAME, SESSION)
    );
    let record = store
        .record(&exec, &receipt.short_id)
        .expect("the launch's record is in the store");
    assert_eq!(record.state, AgentState::Starting);
    assert!(record.holds_name);
    assert_eq!(record.agent.name, NAME);
    assert_eq!(record.agent.terminal.as_deref(), Some(SESSION));
    assert_eq!(record.agent.type_id, store.type_id);
    assert_eq!(
        record.agent.start_folder.as_std_path(),
        place.start.as_path()
    );
    assert!(record.agent.hylla_made_start_folder);
    assert_eq!(
        record.agent.working_folder.as_ref().map(|w| w.as_str()),
        Some(working.as_str())
    );
    // The store may keep whole seconds only, so the bound allows one second above.
    let started = record.agent.started_at.unix_timestamp();
    assert!(
        (before..=after + 1).contains(&started),
        "{before} <= {started} <= {after} + 1"
    );
    assert_eq!(record.agent.host, host.mark());

    let client = the_tab_ran_its_line(&socket, &mut watching, NAME);
    end_shell(client);
}

/// It fails when a launch under a name another agent holds is told as anything but a taken
/// name, saves a record or a short id, leaves the prompt file, or opens a tab.
#[cfg(target_os = "macos")]
#[test]
fn a_taken_name_is_told_and_saves_nothing_and_opens_nothing() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let first = store.starts(&exec, &place.request(&store.type_id, Some(NAME)));
    let holder = first
        .save_starting(Some(NAME), OTHER_SESSION)
        .expect("the first save of the name");
    let request = place.request(&store.type_id, Some(NAME));
    let starts = store.starts(&exec, &request);

    let launch = launched(request, starts);
    assert!(matches!(launch, Launch::NameTaken(ref words) if words.contains(&holder.short_id)));
    assert_eq!(store.held(&exec), BTreeSet::from([NAME.to_owned()]));
    let kept = store
        .record(&exec, &holder.short_id)
        .expect("the holder's record stays");
    assert_eq!(kept.agent.terminal.as_deref(), Some(OTHER_SESSION));
    assert_eq!(
        store.given(&exec).len(),
        1,
        "the refused save gave a short id"
    );
    place.no_prompt_file();
    no_session(&socket, SESSION);
}

/// It fails when a launch under a name a board session holds is told as anything but a taken
/// name, or leaves its record, the name held or the prompt file. Control: the save read the
/// lock, so it had saved a record and given a short id.
#[cfg(target_os = "macos")]
#[test]
fn a_name_a_board_session_holds_is_told_as_taken_and_leaves_nothing() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    // The admission read makes the board sessions folder the serve's lock is taken in.
    let starts = store.starts(&exec, &request);
    let sessions = store.dirs.board_sessions().path.into_std_path_buf();
    let serve = claim_board_name(&sessions, NAME).expect("the serve's lock");

    let launch = launched(request, starts);
    assert!(matches!(launch, Launch::NameTaken(ref words) if words.contains("board")));
    assert!(store.held(&exec).is_empty());
    assert_eq!(
        store.given(&exec).len(),
        1,
        "control: the save never read the lock"
    );
    place.no_prompt_file();
    drop(serve);
}

/// It fails when a launch whose open fails keeps its record in the store, or says it removed a
/// record it never saved.
#[cfg(target_os = "macos")]
#[test]
fn an_open_that_fails_takes_the_record_back_from_the_store() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    let starts = store.starts(&exec, &request);

    let launch = launched(request, starts);
    let Launch::Undone(Undone {
        why: Unstarted::NotCreated(Reason::NoDaemon(_)),
        receipt,
        removal: Ok(Removal::Removed),
        prompt_file_removed: true,
    }) = &launch
    else {
        panic!("the launch with no daemon was not taken back: {launch:?}");
    };
    assert_eq!(receipt.name, NAME);
    assert_eq!(store.record(&exec, &receipt.short_id), None);
    assert!(store.held(&exec).is_empty());
    let saved = ShortId::parse(&receipt.short_id).expect("a short id");
    assert!(
        store.given(&exec).contains(&saved),
        "control: the record was never saved"
    );
    place.no_prompt_file();
}

/// It fails when a launch with no declared name reports another name than the one its record
/// holds, or puts another one on the tab.
#[cfg(target_os = "macos")]
#[test]
fn a_launch_with_no_declared_name_reports_the_drawn_name_as_saved() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let socket = place.socket();
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let request = place.request(&store.type_id, None);
    let starts = store.starts(&exec, &request);

    let at = Instant::now();
    let launch = launched(request, starts);
    let receipt = typed_receipt(launch, at.elapsed(), &socket);
    assert!(
        receipt.name.starts_with(&format!("{TYPE_NAME}-")),
        "{receipt:?}"
    );
    let record = store
        .record(&exec, &receipt.short_id)
        .expect("the launch's record is in the store");
    assert_eq!(record.agent.name, receipt.name);
    assert_eq!(store.held(&exec), BTreeSet::from([receipt.name.clone()]));

    let client = the_tab_ran_its_line(&socket, &mut watching, &receipt.name);
    end_shell(client);
}

/// It fails when the check passes a type other than the request's, or a type the store does not
/// have, or when such a launch saves or writes anything. Control: the request's stored type
/// passes.
#[test]
fn a_start_for_another_type_or_an_unstored_type_is_refused_and_saves_nothing() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    let starts = store.starts(&exec, &request);
    assert_eq!(
        starts.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
        Ok(()),
        "control: the request's stored type"
    );
    assert_eq!(
        starts.check_start("another-type", PROMPT, &[], &LaunchCall::default()),
        Err(StartRefused::OtherType)
    );

    let unstored = place.request("no-such-type", Some(NAME));
    let starts = store.starts(&exec, &unstored);
    assert_eq!(
        starts.check_start("no-such-type", PROMPT, &[], &LaunchCall::default()),
        Err(StartRefused::NoSuchType)
    );
    let launch = launched(unstored, starts);
    assert_eq!(
        launch,
        Launch::Refused(Refusal::Start(StartRefused::NoSuchType))
    );
    place.nothing_made();
    assert!(store.held(&exec).is_empty());
    assert!(store.given(&exec).is_empty());
}

/// It fails when a prompt the type's start line has no place for passes the check, or when such
/// a launch saves a record, gives a short id, writes a prompt file or opens a tab. Control: the
/// same prompt passes for the type whose line has a place for it.
#[test]
fn a_prompt_the_start_line_has_no_place_for_is_refused_before_anything_is_saved_or_opened() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let with_place = place.request(&store.type_id, Some(NAME));
    assert_eq!(
        store.starts(&exec, &with_place).check_start(
            &store.type_id,
            PROMPT,
            &[],
            &LaunchCall::default()
        ),
        Ok(()),
        "control: a line with a place for the prompt"
    );

    let quiet = store.quiet_type(&exec);
    let request = place.request(&quiet, Some(NAME));
    let starts = store.starts(&exec, &request);
    assert_eq!(
        starts.check_start(&quiet, PROMPT, &[], &LaunchCall::default()),
        Err(StartRefused::NoPromptPlace)
    );
    let launch = launched(request, starts);
    assert_eq!(
        launch,
        Launch::Refused(Refusal::Start(StartRefused::NoPromptPlace))
    );
    place.nothing_made();
    assert!(store.held(&exec).is_empty());
    assert!(store.given(&exec).is_empty());
}

/// It fails when a launch of type A passes its check on type B's start line: A's name went to B
/// between the read of the name and the preview. Only B's line has a place for the prompt, so a
/// check that reads B's line passes, and a check that compares the id the preview read refuses.
/// The name goes back to A before the check's caller hears, and nothing reads it again, so
/// giving it back cannot hide the swap. Nothing is saved.
#[test]
fn a_type_whose_name_went_to_another_type_during_the_check_is_refused() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let quiet = store.quiet_type(&exec);
    let request = place.request(&quiet, Some(NAME));

    // The runner keeps each job, so the names can change between the check's two jobs.
    let (keep, kept) = mpsc::channel::<RecordJob>();
    let run: RunRecordJob = Box::new(move |job: RecordJob| keep.send(job).expect("keep the job"));
    let starts = SettingsStarts::new(store.one(run), &request);
    let asked = quiet.clone();
    let checking =
        thread::spawn(move || starts.check_start(&asked, PROMPT, &[], &LaunchCall::default()));
    let next = |what: &str| {
        kept.recv_timeout(BOUND)
            .unwrap_or_else(|e| panic!("the runner kept no job for {what}: {e}"))
    };
    /// Gives the type `id` the name `name`.
    async fn rename(settings: &SettingsDb, id: &str, name: &str) -> Result<(), SettingsError> {
        let Some(row) = settings.agent_type_get(id).await? else {
            panic!("no type {id}");
        };
        let mut declared = row.declaration;
        declared.name = name.to_owned();
        settings
            .agent_type_upsert(Some(id), &declared.stated())
            .await
            .map(|_| ())
    }

    exec.run_to_end(next("the read of the name"));
    // A's name goes to B, a type whose line has a place for the prompt.
    let (settings, a) = (store.settings.clone(), quiet.clone());
    let b = exec
        .block(async move {
            rename(&settings, &a, "quiet-was").await?;
            shipped_as(&settings, "quiet", None).await
        })
        .expect("give the name to another type")
        .expect("the shipped builder type");
    assert_ne!(b, quiet, "control: another type holds the name now");
    exec.run_to_end(next("the preview"));
    // The name goes back to A before the caller hears.
    let (settings, a) = (store.settings.clone(), quiet.clone());
    exec.block(async move {
        rename(&settings, &b, "quiet-other").await?;
        rename(&settings, &a, "quiet").await
    })
    .expect("give the name back");

    assert_eq!(
        checking.join().expect("the checking thread"),
        Err(StartRefused::TypeChanged)
    );
    assert!(store.held(&exec).is_empty());
    assert!(store.given(&exec).is_empty());
}

/// It fails when one value saves a second record.
#[cfg(target_os = "macos")]
#[test]
fn one_value_saves_once() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let starts = store.starts(&exec, &place.request(&store.type_id, Some(NAME)));
    let saved = starts
        .save_starting(Some(NAME), SESSION)
        .expect("the first save");
    assert_eq!(saved.name, NAME);
    assert_eq!(
        starts.save_starting(Some(OTHER_NAME), OTHER_SESSION),
        Err(SaveRefused::Other)
    );
    assert_eq!(store.held(&exec), BTreeSet::from([NAME.to_owned()]));
}

/// A missing record is already gone. A removal fails for a record that is no longer
/// starting, or whose short id does not parse. Control: a starting record is removed.
#[cfg(target_os = "macos")]
#[test]
fn undo_distinguishes_a_missing_record_from_a_living_record_or_a_bad_id() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let starts = store.starts(&exec, &place.request(&store.type_id, Some(NAME)));
    let saved = starts.save_starting(Some(NAME), SESSION).expect("the save");
    assert_eq!(
        starts.remove_unstarted(&saved.short_id),
        Ok(Removal::Removed),
        "control: a starting record"
    );
    assert_eq!(store.record(&exec, &saved.short_id), None);
    assert_eq!(
        starts.remove_unstarted(&saved.short_id),
        Ok(Removal::AlreadyGone)
    );
    assert_eq!(
        starts.remove_unstarted("not a short id"),
        Err(RemovalFailed)
    );

    let living = store
        .starts(&exec, &place.request(&store.type_id, Some(OTHER_NAME)))
        .save_starting(Some(OTHER_NAME), OTHER_SESSION)
        .expect("a second save");
    let settings = store.settings.clone();
    let short_id = ShortId::parse(&living.short_id).expect("a short id");
    exec.block(async move { settings.agent_record_mark_living(&short_id).await })
        .expect("mark the record living");
    assert_eq!(
        starts.remove_unstarted(&living.short_id),
        Err(RemovalFailed)
    );
    let kept = store
        .record(&exec, &living.short_id)
        .expect("the living record stays");
    assert_eq!(kept.state, AgentState::Living);
}

/// It fails when a call whose runner panics or drops the job says anything but a refusal, or
/// when such a save leaves a record or such a removal removes one.
#[cfg(target_os = "macos")]
#[test]
fn a_runner_that_panics_or_drops_the_job_is_a_refusal_and_saves_nothing() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    let kept = store
        .starts(&exec, &request)
        .save_starting(Some(OTHER_NAME), OTHER_SESSION)
        .expect("control: a record a good runner saved");
    let runners: [(&str, RunRecordJob); 2] = [
        (
            "panics",
            Box::new(|_: RecordJob| panic!("the runner panics")),
        ),
        ("drops", Box::new(drop::<RecordJob>)),
    ];
    for (how, run) in runners {
        let starts = SettingsStarts::new(store.one(run), &request);
        assert_eq!(
            starts.check_start(&store.type_id, PROMPT, &[], &LaunchCall::default()),
            Err(StartRefused::NoAnswer),
            "{how}"
        );
        assert_eq!(
            starts.save_starting(Some(NAME), SESSION),
            Err(SaveRefused::Other),
            "{how}"
        );
        assert_eq!(
            starts.remove_unstarted(&kept.short_id),
            Err(RemovalFailed),
            "{how}"
        );
    }
    assert_eq!(store.held(&exec), BTreeSet::from([OTHER_NAME.to_owned()]));
    assert_eq!(store.given(&exec).len(), 1);
    assert!(store.told().is_empty());
}

/// It fails when a save whose caller stopped waiting, because its runner panicked once it had
/// kept the job or because the job came past the bound, is not told as a refusal; when the job
/// never saved; or when the record it saved later still holds its name or is not told.
#[cfg(target_os = "macos")]
#[test]
fn a_record_saved_after_its_caller_stopped_waiting_is_taken_back_and_told() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    let (keep, kept) = mpsc::channel::<RecordJob>();
    let panics = keep.clone();
    let runners: [(&str, RunRecordJob, Duration); 2] = [
        (
            "the runner panics once it kept the job",
            Box::new(move |job: RecordJob| {
                panics.send(job).expect("keep the job");
                panic!("the runner panics once it kept the job");
            }),
            CALL,
        ),
        (
            "the job comes past the bound",
            Box::new(move |job: RecordJob| keep.send(job).expect("keep the job")),
            SHORT_WAIT,
        ),
    ];
    for (done, (how, run, wait)) in (1..).zip(runners) {
        let starts = SettingsStarts::new(
            OneStart {
                wait,
                ..store.one(run)
            },
            &request,
        );
        assert_eq!(
            starts.save_starting(Some(NAME), SESSION),
            Err(SaveRefused::Other),
            "{how}"
        );
        let job = kept
            .recv_timeout(BOUND)
            .unwrap_or_else(|e| panic!("{how}: the runner kept no job: {e}"));
        exec.run_to_end(job);

        assert_eq!(store.given(&exec).len(), done, "{how}: the job never saved");
        assert!(
            store.held(&exec).is_empty(),
            "{how}: the late record holds its name"
        );
        let told = store.told();
        assert_eq!(told.len(), done, "{how}: {told:?}");
        let Unheard::Saved {
            short_id,
            name,
            removed: true,
        } = &told[done - 1]
        else {
            panic!("{how}: the late record was not told as removed: {told:?}");
        };
        assert_eq!(name.as_str(), NAME, "{how}");
        assert_eq!(store.record(&exec, short_id), None, "{how}");
    }
}

/// It fails when a removal whose job came past the bound is told as anything but a failure, or
/// when the removal the job then made is not told. Control: the record is gone once the job ran.
#[cfg(target_os = "macos")]
#[test]
fn a_removal_that_ends_after_its_caller_stopped_waiting_is_told() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let request = place.request(&store.type_id, Some(NAME));
    let saved = store
        .starts(&exec, &request)
        .save_starting(Some(NAME), SESSION)
        .expect("a starting record");
    let (keep, kept) = mpsc::channel::<RecordJob>();
    let run: RunRecordJob = Box::new(move |job: RecordJob| keep.send(job).expect("keep the job"));
    let starts = SettingsStarts::new(
        OneStart {
            wait: SHORT_WAIT,
            ..store.one(run)
        },
        &request,
    );

    assert_eq!(starts.remove_unstarted(&saved.short_id), Err(RemovalFailed));
    let job = kept
        .recv_timeout(BOUND)
        .unwrap_or_else(|e| panic!("the runner kept no job: {e}"));
    exec.run_to_end(job);

    assert_eq!(store.record(&exec, &saved.short_id), None);
    assert_eq!(
        store.told(),
        [Unheard::Removal {
            short_id: saved.short_id.clone(),
            removed: true,
        }]
    );
}

/// It fails when a save whose runner ran the job to its end and then panicked is not given the
/// record the job saved, or when that record is taken back.
#[cfg(target_os = "macos")]
#[test]
fn a_runner_that_panics_after_its_job_ended_still_gives_the_saved_record() {
    let place = Place::new();
    let exec = Exec::new();
    let store = Store::new(&exec, &place.data);
    let queue = exec.sender();
    let run: RunRecordJob = Box::new(move |job: RecordJob| {
        let (ended, end) = mpsc::channel();
        queue.send(at_end(job, ended)).expect("queue the job");
        end.recv_timeout(BOUND).expect("the job ran to its end");
        panic!("the runner panics after its job ended");
    });
    let starts = SettingsStarts::new(store.one(run), &place.request(&store.type_id, Some(NAME)));

    let saved = starts
        .save_starting(Some(NAME), SESSION)
        .expect("the record the job saved is given");
    assert_eq!(saved.name, NAME);
    let record = store
        .record(&exec, &saved.short_id)
        .expect("the record stays");
    assert_eq!(record.state, AgentState::Starting);
    assert!(store.told().is_empty());
}
