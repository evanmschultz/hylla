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
    matcher: bool,
    delivery: Delivery,
}

const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        agent: "claude",
        dir: ".claude",
        file: "settings.json",
        events: &[
            ("UserPromptSubmit", "working"),
            ("Notification", "attention"),
            ("Stop", "finished"),
        ],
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
        matcher: true,
        delivery: Delivery::Osc,
    },
];

/// The OSC 777 payload prefix the pty detector parses.
pub(crate) const MARKER: &str = "notify;Hylla;";
/// Set in every shell this app spawns; a hook outside one stays silent.
pub(crate) const TERMINAL_ENV: &str = "HYLLA_TERMINAL";
/// argv[1] of the Windows hook helper.
pub(crate) const NOTIFY_ARG: &str = "__hylla_notify";

/// Forms an older build installed under the forked name. Still recognised so
/// an existing install is rewritten under the current marker, never orphaned:
/// such a hook tests an env var no shell sets any more, so left alone it would
/// go silent.
pub(crate) const LEGACY_MARKERS: [&str; 3] = ["notify;Terax;", "terax;notify", "__terax_notify"];
#[cfg(windows)]
pub(crate) const LEGACY_NOTIFY_ARG: &str = "__terax_notify";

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

fn hook_command(spec: &AgentSpec, event: &str) -> Result<String, String> {
    match spec.delivery {
        Delivery::TerminalSequence => Ok(format!(
            r#"[ -n "${TERMINAL_ENV}" ] && printf '{{"terminalSequence":"\\u001b]777;{MARKER}{event}\\u0007"}}' || true"#
        )),
        Delivery::Osc => osc_command(spec.agent, event),
    }
}

// Marker to the tty, then `{}` on stdout: Codex/Gemini require a JSON no-op.
#[cfg(unix)]
fn osc_command(agent: &str, event: &str) -> Result<String, String> {
    Ok(format!(
        r#"[ -n "${TERMINAL_ENV}" ] && printf '\033]777;{MARKER}{agent};{event}\007' > /dev/tty; printf '{{}}'"#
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

// The stable substring that proves a given (agent, event) hook is installed.
// Kept in sync with hook_command so status reflects what enable writes.
fn status_needle(spec: &AgentSpec, event: &str) -> String {
    match spec.delivery {
        Delivery::TerminalSequence => format!("{MARKER}{event}"),
        Delivery::Osc => {
            #[cfg(unix)]
            {
                format!("{MARKER}{};{event}", spec.agent)
            }
            #[cfg(windows)]
            {
                format!("{NOTIFY_ARG} {} {event}", spec.agent)
            }
        }
    }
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

fn is_ours(group: &Value) -> bool {
    group_has(group, owns)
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
    let mut rewritten = false;
    for (event, marker) in spec.events {
        let Some(arr) = hooks.get_mut(*event).and_then(Value::as_array_mut) else {
            continue;
        };
        if !arr.iter().any(is_legacy) {
            continue;
        }
        arr.retain(|group| !is_ours(group) && !is_empty_group(group));
        arr.push(hook_group(spec, marker)?);
        rewritten = true;
    }
    Ok(rewritten.then_some(root))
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

// A group with no hooks is inert cruft (e.g. left behind when someone deletes
// our command but not its wrapper). Drop it so the file stays clean.
fn is_empty_group(group: &Value) -> bool {
    group
        .get("hooks")
        .and_then(Value::as_array)
        .is_none_or(|hs| hs.is_empty())
}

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
        arr.retain(|group| !is_ours(group) && !is_empty_group(group));
        arr.push(hook_group(spec, marker)?);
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
    Ok(dirs::home_dir()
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
    let spec = find(&agent)?;
    let path = settings_path(spec)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let existing = read_config(&path)?.unwrap_or_else(|| json!({}));
    write_config(&path, &merge_hooks(existing, spec)?)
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

/// Every agent whose config still carries an older build's hooks, rewritten.
/// Returns one message per agent that could not be carried forward.
pub fn migrate_legacy_hooks() -> Vec<String> {
    AGENTS
        .iter()
        .filter_map(|spec| {
            settings_path(spec)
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
    spec.events
        .iter()
        .all(|(_, m)| content.contains(&status_needle(spec, m)))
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
        assert!(command(&out, "Notification", 0).contains("notify;Hylla;attention"));
        assert!(command(&out, "Stop", 0).contains("notify;Hylla;finished"));
        assert!(command(&out, "UserPromptSubmit", 0).contains("notify;Hylla;working"));
        assert!(command(&out, "Stop", 0).contains(r#"[ -n "$HYLLA_TERMINAL" ]"#));
        assert!(command(&out, "Stop", 0).contains("terminalSequence"));
        assert!(!command(&out, "Stop", 0).contains("/dev/tty"));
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
            let text = out.to_string().to_lowercase();
            assert!(!text.contains("terax"), "{}: {text}", s.agent);
            for (_, event) in s.events {
                assert!(!status_needle(s, event).to_lowercase().contains("terax"));
            }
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
                        "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '\\033]777;terax;notify\\033\\\\' > /dev/tty || true"
                    } ] }
                ]
            }
        });
        let out = merge_hooks(legacy, spec("claude")).unwrap();
        assert_eq!(hook_count(&out, "Notification"), 1);
        assert!(command(&out, "Notification", 0).contains("terminalSequence"));
        assert!(!command(&out, "Notification", 0).contains("/dev/tty"));
    }

    /// Exactly what the forked build wrote for Claude and Codex.
    fn forked_install(agent: &str) -> Value {
        let cmd = match agent {
            "claude" => {
                r#"[ -n "$TERAX_TERMINAL" ] && printf '{"terminalSequence":"\\u001b]777;notify;Terax;finished\\u0007"}' || true"#
            }
            _ => {
                r#"[ -n "$TERAX_TERMINAL" ] && printf '\033]777;notify;Terax;codex;finished\007' > /dev/tty; printf '{}'"#
            }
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
            assert!(!text.to_lowercase().contains("terax"), "{agent}: {text}");
            assert!(
                text.contains(&status_needle(s, "finished")),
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
            "command": "[ -n \"$TERAX_TERMINAL\" ] && printf 'notify;Terax;x'"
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
        assert!(!text.to_lowercase().contains("terax"), "{text}");
        assert!(text.contains("say done"));
        assert!(text.contains(&status_needle(s, "finished")), "{text}");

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
        std::fs::write(&path, "{ not json, notify;Terax;").unwrap();
        assert!(migrate_hooks_at(&path, spec("claude")).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{ not json, notify;Terax;"
        );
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

    #[test]
    fn replaces_non_object_root() {
        let out = merge_hooks(json!("garbage"), spec("codex")).unwrap();
        assert_eq!(hook_count(&out, "Stop"), 1);
    }

    #[test]
    fn prunes_empty_groups_and_collapses_duplicates() {
        let input = json!({
            "hooks": {
                "Notification": [
                    { "hooks": [] },
                    { "hooks": [ { "type": "command", "command": hook_command(spec("claude"), "attention").unwrap() } ] }
                ]
            }
        });
        let out = merge_hooks(input, spec("claude")).unwrap();
        assert_eq!(hook_count(&out, "Notification"), 1);
        assert!(command(&out, "Notification", 0).contains("notify;Hylla;attention"));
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
