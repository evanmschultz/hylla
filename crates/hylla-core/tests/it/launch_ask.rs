//! The core's answer to a launch ask, through a real session daemon served in this process with
//! the core's hook.
//!
//! Each check has its own data root in a temporary folder: the daemon's socket, a seeded
//! settings database, a made-up account whose home holds a stand-in `hylla`, and a stand-in
//! login shell. Asked for its PATH, the stand-in shell gives a folder of the root that holds a
//! stand-in of the shipped type's program. As a tab's shell it writes its environment to the root
//! and runs `/bin/sh`. The stand-in `hylla` writes the words it was started with and its
//! environment to the root. One check uses the real `/bin/zsh` instead, with startup files in
//! the made-up home, to show that a launch gets what a person's own shell exports.
//! Each check dismisses the tabs its daemon holds, which ends their shells, before its folder is
//! removed. Every wait is bounded and names what it waited for.

#[cfg(target_os = "macos")]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
#[cfg(target_os = "macos")]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use hylla_config::TERMINAL_IDENTITY_VAR;
use hylla_config::{
    Account, AccountError, HYLLA_COMMAND, HYLLA_LINK_DIR, TERMINAL_SESSIONS_SOCKET,
};
use hylla_core::PROMPT_FOLDER;
use hylla_core::{AccountFn, core_hook_with_account};
use hylla_runtime::core_host::{
    CoreHost, CoreRegistry, ForkLock, HostConfig, HostLimits, HostReport, SystemClock,
};
#[cfg(target_os = "macos")]
use hylla_sessions::proto::{self, Hello, Tag};
use hylla_sessions::serve::{Start, serve_with};
use hylla_sessions::{
    AgentLaunchAnswer, AgentLaunchAsk, Config, Daemon, NOT_HOSTED_CODE, agent_launch, dismiss, list,
};
#[cfg(target_os = "macos")]
use hylla_sessions::{LAUNCH_EDIT_REFUSED_CODE, LAUNCH_EDIT_REFUSED_WORDS, PROTOCOL};
#[cfg(target_os = "macos")]
use hylla_settings::{AgentRecord, ShortId};
use hylla_settings::{AgentState, SettingsDb};

/// The failure bound of every wait. A passing test never waits this long.
pub(crate) const BOUND: Duration = Duration::from_secs(10);
/// The bound of each call to the daemon.
pub(crate) const CALL: Duration = Duration::from_secs(5);
/// How long the client waits to connect for a launch. The launch's own bound follows.
const CONNECT: Duration = Duration::from_secs(5);
/// How long a dismissed tab's processes have to end.
pub(crate) const GRACE: Duration = Duration::from_millis(500);
/// How long a poll waits between two looks.
pub(crate) const LOOK_GAP: Duration = Duration::from_millis(10);
/// The host's limits, in the daemon and in the check's own host.
const LIMITS: HostLimits = HostLimits {
    longest_sleep: Duration::from_secs(60),
    piece_limit: Duration::from_secs(120),
    shutdown_limit: Duration::from_secs(2),
};
/// The shipped agent type every launch asks for, by its shown name.
pub(crate) const TYPE_NAME: &str = "builder";
/// The name every launch asks for.
pub(crate) const NAME: &str = "b-ada";
/// The words every prompt holds, which must reach no line.
const SECRET: &str = "SECRET-FIRST-WORDS";
/// The file the stand-in shell writes its environment to, in the root.
const ENV_FILE: &str = "tab-env";
/// The file the stand-in `hylla` writes its words to, in the root.
const ARGS_FILE: &str = "hylla-args";
/// The file the stand-in `hylla` writes its environment to, in the root.
const HYLLA_ENV_FILE: &str = "hylla-env";
/// The real zsh, the login shell of most macOS accounts.
const ZSH: &str = "/bin/zsh";
/// What the made-up home's `.zshrc` exports, which must reach the launched `hylla`.
const ZSHRC_MARK: &str = "HYLLA_ZSHRC_MARK=from-zshrc";
/// What the made-up home's `.zprofile` exports, which only a login zsh reads.
const ZPROFILE_MARK: &str = "HYLLA_ZPROFILE_MARK=from-zprofile";
/// What the made-up home's `.zshrc` sets and does not export, which must not reach it.
const UNEXPORTED: &str = "HYLLA_UNEXPORTED";
/// The variables a shell running a script sets and exports by itself.
#[cfg(target_os = "macos")]
const SHELLS_OWN: [&str; 4] = ["PWD", "SHLVL", "_", "OLDPWD"];
/// Every variable the launch gives the tab, and no other.
#[cfg(target_os = "macos")]
const LAUNCH_KEYS: [&str; 7] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "HYLLA_DATA_DIR",
    TERMINAL_IDENTITY_VAR,
];

/// Writes `body` to `path` as a program its owner may run.
fn program(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("make the program's folder");
    fs::write(path, body).expect("write the program");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make it runnable");
}

/// The login shell of a check's made-up account.
#[derive(Clone, Copy)]
enum Shell {
    /// The stand-in shell in the root.
    StandIn,
    /// The real `/bin/zsh`, which reads the startup files in the made-up home.
    // Only the tests gated for the name-lock read build it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Zsh,
}

/// The made-up account of a check, whose home is in `root` and whose shell is `shell`.
fn account(root: &Path, shell: Shell) -> AccountFn {
    let home = root.join("home").to_str().expect("a utf-8 root").to_owned();
    let shell = match shell {
        Shell::StandIn => shell_path(root).to_str().expect("a utf-8 root").to_owned(),
        Shell::Zsh => ZSH.to_owned(),
    };
    Arc::new(move || -> Result<Account, AccountError> {
        Ok(Account {
            home: home.clone().into(),
            user: "tester".to_owned(),
            shell: shell.clone().into(),
        })
    })
}

fn shell_path(root: &Path) -> PathBuf {
    root.join("bin").join("stand-in-shell")
}

/// One check's data root, its daemon and a host of the check's own for its settings calls.
pub(crate) struct Rig {
    dir: tempfile::TempDir,
    pub(crate) socket: PathBuf,
    host: Option<CoreHost>,
    pub(crate) settings: Option<SettingsDb>,
}

impl Rig {
    /// A root with the stand-ins, a seeded settings database when `seeded`, and a daemon
    /// serving on its socket with the core's hook.
    pub(crate) fn new(seeded: bool) -> Self {
        Self::with_shell(seeded, Shell::StandIn)
    }

    /// As [`Rig::new`], with `shell` as the account's login shell.
    fn with_shell(seeded: bool, shell: Shell) -> Self {
        // Short: a unix socket path is capped near 104 bytes on macOS.
        let dir = tempfile::Builder::new()
            .prefix("hc")
            .tempdir()
            .expect("tempdir");
        let root = dir.path().to_owned();
        let root_text = root.to_str().expect("a utf-8 root").to_owned();
        program(&root.join("bin").join("claude"), "#!/bin/sh\n");
        program(
            &shell_path(&root),
            &format!(
                "#!/bin/sh\n\
                 if [ \"$#\" = 1 ] && [ \"$1\" = -l ]; then\n\
                 /usr/bin/env > \"$HYLLA_DATA_DIR/{ENV_FILE}.tmp\"\n\
                 /bin/mv \"$HYLLA_DATA_DIR/{ENV_FILE}.tmp\" \"$HYLLA_DATA_DIR/{ENV_FILE}\"\n\
                 exec /bin/sh\n\
                 fi\n\
                 PATH='{root_text}/bin:/usr/bin:/bin'\n\
                 export PATH\n\
                 exec /bin/sh -c \"$4\"\n"
            ),
        );
        program(
            &root.join("home").join(HYLLA_LINK_DIR).join(HYLLA_COMMAND),
            &format!(
                "#!/bin/sh\n\
                 /usr/bin/env > \"$HYLLA_DATA_DIR/{HYLLA_ENV_FILE}.tmp\"\n\
                 /bin/mv \"$HYLLA_DATA_DIR/{HYLLA_ENV_FILE}.tmp\" \"$HYLLA_DATA_DIR/{HYLLA_ENV_FILE}\"\n\
                 printf '%s\\n' \"$@\" > \"$HYLLA_DATA_DIR/{ARGS_FILE}.tmp\"\n\
                 /bin/mv \"$HYLLA_DATA_DIR/{ARGS_FILE}.tmp\" \"$HYLLA_DATA_DIR/{ARGS_FILE}\"\n"
            ),
        );
        fs::create_dir(root.join("lane")).expect("make the start folder");
        if matches!(shell, Shell::Zsh) {
            // `.zshenv` moves zsh's other startup files into `zdot`, as a person's ZDOTDIR does.
            // `.zprofile` is read only by a login zsh, `.zshrc` only by an interactive one.
            // The PATH line of `.zshrc` is also what lets the start line's check find the
            // shipped type's program.
            fs::write(
                root.join("home").join(".zshenv"),
                "export ZDOTDIR=\"$HOME/zdot\"\n",
            )
            .expect("write .zshenv");
            fs::create_dir(root.join("home").join("zdot")).expect("make the ZDOTDIR folder");
            fs::write(
                root.join("home").join("zdot").join(".zshrc"),
                format!(
                    "export {ZSHRC_MARK}\n\
                     {UNEXPORTED}=1\n\
                     export PATH='{root_text}/bin':\"$PATH\"\n"
                ),
            )
            .expect("write .zshrc");
            fs::write(
                root.join("home").join("zdot").join(".zprofile"),
                format!("export {ZPROFILE_MARK}\n"),
            )
            .expect("write .zprofile");
        }
        let host = CoreHost::spawn(
            CoreRegistry::new(),
            HostConfig {
                limits: LIMITS,
                clock: Arc::new(SystemClock),
                report: Box::new(|_: HostReport| {}),
                fork_lock: ForkLock::new(),
            },
        )
        .expect("start the check's own host");
        let mut rig = Self {
            socket: root.join(TERMINAL_SESSIONS_SOCKET),
            dir,
            host: Some(host),
            settings: None,
        };
        if seeded {
            let path = format!("{root_text}/settings.db");
            let settings = rig
                .block(async move {
                    let settings = SettingsDb::open(path.as_str()).await?;
                    settings.seed_default_start_rows().await?;
                    settings.seed_default_agent_types().await?;
                    settings.seed_default_terminal_sessions().await?;
                    Ok::<_, hylla_settings::SettingsError>(settings)
                })
                .expect("seed the settings database");
            rig.settings = Some(settings);
        }
        rig.serve(account(&root, shell));
        rig
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// Binds a daemon on the socket and serves it on a thread of its own, with the core's hook.
    /// The bind comes first, so a client that connects before serving starts waits in the
    /// socket's queue. It serves until this test process ends.
    fn serve(&self, account: AccountFn) {
        let daemon = Daemon::bind(Config {
            socket: self.socket.clone(),
            client_write_timeout: CALL,
            open_timeout: CALL,
            input_timeout: CALL,
            relaunch: None,
        })
        .expect("bind a daemon");
        let hook = core_hook_with_account(LIMITS, account);
        let socket = self.socket.clone();
        thread::spawn(move || {
            // WHY: a daemon that stops serving fails the check that talks to it.
            let _ = serve_with(daemon, &socket, Start::Serve, Some(hook));
        });
    }

    /// Runs `work` on the check's own host and waits for its answer.
    pub(crate) fn block<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        let (sent, heard) = mpsc::channel();
        let host = self.host.as_ref().expect("the check's host");
        drop(host.handle().spawn(async move {
            // WHY: the check stopped listening only once it has already failed.
            let _ = sent.send(work.await);
        }));
        heard
            .recv_timeout(BOUND)
            .unwrap_or_else(|e| panic!("waited {BOUND:?} for a settings call: {e}"))
    }

    pub(crate) fn ask(&self, agent_type: &str, name: &str) -> AgentLaunchAsk {
        AgentLaunchAsk {
            agent_type: agent_type.to_owned(),
            name: name.to_owned(),
            prompt: format!("{SECRET} for the agent\n"),
            folder: self.root().join("lane").to_str().expect("utf-8").to_owned(),
            space: None,
            ..AgentLaunchAsk::default()
        }
    }

    /// The answer to `ask` once the daemon's host runs. A daemon whose host has not started
    /// yet refuses before it makes anything, so its refusals are asked again.
    pub(crate) fn ask_hosted(&self, ask: &AgentLaunchAsk) -> AgentLaunchAnswer {
        let deadline = Instant::now() + BOUND;
        loop {
            let answer = agent_launch(&self.socket, ask, CONNECT).expect("an answer");
            let not_hosted = matches!(
                &answer,
                AgentLaunchAnswer::Refused { code, .. } if code == NOT_HOSTED_CODE
            );
            if !not_hosted {
                return answer;
            }
            assert!(
                Instant::now() < deadline,
                "the daemon's host did not run within {BOUND:?}"
            );
            thread::sleep(LOOK_GAP);
        }
    }

    /// The text of `file` in the root, once it is there.
    fn wait_for(&self, file: &str) -> String {
        let path = self.root().join(file);
        let deadline = Instant::now() + BOUND;
        while !path.exists() {
            assert!(Instant::now() < deadline, "waited {BOUND:?} for {path:?}");
            thread::sleep(LOOK_GAP);
        }
        fs::read_to_string(&path).expect("read the file")
    }

    /// The space the tab of `session` is listed in, once the daemon lists it.
    #[cfg(target_os = "macos")]
    fn space_of(&self, session: &str) -> Option<String> {
        let deadline = Instant::now() + BOUND;
        loop {
            let listed = list(&self.socket, CALL).expect("a listing");
            if let Some(tab) = listed.into_iter().find(|tab| tab.session == session) {
                return tab.space;
            }
            assert!(
                Instant::now() < deadline,
                "waited {BOUND:?} for {session} to be listed"
            );
            thread::sleep(LOOK_GAP);
        }
    }

    /// The id of the type named `name`.
    #[cfg(target_os = "macos")]
    fn type_id(&self, name: &str) -> String {
        let settings = self.settings.clone().expect("a seeded database");
        let name = name.to_owned();
        self.block(async move { settings.agent_type_get_by_name(&name).await })
            .expect("read the type")
            .expect("the type is stored")
            .id
    }

    /// Waits until no living or lost record that holds its name still holds a terminal of
    /// `closed`: the daemon writes the end of each such record into the settings database, and
    /// that write must be done before the folder goes. A starting record does not count: a
    /// terminal's end leaves it to the launch's own undo. It runs in a drop, which must not
    /// panic, so it gives up quietly past the bound.
    fn wait_for_ends_of(&self, closed: &[String]) {
        let (Some(settings), Some(host)) = (&self.settings, &self.host) else {
            return;
        };
        let deadline = Instant::now() + BOUND;
        while !closed.is_empty() && Instant::now() < deadline {
            let (sent, heard) = mpsc::channel();
            let settings = settings.clone();
            drop(host.handle().spawn(async move {
                // WHY: the drop stopped listening only once it has given up.
                let _ = sent.send(settings.agent_record_list(None).await);
            }));
            let Ok(Ok(listing)) = heard.recv_timeout(BOUND) else {
                return;
            };
            let held = listing.items.iter().any(|record| {
                record.holds_name
                    && matches!(record.state, AgentState::Living | AgentState::Lost)
                    && record
                        .agent
                        .terminal
                        .as_ref()
                        .is_some_and(|terminal| closed.contains(terminal))
            });
            if !held {
                return;
            }
            thread::sleep(LOOK_GAP);
        }
    }

    /// The record with `short_id`, if there is one.
    #[cfg(target_os = "macos")]
    pub(crate) fn record(&self, short_id: &str) -> Option<AgentRecord> {
        let settings = self.settings.clone().expect("a seeded database");
        let short_id = ShortId::parse(short_id).expect("a short id");
        self.block(async move { settings.agent_record_get(&short_id).await })
            .expect("read the record")
    }

    /// The names of the files in the private prompt folder.
    fn prompt_files(&self) -> BTreeSet<String> {
        match fs::read_dir(self.root().join(PROMPT_FOLDER)) {
            Ok(entries) => entries
                .map(|entry| {
                    entry
                        .expect("a prompt folder entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
            Err(e) => panic!("read the prompt folder: {e}"),
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        // Ends every tab this check's daemon opened, so no shell outlives its folder.
        let mut closed = Vec::new();
        if let Ok(listed) = list(&self.socket, CALL) {
            for tab in listed {
                let _ = dismiss(&self.socket, &tab.session, GRACE, CALL);
                closed.push(tab.session);
            }
        }
        self.wait_for_ends_of(&closed);
        drop(self.settings.take());
        if let Some(host) = self.host.take() {
            // A host that does not stop in time is left to end by itself.
            let _ = host.shutdown();
        }
    }
}

#[test]
fn a_named_terminal_start_refuses_invalid_input_before_opening_a_tab() {
    use hylla_sessions::{TerminalStartAnswer, TerminalStartAsk, terminal_start};

    let rig = Rig::new(true);
    // These are real directories: their line breaks, not a missing directory, must be refused.
    for folder in ["line\nfeed", "carriage\rreturn"] {
        fs::create_dir(rig.root().join(folder)).expect("make the folder with a line break");
    }
    fs::write(rig.root().join("regular-file"), b"fixture").expect("make a file, not a folder");
    for (case, folder, command, field) in [
        ("file as folder", "regular-file", ":", "folder"),
        ("relative folder", ".", ":", "folder"),
        ("missing folder", "absent", ":", "folder"),
        ("empty command", "lane", "", "command"),
        ("NUL in command", "lane", ":\0:", "command"),
        ("LF in command", "lane", ":\n:", "command"),
        ("CR in command", "lane", ":\r:", "command"),
        ("NUL in folder", "nul\0byte", ":", "folder"),
        ("LF in folder", "line\nfeed", ":", "folder"),
        ("CR in folder", "carriage\rreturn", ":", "folder"),
    ] {
        let ask = TerminalStartAsk {
            name: "build".to_owned(),
            folder: if folder == "." {
                folder.to_owned()
            } else {
                rig.root().join(folder).to_str().expect("utf-8").to_owned()
            },
            command: hylla_sessions::proto::TerminalStartCommand::Shell(command.to_owned()),
            space: None,
            asker: None,
        };
        let answer = terminal_start(&rig.socket, &ask, CONNECT).expect("a terminal start answer");
        let TerminalStartAnswer::Refused { code, words } = answer else {
            panic!("{case}: expected a refusal, got {answer:?}");
        };
        assert!(
            code.contains(field) || words.contains(field),
            "{case}: expected a refusal about the {field}, got {code}: {words}"
        );
        assert!(
            list(&rig.socket, CALL).expect("a listing").is_empty(),
            "{case} opened a tab"
        );
    }
}

#[test]
fn invalid_terminal_name_or_space_leaves_the_first_number_available() {
    use hylla_sessions::{TerminalStartAnswer, TerminalStartAsk, terminal_start};
    let rig = Rig::new(true);
    let start = |name: &str, space: Option<&str>| {
        terminal_start(
            &rig.socket,
            &TerminalStartAsk {
                name: name.into(),
                space: space.map(str::to_owned),
                folder: rig.root().to_str().unwrap().into(),
                asker: None,
                command: hylla_sessions::proto::TerminalStartCommand::Shell(":".into()),
            },
            CONNECT,
        )
        .expect("start answer")
    };
    let long_name = "a".repeat(4096);
    for (name, space, field) in [
        ("", None, "invalid-name"),
        ("bad\tname", None, "invalid-name"),
        (&long_name[..], None, "invalid-name"),
        ("valid", Some(""), "invalid-space"),
    ] {
        let answer = start(name, space);
        assert!(
            matches!(&answer, TerminalStartAnswer::Refused { code, .. } if code == field),
            "{field}: {answer:?}"
        );
        assert!(list(&rig.socket, CALL).unwrap().is_empty());
    }
    let answer = start("valid", None);
    assert!(
        matches!(answer, TerminalStartAnswer::Opened { terminal: 1, .. }),
        "{answer:?}"
    );
}

#[test]
fn a_shell_that_ends_before_input_reports_no_started_terminal() {
    use hylla_sessions::{TerminalStartAnswer, TerminalStartAsk, terminal_start};
    let rig = Rig::new(true);
    program(&shell_path(rig.root()), "#!/bin/sh\nexit 0\n");
    let ask = TerminalStartAsk {
        name: "silent".into(),
        folder: rig.root().to_str().unwrap().into(),
        command: hylla_sessions::proto::TerminalStartCommand::Shell(":".into()),
        space: None,
        asker: None,
    };
    let answer = terminal_start(&rig.socket, &ask, CONNECT).expect("start answer");
    assert!(
        matches!(&answer, TerminalStartAnswer::Refused { code, .. } if code == "terminal-not-started"),
        "{answer:?}"
    );
}

#[test]
fn a_named_terminal_start_runs_each_command_once_and_reports_the_prior_number() {
    use hylla_sessions::{Client, TerminalStartAnswer, TerminalStartAsk, terminal_start};

    let rig = Rig::new(true);
    let lane = rig.root().join("lane");
    let mut numbers = Vec::new();
    for mark in ["first", "second"] {
        let ask = TerminalStartAsk {
            name: "build".to_owned(),
            folder: lane.to_str().expect("utf-8").to_owned(),
            command: hylla_sessions::proto::TerminalStartCommand::Shell(format!(
                "/usr/bin/tty >> \"${{HYLLA_DATA_DIR:?}}/{mark}-commands\""
            )),
            space: None,
            asker: None,
        };
        let answer = terminal_start(&rig.socket, &ask, CONNECT).expect("a terminal start answer");
        let TerminalStartAnswer::Opened {
            terminal,
            other_same_name,
        } = answer
        else {
            panic!("{mark} terminal did not open: {answer:?}");
        };
        assert_eq!(other_same_name, numbers, "{mark} same-name terminals");
        assert!(!numbers.contains(&terminal), "reused terminal {terminal}");
        numbers.push(terminal);
    }

    let listed = list(&rig.socket, CALL).expect("list the fixture's terminals");
    assert_eq!(listed.len(), numbers.len());
    let mut terminals = Vec::new();
    for (number, mark) in numbers.into_iter().zip(["first", "second"]) {
        let session = format!("desktop-{number}");
        let tab = listed
            .iter()
            .find(|tab| tab.session == session)
            .expect("listed terminal number");
        assert_eq!(tab.name.as_deref(), Some("build"));
        // A later line on the same shell is a barrier, not a timed guess that input has drained.
        let mut client =
            Client::attach(&rig.socket, &session, CALL).expect("attach to fixture tab");
        let barrier = format!(
            "{{ pwd -P && /usr/bin/tty; }} > \"${{HYLLA_DATA_DIR:?}}/{mark}.tmp\" && \
             /bin/mv \"$HYLLA_DATA_DIR/{mark}.tmp\" \"$HYLLA_DATA_DIR/{mark}-done\"\n"
        );
        client.send(barrier.as_bytes()).expect("send the barrier");
        let observed = rig.wait_for(&format!("{mark}-done"));
        let (pwd, tty) = observed.split_once('\n').expect("folder and terminal");
        assert_eq!(
            Path::new(pwd),
            lane.canonicalize().expect("the start folder")
        );
        terminals.push((mark, tty.to_owned()));
    }
    for (mark, tty) in terminals {
        assert_eq!(rig.wait_for(&format!("{mark}-commands")), tty);
    }
    let settings = rig.settings.clone().expect("a seeded database");
    let records = rig
        .block(async move { settings.agent_record_list(None).await })
        .expect("list agent records");
    assert!(records.items.is_empty());
    assert!(rig.prompt_files().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn named_terminal_words_reach_the_accounts_login_shell() {
    use hylla_sessions::proto::TerminalStartCommand;
    use hylla_sessions::{TerminalStartAnswer, TerminalStartAsk, terminal_start};

    let rig = Rig::with_shell(true, Shell::Zsh);
    let recorder = rig.root().join("record words");
    program(
        &recorder,
        "#!/bin/sh\nprintf '<%s>' \"$@\" > words.tmp && /bin/mv words.tmp words\n",
    );
    let mut words = vec![recorder.to_str().unwrap().to_owned()];
    words.extend(["two words", "", "$HOME", "it's", "end\\", "next", ""].map(str::to_owned));
    let ask = TerminalStartAsk {
        name: "words".into(),
        folder: rig.root().to_str().unwrap().into(),
        command: TerminalStartCommand::Words(words),
        space: None,
        asker: None,
    };
    let answer = terminal_start(&rig.socket, &ask, CONNECT).expect("terminal start answer");
    assert!(
        matches!(answer, TerminalStartAnswer::Opened { .. }),
        "{answer:?}"
    );
    assert_eq!(
        rig.wait_for("words"),
        "<two words><><$HOME><it's><end\\><next><>"
    );
}

fn code_of(answer: &AgentLaunchAnswer) -> Option<&str> {
    match answer {
        AgentLaunchAnswer::Refused { code, .. } | AgentLaunchAnswer::Undone { code, .. } => {
            Some(code)
        }
        AgentLaunchAnswer::Typed { .. } | AgentLaunchAnswer::Unknown { .. } => None,
    }
}

// The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
/// It fails when the type's shown name is saved where its id belongs, when the prompt is typed
/// into the tab's line, or when the prompt file can be read by others. The ask comes from a plain
/// client of the socket with no board server in between, and is served: the daemon trusts its
/// own user. A later check by name on the daemon's side must change this test.
#[cfg(target_os = "macos")]
#[test]
fn a_plain_client_launches_by_the_type_name_and_no_prompt_reaches_the_line() {
    let rig = Rig::new(true);
    let answer = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    let AgentLaunchAnswer::Typed {
        short_id,
        name,
        session,
        terminal,
        ..
    } = answer
    else {
        panic!("the launch was not typed: {answer:?}");
    };
    assert_eq!(name, NAME);
    let id = terminal.expect("a desktop terminal's id");
    assert_eq!(session, format!("desktop-{id}"));

    let record = rig.record(&short_id).expect("the saved record");
    assert_eq!(record.agent.type_id, rig.type_id(TYPE_NAME));
    assert_ne!(record.agent.type_id, TYPE_NAME);
    assert_eq!(record.agent.terminal.as_deref(), Some(session.as_str()));

    let words = rig.wait_for(ARGS_FILE);
    assert!(
        !words.contains(SECRET),
        "the prompt reached the line: {words}"
    );
    let saved = format!("--saved={NAME}");
    assert!(words.lines().any(|word| word == saved), "{words}");
    let prompt_file = words
        .lines()
        .find_map(|word| word.strip_prefix("--prompt-file="))
        .unwrap_or_else(|| panic!("no prompt file on the line: {words}"));
    let mode = fs::metadata(prompt_file)
        .expect("the prompt file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "{prompt_file}");
    let held = fs::read_to_string(prompt_file).expect("read the prompt file");
    assert!(held.starts_with(SECRET), "the file holds another prompt");
}

/// It fails when the tab gets a variable the launch did not name, such as one of this process's
/// own, or misses one it did, or when its data root is not the socket's folder.
#[cfg(target_os = "macos")]
#[test]
fn the_tab_holds_only_the_launch_environment() {
    let rig = Rig::new(true);
    let answer = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    assert!(
        matches!(answer, AgentLaunchAnswer::Typed { .. }),
        "{answer:?}"
    );
    let env = rig.wait_for(ENV_FILE);
    let pairs: BTreeMap<&str, &str> = env
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let keys: BTreeSet<&str> = pairs
        .keys()
        .copied()
        .filter(|key| !SHELLS_OWN.contains(key))
        .collect();
    assert_eq!(keys, LAUNCH_KEYS.into_iter().collect::<BTreeSet<_>>());
    let root = rig.root().to_str().expect("utf-8");
    assert_eq!(pairs.get("HYLLA_DATA_DIR").copied(), Some(root));
    assert_eq!(pairs.get("TERM").copied(), Some("xterm-256color"));
    assert_eq!(pairs.get("USER").copied(), Some("tester"));
}

/// It fails when a launch makes a settings database that is not there, or answers anything but
/// `settings-missing`.
#[test]
fn a_missing_settings_database_is_refused_and_not_made() {
    let rig = Rig::new(false);
    let answer = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    assert_eq!(code_of(&answer), Some("settings-missing"), "{answer:?}");
    assert!(
        !rig.root().join("settings.db").exists(),
        "the refusal made settings.db"
    );
}

/// It fails when a name another agent holds opens a tab or leaves a prompt file before the save
/// refuses it, or when the refusal is not `name-taken`.
#[cfg(target_os = "macos")]
#[test]
fn a_taken_name_opens_no_tab_and_leaves_no_prompt_file() {
    let rig = Rig::new(true);
    let first = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    let AgentLaunchAnswer::Typed { session, .. } = first else {
        panic!("the first launch was not typed: {first:?}");
    };
    let files = rig.prompt_files();

    let second = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    assert_eq!(code_of(&second), Some("name-taken"), "{second:?}");

    let listed = list(&rig.socket, CALL).expect("a listing");
    assert!(
        listed.iter().all(|tab| tab.session == session),
        "the refused launch opened a tab: {listed:?}"
    );
    assert_eq!(
        rig.prompt_files(),
        files,
        "the refused launch left a prompt file"
    );
}

/// It fails when the start profile a board ask names does not reach the launched line, or when
/// a profile no row has opens a tab, saves a record, uses a terminal id, or is refused with
/// words that do not name it. The type's own profile asked for by name is the control: its program is the stand-in's.
#[cfg(target_os = "macos")]
#[test]
fn a_board_ask_carries_its_start_profile_and_an_unknown_one_saves_nothing() {
    let rig = Rig::new(true);
    let asked = AgentLaunchAsk {
        profile: Some("claude-code".to_owned()),
        ..rig.ask(TYPE_NAME, NAME)
    };
    let answer = rig.ask_hosted(&asked);
    assert!(
        matches!(answer, AgentLaunchAnswer::Typed { .. }),
        "{answer:?}"
    );
    let words = rig.wait_for(ARGS_FILE);
    assert!(
        words.lines().any(|word| word == "--profile=claude-code"),
        "{words}"
    );
    let tabs = list(&rig.socket, CALL).expect("a listing").len();
    let ids = fs::read_to_string(rig.root().join("terminal-ids")).expect("the first launch's id");

    let unknown = AgentLaunchAsk {
        profile: Some("no-such-profile".to_owned()),
        ..rig.ask(TYPE_NAME, "other-name")
    };
    let answer = rig.ask_hosted(&unknown);
    assert_eq!(code_of(&answer), Some("no-such-profile"), "{answer:?}");
    let AgentLaunchAnswer::Refused { words, .. } = &answer else {
        panic!("not a refusal: {answer:?}");
    };
    assert!(words.contains("\"no-such-profile\""), "{words}");
    assert_eq!(list(&rig.socket, CALL).expect("a listing").len(), tabs);
    assert_eq!(
        fs::read_to_string(rig.root().join("terminal-ids")).expect("the id file"),
        ids,
        "the refused launch used a terminal id"
    );
    let settings = rig.settings.clone().expect("a seeded database");
    let given = rig
        .block(async move { settings.agent_short_ids_given().await })
        .expect("read the given short ids");
    assert_eq!(given.len(), 1, "only the first launch saved a record");
}

/// It fails when the start profile and the model a board ask picks do not both reach the
/// launched line, each in its option's word; when a model not in its form opens a tab, saves a
/// record or uses a terminal id; or when a board ask that changes a word, a component or a
/// variable of the start line (a set, an unset, a use, a word, an add or a drop) starts
/// anything, uses a terminal id, saves a record, or is refused without the words of the rule.
/// A board launch may pick a start profile and a model only.
#[cfg(target_os = "macos")]
#[test]
fn a_board_ask_picks_a_profile_and_a_model_and_a_start_line_edit_starts_nothing() {
    let rig = Rig::new(true);
    let asked = AgentLaunchAsk {
        profile: Some("claude-code".to_owned()),
        model: Some("claude-made-up-1".to_owned()),
        ..rig.ask(TYPE_NAME, NAME)
    };
    let answer = rig.ask_hosted(&asked);
    assert!(
        matches!(answer, AgentLaunchAnswer::Typed { .. }),
        "{answer:?}"
    );
    let words = rig.wait_for(ARGS_FILE);
    assert!(
        words.lines().any(|word| word == "--profile=claude-code"),
        "{words}"
    );
    assert!(
        words.lines().any(|word| word == "--model=claude-made-up-1"),
        "{words}"
    );
    let tabs = list(&rig.socket, CALL).expect("a listing").len();
    let ids = fs::read_to_string(rig.root().join("terminal-ids")).expect("the first launch's id");
    let unchanged = |what: &str| {
        assert_eq!(
            list(&rig.socket, CALL).expect("a listing").len(),
            tabs,
            "{what} opened a tab"
        );
        assert_eq!(
            fs::read_to_string(rig.root().join("terminal-ids")).expect("the id file"),
            ids,
            "{what} used a terminal id"
        );
    };

    let empty_model = AgentLaunchAsk {
        model: Some(String::new()),
        ..rig.ask(TYPE_NAME, "other-name")
    };
    let answer = rig.ask_hosted(&empty_model);
    assert_eq!(code_of(&answer), Some("call-refused"), "{answer:?}");
    unchanged("an empty model");

    // A temporary folder's path holds no sign JSON must escape.
    let folder = rig.root().join("lane").to_str().expect("utf-8").to_owned();
    assert!(
        !folder.contains(['"', '\\']) && !folder.chars().any(char::is_control),
        "{folder}"
    );
    for (key, value) in [
        ("set", "A=1"),
        ("unset", "B"),
        ("use", "2=claude-code"),
        ("word", "6.2=plan"),
        ("add", "3=claude-code"),
        ("drop", "4"),
    ] {
        let body = format!(
            r#"{{"agent_type":"{TYPE_NAME}","name":"other-name","prompt":"{SECRET}","folder":"{folder}","profile":"claude-code","model":"claude-made-up-1","{key}":["{value}"]}}"#
        );
        let answer = raw_ask(&rig.socket, body.as_bytes());
        assert_eq!(
            answer,
            AgentLaunchAnswer::Refused {
                code: LAUNCH_EDIT_REFUSED_CODE.to_owned(),
                words: LAUNCH_EDIT_REFUSED_WORDS.to_owned(),
            },
            "{key}"
        );
        unchanged(key);
    }
    let rule = "a board launch may pick a start profile and a model only";
    assert!(
        LAUNCH_EDIT_REFUSED_WORDS.contains(rule),
        "{LAUNCH_EDIT_REFUSED_WORDS}"
    );
    let settings = rig.settings.clone().expect("a seeded database");
    let given = rig
        .block(async move { settings.agent_short_ids_given().await })
        .expect("read the given short ids");
    assert_eq!(given.len(), 1, "only the first launch saved a record");
}

/// Sends `body` as a launch ask on a connection of its own, as no client of this workspace
/// sends it, and reads the one answer frame.
#[cfg(target_os = "macos")]
fn raw_ask(socket: &Path, body: &[u8]) -> AgentLaunchAnswer {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream.set_read_timeout(Some(CALL)).expect("a read timeout");
    proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_frame(&mut stream, Tag::AgentLaunch, body).expect("the ask");
    match proto::read_frame(&mut stream).expect("an answer frame") {
        Some((Tag::AgentLaunched, answer)) => {
            proto::parse(Tag::AgentLaunched, &answer).expect("an answer that reads")
        }
        other => panic!("not a launch answer: {other:?}"),
    }
}

/// It fails when a type name no stored type has is looked up after a terminal id is handed out,
/// or when the refusal repeats the asked name.
#[test]
fn an_unknown_type_is_refused_before_a_terminal_id_is_used() {
    let rig = Rig::new(true);
    let answer = rig.ask_hosted(&rig.ask("nope", NAME));
    assert_eq!(code_of(&answer), Some("no-such-type"), "{answer:?}");
    let AgentLaunchAnswer::Refused { words, .. } = &answer else {
        panic!("not a refusal: {answer:?}");
    };
    assert!(!words.contains("nope"), "{words}");
    assert!(
        !rig.root().join("terminal-ids").exists(),
        "a terminal id was handed out"
    );
}

/// It fails when the tab opens in another space than the one the ask names, or in no space when
/// the ask names none: a session with no space is attachable at once, so a client could take
/// the tab over before the line is typed.
#[cfg(target_os = "macos")]
#[test]
fn the_tab_opens_in_the_asked_space_or_in_the_holding_space() {
    let rig = Rig::new(true);
    for (name, target) in [
        (NAME, None),
        ("b-bea", Some("default")),
        ("b-cal", Some("work")),
    ] {
        let mut ask = rig.ask(TYPE_NAME, name);
        ask.space = target.map(str::to_owned);
        let answer = rig.ask_hosted(&ask);
        let AgentLaunchAnswer::Typed { session, .. } = answer else {
            panic!("{name} was not typed: {answer:?}");
        };
        assert_eq!(
            rig.space_of(&session).as_deref(),
            Some(target.unwrap_or("default"))
        );
        let tab = list(&rig.socket, CALL)
            .unwrap()
            .into_iter()
            .find(|tab| tab.session == session)
            .unwrap();
        let row = serde_json::to_value(tab).unwrap();
        assert_eq!(
            row.get("requested_space").and_then(|v| v.as_str()),
            target,
            "{name}"
        );
    }
}

/// It fails when a launch from the board does not get what the user's `.zprofile` and `.zshrc`
/// export, as a launch typed into a zsh tab does: when the tab's shell is not a login shell,
/// when it loses its terminal, or when a variable the startup files set but do not export gets
/// through. Its control shows that a zsh with no terminal does not read `.zshrc`, so the check
/// tells the two apart. It reads the environment of the `hylla` the typed line starts; that
/// the agent's program inherits it is checked in `hylla-runtime`'s launch tests.
///
/// Red: drop `"-l"` from the tab's argv in `Asks`, and the `.zprofile` mark is missing.
#[cfg(target_os = "macos")]
#[test]
fn a_board_launch_gets_what_the_users_zshrc_exports_as_a_zsh_tab_does() {
    if !Path::new(ZSH).is_file() {
        println!("SKIP: {ZSH} is not on this machine");
        return;
    }
    let rig = Rig::with_shell(true, Shell::Zsh);
    let root = rig.root().to_str().expect("utf-8").to_owned();
    let home = format!("{root}/home");

    let control = std::process::Command::new(ZSH)
        .args(["-l", "-c", "/usr/bin/env"])
        .env_clear()
        .env("HOME", &home)
        .env("USER", "tester")
        .env("SHELL", ZSH)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run zsh with no terminal");
    let control = String::from_utf8_lossy(&control.stdout);
    assert!(
        !control.lines().any(|line| line == ZSHRC_MARK),
        "a zsh with no terminal read .zshrc, so this check proves nothing: {control}"
    );

    let answer = rig.ask_hosted(&rig.ask(TYPE_NAME, NAME));
    assert!(
        matches!(answer, AgentLaunchAnswer::Typed { .. }),
        "{answer:?}"
    );
    let env = rig.wait_for(HYLLA_ENV_FILE);
    let pairs: BTreeMap<&str, &str> = env
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    assert!(env.lines().any(|line| line == ZSHRC_MARK), "{env}");
    assert!(env.lines().any(|line| line == ZPROFILE_MARK), "{env}");
    assert!(!pairs.contains_key(UNEXPORTED), "{env}");
    let zdotdir = format!("{home}/zdot");
    assert_eq!(pairs.get("ZDOTDIR").copied(), Some(zdotdir.as_str()));
    let path = pairs.get("PATH").copied().unwrap_or_default();
    assert!(path.starts_with(&format!("{root}/bin:")), "PATH={path}");
}
