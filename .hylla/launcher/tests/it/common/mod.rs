//! A real constitution document, real folders and real git for the launcher's tests.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hylla_agent_launch::constitution::{
    Budget, Constitution, DOCUMENT, Document, Rule, Skill, content_digest,
};
use hylla_agent_launch::{Environment, NewAgent, Place};

pub fn rule(id: &str) -> Rule {
    Rule {
        id: id.into(),
        title: format!("Title {id}"),
        body: format!("Body {id}"),
        source: "DL-1".into(),
    }
}

fn skill(name: &str, requires: &[&str]) -> Skill {
    Skill {
        name: name.into(),
        title: format!("Skill {name}"),
        trigger: format!("Use {name}."),
        disable_model_invocation: false,
        index: format!("Index {name}"),
        requires: requires.iter().map(|r| (*r).to_owned()).collect(),
        roles: vec![],
        rules: vec![rule(&format!("{name}-a"))],
    }
}

/// Three roles, one role constitution for `orch` and `planner`, and three skills where `build` requires
/// `test`, which requires `plan`; each also requires the shared constitution.
pub fn document() -> Document {
    let mut doc = Document {
        format: hylla_agent_launch::constitution::FORMAT,
        digest: String::new(),
        budget: Budget {
            max_tokens: 70_000,
            max_window_share: 0.15,
            compact_window: 200_000,
            hook_char_cap: 10_000,
            skill_description_cap: 1_536,
        },
        roles: vec!["orch".into(), "builder".into(), "planner".into()],
        constitutions: vec![
            Constitution {
                id: "shared".into(),
                title: "Shared".into(),
                shared: true,
                roles: vec![],
                index: "Shared index.".into(),
                rules: vec![rule("shared-a")],
            },
            Constitution {
                id: "orch-rules".into(),
                title: "Orch".into(),
                shared: false,
                roles: vec!["orch".into(), "planner".into()],
                index: "Orch index.".into(),
                rules: vec![rule("orch-a")],
            },
        ],
        skills: vec![
            skill("build", &["test", "shared"]),
            skill("test", &["plan", "shared"]),
            skill("plan", &["shared"]),
        ],
    };
    doc.digest = content_digest(&doc).unwrap();
    doc
}

pub fn write_document(checkout: &Path, doc: &Document) {
    let path = checkout.join(DOCUMENT);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(doc).unwrap()).unwrap();
}

pub fn git_init(dir: &Path, bare: bool) {
    std::fs::create_dir_all(dir).unwrap();
    let mut cmd = Command::new("git");
    cmd.arg("init").arg("-q");
    if bare {
        cmd.arg("--bare");
    }
    let status = cmd.arg(dir).status().unwrap();
    assert!(status.success(), "git init {}", dir.display());
}

pub fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x\n").unwrap();
}

/// How long macOS may take to start a program file it has never started. This bounds the OS's
/// check of a new file, never the launcher: no wait on the code under test may lean on it.
const ADMISSION_BOUND: Duration = Duration::from_secs(120);

/// The argument [`admit`] passes to a stand-in; no caller under test passes it.
const ADMIT_ARG: &str = "--hylla-test-admit";

/// The first line after a stand-in's shebang: it ends the script at once on [`ADMIT_ARG`], before
/// the body writes anything a test reads.
const ADMIT_LINE: &str = "[ \"$1\" = --hylla-test-admit ] && exit 0\n";

/// An executable shell script at `path` with `body`; stands in for programs outside this crate.
///
/// macOS checks a new program file on its first start, which can take many seconds beside a
/// build. The file is started once here, so a test's own timed start of it does not pay that
/// check. A script written again at the same path is a new file and is started again.
///
/// This is the launcher's own copy of `hylla_test_support::warm_up::write_admitted_script`: that
/// crate would bring the storage and SQLite crates into this tool's tests.
pub fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // `fs::write` has closed the file by the time it returns: a file still open for writing
    // cannot be started.
    std::fs::write(path, format!("#!/bin/sh\n{ADMIT_LINE}{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    admit(path);
}

/// Starts the stand-in at `program` with [`ADMIT_ARG`] and waits for it to exit 0, all within
/// [`ADMISSION_BOUND`]. The start runs on a thread of its own, since the OS may hold the start
/// itself.
fn admit(program: &Path) {
    let shown = format!("{} {ADMIT_ARG}", program.display());
    let late = || {
        format!(
            "macOS did not start a new program file within {}s: `{shown}`. This bounds the OS's \
             check of a new file, not the code under test",
            ADMISSION_BOUND.as_secs()
        )
    };
    let deadline = Instant::now() + ADMISSION_BOUND;
    let mut command = Command::new(program);
    command
        .arg(ADMIT_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (started, spawned) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // WHY: the receiver is gone only once the test has already failed on the bound.
        let _ = started.send(command.spawn());
    });
    let mut child = spawned
        .recv_timeout(ADMISSION_BOUND)
        .unwrap_or_else(|_| panic!("{}", late()))
        .unwrap_or_else(|e| panic!("admit: cannot start `{shown}`: {e}"));
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill(); // WHY: the panic below is the verdict; a kill error adds nothing.
            let _ = child.wait();
            panic!("{}", late());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "`{shown}` exited {status}");
}

/// A stand-in for the `hylla` binary, which is outside this crate; `tests/it/gate_live.rs` runs the
/// real one. `policy mint` makes a run dir under `$HYLLA_DATA_DIR` the way the real mint lays it
/// out, appends its argv to `$HYLLA_DATA_DIR/mint.log`, and prints an entry whose upstream is
/// this script again. `lagom-gate` serves as the board: it records its argv and every request
/// line in `$BOARD_LOG`, and answers `initialize` and `tools/call` by the request's id.
///
/// `FAKE_MINT=fail` refuses the mint and `FAKE_MINT=hang` hangs it. `BOARD_MODE=exit` closes at
/// once, `hang` hangs, `wrapper` hangs in a child of its own (its pid in `$PIDFILE`), and
/// `tool-error` makes the tool result an error. With `$BOARD_REPLIES` set, a call of a tool with a
/// file `$BOARD_REPLIES/<tool>.json` gets that file, one line of JSON, as its structured result.
pub const FAKE_HYLLA: &str = r#"case "$1" in
policy)
  printf '%s\n' "$*" >> "$HYLLA_DATA_DIR/mint.log"
  case "$FAKE_MINT" in
    fail) echo "no lagom ceiling named \`ghost\`; nothing was minted" >&2; exit 1 ;;
    hang) exec sleep 30 ;;
  esac
  server=hylla; channel=
  while [ $# -gt 0 ]; do
    case "$1" in
      --server-name) server=$2; shift ;;
      --board-channel) channel=$2; shift ;;
    esac
    shift
  done
  mkdir -p "$HYLLA_DATA_DIR/agent-runs/runs"
  run=$(mktemp -d "$HYLLA_DATA_DIR/agent-runs/runs/session-XXXXXX")
  mkdir "$run/lagom"
  printf '{"resolved":{"upstream":{"command":"%s","args":["serve","--board-channel","%s"],"env":[]}}}\n' \
    "$0" "$channel" > "$run/lagom/mint.json"
  printf '{"mcpServers":{"%s":{"command":"%s","args":["lagom-gate","refire","--record","%s/lagom/mint.json","--sha256","0000000000000000000000000000000000000000000000000000000000000000","--","%s","serve","--board-channel","%s"],"env":{"HYLLA_DATA_DIR":"%s"}}}}\n' \
    "$server" "$0" "$run" "$0" "$channel" "$HYLLA_DATA_DIR"
  ;;
lagom-gate)
  [ -n "$BOARD_LOG" ] && printf '%s\n' "$@" > "$BOARD_LOG.args"
  case "$BOARD_MODE" in
    exit) exit 0 ;;
    hang) exec sleep 30 ;;
    wrapper) sleep 30 & echo $! > "$PIDFILE"; wait; exit 0 ;;
  esac
  while IFS= read -r line; do
    [ -n "$BOARD_LOG" ] && printf '%s\n' "$line" >> "$BOARD_LOG"
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"stand-in","version":"0"}}}\n' "$id" ;;
      *'"method":"tools/call"'*)
        if [ "$BOARD_MODE" = tool-error ]; then err=true; else err=false; fi
        tool=$(printf '%s' "$line" | sed -n 's/.*"name":"\([a-z_]*\)".*/\1/p')
        if [ -n "$BOARD_REPLIES" ] && [ -f "$BOARD_REPLIES/$tool.json" ]; then
          printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"ok"}],"structuredContent":%s,"isError":%s}}\n' "$id" "$(cat "$BOARD_REPLIES/$tool.json")" "$err"
        else
          printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"done"}],"isError":%s}}\n' "$id" "$err"
        fi ;;
    esac
  done
  ;;
*) echo "stand-in hylla: unexpected $*" >&2; exit 2 ;;
esac"#;

/// One test's world: a source checkout, settings and MCP files, an agents root, a stand-in
/// `hylla` and its data dir, all in a fresh temporary folder outside any repo.
pub struct World {
    pub dir: tempfile::TempDir,
    pub source: PathBuf,
    pub settings: PathBuf,
    pub mcp: PathBuf,
    pub root: PathBuf,
    pub exe: PathBuf,
    pub hylla: PathBuf,
    pub data_dir: PathBuf,
}

/// The owner's declared settings: one permission of their own, and the sandbox the launcher
/// requires before it starts an agent.
pub const SETTINGS: &str = "{\"permissions\": {\"allow\": [\"Read\"]}, \"sandbox\": {\"enabled\": \
                            true, \"failIfUnavailable\": true, \"allowUnsandboxedCommands\": \
                            false}}\n";

/// The sandbox block the launcher requires, for tests that write settings of their own.
pub fn sandbox_on() -> serde_json::Value {
    serde_json::json!({"enabled": true, "failIfUnavailable": true, "allowUnsandboxedCommands": false})
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let source = base.join("checkout");
        write_document(&source, &document());
        let settings = base.join("settings.json");
        std::fs::write(&settings, SETTINGS).unwrap();
        let data_dir = base.join("hylla-data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let mcp = base.join("mcp.json");
        std::fs::write(
            &mcp,
            serde_json::to_vec_pretty(&serde_json::json!({"mcpServers": {"hylla_board": {
                "command": "/usr/bin/true",
                "env": {"HYLLA_DATA_DIR": data_dir},
            }}}))
            .unwrap(),
        )
        .unwrap();
        let root = base.join("agents");
        let exe = base.join("bin").join("hylla-agent");
        let hylla = base.join("fake-bin").join("hylla");
        script(&hylla, FAKE_HYLLA);
        World {
            dir,
            source,
            settings,
            mcp,
            root,
            exe,
            hylla,
            data_dir,
        }
    }

    /// Every run dir the stand-in mint has made and the launcher has not removed.
    pub fn run_dirs(&self) -> Vec<PathBuf> {
        let runs = self.data_dir.join("agent-runs/runs");
        let mut dirs: Vec<PathBuf> = match std::fs::read_dir(&runs) {
            Ok(entries) => entries.map(|e| e.unwrap().path()).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("{e}"),
        };
        dirs.sort();
        dirs
    }

    pub fn base(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap()
    }

    pub fn place(&self) -> Place {
        Place {
            root: self.root.clone(),
            project: "hylla".into(),
        }
    }

    pub fn place_at(&self, root: &Path) -> Place {
        Place {
            root: root.to_owned(),
            project: "hylla".into(),
        }
    }

    pub fn home(&self, name: &str) -> PathBuf {
        self.root.join("hylla").join(name)
    }

    /// The folder holding an agent's launcher files, beside the homes and outside every one.
    pub fn records(&self, name: &str) -> PathBuf {
        self.root.join("hylla").join(".records").join(name)
    }

    pub fn spec(&self, name: &str, role: &str, skills: &[&str]) -> NewAgent {
        NewAgent {
            name: name.into(),
            role: role.into(),
            source: self.source.clone(),
            settings: self.settings.clone(),
            mcp_config: self.mcp.clone(),
            hylla_program: self.hylla.clone(),
            skills: skills.iter().map(|s| (*s).to_owned()).collect(),
            skill_dirs: vec![],
            plugin_dirs: vec![],
            profile: None,
            model: None,
            permission_mode: None,
            args: vec![],
            compaction_warn: hylla_agent_launch::DEFAULT_COMPACTION_WARN,
            compaction_alarm: hylla_agent_launch::DEFAULT_COMPACTION_ALARM,
            restart_prompt: None,
            board_server: hylla_agent_launch::DEFAULT_BOARD_SERVER.into(),
            board_timeout_secs: hylla_agent_launch::DEFAULT_BOARD_TIMEOUT_SECS,
        }
    }

    /// A worktree folder under the world, outside the agents root.
    pub fn worktree(&self, name: &str) -> PathBuf {
        let path = self.base().join("worktrees").join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

/// An environment that exempts nothing and loads no added-dir rules.
pub fn clean_env() -> Environment {
    Environment {
        user_home: None,
        added_dir_instructions: false,
        claude_tmp_root: None,
        claude_config_dir: None,
    }
}
