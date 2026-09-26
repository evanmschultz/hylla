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

// Substrings identifying a hook command as ours, across every form we've ever
// emitted (legacy /dev/tty Claude, current TerminalSequence, Osc, Windows
// helper). Used to prune our own groups before reinserting so installs are
// idempotent and migrate older markers.
const OWNED_MARKERS: [&str; 3] = ["notify;Terax;", "terax;notify", "__terax_notify"];

fn find(agent: &str) -> Result<&'static AgentSpec, String> {
    AGENTS
        .iter()
        .find(|s| s.agent == agent)
        .ok_or_else(|| format!("unknown agent {agent}"))
}

// Set by our PTY; hooks stay silent in any other terminal. One constant so a
// rename touches one line.
const GATE_VAR: &str = "TERAX_TERMINAL";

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

fn hook_command(spec: &AgentSpec, event: &str) -> Result<String, String> {
    match spec.delivery {
        Delivery::TerminalSequence => {
            let tmux = tmux_branch(&format!("notify;Terax;{event}"));
            Ok(format!(
                r#"if [ -n "${GATE_VAR}" ]; then {tmux} printf '{{"terminalSequence":"\\u001b]777;notify;Terax;{event}\\u0007"}}'; fi; fi; true"#
            ))
        }
        Delivery::Osc => osc_command(spec.agent, event),
    }
}

// Marker to the tty, then `{}` on stdout: Codex/Gemini require a JSON no-op.
#[cfg(unix)]
fn osc_command(agent: &str, event: &str) -> Result<String, String> {
    let tmux = tmux_branch(&format!("notify;Terax;{agent};{event}"));
    Ok(format!(
        r#"if [ -n "${GATE_VAR}" ]; then {tmux} printf '\033]777;notify;Terax;{agent};{event}\007' > /dev/tty; fi; fi; printf '{{}}'"#
    ))
}

// A guessed executable name would install a hook that silently never fires.
#[cfg(windows)]
fn osc_command(agent: &str, event: &str) -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("cannot resolve this app's executable for the {agent} hook: {e}"))?;
    Ok(format!(
        r#""{}" __terax_notify {agent} {event}"#,
        exe.display()
    ))
}

fn is_ours(group: &Value) -> bool {
    group
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hs| {
            hs.iter().any(|h| {
                h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|c| OWNED_MARKERS.iter().any(|m| c.contains(m)))
            })
        })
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
        let mut group = json!({
            "hooks": [ { "type": "command", "command": hook_command(spec, marker)? } ]
        });
        if spec.matcher {
            group["matcher"] = json!("*");
        }
        arr.push(group);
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

#[tauri::command]
pub fn agent_enable_hooks(agent: String) -> Result<(), String> {
    let spec = find(&agent)?;
    let path = settings_path(spec)?;
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;

    let existing = match std::fs::read_to_string(&path) {
        Ok(s) => existing_config(Some(&s), &path)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };

    let merged = merge_hooks(existing, spec)?;
    let out = serde_json::to_string_pretty(&merged).map_err(|e| e.to_string())?;

    // Write to a sibling temp file then rename so a crash mid-write can't leave
    // a truncated config.
    let tmp = path.with_extension("terax-tmp");
    std::fs::write(&tmp, out).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename into {}: {e}", path.display())
    })?;
    Ok(())
}

// The raw OSC 777 bytes the detector parses. Kept in one place so the Windows
// CONOUT$ path can't drift from what the Unix /dev/tty hook emits.
#[cfg(any(windows, test))]
fn conout_marker(agent: &str, event: &str) -> String {
    format!("\x1b]777;notify;Terax;{agent};{event}\x07")
}

// Windows has no /dev/tty: the hook calls `terax.exe __terax_notify ...` and we
// write the marker into the ConPTY console. GUI-subsystem release inherits no
// console, so attach to the hook runner's first.
#[cfg(windows)]
pub fn emit_conout_marker(agent: &str, event: &str) {
    use std::io::Write;
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};

    if std::env::var_os(GATE_VAR).is_none() {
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
        assert!(command(&out, "Notification", 0).contains("notify;Terax;attention"));
        assert!(command(&out, "Stop", 0).contains("notify;Terax;finished"));
        assert!(command(&out, "UserPromptSubmit", 0).contains("notify;Terax;working"));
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
            "\u{1b}]777;notify;Terax;gemini;attention\u{7}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn codex_emits_four_field_dev_tty_marker() {
        let out = merge_hooks(json!({}), spec("codex")).unwrap();
        assert_eq!(hook_count(&out, "UserPromptSubmit"), 1);
        assert_eq!(hook_count(&out, "PermissionRequest"), 1);
        assert_eq!(hook_count(&out, "Stop"), 1);
        let stop = command(&out, "Stop", 0);
        assert!(stop.contains("notify;Terax;codex;finished"));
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
        assert!(command(&out, "AfterAgent", 0).contains("notify;Terax;gemini;finished"));
        assert!(command(&out, "Notification", 0).contains("notify;Terax;gemini;attention"));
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
        assert!(command(&out, "Notification", 0).contains("notify;Terax;attention"));
    }

    #[cfg(unix)]
    const WRAPPED_CLAUDE: &[u8] = b"\x1bPtmux;\x1b\x1b]777;notify;Terax;attention\x07\x1b\\";

    // Runs a hook the way an agent would, with a fake `tmux` that answers
    // only the exact pane-tty query and names `tty` as the pane's tty.
    #[cfg(unix)]
    const IN_TMUX: &[(&str, &str)] = &[("TMUX", "/tmp/tmux-0/default,1,0"), ("TMUX_PANE", "%7")];

    #[cfg(unix)]
    fn run_hook(cmd: &str, gate: bool, tmux_env: &[(&str, &str)]) -> (String, Vec<u8>) {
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
            c.env(GATE_VAR, "1");
        }
        c.envs(tmux_env.iter().copied());
        let out = c.output().unwrap();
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
            r#"{"terminalSequence":"\u001b]777;notify;Terax;attention\u0007"}"#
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
            r#"{"terminalSequence":"\u001b]777;notify;Terax;attention\u0007"}"#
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
            b"\x1bPtmux;\x1b\x1b]777;notify;Terax;codex;finished\x07\x1b\\"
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
            "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Terax;working\\\\u0007\"}' || true" }] }],
            "Notification": [{ "hooks": [{ "type": "command", "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Terax;attention\\\\u0007\"}' || true" }] }],
            "Stop": [{ "hooks": [{ "type": "command", "command": "[ -n \"$TERAX_TERMINAL\" ] && printf '{\"terminalSequence\":\"\\\\u001b]777;notify;Terax;finished\\\\u0007\"}' || true" }] }]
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
            let stale = legacy["hooks"]
                .get(*event)
                .unwrap_or_else(|| panic!("no legacy hook for {event}"));
            let mut partial = fresh.clone();
            partial["hooks"][*event] = stale.clone();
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
                "printf '\\033]777;notify;Terax;control\\007' > {TMUX_PANE_TTY}; tmux wait-for -S ctl\n"
            ),
        )
        .unwrap();
        let hook = dir.path().join("hook.sh");
        std::fs::write(&hook, hook_command(spec("claude"), "attention").unwrap()).unwrap();
        let gate = format!("{GATE_VAR}=1");
        tmux(&["new-window", &format!("sh {}; sleep 30", control.display())]);
        tmux(&["wait-for", "ctl"]);
        tmux(&[
            "new-window",
            "-e",
            &gate,
            &format!("sh {}; sleep 30", hook.display()),
        ]);

        let want: &[u8] = b"\x1b]777;notify;Terax;attention\x07";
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
        let control_marker: &[u8] = b"notify;Terax;control";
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
