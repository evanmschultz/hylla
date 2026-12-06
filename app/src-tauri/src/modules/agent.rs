use serde_json::{json, Value};

// How a given agent's hook delivers our OSC 777 marker into the terminal.
#[derive(Clone, Copy)]
enum Delivery {
    // Claude returns the sequence via a `terminalSequence` JSON field (it lost
    // /dev/tty access in v2.1.139) and emits it in-band. Cross-platform.
    TerminalSequence,
    // Codex/Gemini hooks can't write to the terminal, so the hook command emits
    // the marker itself: to /dev/tty on Unix, via a CONOUT$ helper on Windows.
    Osc,
}

struct AgentSpec {
    agent: &'static str,
    dir: &'static str,
    file: &'static str,
    events: &'static [(&'static str, &'static str)],
    /// Events a later build added. An install that holds exactly the set an
    /// earlier build wrote gains them at one startup, so an update keeps it
    /// whole; a set the person changed keeps what he left.
    added: &'static [&'static str],
    matcher: bool,
    delivery: Delivery,
}

const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        agent: "claude",
        dir: ".claude",
        file: "settings.json",
        // A tool that ran ends a wait: a permission approved without typing
        // in the pane sends no prompt, and the turn may run long before Stop.
        events: &[
            ("UserPromptSubmit", "working"),
            ("PostToolUse", "working"),
            ("Notification", "attention"),
            ("Stop", "finished"),
        ],
        added: &["PostToolUse"],
        matcher: false,
        delivery: Delivery::TerminalSequence,
    },
    AgentSpec {
        agent: "codex",
        dir: ".codex",
        file: "hooks.json",
        events: &[
            ("UserPromptSubmit", "working"),
            ("PermissionRequest", "attention"),
            ("Stop", "finished"),
        ],
        added: &[],
        matcher: false,
        delivery: Delivery::Osc,
    },
    AgentSpec {
        agent: "gemini",
        dir: ".gemini",
        file: "settings.json",
        events: &[
            ("BeforeAgent", "working"),
            ("Notification", "attention"),
            ("AfterAgent", "finished"),
        ],
        added: &[],
        matcher: true,
        delivery: Delivery::Osc,
    },
];

/// The OSC 777 payload prefix the pty detector parses.
pub(crate) const MARKER: &str = "notify;Hylla;";
/// Set in every shell this app spawns; a hook outside one stays silent.
pub(crate) const TERMINAL_ENV: &str = "HYLLA_TERMINAL";
/// `argv[1]` of the Windows hook helper.
pub(crate) const NOTIFY_ARG: &str = "__hylla_notify";

/// Forms an older build installed under the forked name. Still recognised so
/// an existing install is rewritten under the current marker, never orphaned:
/// such a hook tests an env var no shell sets any more, so left alone it would
/// go silent.
pub(crate) const LEGACY_MARKERS: [&str; 3] = ["notify;Terax;", "terax;notify", "__terax_notify"];
#[cfg(windows)]
pub(crate) const LEGACY_NOTIFY_ARG: &str = "__terax_notify";
/// The env var those legacy hooks test; no shell this app spawns sets it.
#[cfg(test)]
pub(crate) const LEGACY_TERMINAL_ENV: &str = "TERAX_TERMINAL";

/// Commands an earlier build of this app wrote, exactly, by agent and event
/// marker. Carried forward to today's command at startup, so a hook the person
/// enabled keeps reading enabled after an update. Only an exact match is
/// rewritten: a copy anyone edited is theirs.
const PRIOR_COMMANDS: &[(&str, &str, &str)] = &[
    (
        "claude",
        "attention",
        r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;attention\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;attention\\u0007"}'; fi; fi; true"#,
    ),
    (
        "claude",
        "working",
        r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;working\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;working\\u0007"}'; fi; fi; true"#,
    ),
    (
        "claude",
        "working",
        r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ ! -t 0 ] && grep -Ec '"agent_id"[[:space:]]*:' > /dev/null; then :; else if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;working\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;working\\u0007"}'; fi; fi; fi; true"#,
    ),
    (
        "claude",
        "working",
        r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ ! -t 0 ] && awk '!cut { i = index($0, "\"tool_input\""); if (i) { $0 = substr($0, 1, i - 1); cut = 1 } if ($0 ~ /"agent_id"[[:space:]]*:/) found = 1 } END { exit !found }'; then :; else if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;working\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;working\\u0007"}'; fi; fi; fi; true"#,
    ),
];

fn is_prior(spec: &AgentSpec, marker: &str, command: &str) -> bool {
    PRIOR_COMMANDS
        .iter()
        .any(|(agent, m, prior)| *agent == spec.agent && *m == marker && *prior == command)
}

fn owns(command: &str) -> bool {
    [MARKER, NOTIFY_ARG]
        .iter()
        .chain(LEGACY_MARKERS.iter())
        .any(|m| command.contains(m))
}

fn find(agent: &str) -> Result<&'static AgentSpec, String> {
    AGENTS
        .iter()
        .find(|s| s.agent == agent)
        .ok_or_else(|| format!("unknown agent {agent}"))
}

// tmux drops a bare OSC 777; DCS passthrough (inner ESCs doubled) reaches the
// outer terminal under `allow-passthrough`. Claude's terminalSequence rejects
// any non-OSC payload, so the hook writes the wrapped marker onto the pane's
// tty itself, resolved by path because Claude hooks have no /dev/tty.
const TMUX_PANE_TTY: &str = r#""$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')""#;

fn tmux_branch(payload: &str) -> String {
    format!(
        r#"if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;{payload}\007\033\\' > {TMUX_PANE_TTY}; else"#
    )
}

/// The event a Claude wait marks when Claude Code says the wait is its idle
/// prompt: the turn ended and nothing was asked. The app tells it from every
/// other wait, because a board question from the same terminal may already
/// have reached the person about it.
pub(crate) const IDLE_EVENT: &str = "idle";

/// Matches the hook input's `notification_type` field set to `idle_prompt`,
/// as JSON writes it. A quote inside a string value is escaped, so message
/// text cannot match.
const IDLE_PROMPT_INPUT: &str = r#""notification_type"[[:space:]]*:[[:space:]]*"idle_prompt""#;

fn hook_command(spec: &AgentSpec, event: &str) -> Result<String, String> {
    match spec.delivery {
        // Claude's wait reads its input to say which wait it is. Input from a
        // terminal is a person, not the agent, and reading it would wait on them.
        Delivery::TerminalSequence if event == "attention" => {
            let idle = claude_marker(IDLE_EVENT);
            let other = claude_marker(event);
            Ok(format!(
                r#"if [ -n "${TERMINAL_ENV}" ]; then if [ ! -t 0 ] && grep -Eq '{IDLE_PROMPT_INPUT}'; then {idle}; else {other}; fi; fi; true"#
            ))
        }
        // Every tool that ran marks working, a subagent's too: one that ends
        // a wait of the main agent costs at most one more notice for the
        // agent's next ask, never a missed one. A parallel tool that ends
        // after Claude began to wait may show the pane working while Claude
        // still waits; the person was told of that wait once already. Rare
        // edge, card 6690bb3f-fb1b-47b4-b11d-d4c60296437d. The input, a
        // tool's whole result, is read to its end, so the agent's write of a
        // long one never meets a closed pipe.
        Delivery::TerminalSequence if event == "working" => {
            let marker = claude_marker(event);
            Ok(format!(
                r#"if [ -n "${TERMINAL_ENV}" ]; then if [ ! -t 0 ]; then cat > /dev/null; fi; {marker}; fi; true"#
            ))
        }
        Delivery::TerminalSequence => {
            let marker = claude_marker(event);
            Ok(format!(
                r#"if [ -n "${TERMINAL_ENV}" ]; then {marker}; fi; true"#
            ))
        }
        Delivery::Osc => osc_command(spec.agent, event),
    }
}

/// Hands Claude Code `event`'s marker, or writes it onto the tmux pane.
fn claude_marker(event: &str) -> String {
    let tmux = tmux_branch(&format!("{MARKER}{event}"));
    format!(r#"{tmux} printf '{{"terminalSequence":"\\u001b]777;{MARKER}{event}\\u0007"}}'; fi"#)
}

// Marker to the tty, then `{}` on stdout: Codex/Gemini require a JSON no-op.
#[cfg(unix)]
fn osc_command(agent: &str, event: &str) -> Result<String, String> {
    let tmux = tmux_branch(&format!("{MARKER}{agent};{event}"));
    Ok(format!(
        r#"if [ -n "${TERMINAL_ENV}" ]; then {tmux} printf '\033]777;{MARKER}{agent};{event}\007' > /dev/tty; fi; fi; printf '{{}}'"#
    ))
}

// A guessed executable name would install a hook that silently never fires.
#[cfg(windows)]
fn osc_command(agent: &str, event: &str) -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("cannot resolve this app's executable for the {agent} hook: {e}"))?;
    Ok(format!(
        r#""{}" {NOTIFY_ARG} {agent} {event}"#,
        exe.display()
    ))
}

fn group_has(group: &Value, pred: impl Fn(&str) -> bool) -> bool {
    group
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hs| {
            hs.iter()
                .any(|h| h.get("command").and_then(Value::as_str).is_some_and(&pred))
        })
}

fn is_legacy(group: &Value) -> bool {
    group_has(group, |c| LEGACY_MARKERS.iter().any(|m| c.contains(m)))
}

/// Some(rewritten) when the config still carries a hook an older build
/// installed; None when there is nothing of ours to carry forward. Only the
/// events that carried one are rewritten: an event the user removed stays off.
fn migrate_config(mut root: Value, spec: &AgentSpec) -> Result<Option<Value>, String> {
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(None);
    };
    // Read before any rewrite: the rewrite below makes an older build's set
    // look like this build's, so the added events go in on one startup only.
    let gains_added = older_builds_set(spec, hooks)?;
    let mut rewritten = false;
    for (event, marker) in spec.events {
        let Some(arr) = hooks.get_mut(*event).and_then(Value::as_array_mut) else {
            continue;
        };
        // An earlier form of today's command is replaced where it stands, so
        // the group and anything the person put beside it stay as they were.
        for hook in arr
            .iter_mut()
            .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
            .flatten()
        {
            if hook
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| is_prior(spec, marker, c))
            {
                hook["command"] = Value::String(hook_command(spec, marker)?);
                rewritten = true;
            }
        }
        if !arr.iter().any(is_legacy) {
            continue;
        }
        // This runs unasked at startup, so it removes only the commands it
        // installed: a user's command sharing a group with ours stays put.
        arr.retain_mut(|group| {
            let Some(hs) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = hs.len();
            hs.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(owns));
            before == hs.len() || !hs.is_empty()
        });
        arr.push(hook_group(spec, marker)?);
        rewritten = true;
    }
    let added = spec.events.iter().filter(|(e, _)| spec.added.contains(e));
    for (event, marker) in added.filter(|_| gains_added) {
        let group = hook_group(spec, marker)?;
        match hooks.get_mut(*event).and_then(Value::as_array_mut) {
            Some(arr) => arr.push(group),
            None => {
                hooks.insert((*event).to_owned(), json!([group]));
            }
        }
        rewritten = true;
    }
    Ok(rewritten.then_some(root))
}

/// True when `hooks` is exactly the set a build before `spec.added` wrote:
/// every other event holds our command in a form a build wrote, one at least
/// in a form only an older build wrote, and no added event holds ours. A set
/// the person changed since, or one this build wrote, is his as it stands.
fn older_builds_set(
    spec: &AgentSpec,
    hooks: &serde_json::Map<String, Value>,
) -> Result<bool, String> {
    if spec.added.is_empty() {
        return Ok(false);
    }
    let ours = |event: &str| -> Vec<&str> {
        hooks
            .get(event)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|g| g.get("hooks").and_then(Value::as_array))
            .flatten()
            .filter_map(|h| h.get("command").and_then(Value::as_str))
            .filter(|c| owns(c))
            .collect()
    };
    let mut older = false;
    for (event, marker) in spec.events {
        let commands = ours(event);
        if spec.added.contains(event) {
            if !commands.is_empty() {
                return Ok(false);
            }
            continue;
        }
        if commands.is_empty() {
            return Ok(false);
        }
        let today = hook_command(spec, marker)?;
        for command in commands {
            let before = is_prior(spec, marker, command)
                || LEGACY_MARKERS.iter().any(|m| command.contains(m));
            if !before && command != today {
                return Ok(false);
            }
            older |= before;
        }
    }
    Ok(older)
}

fn hook_group(spec: &AgentSpec, marker: &str) -> Result<Value, String> {
    let mut group = json!({
        "hooks": [ { "type": "command", "command": hook_command(spec, marker)? } ]
    });
    if spec.matcher {
        group["matcher"] = json!("*");
    }
    Ok(group)
}

/// The config is the person's: Enable touches only Hylla's own commands. The
/// first of ours under an event is updated where it stands, any other copy of
/// ours is removed, and a group is dropped only when that removal emptied it.
/// Every other command, group, matcher and key stays as it was.
fn merge_hooks(mut root: Value, spec: &AgentSpec) -> Result<Value, String> {
    if !root.is_object() {
        root = json!({});
    }
    let obj = root.as_object_mut().unwrap();
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut().unwrap();

    for (event, marker) in spec.events {
        let arr = hooks.entry(*event).or_insert_with(|| json!([]));
        if !arr.is_array() {
            *arr = json!([]);
        }
        let arr = arr.as_array_mut().unwrap();
        let want = hook_command(spec, marker)?;
        let mut placed = false;
        arr.retain_mut(|group| {
            let Some(hs) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = hs.len();
            hs.retain_mut(|h| {
                if !h.get("command").and_then(Value::as_str).is_some_and(owns) {
                    return true;
                }
                if placed {
                    return false;
                }
                placed = true;
                if h.get("command").and_then(Value::as_str) != Some(want.as_str()) {
                    h["command"] = Value::String(want.clone());
                }
                true
            });
            before == hs.len() || !hs.is_empty()
        });
        if !placed {
            arr.push(hook_group(spec, marker)?);
        }
    }
    Ok(root)
}

fn existing_config(contents: Option<&str>, path: &std::path::Path) -> Result<Value, String> {
    match contents {
        Some(s) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).map_err(|e| {
            format!(
                "{} is not valid JSON ({e}); refusing to overwrite",
                path.display()
            )
        }),
        _ => Ok(json!({})),
    }
}

fn settings_path(spec: &AgentSpec) -> Result<std::path::PathBuf, String> {
    settings_path_in(dirs::home_dir().as_deref(), spec)
}

fn settings_path_in(
    home: Option<&std::path::Path>,
    spec: &AgentSpec,
) -> Result<std::path::PathBuf, String> {
    Ok(home
        .ok_or_else(|| "could not resolve home dir".to_string())?
        .join(spec.dir)
        .join(spec.file))
}

fn read_config(path: &std::path::Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => existing_config(Some(&s), path).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

fn write_config(path: &std::path::Path, root: &Value) -> Result<(), String> {
    let out = serde_json::to_string_pretty(root).map_err(|e| e.to_string())?;
    // A dotfiles-managed config is a symlink: renaming onto the link would
    // replace it with a detached copy, so the write lands at its target. A
    // dangling link errors here rather than being overwritten.
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if is_link {
        std::fs::canonicalize(path).map_err(|e| format!("resolve {}: {e}", path.display()))?
    } else {
        path.to_path_buf()
    };
    let path = target.as_path();
    // Sibling temp file then rename: a crash mid-write cannot leave a
    // truncated config.
    let tmp = path.with_extension("hylla-tmp");
    std::fs::write(&tmp, out).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        // The rename error is the one reported; a leftover temp file is harmless.
        let _ = std::fs::remove_file(&tmp);
        format!("rename into {}: {e}", path.display())
    })
}

#[tauri::command]
pub fn agent_enable_hooks(agent: String) -> Result<(), String> {
    enable_hooks_in(dirs::home_dir().as_deref(), find(&agent)?)
}

fn enable_hooks_in(home: Option<&std::path::Path>, spec: &AgentSpec) -> Result<(), String> {
    let path = settings_path_in(home, spec)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let existing = read_config(&path)?.unwrap_or_else(|| json!({}));
    let merged = merge_hooks(existing.clone(), spec)?;
    // Already enabled: the person's file keeps its own bytes and formatting.
    if path.exists() && merged == existing {
        return Ok(());
    }
    write_config(&path, &merged)
}

/// Rewrites, in the file at `path`, any hook an older build installed. The
/// user enabled it once; the rename must not quietly switch it off.
fn migrate_hooks_at(path: &std::path::Path, spec: &AgentSpec) -> Result<bool, String> {
    let Some(existing) = read_config(path)? else {
        return Ok(false);
    };
    match migrate_config(existing, spec)? {
        Some(rewritten) => write_config(path, &rewritten).map(|()| true),
        None => Ok(false),
    }
}

/// Every agent config under `home` that still carries an older build's
/// hooks, rewritten. Returns one message per agent that could not be carried
/// forward.
///
/// A lane's test build (`identifier`) reads and writes none of them: it runs
/// on an agent's behalf, and the configs are the developer's own.
pub fn migrate_legacy_hooks(identifier: &str, home: Option<&std::path::Path>) -> Vec<String> {
    if crate::notices::is_test_build(identifier) {
        log::info!("agent notifications: a test build leaves the agents' configs as they are");
        return Vec::new();
    }
    AGENTS
        .iter()
        .filter_map(|spec| {
            settings_path_in(home, spec)
                .and_then(|p| migrate_hooks_at(&p, spec))
                .err()
                .map(|e| format!("{} hooks: {e}", spec.agent))
        })
        .collect()
}

// The raw OSC 777 bytes the detector parses. Kept in one place so the Windows
// CONOUT$ path can't drift from what the Unix /dev/tty hook emits.
#[cfg(any(windows, test))]
fn conout_marker(agent: &str, event: &str) -> String {
    format!("\x1b]777;{MARKER}{agent};{event}\x07")
}

// Windows has no /dev/tty: the hook runs this exe with NOTIFY_ARG and we
// write the marker into the ConPTY console. GUI-subsystem release inherits no
// console, so attach to the hook runner's first.
#[cfg(windows)]
pub fn emit_conout_marker(agent: &str, event: &str) {
    use std::io::Write;
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};

    if std::env::var_os(TERMINAL_ENV).is_none() {
        return;
    }
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")
    {
        let _ = f.write_all(conout_marker(agent, event).as_bytes());
    }
}

#[tauri::command]
pub fn agent_hooks_status(agent: String) -> bool {
    let Ok(spec) = find(&agent) else {
        return false;
    };
    let Some(content) = settings_path(spec)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
    else {
        return false;
    };
    hooks_current(spec, &content)
}

// Current = each event holds exactly the command enable writes today. Any older
// form of ours (e.g. pre-tmux) reads as stale so the bell offers re-enable, and
// another tool's hook can never vouch for ours.
fn hooks_current(spec: &AgentSpec, content: &str) -> bool {
    let Ok(root) = serde_json::from_str::<Value>(content) else {
        return false;
    };
    spec.events.iter().all(|(event, marker)| {
        let Ok(want) = hook_command(spec, marker) else {
            return false;
        };
        root.get("hooks")
            .and_then(|h| h.get(*event))
            .and_then(Value::as_array)
            .is_some_and(|groups| {
                groups
                    .iter()
                    .filter_map(|g| g.get("hooks").and_then(Value::as_array))
                    .flatten()
                    .any(|h| h.get("command").and_then(Value::as_str) == Some(want.as_str()))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(agent: &str) -> &'static AgentSpec {
        find(agent).unwrap()
    }

    fn hook_count(root: &Value, event: &str) -> usize {
        root["hooks"][event].as_array().map_or(0, Vec::len)
    }

    fn command(root: &Value, event: &str, idx: usize) -> String {
        root["hooks"][event][idx]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn claude_adds_all_event_hooks_to_empty_config() {
        let out = merge_hooks(json!({}), spec("claude")).unwrap();
        assert_eq!(hook_count(&out, "UserPromptSubmit"), 1);
        assert_eq!(hook_count(&out, "Notification"), 1);
        assert_eq!(hook_count(&out, "Stop"), 1);
        assert_eq!(hook_count(&out, "PostToolUse"), 1);
        assert!(command(&out, "Notification", 0).contains("notify;Hylla;attention"));
        assert!(command(&out, "Stop", 0).contains("notify;Hylla;finished"));
        assert!(command(&out, "UserPromptSubmit", 0).contains("notify;Hylla;working"));
        assert_eq!(
            command(&out, "PostToolUse", 0),
            command(&out, "UserPromptSubmit", 0)
        );
        assert_eq!(out["hooks"]["PostToolUse"][0].get("matcher"), None);
        assert!(command(&out, "Stop", 0).contains(r#"[ -n "$HYLLA_TERMINAL" ]"#));
        assert!(command(&out, "Stop", 0).contains("terminalSequence"));
        assert!(!command(&out, "Stop", 0).contains("/dev/tty"));
    }

    /// The sequence a Claude hook hands back, as Claude Code reads it.
    #[cfg(unix)]
    fn sequence(stdout: &str) -> String {
        let v: Value = serde_json::from_str(stdout).expect("the hook prints JSON");
        v["terminalSequence"]
            .as_str()
            .expect("a terminalSequence")
            .to_owned()
    }

    fn notification(kind: &str, message: &str) -> String {
        json!({
            "session_id": "s", "transcript_path": "/t.jsonl", "cwd": "/",
            "hook_event_name": "Notification", "message": message,
            "notification_type": kind,
        })
        .to_string()
    }

    /// Claude's wait hook says which wait it is: the idle prompt (Claude
    /// Code's `idle_prompt`, nothing asked) apart from every other, from the
    /// type in its input and never from the message text.
    #[cfg(unix)]
    #[test]
    fn claudes_wait_hook_tells_the_idle_prompt_from_every_other_wait() {
        let cmd = hook_command(spec("claude"), "attention").expect("command");
        let idle = notification("idle_prompt", "Claude is waiting for your input");
        let (out, tty) = run_hook_with(&cmd, true, &[], &idle);
        assert_eq!(sequence(&out), "\u{1b}]777;notify;Hylla;idle\u{7}");
        assert!(tty.is_empty());
        for (kind, message) in [
            (
                "permission_prompt",
                "Claude needs your permission to use Bash",
            ),
            ("elicitation_dialog", "Claude needs your input"),
            (
                "permission_prompt",
                r#"say "notification_type": "idle_prompt""#,
            ),
        ] {
            let (out, _) = run_hook_with(&cmd, true, &[], &notification(kind, message));
            assert_eq!(
                sequence(&out),
                "\u{1b}]777;notify;Hylla;attention\u{7}",
                "{kind}: {message}"
            );
        }
        let (out, tty) = run_hook_with(&cmd, true, IN_TMUX, &idle);
        assert_eq!(out, "");
        assert_eq!(tty, b"\x1bPtmux;\x1b\x1b]777;notify;Hylla;idle\x07\x1b\\");
        let (out, tty) = run_hook_with(&cmd, false, &[], &idle);
        assert_eq!(
            (out.as_str(), tty.is_empty()),
            ("", true),
            "a hook outside a Hylla terminal said something"
        );
    }

    #[cfg(unix)]
    fn hook_input(event: &str, extra: Value) -> String {
        let mut input = json!({
            "session_id": "s", "transcript_path": "/t.jsonl", "cwd": "/",
            "hook_event_name": event,
        });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        input.to_string()
    }

    /// A tool's hook input as Claude Code writes it: the common fields, a
    /// subagent's `agent_id` among them, before the tool's own.
    #[cfg(unix)]
    fn tool_run(subagent: bool, input: &str, response: &str) -> String {
        let agent = if subagent {
            r#""agent_id":"a1","agent_type":"Explore","#
        } else {
            ""
        };
        format!(
            r#"{{"session_id":"s","transcript_path":"/t.jsonl","cwd":"/","permission_mode":"default",{agent}"hook_event_name":"PostToolUse","tool_name":"mcp__hylla_board__hylla_card_get","tool_input":{input},"tool_response":{response},"tool_use_id":"t"}}"#
        )
    }

    /// A prompt sent, or any tool that ran, marks working: the main agent's
    /// or a subagent's, whatever `agent_id` its input or result holds.
    #[cfg(unix)]
    #[test]
    fn claudes_working_hook_marks_every_tool_that_ran() {
        let cmd = hook_command(spec("claude"), "working").expect("command");
        let plain = (r#"{"command":"ls"}"#, r#"{"stdout":"a"}"#);
        let nested = r#"{"card":{"agent_id":"orch","title":"x"}}"#;
        for (name, input) in [
            (
                "a prompt sent",
                hook_input("UserPromptSubmit", json!({"prompt": "go"})),
            ),
            (
                "a tool the main agent ran",
                tool_run(false, plain.0, plain.1),
            ),
            (
                "a main tool whose input holds the key",
                tool_run(false, nested, plain.1),
            ),
            (
                "a main tool whose result holds the key",
                tool_run(false, plain.0, nested),
            ),
            ("a subagent's tool", tool_run(true, plain.0, plain.1)),
        ] {
            let (out, tty) = run_hook_with(&cmd, true, &[], &input);
            assert!(tty.is_empty(), "{name}");
            assert_eq!(
                sequence(&out),
                "\u{1b}]777;notify;Hylla;working\u{7}",
                "{name}"
            );
        }
    }

    /// Each working hook an earlier build wrote, exactly, built as that
    /// build built it: an install that holds one is carried to today's.
    #[test]
    fn our_previous_claude_working_hooks_are_known_byte_for_byte() {
        let marker = claude_marker("working");
        let subagent = |check: &str| {
            format!(
                r#"if [ -n "${TERMINAL_ENV}" ]; then if [ ! -t 0 ] && {check}; then :; else {marker}; fi; fi; true"#
            )
        };
        let forms = [
            (
                "before tools",
                format!(r#"if [ -n "${TERMINAL_ENV}" ]; then {marker}; fi; true"#),
            ),
            (
                "the subagent grep",
                subagent(r#"grep -Ec '"agent_id"[[:space:]]*:' > /dev/null"#),
            ),
            (
                "the subagent awk",
                subagent(
                    r#"awk '!cut { i = index($0, "\"tool_input\""); if (i) { $0 = substr($0, 1, i - 1); cut = 1 } if ($0 ~ /"agent_id"[[:space:]]*:/) found = 1 } END { exit !found }'"#,
                ),
            ),
        ];
        assert_eq!(forms[0].1, CLAUDE_WORKING_BEFORE_TOOLS);
        let today = hook_command(spec("claude"), "working").unwrap();
        for (name, form) in &forms {
            assert!(is_prior(spec("claude"), "working", form), "{name}");
            assert_ne!(*form, today, "{name}");
        }
    }

    /// An install that holds this build's set with an earlier working hook
    /// under both events moves to today's command, and gains no second tool
    /// hook.
    #[test]
    fn an_earlier_tool_hook_install_moves_to_todays_command() {
        let s = spec("claude");
        let today = hook_command(s, "working").unwrap();
        let earlier: Vec<&str> = PRIOR_COMMANDS
            .iter()
            .filter(|(agent, m, prior)| {
                *agent == "claude" && *m == "working" && *prior != CLAUDE_WORKING_BEFORE_TOOLS
            })
            .map(|(_, _, prior)| *prior)
            .collect();
        assert_eq!(earlier.len(), 2);
        for prior in earlier {
            let mut config = merge_hooks(json!({}), s).unwrap();
            for event in ["UserPromptSubmit", "PostToolUse"] {
                config["hooks"][event][0]["hooks"][0]["command"] = json!(prior);
            }
            let out = migrate_config(config, s)
                .unwrap()
                .expect("the install is carried forward");
            assert!(hooks_current(s, &out.to_string()), "{prior}: {out}");
            for event in ["UserPromptSubmit", "PostToolUse"] {
                assert_eq!(commands(&out, event), vec![today.clone()], "{prior}");
            }
            assert_eq!(migrate_config(out, s).unwrap(), None, "{prior}: again");
        }
    }

    const CLAUDE_WORKING_BEFORE_TOOLS: &str = r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;working\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;working\\u0007"}'; fi; fi; true"#;

    /// A Claude config the build before tools ended a wait enabled, with a
    /// command of the person's own beside ours in the wait's group.
    fn enabled_before_tools() -> Value {
        let s = spec("claude");
        json!({ "hooks": {
            "UserPromptSubmit": [ { "hooks": [
                { "type": "command", "command": CLAUDE_WORKING_BEFORE_TOOLS }
            ] } ],
            "Notification": [ { "hooks": [
                { "type": "command", "command": "say mine" },
                { "type": "command", "command": hook_command(s, "attention").unwrap() }
            ] } ],
            "Stop": [ { "hooks": [
                { "type": "command", "command": hook_command(s, "finished").unwrap() }
            ] } ]
        } })
    }

    /// The tool hook is added once, to exactly the set a build before it
    /// installed. A set the person changed since, or one this build wrote
    /// and he took the tool hook out of, keeps what he left.
    #[test]
    fn only_the_set_of_a_build_before_the_tool_hook_gains_it() {
        let s = spec("claude");
        let mut cut = enabled_before_tools();
        cut["hooks"].as_object_mut().unwrap().remove("Notification");
        let mut edited = enabled_before_tools();
        edited["hooks"]["Stop"][0]["hooks"][0]["command"] = json!(hook_command(s, "finished")
            .unwrap()
            .replace("; true", "; say done; true"));
        let mut taken_out = merge_hooks(json!({}), s).unwrap();
        taken_out["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("PostToolUse");
        for (name, config, gains) in [
            ("the build before's set", enabled_before_tools(), true),
            ("that set with an event removed", cut, false),
            ("that set with our command edited", edited, false),
            ("this build's set less the tool hook", taken_out, false),
        ] {
            let out = migrate_config(config.clone(), s).unwrap().unwrap_or(config);
            assert_eq!(
                out["hooks"].get("PostToolUse").is_some(),
                gains,
                "{name}: {out}"
            );
            assert_eq!(migrate_config(out, s).unwrap(), None, "{name}: again");
        }

        let out = migrate_config(enabled_before_tools(), s)
            .unwrap()
            .expect("the install is carried forward");
        assert!(hooks_current(s, &out.to_string()), "{out}");
        assert_eq!(
            commands(&out, "PostToolUse"),
            vec![hook_command(s, "working").unwrap()]
        );
        assert_eq!(commands(&out, "Notification")[0], "say mine", "{out}");
    }

    #[test]
    fn is_idempotent_per_agent() {
        for agent in ["claude", "codex", "gemini"] {
            let s = spec(agent);
            let once = merge_hooks(json!({}), s).unwrap();
            let twice = merge_hooks(once.clone(), s).unwrap();
            assert_eq!(once, twice, "{agent} not idempotent");
        }
    }

    #[test]
    fn conout_marker_matches_detector_format() {
        // Exactly the bytes pty/agent_detect parses (ESC ] 777 ; ... BEL).
        assert_eq!(
            conout_marker("gemini", "attention"),
            "\u{1b}]777;notify;Hylla;gemini;attention\u{7}"
        );
    }

    #[test]
    fn no_installed_hook_names_the_fork() {
        for s in AGENTS {
            let out = merge_hooks(json!({}), s).unwrap();
            let text = out.to_string();
            assert!(!carries_legacy(&text), "{}: {text}", s.agent);
            assert!(hooks_current(s, &out.to_string()), "{}", s.agent);
        }
    }

    #[cfg(unix)]
    #[test]
    fn codex_emits_four_field_dev_tty_marker() {
        let out = merge_hooks(json!({}), spec("codex")).unwrap();
        assert_eq!(hook_count(&out, "UserPromptSubmit"), 1);
        assert_eq!(hook_count(&out, "PermissionRequest"), 1);
        assert_eq!(hook_count(&out, "Stop"), 1);
        let stop = command(&out, "Stop", 0);
        assert!(stop.contains("notify;Hylla;codex;finished"));
        assert!(stop.contains(r#"[ -n "$HYLLA_TERMINAL" ]"#));
        assert!(stop.contains("> /dev/tty"));
        // Codex Stop rejects empty/non-JSON stdout; the hook must emit a no-op.
        assert!(stop.contains("printf '{}'"));
        assert!(!stop.contains("terminalSequence"));
    }

    #[cfg(unix)]
    #[test]
    fn gemini_uses_matcher_and_named_marker() {
        let out = merge_hooks(json!({}), spec("gemini")).unwrap();
        assert_eq!(out["hooks"]["BeforeAgent"][0]["matcher"], "*");
        assert!(command(&out, "AfterAgent", 0).contains("notify;Hylla;gemini;finished"));
        assert!(command(&out, "Notification", 0).contains("notify;Hylla;gemini;attention"));
    }

    #[test]
    fn migrates_legacy_dev_tty_hook() {
        let legacy = json!({
            "hooks": {
                "Notification": [
                    { "hooks": [ {
                        "type": "command",
                        "command": format!(
                            "[ -n \"${LEGACY_TERMINAL_ENV}\" ] && printf '\\033]777;{}\\033\\\\' > /dev/tty || true",
                            LEGACY_MARKERS[1]
                        )
                    } ] }
                ]
            }
        });
        let out = merge_hooks(legacy, spec("claude")).unwrap();
        assert_eq!(hook_count(&out, "Notification"), 1);
        assert!(command(&out, "Notification", 0).contains("terminalSequence"));
        assert!(!command(&out, "Notification", 0).contains("/dev/tty"));
    }

    /// Whether `text` still holds any spelling an older build installed.
    fn carries_legacy(text: &str) -> bool {
        LEGACY_MARKERS.iter().any(|m| text.contains(m)) || text.contains(LEGACY_TERMINAL_ENV)
    }

    /// Exactly what an older build wrote for Claude and Codex.
    fn forked_install(agent: &str) -> Value {
        let (env, marker) = (LEGACY_TERMINAL_ENV, LEGACY_MARKERS[0]);
        let cmd = match agent {
            "claude" => format!(
                r#"[ -n "${env}" ] && printf '{{"terminalSequence":"\\u001b]777;{marker}finished\\u0007"}}' || true"#
            ),
            _ => format!(
                r#"[ -n "${env}" ] && printf '\033]777;{marker}codex;finished\007' > /dev/tty; printf '{{}}'"#
            ),
        };
        json!({
            "permissions": { "allow": ["Bash"] },
            "hooks": {
                "Stop": [
                    { "hooks": [ { "type": "command", "command": "say done" } ] },
                    { "hooks": [ { "type": "command", "command": cmd } ] }
                ]
            }
        })
    }

    #[test]
    fn a_forked_install_is_rewritten_not_dropped() {
        for agent in ["claude", "codex"] {
            let s = spec(agent);
            let out = migrate_config(forked_install(agent), s)
                .unwrap()
                .unwrap_or_else(|| panic!("{agent}: a forked install must be carried forward"));
            let text = out.to_string();
            assert!(!carries_legacy(&text), "{agent}: {text}");
            assert_eq!(
                command(&out, "Stop", 1),
                hook_command(s, "finished").unwrap(),
                "{agent}: {text}"
            );
            assert_eq!(out["permissions"]["allow"][0], "Bash");
            assert_eq!(command(&out, "Stop", 0), "say done");
            assert_eq!(hook_count(&out, "Stop"), 2);
        }
    }

    #[test]
    fn an_event_the_user_removed_stays_off() {
        for agent in ["claude", "codex"] {
            let out = migrate_config(forked_install(agent), spec(agent))
                .unwrap()
                .unwrap();
            assert_eq!(
                out["hooks"].as_object().unwrap().keys().collect::<Vec<_>>(),
                vec!["Stop"],
                "{agent}: {out}"
            );
        }
    }

    #[test]
    fn a_legacy_hook_under_an_event_we_do_not_install_is_left_and_not_rewritten() {
        let config = json!({ "hooks": { "SessionStart": [ { "hooks": [ {
            "command": format!(
                "[ -n \"${LEGACY_TERMINAL_ENV}\" ] && printf '{}x'",
                LEGACY_MARKERS[0]
            )
        } ] } ] } });
        assert_eq!(migrate_config(config, spec("claude")).unwrap(), None);
    }

    #[test]
    fn nothing_to_migrate_leaves_the_config_alone() {
        let s = spec("claude");
        let current = merge_hooks(json!({}), s).unwrap();
        assert_eq!(migrate_config(current, s).unwrap(), None);
        let foreign = json!({ "hooks": { "Stop": [ { "hooks": [ { "command": "say hi" } ] } ] } });
        assert_eq!(migrate_config(foreign, s).unwrap(), None);
        assert_eq!(migrate_config(json!({}), s).unwrap(), None);
    }

    #[test]
    fn migration_on_disk_rewrites_once_and_keeps_foreign_hooks() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.json");
        let s = spec("claude");

        assert!(
            !migrate_hooks_at(&path, s).unwrap(),
            "absent file is a no-op"
        );
        assert!(!path.exists());

        std::fs::write(&path, forked_install("claude").to_string()).unwrap();
        assert!(migrate_hooks_at(&path, s).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!carries_legacy(&text), "{text}");
        assert!(text.contains("say done"));
        let written: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            command(&written, "Stop", 1),
            hook_command(s, "finished").unwrap(),
            "{text}"
        );

        assert!(
            !migrate_hooks_at(&path, s).unwrap(),
            "second pass has nothing to do"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn migration_refuses_to_clobber_an_unreadable_config() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.json");
        let unreadable = format!("{{ not json, {}", LEGACY_MARKERS[0]);
        std::fs::write(&path, &unreadable).unwrap();
        assert!(migrate_hooks_at(&path, spec("claude")).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), unreadable);
    }

    /// A user who added their own command beside ours in one group keeps it:
    /// the startup rewrite runs unasked, so it may drop only what it installed.
    #[test]
    fn migration_keeps_a_user_command_sharing_a_group_with_a_legacy_hook() {
        let mut config = forked_install("claude");
        let legacy = command(&config, "Stop", 1).to_string();
        config["hooks"]["Stop"] = json!([ { "hooks": [
            { "type": "command", "command": "say mine" },
            { "type": "command", "command": legacy }
        ] } ]);
        let out = migrate_config(config, spec("claude")).unwrap().unwrap();
        assert!(out.to_string().contains("say mine"), "{out}");
    }

    /// Claude's wait hook exactly as the build before the idle-prompt split
    /// wrote it, byte for byte: the form an existing install holds today.
    const CLAUDE_WAIT_BEFORE_IDLE: &str = r#"if [ -n "$HYLLA_TERMINAL" ]; then if [ -n "$TMUX" ] && [ -n "$TMUX_PANE" ]; then printf '\033Ptmux;\033\033]777;notify;Hylla;attention\007\033\\' > "$(tmux display -p -t "$TMUX_PANE" '#{pane_tty}')"; else printf '{"terminalSequence":"\\u001b]777;notify;Hylla;attention\\u0007"}'; fi; fi; true"#;

    /// A Claude config the build before the idle-prompt split enabled, with a
    /// command of the person's own beside ours in the wait's group.
    fn enabled_before_idle() -> Value {
        let s = spec("claude");
        let mut config = merge_hooks(json!({}), s).unwrap();
        config["hooks"]["Notification"] = json!([ { "hooks": [
            { "type": "command", "command": "say mine" },
            { "type": "command", "command": CLAUDE_WAIT_BEFORE_IDLE }
        ] } ]);
        config
    }

    /// Hylla changed its own Claude wait hook; an install that enabled the old
    /// one is carried forward at startup, so the bell keeps reading enabled
    /// rather than offering "Enable" again for no reason the person can see.
    #[test]
    fn our_previous_claude_wait_hook_is_carried_forward_and_reads_enabled() {
        let s = spec("claude");
        let before = enabled_before_idle();
        assert!(
            !hooks_current(s, &before.to_string()),
            "the old form must read stale before the rewrite"
        );
        let out = migrate_config(before, s)
            .unwrap()
            .expect("our previous command is rewritten");
        assert!(hooks_current(s, &out.to_string()), "{out}");
        let wait = &out["hooks"]["Notification"][0]["hooks"];
        assert_eq!(wait[0]["command"], json!("say mine"), "{out}");
        assert_eq!(wait.as_array().unwrap().len(), 2, "{out}");
        assert_eq!(
            migrate_config(out, s).unwrap(),
            None,
            "a second pass has nothing to do"
        );
    }

    /// Only Hylla's exact earlier command is ours to rewrite: a copy the
    /// person edited, or another tool's hook, is never touched.
    #[test]
    fn an_edited_or_foreign_wait_hook_is_never_rewritten() {
        let s = spec("claude");
        for other in [
            CLAUDE_WAIT_BEFORE_IDLE.replace("; true", "; say waiting; true"),
            format!(" {CLAUDE_WAIT_BEFORE_IDLE}"),
            "notify-send claude".to_owned(),
        ] {
            let mut config = merge_hooks(json!({}), s).unwrap();
            config["hooks"]["Notification"] =
                json!([ { "hooks": [ { "type": "command", "command": other } ] } ]);
            assert_eq!(migrate_config(config, s).unwrap(), None, "{other}");
        }
    }

    /// On disk, through the startup path the installed app runs.
    #[test]
    fn the_installed_app_carries_our_previous_wait_hook_forward_on_disk() {
        let home = tempfile::TempDir::new().unwrap();
        let s = spec("claude");
        let path = settings_path_in(Some(home.path()), s).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, enabled_before_idle().to_string()).unwrap();
        let failures = migrate_legacy_hooks("app.hylla", Some(home.path()));
        assert!(failures.is_empty(), "{failures:?}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(hooks_current(s, &text), "{text}");
        assert!(text.contains("say mine"), "{text}");
    }

    /// A dotfiles-managed config is a symlink; the rewrite must land in the
    /// file it points at, never replace the link with a detached copy.
    #[cfg(unix)]
    #[test]
    fn migration_writes_through_a_symlinked_config() {
        let dir = tempfile::TempDir::new().unwrap();
        let real = dir.path().join("dotfiles-settings.json");
        let link = dir.path().join("settings.json");
        std::fs::write(&real, forked_install("claude").to_string()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(migrate_hooks_at(&link, spec("claude")).unwrap());
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link was replaced by a regular file"
        );
        assert!(!carries_legacy(&std::fs::read_to_string(&real).unwrap()));
    }

    /// A home holding an older build's Claude and Codex hooks.
    fn forked_home() -> (tempfile::TempDir, Vec<std::path::PathBuf>) {
        let home = tempfile::TempDir::new().unwrap();
        let files = ["claude", "codex"]
            .into_iter()
            .map(|agent| {
                let path = settings_path_in(Some(home.path()), spec(agent)).unwrap();
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, forked_install(agent).to_string()).unwrap();
                path
            })
            .collect();
        (home, files)
    }

    /// A lane's test build runs for an agent, and the agent configs under its
    /// HOME are the developer's own: it reads and writes none of them.
    #[test]
    fn a_test_build_leaves_the_agent_configs_alone() {
        let (home, files) = forked_home();
        let before: Vec<String> = files
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap())
            .collect();
        let failures = migrate_legacy_hooks("app.hylla.test.somejob", Some(home.path()));
        assert!(failures.is_empty(), "{failures:?}");
        for (file, was) in files.iter().zip(&before) {
            assert_eq!(
                &std::fs::read_to_string(file).unwrap(),
                was,
                "{}",
                file.display()
            );
        }
    }

    /// The control: the installed app carries the hooks forward as before.
    #[test]
    fn the_installed_app_carries_the_hooks_forward() {
        for identifier in ["app.hylla", "app.hylla.dev"] {
            let (home, files) = forked_home();
            let failures = migrate_legacy_hooks(identifier, Some(home.path()));
            assert!(failures.is_empty(), "{identifier}: {failures:?}");
            for file in &files {
                let text = std::fs::read_to_string(file).unwrap();
                assert!(!carries_legacy(&text), "{identifier}: {text}");
            }
        }
    }

    #[test]
    fn preserves_unrelated_settings_and_foreign_hooks() {
        let input = json!({
            "permissions": { "allow": ["Bash"] },
            "hooks": {
                "Notification": [
                    { "hooks": [ { "type": "command", "command": "say hi" } ] }
                ]
            }
        });
        let out = merge_hooks(input, spec("claude")).unwrap();
        assert_eq!(out["permissions"]["allow"][0], "Bash");
        assert_eq!(hook_count(&out, "Notification"), 2);
        assert_eq!(command(&out, "Notification", 0), "say hi");
    }

    /// A Claude config Hylla already enabled, where the person put their own
    /// command in the same group as ours, and kept an empty group and a
    /// matcher of their own beside it.
    fn person_shares_our_groups() -> Value {
        let s = spec("claude");
        let mut config = merge_hooks(json!({}), s).unwrap();
        config["hooks"]["Notification"] = json!([
            { "matcher": "permission_prompt", "hooks": [] },
            { "matcher": "", "hooks": [
                { "type": "command", "command": "say mine", "timeout": 5 },
                { "type": "command", "command": hook_command(s, "attention").unwrap() }
            ] }
        ]);
        config["hooks"]["Stop"] = json!([ { "hooks": [
            { "type": "command", "command": CLAUDE_WAIT_BEFORE_IDLE.replace("attention", "finished") },
            { "type": "command", "command": "say stopped" }
        ] } ]);
        config
    }

    /// Every command under `event`, in order, across its groups.
    fn commands(root: &Value, event: &str) -> Vec<String> {
        root["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g["hooks"].as_array())
            .flatten()
            .filter_map(|h| h["command"].as_str().map(str::to_owned))
            .collect()
    }

    /// Enable may add or update only Hylla's own commands: a person's command
    /// sharing a group with ours, their empty group and their matcher stay.
    #[test]
    fn enable_keeps_a_person_command_sharing_our_group() {
        let s = spec("claude");
        let out = merge_hooks(person_shares_our_groups(), s).unwrap();
        assert!(hooks_current(s, &out.to_string()), "{out}");
        assert!(
            commands(&out, "Notification").contains(&"say mine".to_owned()),
            "{out}"
        );
        assert!(
            commands(&out, "Stop").contains(&"say stopped".to_owned()),
            "{out}"
        );
        let wait = &out["hooks"]["Notification"];
        assert_eq!(
            wait[0],
            json!({ "matcher": "permission_prompt", "hooks": [] }),
            "{out}"
        );
        assert_eq!(wait[1]["matcher"], json!(""), "{out}");
        assert_eq!(
            wait[1]["hooks"][0],
            json!({ "type": "command", "command": "say mine", "timeout": 5 }),
            "{out}"
        );
        // Ours is updated where it stands: one copy, never a second group.
        let ours = |e: &str| commands(&out, e).iter().filter(|c| owns(c)).count();
        assert_eq!((ours("Notification"), ours("Stop")), (1, 1), "{out}");
        assert_eq!(hook_count(&out, "Stop"), 1, "{out}");
    }

    /// Enable on a config it already enabled changes nothing at all, even
    /// where the person keeps their own commands in our groups.
    #[test]
    fn enable_twice_is_a_no_op() {
        let s = spec("claude");
        let mut enabled = person_shares_our_groups();
        enabled["hooks"]["Stop"][0]["hooks"][0]["command"] =
            json!(hook_command(s, "finished").unwrap());
        assert!(hooks_current(s, &enabled.to_string()));
        let once = merge_hooks(enabled.clone(), s).unwrap();
        assert_eq!(once, enabled, "Enable changed an enabled config");
        assert_eq!(merge_hooks(once.clone(), s).unwrap(), once);
    }

    /// The same, through the file the Enable button writes, under a temporary
    /// HOME: a config the person wrote keeps every key Hylla does not know,
    /// in place, and an already-enabled file is left byte for byte.
    #[test]
    fn enable_on_disk_keeps_unknown_keys_and_rewrites_nothing_it_need_not() {
        let home = tempfile::TempDir::new().unwrap();
        let s = spec("claude");
        let path = settings_path_in(Some(home.path()), s).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut config = person_shares_our_groups();
        let config = {
            let hooks = config["hooks"].take();
            json!({
                "zeta": { "nested": [1, 2, { "deep": true }] },
                "model": "opus",
                "hooks": hooks,
                "alpha": "last",
                "statusLine": { "type": "command", "command": "status.sh" }
            })
        };
        std::fs::write(&path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

        enable_hooks_in(Some(home.path()), s).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let written: Value = serde_json::from_str(&text).unwrap();
        assert!(hooks_current(s, &text), "{text}");
        for key in ["zeta", "model", "alpha", "statusLine"] {
            assert_eq!(written[key], config[key], "{key}: {text}");
        }
        assert_eq!(
            written.as_object().unwrap().keys().collect::<Vec<_>>(),
            vec!["zeta", "model", "hooks", "alpha", "statusLine"],
            "{text}"
        );
        assert!(
            text.contains("say mine") && text.contains("say stopped"),
            "{text}"
        );

        // Enabled already, in the person's own formatting: no write at all.
        let theirs = serde_json::to_string(&written).unwrap() + "\n";
        std::fs::write(&path, &theirs).unwrap();
        enable_hooks_in(Some(home.path()), s).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    }

    #[test]
    fn replaces_non_object_root() {
        let out = merge_hooks(json!("garbage"), spec("codex")).unwrap();
        assert_eq!(hook_count(&out, "Stop"), 1);
    }

    /// A second copy of ours is removed, with the group only it filled; a
    /// group the person left empty is theirs and stays.
    #[test]
    fn collapses_duplicates_and_keeps_a_group_it_did_not_empty() {
        let ours = hook_command(spec("claude"), "attention").unwrap();
        let input = json!({
            "hooks": {
                "Notification": [
                    { "hooks": [] },
                    { "hooks": [ { "type": "command", "command": ours } ] },
                    { "hooks": [ { "type": "command", "command": ours } ] }
                ]
            }
        });
        let out = merge_hooks(input, spec("claude")).unwrap();
        assert_eq!(hook_count(&out, "Notification"), 2, "{out}");
        assert_eq!(out["hooks"]["Notification"][0], json!({ "hooks": [] }));
        assert!(command(&out, "Notification", 1).contains("notify;Hylla;attention"));
    }

    #[cfg(unix)]
    const WRAPPED_CLAUDE: &[u8] = b"\x1bPtmux;\x1b\x1b]777;notify;Hylla;attention\x07\x1b\\";

    // Runs a hook the way an agent would, with a fake `tmux` that answers
    // only the exact pane-tty query and names `tty` as the pane's tty.
    #[cfg(unix)]
    const IN_TMUX: &[(&str, &str)] = &[("TMUX", "/tmp/tmux-0/default,1,0"), ("TMUX_PANE", "%7")];

    #[cfg(unix)]
    fn run_hook(cmd: &str, gate: bool, tmux_env: &[(&str, &str)]) -> (String, Vec<u8>) {
        run_hook_with(cmd, gate, tmux_env, "")
    }

    /// [`run_hook`] with the hook's input on stdin, as the agent writes it.
    #[cfg(unix)]
    fn run_hook_with(
        cmd: &str,
        gate: bool,
        tmux_env: &[(&str, &str)],
        stdin: &str,
    ) -> (String, Vec<u8>) {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tty = dir.path().join("tty");
        std::fs::write(&tty, b"").unwrap();
        let fake = dir.path().join("tmux");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\n[ \"$*\" = 'display -p -t %7 #{{pane_tty}}' ] && echo '{}'\n",
                tty.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut c = std::process::Command::new("/bin/sh");
        c.arg("-c")
            .arg(cmd)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()));
        if gate {
            c.env(TERMINAL_ENV, "1");
        }
        c.envs(tmux_env.iter().copied())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        // A hook that never reads its input may exit before it is written.
        match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => panic!("stdin: {e}"),
            _ => {}
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        (
            String::from_utf8(out.stdout).unwrap(),
            std::fs::read(&tty).unwrap(),
        )
    }

    #[cfg(unix)]
    #[test]
    fn claude_hook_outside_tmux_returns_bare_terminal_sequence() {
        let cmd = hook_command(spec("claude"), "attention").unwrap();
        let (stdout, tty) = run_hook(&cmd, true, &[]);
        assert_eq!(
            stdout,
            r#"{"terminalSequence":"\u001b]777;notify;Hylla;attention\u0007"}"#
        );
        assert!(tty.is_empty());
    }

    // TMUX alone names no pane to write to, so the hook keeps the plain path.
    #[cfg(unix)]
    #[test]
    fn claude_hook_with_tmux_but_no_pane_returns_bare_terminal_sequence() {
        let cmd = hook_command(spec("claude"), "attention").unwrap();
        let (stdout, tty) = run_hook(&cmd, true, &IN_TMUX[..1]);
        assert_eq!(
            stdout,
            r#"{"terminalSequence":"\u001b]777;notify;Hylla;attention\u0007"}"#
        );
        assert!(tty.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn claude_hook_in_tmux_writes_wrapped_marker_to_pane_tty() {
        let cmd = hook_command(spec("claude"), "attention").unwrap();
        let (stdout, tty) = run_hook(&cmd, true, IN_TMUX);
        assert_eq!(stdout, "");
        assert_eq!(tty, WRAPPED_CLAUDE);
    }

    #[cfg(unix)]
    #[test]
    fn codex_hook_in_tmux_writes_wrapped_marker_and_json_noop() {
        let cmd = hook_command(spec("codex"), "finished").unwrap();
        let (stdout, tty) = run_hook(&cmd, true, IN_TMUX);
        assert_eq!(stdout, "{}");
        assert_eq!(
            tty,
            b"\x1bPtmux;\x1b\x1b]777;notify;Hylla;codex;finished\x07\x1b\\"
        );
    }

    #[cfg(unix)]
    #[test]
    fn hooks_stay_silent_without_the_gate_var() {
        for (agent, event, noop) in [("claude", "attention", ""), ("codex", "finished", "{}")] {
            let cmd = hook_command(spec(agent), event).unwrap();
            for (in_tmux, env) in [(false, &[][..]), (true, IN_TMUX)] {
                let (stdout, tty) = run_hook(&cmd, false, env);
                assert_eq!(stdout, noop, "{agent} tmux={in_tmux}");
                assert!(tty.is_empty(), "{agent} tmux={in_tmux}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn pre_tmux_install_reads_as_stale() {
        let legacy = json!({ "hooks": {
            "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "[ -n \"$HYLLA_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Hylla;working\\\\u0007\"}' || true" }] }],
            "Notification": [{ "hooks": [{ "type": "command", "command": "[ -n \"$HYLLA_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Hylla;attention\\\\u0007\"}' || true" }] }],
            "Stop": [{ "hooks": [{ "type": "command", "command": "[ -n \"$HYLLA_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Hylla;finished\\\\u0007\"}' || true" }] }]
        }});
        let s = spec("claude");
        assert!(!hooks_current(s, &legacy.to_string()));
        let mut foreign = legacy.clone();
        foreign["hooks"]["Stop"][0]["hooks"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "command", "command": "other-tool --tty '#{pane_tty}'" }));
        assert!(
            !hooks_current(s, &foreign.to_string()),
            "another tool's pane_tty hook vouched for our stale install"
        );
        for agent in ["claude", "codex", "gemini"] {
            let fresh = merge_hooks(json!({}), spec(agent)).unwrap();
            assert!(hooks_current(spec(agent), &fresh.to_string()), "{agent}");
        }
        let fresh = merge_hooks(json!({}), s).unwrap();
        assert!(!s.events.is_empty());
        for (event, _) in s.events {
            // An event that build never installed is missing, not stale.
            let mut partial = fresh.clone();
            match legacy["hooks"].get(*event) {
                Some(stale) => partial["hooks"][*event] = stale.clone(),
                None => {
                    partial["hooks"].as_object_mut().unwrap().remove(*event);
                }
            }
            assert!(
                !hooks_current(s, &partial.to_string()),
                "stale {event} read as a current install"
            );
        }
        let merged = merge_hooks(legacy, s).unwrap();
        assert!(hooks_current(
            s,
            &serde_json::to_string_pretty(&merged).unwrap()
        ));
    }

    // Real tmux: a client attached through a PTY we own stands in for the
    // outer terminal. A bare OSC written first is the control proving tmux
    // drops it; the hook's wrapped marker must arrive unwrapped.
    #[cfg(unix)]
    #[test]
    fn real_tmux_forwards_hook_marker_to_outer_terminal() {
        use portable_pty::{native_pty_system, CommandBuilder, PtySize};
        use std::io::Read;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        if std::process::Command::new("tmux")
            .arg("-V")
            .output()
            .is_err()
        {
            eprintln!("SKIP real_tmux_forwards_hook_marker_to_outer_terminal: tmux not on PATH");
            return;
        }
        let sock = format!("hylla-test-{}", std::process::id());
        struct Server(String);
        impl Drop for Server {
            fn drop(&mut self) {
                // Only this test's socket; a failure leaves nothing to clean.
                let _ = std::process::Command::new("tmux")
                    .args(["-L", &self.0, "kill-server"])
                    .output();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("tmux.conf");
        std::fs::write(&conf, "set -g allow-passthrough all\n").unwrap();
        let conf = conf.to_str().unwrap().to_string();
        let tmux = |args: &[&str]| {
            let out = std::process::Command::new("tmux")
                .args(["-L", &sock, "-f", &conf])
                .args(args)
                .env_remove("TMUX")
                .env_remove("TMUX_PANE")
                .output()
                .unwrap();
            assert!(out.status.success(), "tmux {args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let _server = Server(sock.clone());
        tmux(&[
            "new-session",
            "-d",
            "-s",
            "t",
            "-x",
            "80",
            "-y",
            "24",
            "sleep 60",
        ]);

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut attach = CommandBuilder::new("tmux");
        attach.args(["-L", &sock, "-f", &conf, "attach", "-t", "t"]);
        attach.env("TERM", "xterm-256color");
        attach.env_remove("TMUX");
        attach.env_remove("TMUX_PANE");
        let mut client = pair.slave.spawn_command(attach).unwrap();
        drop(pair.slave);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut reader = pair.master.try_clone_reader().unwrap();
        let sink = Arc::clone(&seen);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while tmux(&["list-clients"]).trim().is_empty() {
            assert!(Instant::now() < deadline, "tmux client never attached");
            std::thread::sleep(Duration::from_millis(50));
        }

        let control = dir.path().join("control.sh");
        std::fs::write(
            &control,
            format!(
                "printf '\\033]777;{MARKER}control\\007' > {TMUX_PANE_TTY}; tmux wait-for -S ctl\n"
            ),
        )
        .unwrap();
        let hook = dir.path().join("hook.sh");
        std::fs::write(&hook, hook_command(spec("claude"), "attention").unwrap()).unwrap();
        let gate = format!("{TERMINAL_ENV}=1");
        tmux(&["new-window", &format!("sh {}; sleep 30", control.display())]);
        tmux(&["wait-for", "ctl"]);
        tmux(&[
            "new-window",
            "-e",
            &gate,
            &format!("sh {}; sleep 30", hook.display()),
        ]);

        let want: &[u8] = b"\x1b]777;notify;Hylla;attention\x07";
        let deadline = Instant::now() + Duration::from_secs(10);
        let found = loop {
            if seen.lock().unwrap().windows(want.len()).any(|w| w == want) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let bytes = seen.lock().unwrap().clone();
        drop(_server);
        // The client exits with its server; kill only covers a hung client.
        let _ = client.kill();
        assert!(
            found,
            "marker never reached the outer pty: {:?}",
            String::from_utf8_lossy(&bytes)
        );
        let control_marker: &[u8] = b"notify;Hylla;control";
        assert!(
            !bytes
                .windows(control_marker.len())
                .any(|w| w == control_marker),
            "tmux forwarded a bare OSC; the control no longer proves the wrap is needed"
        );
    }

    #[test]
    fn existing_config_absent_or_empty_starts_fresh() {
        let p = std::path::Path::new("/x/settings.json");
        assert_eq!(existing_config(None, p).unwrap(), json!({}));
        assert_eq!(existing_config(Some("   \n"), p).unwrap(), json!({}));
    }

    #[test]
    fn existing_config_refuses_to_clobber_invalid_json() {
        let p = std::path::Path::new("/x/settings.json");
        assert!(existing_config(Some("{ not json,"), p).is_err());
        assert_eq!(
            existing_config(Some(r#"{"permissions":{}}"#), p).unwrap(),
            json!({ "permissions": {} })
        );
    }
}
