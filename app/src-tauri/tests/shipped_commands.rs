//! The shipped Tauri command list, locked by reading the source it is written
//! in. Nothing else can see it: a command dropped from `hylla_invoke_handler`
//! still compiles and still lints clean — `dead_code` fires only for a command
//! with no other user, and every one of these has one — while every caller,
//! desktop and phone alike, breaks at runtime. A mock-runtime handler cannot
//! stand in either: the vendored shell's commands take a concrete `AppHandle`
//! or `WebviewWindow`, which pins the list to the real runtime.
//!
//! Both sides of the lock are derived from code that moves with the surface —
//! the `#[tauri::command]` functions, the remote RPC dispatch table and the
//! frontend's own `invoke` sites — so neither side is a second copy of the list
//! to keep in step by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Registered commands no caller reaches yet. Each entry is a deliberate
/// decision to ship a surface early; an addition that lands here unannounced
/// fails the lock instead of widening the surface silently.
///
/// NOT a place to silence a false no-caller report. `invoked_by_frontend`
/// reads `invoke("literal")` only, so a desktop call site that names its
/// command through a module const is invisible to it: `theme_authority_snapshot`
/// and `theme_authority_mutate` are called by the desktop on every theme load
/// (`app/src/modules/theme/customThemes.ts`) and reach `required` only because
/// the RPC table also dispatches them, as `wsl_default_distro` does with no
/// desktop caller at all. Adding any of the three here would exempt a live
/// surface, and deleting it would then break the desktop at runtime while this
/// lock stayed green.
///
/// `hylla_enrichment_claim_policy_{get,set}` are the desktop mirror of the
/// shipped `hylla_settings_enrichment_claim_policy_{get,set}` MCP pair, which is
/// the live route today. No settings screen offers the lease yet, and Rule Zero
/// bars shipping one nobody has run and looked at, so the pair is named here
/// rather than wired to a surface invented to satisfy this lock.
///
/// `hylla_link_read`, `hylla_link_candidates` and `hylla_link_status` serve
/// the `[[` picker, Space preview and "changed since" badge, whose screens
/// are not built yet; Rule Zero bars wiring a screen nobody has run and
/// looked at.
const NO_CALLER_YET: &[&str] = &[
    "hylla_enrichment_claim_policy_get",
    "hylla_enrichment_claim_policy_set",
    "hylla_group_create",
    "hylla_group_delete",
    "hylla_group_get",
    "hylla_group_list",
    "hylla_link_candidates",
    "hylla_link_read",
    "hylla_link_status",
    "hylla_prompt_get",
    "hylla_routes_list",
    "hylla_routes_set",
    "hylla_workflow_get",
    "hylla_workflow_list",
    "hylla_workflow_upsert",
];

/// Names the frontend invokes that no Tauri command serves: Tauri's own
/// event-plugin routes, and the desktop terminal surface the phone reaches
/// only through the sealed link's RPC arms. Reading this exclusion off the RPC
/// table instead would excuse a command deleted from this crate, which is the
/// hole the lock exists to close, so each is named and each is checked to be
/// registered nowhere.
const NOT_A_TAURI_COMMAND: &[&str] = &[
    "plugin:event|listen",
    "plugin:event|unlisten",
    "remote_pty_attach",
    "remote_sessions",
    // The link's own call that tells a phone where to dial next time.
    "rpc_routes",
];

/// The in-app AI chat's commands: its keychain, its direct model proxy and its
/// provider ping. The chat is off in every build, and with no ACL manifest the
/// shipped handler IS the IPC allowlist, so these stay defined for the chat's
/// kept code but are served to no webview. The chat's frontend still names
/// them, behind its own off switch, so they are excused from `required` here
/// and nowhere else.
const CHAT_ONLY_UNSERVED: &[&str] = &[
    "ai_http_request",
    "ai_http_stream",
    "lm_ping",
    "secrets_delete",
    "secrets_get",
    "secrets_get_all",
    "secrets_set",
];

/// A name the chat owns by family, so a new keychain or proxy command cannot
/// slip into the handler under a name this list does not spell yet.
fn chat_only(name: &str) -> bool {
    name.starts_with("secrets_")
        || name.starts_with("ai_http_")
        || CHAT_ONLY_UNSERVED.contains(&name)
}

fn crate_root() -> PathBuf {
    PathBuf::from(hylla_config::source_root::test_package_dir_str())
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{} is readable: {e}", path.display()))
}

fn files_under(dir: &Path, ext: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let entries =
            fs::read_dir(&next).unwrap_or_else(|e| panic!("{} is listable: {e}", next.display()));
        for entry in entries {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| ext.contains(&e))
            {
                found.push(path);
            }
        }
    }
    found
}

/// The command names inside the first `generate_handler!` of `source`, by
/// bracket depth rather than by a closing line, so reformatting cannot make the
/// lock read a short list and pass.
fn registered(source: &str) -> Vec<String> {
    let (_, after) = source
        .split_once("tauri::generate_handler![")
        .expect("the source registers a handler");
    let mut depth = 1usize;
    let mut body = String::new();
    for ch in after.chars() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        body.push(ch);
    }
    assert_eq!(depth, 0, "the handler list closes");
    // Split on commas, not lines: a path that shares a line with another must
    // be read too, or it is served where no lock can see it.
    body.lines()
        .map(|l| l.split_once("//").map_or(l, |(code, _)| code))
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.rsplit("::").next().expect("a command path").to_owned())
        .collect()
}

/// Every `#[tauri::command]` function under `dir`: what MAY be registered.
fn command_fns(dir: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in files_under(dir, &["rs"]) {
        let text = read(&path);
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !line.trim_start().starts_with("#[tauri::command") {
                continue;
            }
            let name = lines[i + 1..]
                .iter()
                .take(8)
                .find_map(|l| after_token(l, "fn "))
                .map(ident)
                .unwrap_or_else(|| panic!("{}:{} names a function", path.display(), i + 1));
            found.insert(name);
        }
    }
    found
}

/// The name argument of each `needle` CALL in `text`: only whitespace, plain
/// identifiers and commas may sit between the needle and the quote, so a
/// function whose own name ends in the needle, and any string inside such a
/// function, is not read as a dispatched command.
fn quoted_arg(text: &str, needle: &str, into: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(at) = rest.find(needle) {
        rest = &rest[at + needle.len()..];
        let Some(open) = rest.find('"') else { break };
        let head = &rest[..open];
        if !head
            .chars()
            .all(|c| c.is_whitespace() || c.is_alphanumeric() || c == '_' || c == ',')
        {
            continue;
        }
        let after = &rest[open + 1..];
        let Some(close) = after.find('"') else { break };
        into.insert(after[..close].to_owned());
    }
}

/// Commands the paired phone reaches over RPC, from the dispatch table itself.
fn rpc_dispatched(dir: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in files_under(dir, &["rs"]) {
        let text = read(&path);
        quoted_arg(&text, "table.add(", &mut found);
        quoted_arg(&text, "arm(", &mut found);
    }
    found
}

fn after_token<'a>(line: &'a str, token: &str) -> Option<&'a str> {
    line.find(token).map(|at| &line[at + token.len()..])
}

fn ident(rest: &str) -> String {
    rest.chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// Command names the frontend invokes by literal, tests excluded: a test names
/// commands that need not exist.
fn invoked_by_frontend(dir: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in files_under(dir, &["ts", "tsx"]) {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.contains(".test.") || name.contains(".test-support.") {
            continue;
        }
        let text = read(&path);
        let mut rest = text.as_str();
        while let Some(at) = rest.find("nvoke") {
            rest = &rest[at + "nvoke".len()..];
            // The optional TS type argument sits between the name and the call.
            let call = match rest.strip_prefix('<') {
                Some(typed) => match typed.find('>') {
                    Some(end) => &typed[end + 1..],
                    None => continue,
                },
                None => rest,
            };
            let Some(args) = call.strip_prefix('(') else {
                continue;
            };
            let args = args.trim_start();
            let Some(literal) = args.strip_prefix('"') else {
                continue;
            };
            let Some(end) = literal.find('"') else {
                continue;
            };
            found.insert(literal[..end].to_owned());
        }
    }
    found
}

/// Recovery stays local to each host, with the same commands served by both.
const HOST_LOCAL_RECOVERY: [&str; 3] = [
    "hylla_recovery_load",
    "hylla_recovery_write",
    "hylla_recovery_delete",
];

/// What the desktop UI and the phone running it both need present: every
/// literal the frontend invokes and every command the RPC table dispatches,
/// less phone-only commands. The exclusion is derived from the PHONE crate,
/// never this one: deleting a desktop command must not excuse its callers.
fn required(root: &Path, phone_defined: &BTreeSet<String>) -> BTreeSet<String> {
    let mut want = invoked_by_frontend(&root.join("../src"));
    want.extend(rpc_dispatched(&root.join("src/modules/remote/rpc")));
    want.into_iter()
        .filter(|c| !phone_defined.contains(c) || HOST_LOCAL_RECOVERY.contains(&c.as_str()))
        .filter(|c| !NOT_A_TAURI_COMMAND.contains(&c.as_str()))
        .filter(|c| !CHAT_ONLY_UNSERVED.contains(&c.as_str()))
        .collect()
}

#[test]
fn every_command_this_crate_defines_is_registered_in_the_shipped_handler() {
    let root = crate_root();
    let listed = registered(&read(&root.join("src/lib.rs")));
    let defined = command_fns(&root.join("src"));
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for name in &listed {
        *seen.entry(name.as_str()).or_default() += 1;
    }
    let duplicated: Vec<&str> = seen
        .iter()
        .filter(|(_, n)| **n > 1)
        .map(|(name, _)| *name)
        .collect();
    let registered: BTreeSet<String> = listed.iter().cloned().collect();

    assert!(
        defined.len() > 100,
        "the scan found only {} commands, so it is reading the wrong tree",
        defined.len()
    );
    assert_eq!(
        (
            defined
                .difference(&registered)
                .filter(|c| !CHAT_ONLY_UNSERVED.contains(&c.as_str()))
                .collect::<Vec<_>>(),
            registered.difference(&defined).collect::<Vec<_>>(),
            duplicated,
        ),
        (Vec::new(), Vec::new(), Vec::new()),
        "left: defined but never registered — every caller of these breaks at \
         runtime; middle: registered but defined nowhere; right: listed twice"
    );
}

/// Every lock above reads the handler through `registered`, so a path it skips
/// is a command no lock can see: a chat command placed before another on one
/// line would be served while every assertion stayed green.
#[test]
fn the_handler_reader_sees_every_path_on_a_shared_line() {
    let source = "tauri::generate_handler![\n\
                  a::first,\n\
                  secrets::secrets_get, history::history_suggest,\n\
                  b::last // trailing note, c::not_a_command\n\
                  ]";
    assert_eq!(
        registered(source),
        ["first", "secrets_get", "history_suggest", "last"]
    );
}

/// No MVP build serves the in-app chat's keychain, model proxy
/// or provider ping over IPC. The real-app refusal is `real_app_ipc.rs`; this
/// is the lock every test run reads.
#[test]
fn the_in_app_chat_commands_are_not_served() {
    let root = crate_root();
    let registered = registered(&read(&root.join("src/lib.rs")));
    let defined = command_fns(&root.join("src"));

    // Control: the scan sees each of them, so an empty result below means
    // "left out", not "never looked".
    let unseen: Vec<&&str> = CHAT_ONLY_UNSERVED
        .iter()
        .filter(|c| !defined.contains(**c))
        .collect();
    assert!(
        unseen.is_empty(),
        "{unseen:?} are not defined in this crate any more; drop them from \
         CHAT_ONLY_UNSERVED"
    );
    let unlisted: Vec<&String> = defined
        .iter()
        .filter(|c| chat_only(c) && !CHAT_ONLY_UNSERVED.contains(&c.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "{unlisted:?} belong to the chat's command family; name them in \
         CHAT_ONLY_UNSERVED"
    );

    let served: Vec<&String> = registered.iter().filter(|c| chat_only(c)).collect();
    assert!(
        served.is_empty(),
        "the shipped handler serves {served:?}, so any webview can reach the \
         keychain or a direct model call"
    );
}

/// The Pairing panel's address choices fall back to typing on any failure, so
/// an unregistered lookup would look like a machine with no network.
#[test]
fn the_pairing_address_lookup_is_registered() {
    let registered = registered(&read(&crate_root().join("src/lib.rs")));
    assert!(
        registered.iter().any(|c| c == "remote_link_addresses"),
        "{registered:?}"
    );
}

#[test]
fn the_shipped_handler_holds_what_the_desktop_and_the_phone_call_and_names_the_rest() {
    let root = crate_root();
    let registered: BTreeSet<String> = registered(&read(&root.join("src/lib.rs")))
        .into_iter()
        .collect();
    let phone_defined = command_fns(&root.join("../../mobile/src-tauri/src"));
    let defined = command_fns(&root.join("src"));
    let required = required(&root, &phone_defined);
    let named: BTreeSet<String> = NO_CALLER_YET.iter().map(|s| (*s).to_owned()).collect();

    // Recovery is local to each host. Its shared names must not subtract
    // the desktop obligation, even if a desktop definition is deleted.
    let shared: BTreeSet<String> = HOST_LOCAL_RECOVERY
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(
        defined
            .intersection(&phone_defined)
            .cloned()
            .collect::<BTreeSet<_>>(),
        shared,
        "only host-local recovery commands may share names"
    );
    let phone_registered: BTreeSet<String> =
        self::registered(&read(&root.join("../../mobile/src-tauri/src/lib.rs")))
            .into_iter()
            .collect();
    for command in HOST_LOCAL_RECOVERY {
        assert!(
            required.contains(command),
            "desktop obligation lost: {command}"
        );
        assert!(
            registered.contains(command),
            "desktop recovery not registered: {command}"
        );
        assert!(
            phone_registered.contains(command),
            "phone recovery not registered: {command}"
        );
    }
    assert!(
        required.contains("pty_write") && required.contains("pty_open"),
        "the frontend scan reads no typing commands, so it proves nothing"
    );
    assert!(
        !phone_defined.is_empty(),
        "the phone-crate scan found no commands, so it subtracts nothing and \
         every phone-served name would read as missing here"
    );
    assert_eq!(
        (
            required.difference(&registered).collect::<Vec<_>>(),
            registered
                .difference(&required)
                .filter(|c| !named.contains(*c))
                .collect::<Vec<_>>(),
            named.difference(&registered).collect::<Vec<_>>(),
            NOT_A_TAURI_COMMAND
                .iter()
                .filter(|c| registered.contains(**c))
                .collect::<Vec<_>>(),
        ),
        (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        "left: called but not shipped; middle: shipped with no caller and not \
         named in NO_CALLER_YET; right: named there but no longer shipped; \
         last: excluded as no command of ours yet registered as one"
    );
}
