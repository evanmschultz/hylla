//! The suites never take the developer's front app, and the launch wrapper
//! never damages the binary it wraps.
//!
//! A suite that runs the app binary as the APP must start it through
//! `background::launch`. The others exec it directly, and each is listed below
//! with why that is safe: measured under `lsappinfo listen +all`, none of them
//! registered an app with LaunchServices, so there was nothing to activate.
//!
//! A suite that launches in the background runs no other program itself but
//! its own test binary (a copy of it, in another build dir): every
//! `Command::new` there takes its program through `background::this_suite`,
//! which panics unless the file is this test binary byte for byte. The text is
//! what this scan reads; the bytes are what `this_suite` checks, so a suite
//! that names the app there is refused when it runs.

mod background;

use std::path::{Path, PathBuf};

/// Built from pieces so this file does not match its own scan.
const APP_BIN: &str = concat!("CARGO_BIN_EXE_", "hylla-app");
const LAUNCH: &str = "background::launch(";
const DIRECT: &str = concat!("Command::", "new(");
const OWN_BINARY: &str = concat!("background::", "this_suite(");

fn forwarded_policy(input: impl std::io::Read) -> String {
    let mut out = Vec::new();
    background::forward_native_policy(input, &mut out).expect("write diagnostics");
    String::from_utf8(out).expect("diagnostics are ASCII")
}

#[test]
fn native_policy_forwarding_accepts_only_known_records() {
    let records = [
        "focus: native-policy position=hold-before-run requested=Prohibited main_thread=true thread=ThreadId(1) before=Ok(ReadBack { policy: 0, menu_items: None })",
        "focus: native-policy position=release-in-setup requested=Regular accepted=false main_thread=true is_running=false immediate=Ok(ReadBack { policy: 2, menu_items: Some(6) })",
        "focus: native-policy position=run-ready identifier=app.hylla.test.bg-proof-123-0 main_thread=true read=Ok(ReadBack { policy: 0, menu_items: Some(6) })",
        "focus: native-policy position=hold-before-run requested=Prohibited main_thread=false thread=ThreadId(19) before=Err(\"AppKit is read only on the main thread\")",
        "focus: native-policy position=release-in-setup requested=Regular accepted=true main_thread=true is_running=true immediate=Err(\"AppKit has no NSApplication\")",
        "focus: native-policy position=run-ready identifier=app.hylla.test.proof main_thread=true read=Err(\"NSApplication has no shared application\")",
        "focus: native-policy position=release-retry attempt=1 requested=Regular main_thread=true thread=ThreadId(1) before=Ok(ReadBack { policy: 2, menu_items: Some(6) })",
        "focus: native-policy position=release-retry attempt=39 requested=Regular accepted=true main_thread=true is_running=true immediate=Ok(ReadBack { policy: 0, menu_items: Some(6) })",
    ];
    // No newline on the last record: a process may exit without one.
    let input = format!("unrelated private output\n{}", records.join("\n"));
    assert_eq!(
        forwarded_policy(input.as_bytes()),
        format!("{}\n", records.join("\n"))
    );
    // The grammar does not depend on the reader's chunk boundaries.
    struct OneByte<'a>(&'a [u8]);
    impl std::io::Read for OneByte<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = out.len().min(1);
            std::io::Read::read(&mut self.0, &mut out[..n])
        }
    }
    assert_eq!(
        forwarded_policy(OneByte(input.as_bytes())),
        format!("{}\n", records.join("\n"))
    );
}

#[test]
fn native_policy_forwarding_rejects_unrelated_and_malformed_content() {
    let valid = "focus: native-policy position=release-in-setup requested=Regular accepted=true main_thread=true is_running=false immediate=Ok(ReadBack { policy: 0, menu_items: Some(6) })";
    for bad in [
        "secret".to_owned(),
        format!("prefix {valid}"),
        format!("{valid} private suffix"),
        valid.replace("release-in-setup", "unknown-position"),
        valid.replace("release-in-setup", "release-retry"),
        valid.replace("release-in-setup", "release-retry attempt=0"),
        valid.replace("release-in-setup", "release-retry attempt=SECRET"),
        valid.replace("release-in-setup", "release-retry attempt=+01"),
        valid.replace("release-in-setup", "release-retry attempt=007"),
        valid.replace("Regular", "Unknown"),
        valid.replace("accepted=true", "accepted=1"),
        valid.replace("main_thread=true", "main_thread=yes"),
        valid.replace("is_running=false", "is_running=no"),
        valid.replace("policy: 0", "policy: SECRET"),
        valid.replace("Some(6)", "Some(6) SECRET"),
        valid.replace("Ok(ReadBack { policy: 0, menu_items: Some(6) })", "Err(\"SECRET\")"),
        "focus: native-policy position=run-ready identifier=app.hylla.test.\u{1b} main_thread=true read=Ok(ReadBack { policy: 0, menu_items: None })".to_owned(),
        "focus: native-policy position=hold-before-run requested=Prohibited main_thread=true thread=ThreadId(secret) before=Ok(ReadBack { policy: 0, menu_items: None })".to_owned(),
    ] {
        assert_eq!(forwarded_policy(bad.as_bytes()), "", "{bad:?}");
    }
    assert_eq!(forwarded_policy(&b"\xff\xfe\n"[..]), "");
}

#[test]
fn native_policy_forwarding_reports_overflow_without_content() {
    let want = "native-policy forwarding: overflow; diagnostics incomplete\n";
    // An overlong line and many short lines exercise both bounds.
    assert_eq!(forwarded_policy(vec![b'x'; 1025].as_slice()), want);
    assert_eq!(
        forwarded_policy(vec![b'\n'; 1024 * 1024 + 1].as_slice()),
        want
    );
    assert_eq!(forwarded_policy(vec![b'x'; 1024].as_slice()), "");
    assert_eq!(forwarded_policy(vec![b'\n'; 1024 * 1024].as_slice()), "");
}

#[test]
fn native_policy_forwarding_reports_read_error_without_content() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("PRIVATE PATH AND CONTENT"))
        }
    }
    assert_eq!(
        forwarded_policy(Broken),
        "native-policy forwarding: read-error; diagnostics incomplete\n"
    );
    let record = "focus: native-policy position=run-ready identifier=app.hylla.test.proof main_thread=true read=Ok(ReadBack { policy: 0, menu_items: None })\n";
    let partial = std::io::Read::chain(record.as_bytes(), Broken);
    assert_eq!(
        forwarded_policy(partial),
        format!("{record}native-policy forwarding: read-error; diagnostics incomplete\n")
    );
}

#[test]
fn native_policy_forwarding_returns_write_errors_without_panicking() {
    struct Broken;
    impl std::io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let record = b"focus: native-policy position=run-ready identifier=app.hylla.test.proof main_thread=true read=Ok(ReadBack { policy: 0, menu_items: None })\n";
    assert_eq!(
        background::forward_native_policy(&record[..], &mut Broken)
            .expect_err("broken runner pipe")
            .kind(),
        std::io::ErrorKind::BrokenPipe
    );
}

/// The helper runs `ps` by its full path, never as found through `PATH`: a
/// suite's `PATH` may lead to another `ps`, and its table decides which
/// processes a test treats as its own.
#[test]
fn the_helper_runs_ps_by_its_full_path() {
    let source =
        std::fs::read_to_string(background::manifest_dir().join("tests/background/mod.rs"))
            .expect("background helper source");
    let bare = format!("{DIRECT}\"ps\")");
    let lines: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(&bare))
        .map(|(at, _)| at + 1)
        .collect();
    assert!(
        lines.is_empty(),
        "tests/background/mod.rs runs `ps` through PATH at lines {lines:?}"
    );
}

#[test]
fn native_policy_forwarding_precedes_cleanup_after_stop() {
    let source =
        std::fs::read_to_string(background::manifest_dir().join("tests/background/mod.rs"))
            .expect("background helper source");
    let (_, teardown) = source
        .split_once("impl Drop for Reaped {")
        .expect("drop impl");
    let stop = teardown.find("self.stop();").expect("stop child");
    let forward = teardown
        .find("forward_native_policy(input, &mut output)")
        .expect("forward records");
    let cleanup = teardown
        .find("forget_bundle_state(&self.home, id)")
        .expect("bundle cleanup");
    let remove = teardown
        .find("std::fs::remove_file(log)")
        .expect("remove log");
    assert!(stop < forward && forward < cleanup && cleanup < remove);
}
const COMMAND_AS: &str = concat!("Command ", "as ");

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The names `name` is given in `text`: `name as X` (an import or re-export
/// renamed, grouped or not), and `type X = …name;`.
fn renames_of(text: &str, name: &str) -> Vec<String> {
    let mut names = Vec::new();
    let renamed = format!("{name} as ");
    for (at, m) in text.match_indices(&renamed) {
        if text[..at].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let new: String = text[at + m.len()..]
            .chars()
            .take_while(|c| is_ident(*c))
            .collect();
        if !new.is_empty() {
            names.push(new);
        }
    }
    for line in text.lines() {
        let line = line.trim_start();
        let Some(rest) = line
            .strip_prefix("type ")
            .or_else(|| line.strip_prefix("pub type "))
            .or_else(|| line.strip_prefix("pub(crate) type "))
        else {
            continue;
        };
        let Some((new, target)) = rest.split_once('=') else {
            continue;
        };
        let target = target.trim().trim_end_matches(';').trim_end();
        if target == name || target.ends_with(&format!("::{name}")) {
            names.push(new.trim().to_owned());
        }
    }
    names
}

/// Every other name `files` give `Command`, in any of them: a suite's own, and
/// one a shared module declares (`pub use …::Command as Proc;`), which every
/// suite using that module may call by it, renamed again or not. Any rename
/// counts, whichever module it names, `std::process::Command` or tokio's, and
/// it counts in every suite: one too many makes the scan stricter, one too few
/// lets the app run unseen.
fn command_aliases(files: &[(String, String)]) -> Vec<String> {
    let mut names = vec!["Command".to_owned()];
    let mut next = 0;
    while next < names.len() {
        let name = names[next].clone();
        next += 1;
        for (_, text) in files {
            for new in renames_of(text, &name) {
                if !names.contains(&new) {
                    names.push(new);
                }
            }
        }
    }
    names.remove(0);
    names
}

/// The line of each `Command::new(`, or the same call under one of `aliases`
/// ([`command_aliases`]), in `text` whose program is not taken through
/// [`OWN_BINARY`].
fn foreign_execs(text: &str, aliases: &[String]) -> Vec<usize> {
    let mut calls: Vec<(usize, usize)> = text
        .match_indices(DIRECT)
        .map(|(at, m)| (at, m.len()))
        .collect();
    for alias in aliases {
        let call = format!("{alias}::new(");
        calls.extend(
            text.match_indices(&call)
                .filter(|(at, _)| !text[..*at].chars().next_back().is_some_and(is_ident))
                .map(|(at, m)| (at, m.len())),
        );
    }
    let mut lines: Vec<usize> = calls
        .into_iter()
        .filter(|(at, len)| !text[at + len..].trim_start().starts_with(OWN_BINARY))
        .map(|(at, _)| text[..at].matches('\n').count() + 1)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// Suites that run the app's event loop, so they must launch in the background.
const IN_BACKGROUND: &[&str] = &[
    "background_exit.rs",
    "background_policy.rs",
    "setup_refusal.rs",
    "startup_migration.rs",
];

/// Suites that name the binary but never start its event loop: they exec it
/// in a mode that exits first, or only read its bytes.
const HEADLESS: &[(&str, &str)] = &[
    (
        "app_gate.rs",
        "the `lagom-gate` argv, answered in `main` over stdio",
    ),
    (
        "app_serve.rs",
        "the `serve` argv: the MCP server over stdio",
    ),
    ("cli_command.rs", "linked as `hylla`: the CLI, which exits"),
    (
        "log_refusal.rs",
        "refuses before `tauri::Builder`, dialog `none`",
    ),
    (
        "desktop_settings_refusal.rs",
        "refuses before `tauri::Builder`, dialog `none` or `record`",
    ),
    (
        "startup_state_refusal.rs",
        "refuses before `tauri::Builder`, dialog `none`",
    ),
    (
        "test_process_refusal.rs",
        "a test-marked launch refuses before `tauri::Builder` with no dialog",
    ),
    (
        "real_app_private_webkit_call.rs",
        "reads the binary's bytes to find a selector; never runs it",
    ),
    (
        "comment_fault_feature.rs",
        "reads the binary's bytes to find fault event names; never runs it",
    ),
];

/// Every rule a suite breaks, naming the file.
fn violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    let aliases = command_aliases(files);
    for (name, text) in files {
        if !text.contains(APP_BIN) {
            continue;
        }
        let headless = HEADLESS.iter().any(|(listed, _)| listed == name);
        let background = IN_BACKGROUND.contains(&name.as_str());
        if background {
            if !text.contains(LAUNCH) {
                found.push(format!(
                    "{name}: listed as launching in the background, never calls {LAUNCH}"
                ));
            }
            for line in foreign_execs(text, &aliases) {
                found.push(format!(
                    "{name}:{line}: launches in the background yet calls {DIRECT} on a program \
                     not taken through {OWN_BINARY}: the app goes through {LAUNCH}, and only \
                     this suite's own binary runs directly"
                ));
            }
        } else if !headless {
            found.push(format!(
                "{name} runs the app binary but is in neither list: launch it through \
                 {LAUNCH}, or measure that it never starts the event loop and list it as headless"
            ));
        }
    }
    for listed in IN_BACKGROUND
        .iter()
        .copied()
        .chain(HEADLESS.iter().map(|(name, _)| *name))
    {
        let present = files
            .iter()
            .any(|(name, text)| name == listed && text.contains(APP_BIN));
        if !present {
            found.push(format!(
                "{listed}: listed, but no suite of that name runs the app binary"
            ));
        }
    }
    found
}

/// Every `.rs` under `tests/`, named by its path below it with `/`: the suites
/// at the top and in the one program `it/` (named as if at the top), and the
/// shared modules they declare (`background/mod.rs`), whose names for
/// `Command` reach every suite using them.
fn suites() -> Vec<(String, String)> {
    let top = Path::new(hylla_config::source_root::test_package_dir_str()).join("tests");
    let mut files = Vec::new();
    let mut dirs = vec![top.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("read a tests/ dir") {
            let path: PathBuf = entry.expect("a tests/ entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path
                    .strip_prefix(top.join("it"))
                    .or_else(|_| path.strip_prefix(&top))
                    .expect("a path under tests/")
                    .components()
                    .map(|c| c.as_os_str().to_str().expect("a utf-8 name"))
                    .collect::<Vec<_>>()
                    .join("/");
                let text = std::fs::read_to_string(&path).expect("read a suite");
                files.push((name, text));
            }
        }
    }
    files
}

#[test]
fn no_suite_execs_the_app_where_it_could_take_the_front() {
    let files = suites();
    assert!(
        files.iter().filter(|(_, t)| t.contains(APP_BIN)).count() >= 9,
        "the scan found too few suites to be reading tests/: {:?}",
        files.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    let found = violations(&files);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_scan_fires_on_a_suite_that_execs_the_app_directly() {
    let mut files = suites();
    let direct = format!("let c = {DIRECT}env!(\"{APP_BIN}\"));");
    files.push(("new_window_suite.rs".to_owned(), direct.clone()));
    let found = violations(&files);
    assert!(
        found.iter().any(|v| v.starts_with("new_window_suite.rs")),
        "an unlisted direct exec passed: {found:#?}"
    );

    let mut files = suites();
    for (name, text) in &mut files {
        if name == "startup_migration.rs" {
            text.push_str(&direct);
        }
    }
    let found = violations(&files);
    assert!(
        found.iter().any(|v| v.starts_with("startup_migration.rs")),
        "a background suite that also execs directly passed: {found:#?}"
    );

    // The app named by a binding, and a named program: neither is the suite's own.
    for exec in [
        format!("let bin = env!(\"{APP_BIN}\");\nlet c = {DIRECT}bin);"),
        format!("let c = std::process::{DIRECT}\"open\");"),
    ] {
        let mut files = suites();
        for (name, text) in &mut files {
            if name == "background_exit.rs" {
                text.push_str(&exec);
            }
        }
        let found = violations(&files);
        assert!(
            found.iter().any(|v| v.starts_with("background_exit.rs:")),
            "a background suite running {exec:?} passed: {found:#?}"
        );
    }
}

/// `Command` under another name is still `Command`: an import renamed with
/// `as`, std's or tokio's, or a type alias, runs the app as directly as the
/// plain name does. The renamed one taking this suite's own binary passes.
#[test]
fn the_scan_fires_on_command_under_another_name() {
    for exec in [
        format!("use std::process::{COMMAND_AS}Run;\nlet c = Run::new(bin);"),
        format!("use std::process::{{Stdio, {COMMAND_AS}Run}};\nlet c = Run::new(bin);"),
        format!("use tokio::process::{COMMAND_AS}Spawn;\nlet c = Spawn::new(bin);"),
        "type Run = std::process::Command;\nlet c = Run::new(bin);".to_owned(),
    ] {
        let mut files = suites();
        for (name, text) in &mut files {
            if name == "background_exit.rs" {
                text.push_str(&exec);
            }
        }
        let found = violations(&files);
        assert!(
            found.iter().any(|v| v.starts_with("background_exit.rs:")),
            "a background suite running {exec:?} passed: {found:#?}"
        );
    }
    let own = format!(
        "use std::process::{COMMAND_AS}Run;\nlet a = Run::new(background::this_suite(&me));\n"
    );
    assert_eq!(execs_alone(&own), Vec::<usize>::new(), "{own}");
    // A name that only ends in an alias is another type.
    let other = format!("use std::process::{COMMAND_AS}Run;\nlet a = ReRun::new(bin);\n");
    assert_eq!(execs_alone(&other), Vec::<usize>::new(), "{other}");
}

/// [`foreign_execs`] in `text` read as the only file there is.
fn execs_alone(text: &str) -> Vec<usize> {
    let files = [("alone.rs".to_owned(), text.to_owned())];
    foreign_execs(text, &command_aliases(&files))
}

/// A name given to `Command` in a shared module (`tests/background/mod.rs`,
/// which every background suite declares) reaches each suite that uses it,
/// through the module path, a `use` of it, or a further rename or alias.
#[test]
fn the_scan_fires_on_command_renamed_in_a_shared_module() {
    let shared = "background/mod.rs";
    assert!(
        suites().iter().any(|(name, _)| name == shared),
        "the scan does not read the shared module {shared}"
    );
    for (declared, exec) in [
        (
            format!("pub use std::process::{COMMAND_AS}Proc;\n"),
            "let c = background::Proc::new(bin);".to_owned(),
        ),
        (
            format!("pub use std::process::{COMMAND_AS}Proc;\n"),
            "use background::Proc;\nlet c = Proc::new(bin);".to_owned(),
        ),
        (
            format!("pub use std::process::{COMMAND_AS}Proc;\n"),
            "use background::Proc as Run;\nlet c = Run::new(bin);".to_owned(),
        ),
        (
            "pub type Proc = std::process::Command;\n".to_owned(),
            "type Run = background::Proc;\nlet c = Run::new(bin);".to_owned(),
        ),
    ] {
        let mut files = suites();
        if !files.iter().any(|(name, _)| name == shared) {
            files.push((shared.to_owned(), String::new()));
        }
        for (name, text) in &mut files {
            if name == shared {
                text.push_str(&declared);
            }
            if name == "background_exit.rs" {
                text.push_str(&exec);
            }
        }
        let found = violations(&files);
        assert!(
            found.iter().any(|v| v.starts_with("background_exit.rs:")),
            "{shared} declaring {declared:?}, a background suite running {exec:?} passed: \
             {found:#?}"
        );
    }
}

/// A background suite running its own binary through `this_suite` passes the
/// scan, however rustfmt lays the call out; one that also runs anything else
/// is caught at that line alone.
#[test]
fn the_scan_passes_a_suite_that_runs_its_own_binary() {
    let own = format!(
        "background::launch(env!(\"{APP_BIN}\"));\n\
         let a = {DIRECT}background::this_suite(&suite));\n\
         let b = std::process::{DIRECT}\n    background::this_suite(other))\n    .output();\n"
    );
    let mut files = suites();
    for (name, text) in &mut files {
        if name == "background_exit.rs" {
            *text = own.clone();
        }
    }
    let found = violations(&files);
    assert!(found.is_empty(), "{found:#?}");
    assert_eq!(execs_alone(&own), Vec::<usize>::new());
    let mixed = format!("{own}let c = {DIRECT}bin);\n");
    assert_eq!(execs_alone(&mixed), [6], "{mixed}");
}

/// What the scan cannot read, `this_suite` checks when it runs: this test
/// binary and a copy of it pass; any other file, the app among them, panics.
#[test]
fn this_suite_takes_only_this_test_binary() {
    let me = std::env::current_exe().expect("this test binary");
    assert_eq!(background::this_suite(&me), me.as_path());
    let dir = tempfile::tempdir().expect("tempdir");
    let copy = dir.path().join("copy-of-this-suite");
    std::fs::copy(&me, &copy).expect("copy this test binary");
    assert_eq!(background::this_suite(&copy), copy.as_path());

    let (other, _) = fake_binary(dir.path());
    let mut bytes = std::fs::read(&me).expect("read this test binary");
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let altered = dir.path().join("altered");
    std::fs::write(&altered, &bytes).expect("write an altered copy");
    for wrong in [other, altered, dir.path().join("missing")] {
        let refused = std::panic::catch_unwind(|| {
            background::this_suite(&wrong);
        });
        assert!(refused.is_err(), "{} passed as this suite", wrong.display());
    }
}

/// `lsappinfo info -only pid` before macOS 27: one quoted key per line.
const INFO_QUOTED: &str = "\"pid\"=46702\n";

/// The same query on macOS 27.0.1, byte for byte as the gate captured it: the
/// whole record with every field but the pid NULL, and the key unquoted.
const INFO_NULL_FIELDS: &str = "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n    bundle path=[ NULL ] \n    executable path=[ NULL ] \n    pid = 61195 !cgsConnection !signalled type=[ NULL ]  flavor=[ NULL ]  Version=[ NULL ]  Arch=!!none \n\n";

/// The full record `lsappinfo info` prints, whose `token=[… pid=…]` names a pid
/// that is not the field.
const INFO_FULL: &str = "\"Finder\" ASN:0x0-0x42042: \n    bundleID=\"com.apple.finder\"\n    pid = 1746 token=[sess=100016 pid=9 uid:501,501,501 g:20,20 pV:4522] type=\"Foreground\" flavor=3 Arch=ARM64 \n";

/// The runner, not the compiler, names the package dir, so a test run from an archive on
/// another checkout reaches that checkout's files (the real-app tier on main's prebuilt tests).
#[test]
fn the_package_dir_is_the_one_the_runner_names() {
    let dir = background::manifest_dir();
    assert!(dir.join("Cargo.toml").is_file(), "{}", dir.display());
    assert!(
        dir.join("tests/background/mod.rs").is_file(),
        "{}",
        dir.display()
    );
}

#[test]
fn the_pid_is_read_from_every_lsappinfo_form() {
    assert_eq!(background::pid_from_info(INFO_QUOTED), Some(46702));
    assert_eq!(background::pid_from_info(INFO_NULL_FIELDS), Some(61195));
    assert_eq!(background::pid_from_info(INFO_FULL), Some(1746));
}

#[test]
fn no_pid_field_is_no_pid() {
    for info in [
        "",
        "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n",
        "    pid = [ NULL ] \n",
        "    token=[sess=1 pid=9]\n",
        "    pidfile = 12\n",
    ] {
        assert_eq!(background::pid_from_info(info), None, "{info:?}");
    }
}

/// An ASN that `lsappinfo find` lists before its app has a pid, or after it
/// quit, is an app not running (yet, or any more), never a failure: hosted CI
/// read `"pid"=[ NULL ]` for one, and macOS 27 prints nothing for a gone ASN.
/// Output that names no pid field at all is a layout this reader does not know.
#[test]
fn a_listed_app_with_no_pid_yet_is_not_running() {
    assert_eq!(
        background::listed_pid("\"pid\"=[ NULL ]\n"),
        Ok(None),
        "the hosted CI form"
    );
    assert_eq!(background::listed_pid("    pid = [ NULL ] \n"), Ok(None));
    assert_eq!(background::listed_pid(""), Ok(None), "macOS 27, gone");
    assert_eq!(background::listed_pid(INFO_QUOTED), Ok(Some(46702)));
    assert_eq!(background::listed_pid(INFO_NULL_FIELDS), Ok(Some(61195)));
    for unknown in [
        "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n",
        "    pid = banana\n",
        "    pidfile = 12\n",
    ] {
        assert!(
            background::listed_pid(unknown).is_err(),
            "{unknown:?} read as a known layout"
        );
    }
}

/// LaunchServices lists a quit app under its id, pid and all, for a moment
/// after the process is gone. Before a launch, such a pid is an app that
/// already quit: neither one to end nor a stranger to refuse for. Only a
/// running pid that runs something other than the wrapper is refused.
#[test]
fn a_launch_passes_a_listed_app_that_already_quit() {
    // 40 quit; 41 runs from the wrapper; 42 runs something else.
    let alive = |pid| pid != 40;
    assert_eq!(
        background::leftovers(vec![40], &[], &alive),
        Ok(vec![]),
        "a quit app read as a stranger"
    );
    assert_eq!(
        background::leftovers(vec![40, 41], &[41], &alive),
        Ok(vec![41])
    );
    assert_eq!(
        background::leftovers(vec![40, 41, 42], &[41], &alive),
        Err(vec![42])
    );
    assert_eq!(
        background::still_running(vec![40, 41, 42], &alive),
        vec![41, 42]
    );
}

/// A launch's look for its app. Once `open` has ended, LaunchServices may
/// still list the app that ended, pid and all: read as the launch's app, that
/// pid would be watched and signalled after the system gave it to another
/// process. A running pid is the app whether or not `open` has ended.
#[test]
fn a_launch_looks_past_a_listed_app_that_already_ended() {
    use background::Look;
    // 40 ended; 41 and 42 run.
    let alive = |pid| pid != 40;
    assert_eq!(
        background::look(vec![40], &[], true, &alive),
        Look::Gone,
        "an app that ended read as running"
    );
    assert_eq!(background::look(vec![40], &[], false, &alive), Look::NotYet);
    assert_eq!(background::look(vec![], &[], true, &alive), Look::Gone);
    assert_eq!(background::look(vec![], &[], false, &alive), Look::NotYet);
    assert_eq!(
        background::look(vec![40, 41], &[], true, &alive),
        Look::App(41)
    );
    assert_eq!(
        background::look(vec![41], &[], false, &alive),
        Look::App(41)
    );
    assert_eq!(
        background::look(vec![41, 42], &[], false, &alive),
        Look::Many(vec![41, 42])
    );
}

/// A pid the launch ended as a leftover is never its app, even while the
/// system still lists it and it still answers: the launch would watch, and
/// later signal, the old app.
#[test]
fn a_launch_never_takes_a_leftover_it_ended_for_its_app() {
    use background::Look;
    let alive = |_: u32| true;
    assert_eq!(
        background::look(vec![40], &[40], false, &alive),
        Look::NotYet,
        "the ended leftover read as this launch's app"
    );
    assert_eq!(background::look(vec![40], &[40], true, &alive), Look::Gone);
    assert_eq!(
        background::look(vec![40, 41], &[40], false, &alive),
        Look::App(41),
        "the ended leftover read as a second app"
    );
}

/// The process table names a leftover that LaunchServices does not list:
/// it is ended all the same, never passed as nothing there.
#[test]
fn a_leftover_the_system_list_misses_is_still_ended() {
    // 40 quit; 41 runs from the wrapper.
    let alive = |pid| pid != 40;
    assert_eq!(
        background::leftovers(vec![], &[41], &alive),
        Ok(vec![41]),
        "an empty system list hid a live leftover"
    );
    assert_eq!(background::leftovers(vec![40], &[41], &alive), Ok(vec![41]));
    assert_eq!(background::leftovers(vec![], &[40], &alive), Ok(vec![]));
}

/// An older build ran the terminal-session daemon as the app's own
/// executable. The process table names it beside the app, and it is no
/// leftover app: ended, the shells an update must keep would die.
#[test]
fn a_daemon_run_as_the_app_is_no_leftover_app() {
    let exe = "/build/hylla-launch-x.app/Contents/MacOS/hylla-app";
    assert!(background::runs_as_daemon(&format!(
        "{exe} {} serve --socket /data/sessions.sock",
        hylla_sessions::serve::APP_ARG
    )));
    assert!(
        !background::runs_as_daemon(&format!("{exe} /build/hylla-launch-x.home/workspace")),
        "the app read as a daemon"
    );
}

/// A leftover counts as ended only once its pid is gone and the system no
/// longer lists it: an `open` that meets the old app may attach to it.
#[test]
fn a_leftover_is_ended_only_once_gone_and_unlisted() {
    // 40 ended and gone; 41 ended and still alive; 42 runs, not ended.
    let alive = |pid| pid != 40;
    assert_eq!(
        background::not_yet_ended(&[40], vec![40], &alive),
        vec![40],
        "a gone leftover still listed read as ended"
    );
    assert_eq!(
        background::not_yet_ended(&[41], vec![], &alive),
        vec![41],
        "a killed leftover still alive read as ended"
    );
    assert_eq!(
        background::not_yet_ended(&[40], vec![], &alive),
        Vec::<u32>::new()
    );
    assert_eq!(background::not_yet_ended(&[40], vec![42], &alive), vec![42]);
}

/// `open -W` also ends nonzero for an app that ended before it could start
/// watching it, so an app whose own log grew ran, and its launch says it
/// ended; an `open` that failed with the app silent is a failed launch.
#[test]
fn a_nonzero_open_after_the_app_ran_is_a_launch_that_ended() {
    assert!(background::open_ended_well(true, false));
    assert!(
        background::open_ended_well(false, true),
        "open ended nonzero after its app ran, and the launch called it failed"
    );
    assert!(!background::open_ended_well(false, false));
}

/// launchd's own lines from a gate run where a test app died before serving
/// WebDriver, with its neighbours: the reason is read for that job and pid
/// alone.
#[test]
fn the_exit_reason_is_read_for_its_own_job_and_pid() {
    let shown = "\
2026-10-11 02:08:10.098 Df launchd[1:6370bd2] [gui/501/application.app.hylla.test.bg-62850.27492612.27492211.3F4C3E44-0109-43F0-865E-2E5DB1E306B4 [99958]:] exited with exit reason (namespace: 9 code: 0x8) - OS_REASON_EXEC | Gatekeeper policy (Malware) blocked execution, ran for 12888ms
2026-10-11 02:08:10.098 Df launchd[1:6370bd2] [gui/501/application.app.hylla.test.bg-62850.27492612.27492211.3F4C3E44-0109-43F0-865E-2E5DB1E306B4 [99958]:] service state: exited
2026-10-11 02:08:10.241 Df launchd[1:6367c55] [gui/501/application.app.hylla.test.bg-62843.27492499.27492211.EC716863-A88E-4DB8-9FC4-FAC96CEA08CB [99847]:] exited due to SIGTERM | sent by kill[14411], ran for 13055ms
2026-10-11 02:08:10.242 Df launchd[1:6367c55] [pid/99847/com.apple.WebKit.WebContent.F52ABBEA-D7E7-466A-A258-4C98CD6988B2 [10973]:] exited due to exit(0), ran for 4562ms
";
    let gatekeeper = background::exit_lines(shown, "app.hylla.test.bg-62850", 99958);
    assert_eq!(gatekeeper.len(), 1, "{gatekeeper:#?}");
    assert!(gatekeeper[0].contains("Gatekeeper policy (Malware) blocked execution"));
    let term = background::exit_lines(shown, "app.hylla.test.bg-62843", 99847);
    assert_eq!(term.len(), 1, "{term:#?}");
    assert!(term[0].contains("SIGTERM | sent by kill[14411]"));
    // Another job's pid, a prefix of the id, and a child service of the app.
    assert!(background::exit_lines(shown, "app.hylla.test.bg-62850", 99847).is_empty());
    assert!(background::exit_lines(shown, "app.hylla.test.bg-6285", 99958).is_empty());
    assert!(background::exit_lines(shown, "app.hylla.test.bg-62843", 10973).is_empty());
}

/// Lines of a real system log: the second launch of `take-turns`, spawned by
/// launchd and killed by Gatekeeper 173 ms later, and the lines around them.
/// The first launch's spawn line has the form of the second's, with the
/// first's own job label and pid: the capture held none of it. The last four
/// lines are decoys made by hand: the second's pid under another job's label,
/// ended by a TERM and with the exec security-policy reason, and a Gatekeeper kill of
/// a pid that starts with the second's digits.
const GATEKEEPER_KILL_LOG: &str = "\
2026-11-25 05:24:41.444 Df launchd[1:7b10000] [gui/501/application.app.hylla.test.bg-take-turns-ad444260-0.16369771.16369775.CDF0D99D-4309-4B87-8AAC-A91A489CF08B [94195]:] Successfully spawned hylla-app[94195] because launch job demand
2026-11-25 05:24:45.691 Df runningboardd[655:7b13556] [com.apple.runningboard:ttl] [app<application.app.hylla.test.bg-take-turns-ad444260-0.16369771.16369775.CDF0D99D-4309-4B87-8AAC-A91A489CF08B(501)>:94195] termination reported by launchd (2, 15, 15)
2026-11-25 05:24:45.904 Df launchd[1:7b13632] [gui/501/application.app.hylla.test.bg-take-turns-ad444260-0.16369875.16369879.D36BCAD4-F124-41BA-96A6-0277C598B517 [97986]:] xpcproxy spawned with pid 97986
2026-11-25 05:24:45.913 Df launchd[1:7b146c6] [gui/501/application.app.hylla.test.bg-take-turns-ad444260-0.16369875.16369879.D36BCAD4-F124-41BA-96A6-0277C598B517 [97986]:] Successfully spawned hylla-app[97986] because launch job demand
2026-11-25 05:24:46.085 E  syspolicyd[46463:7b04b89] [com.apple.syspolicy:default] Target is not the object that was scanned: (16777249,16369875) != (16777249,16369771), <private>
2026-11-25 05:24:46.085 E  syspolicyd[46463:7b078da] [com.apple.syspolicy.exec:default] Terminating process due to Gatekeeper rejection: 94195, <private>
2026-11-25 05:24:46.085 E  syspolicyd[46463:7b138cc] [com.apple.syspolicy.exec:default] Terminating process due to Gatekeeper rejection: 97986, <private>
2026-11-25 05:24:46.086 Df runningboardd[655:7b13ec3] [com.apple.runningboard:ttl] [app<application.app.hylla.test.bg-take-turns-ad444260-0.16369875.16369879.D36BCAD4-F124-41BA-96A6-0277C598B517(501)>:97986] termination reported by launchd (9, 8, 9)
2026-11-25 05:24:46.200 Df launchd[1:7b14700] [gui/501/application.app.hylla.test.bg-decoy-0.555.556.0A1B2C3D-0000-0000-0000-000000000000 [97986]:] Successfully spawned hylla-app[97986] because launch job demand
2026-11-25 05:24:46.300 Df runningboardd[655:7b13ec4] [com.apple.runningboard:ttl] [app<application.app.hylla.test.bg-decoy-0.555.556.0A1B2C3D-0000-0000-0000-000000000000(501)>:97986] termination reported by launchd (2, 15, 15)
2026-11-25 05:24:46.310 Df runningboardd[655:7b13ec5] [com.apple.runningboard:ttl] [app<application.app.hylla.test.bg-decoy-0.555.556.0A1B2C3D-0000-0000-0000-000000000000(501)>:97986] termination reported by launchd (9, 8, 9)
2026-11-25 05:24:46.320 E  syspolicyd[46463:7b138cd] [com.apple.syspolicy.exec:default] Terminating process due to Gatekeeper rejection: 979860, <private>
";

/// The id the log's launches ran as.
const TAKE_TURNS: &str = "app.hylla.test.bg-take-turns-ad444260-0";

/// The log's lines at `picks`, joined as `log show` prints them.
fn kill_log(picks: &[usize]) -> String {
    let lines: Vec<&str> = GATEKEEPER_KILL_LOG.lines().collect();
    picks.iter().map(|&at| format!("{}\n", lines[at])).collect()
}

/// The log does not always keep launchd's spawn line. Catches: the pid read
/// only from that line, so a kill whose spawn line the log dropped is never
/// seen.
#[test]
fn a_kill_is_read_from_the_termination_line_alone() {
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    let first = background::job_label(TAKE_TURNS, 16369771, 16369775);
    // The log does not always keep launchd's spawn line: runningboardd's
    // termination line names the label, the pid and the reason by itself.
    assert_eq!(
        background::system_end(Ok(kill_log(&[7]).as_str()), &job),
        background::SystemEnd::Killed(97986)
    );
    // The first app's own termination line, a TERM, is an end and no kill.
    assert_eq!(
        background::system_end(Ok(kill_log(&[1]).as_str()), &first),
        background::SystemEnd::NotKilled
    );
    // Gatekeeper's word on a pid no line under the label names proves nothing.
    assert_eq!(
        background::system_end(Ok(kill_log(&[6]).as_str()), &job),
        background::SystemEnd::NotKnown
    );
}

/// The second launch's job, killed by Gatekeeper, reads as killed by the
/// system, by its own pid, with its spawn and end lines. The termination's
/// reason under the label (namespace 9, code 8) is the proof; Gatekeeper's own
/// word names a pid alone and proves nothing by itself. Catches: the kill
/// clause dropped, the label built in another shape, lines of the first launch
/// or of the decoys read as this job's, or syspolicyd's line read as proof.
#[test]
fn a_gatekeeper_kill_of_the_tried_job_reads_as_killed_by_the_system() {
    let lines: Vec<&str> = GATEKEEPER_KILL_LOG.lines().collect();
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    assert!(
        lines[3].contains(&job),
        "{job} is not the label launchd wrote"
    );
    let record = background::job_record(GATEKEEPER_KILL_LOG, &job);
    assert_eq!(record.spawned, [97986]);
    assert_eq!(record.killed, Some(97986));
    assert_eq!(record.lines, [lines[2], lines[3], lines[6], lines[7]]);
    assert_eq!(
        background::system_end(Ok(GATEKEEPER_KILL_LOG), &job),
        background::SystemEnd::Killed(97986)
    );
    assert_eq!(
        background::system_end(Ok(kill_log(&[2, 3, 7]).as_str()), &job),
        background::SystemEnd::Killed(97986),
        "the termination's reason alone did not prove the kill"
    );
    // syspolicyd's line names a pid alone and comes for apps that ended
    // another way too: with no termination under the label it proves nothing.
    assert_eq!(
        background::system_end(Ok(kill_log(&[2, 3, 6]).as_str()), &job),
        background::SystemEnd::NotKnown
    );
    // The first app ended by the test's TERM and syspolicyd named it later:
    // its own termination line wins, on the whole log.
    let first = background::job_label(TAKE_TURNS, 16369771, 16369775);
    assert_eq!(
        background::system_end(Ok(GATEKEEPER_KILL_LOG), &first),
        background::SystemEnd::NotKilled
    );
    let report = background::system_log_report(Ok(GATEKEEPER_KILL_LOG), &job, &[], TAKE_TURNS);
    let (own, others) = report
        .split_once("\nunder other jobs of the id:\n")
        .expect("the first launch's lines are named apart");
    assert_eq!(own, [lines[2], lines[3], lines[6], lines[7]].join("\n"));
    assert_eq!(others, [lines[0], lines[1]].join("\n"));
    let bare = format!(
        "{}2026-11-25 05:24:46.085 E  syspolicyd[46463:7b138cc] [com.apple.syspolicy.exec:default] \
         Terminating process due to Gatekeeper rejection: 97986\n",
        kill_log(&[2, 3])
    );
    assert_eq!(
        background::system_end(Ok(bare.as_str()), &job),
        background::SystemEnd::NotKnown,
        "Gatekeeper's word alone, at the end of its line, was read as proof"
    );
    assert!(
        background::job_record(&bare, &job)
            .lines
            .iter()
            .any(|line| line.ends_with("Gatekeeper rejection: 97986")),
        "the report leaves out Gatekeeper's word at the end of its line"
    );
}

/// A try after a kill runs the same files under the same label, and the read
/// still holds the killed try. The earlier try's kill is never read as the
/// later try's: a second try that ended another way is not killed, and one
/// with no end yet is not known. Catches: the earlier tries' pids not left
/// out, so a real failure of the second try is launched again as a kill.
#[test]
fn an_earlier_trys_kill_is_never_read_as_the_next_trys() {
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    let killed_first = kill_log(&[7]);
    let second_end = |reason: &str| {
        format!(
            "{killed_first}2026-11-25 05:24:48.500 Df runningboardd[655:7b13ec3] \
             [com.apple.runningboard:ttl] [app<{job}D36BCAD4-F124-41BA-96A6-0277C598B517(501)>:98001] \
             termination reported by launchd {reason}\n"
        )
    };
    let crashed = second_end("(2, 11, 11)");
    // The control: read as one try, the first pid's kill is what is found.
    assert_eq!(
        background::system_end(Ok(crashed.as_str()), &job),
        background::SystemEnd::Killed(97986)
    );
    assert_eq!(
        background::system_end_after(Ok(crashed.as_str()), &job, &[97986]),
        background::SystemEnd::NotKilled
    );
    assert_eq!(
        background::job_record_after(&crashed, &job, &[97986]).spawned,
        [98001]
    );
    // The second try's end has not reached the log yet.
    assert_eq!(
        background::system_end_after(Ok(killed_first.as_str()), &job, &[97986]),
        background::SystemEnd::NotKnown
    );
    // A second kill is the second try's own.
    assert_eq!(
        background::system_end_after(Ok(second_end("(9, 8, 9)").as_str()), &job, &[97986]),
        background::SystemEnd::Killed(98001)
    );
    // The report names the second try's own lines, never the first's kill.
    let report = background::system_log_report(Ok(crashed.as_str()), &job, &[97986], TAKE_TURNS);
    assert!(report.contains(":98001]"), "{report}");
    assert!(
        !report.contains("97986"),
        "an earlier try's kill shown as this try's:\n{report}"
    );
    assert_eq!(
        background::system_log_report(Ok(killed_first.as_str()), &job, &[97986], TAKE_TURNS),
        format!("launchd spawned nothing under {job}")
    );
}

/// An app that ran and was ended by a TERM is no kill by the system: the first
/// launch's own lines, and the second's pid ended in another namespace, read
/// as not killed. Catches: any termination read as a kill.
#[test]
fn an_end_by_term_is_no_kill_by_the_system() {
    let first = background::job_label(TAKE_TURNS, 16369771, 16369775);
    let first_only = kill_log(&[0, 1]);
    let record = background::job_record(&first_only, &first);
    assert_eq!(record.spawned, [94195]);
    assert_eq!(record.killed, None);
    assert_eq!(
        background::system_end(Ok(kill_log(&[0, 1]).as_str()), &first),
        background::SystemEnd::NotKilled
    );
    let second = background::job_label(TAKE_TURNS, 16369875, 16369879);
    let termed = format!(
        "{}2026-11-25 05:24:46.086 Df runningboardd[655:7b13ec3] [com.apple.runningboard:ttl] \
         [app<{second}D36BCAD4-F124-41BA-96A6-0277C598B517(501)>:97986] termination reported by \
         launchd (2, 15, 15)\n",
        kill_log(&[2, 3])
    );
    assert_eq!(
        background::system_end(Ok(termed.as_str()), &second),
        background::SystemEnd::NotKilled
    );
}

/// A pid counts only under the tried job's own label: the same pid spawned,
/// ended with the exec security-policy reason or killed under another job never
/// counts, nor a kill of a pid that only starts with its digits, nor a spawn
/// under the same id from another wrapper's files or under an id that is a
/// prefix of it. Catches: a spawn matched by pid or by the id alone, a
/// termination matched without the label, or a Gatekeeper pid matched as a
/// prefix.
#[test]
fn a_pid_under_another_jobs_label_is_ignored() {
    let lines: Vec<&str> = GATEKEEPER_KILL_LOG.lines().collect();
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    // The kill and the decoy spawn, with the tried job's spawn left out.
    assert_eq!(
        background::system_end(Ok(kill_log(&[0, 1, 4, 5, 6, 8, 9, 10, 11]).as_str()), &job),
        background::SystemEnd::NotKnown
    );
    // The tried job's spawn, with only the decoys' ends of its pid.
    let decoys = kill_log(&[2, 3, 8, 9, 10, 11]);
    let record = background::job_record(&decoys, &job);
    assert_eq!(record.spawned, [97986]);
    assert_eq!(record.killed, None, "{:?}", record.lines);
    assert_eq!(record.lines, [lines[2], lines[3]]);
    assert!(!record.ended, "another job's end read as this one's");
    assert_eq!(
        background::system_end(Ok(decoys.as_str()), &job),
        background::SystemEnd::NotKnown
    );
    // Another wrapper's files, and an id that is a prefix of this one.
    for other in [
        background::job_label(TAKE_TURNS, 16369875, 16369876),
        background::job_label("app.hylla.test.bg-take-turns-ad444260", 16369875, 16369879),
    ] {
        assert_eq!(
            background::system_end(Ok(GATEKEEPER_KILL_LOG), &other),
            background::SystemEnd::NotKnown,
            "{other}"
        );
    }
}

/// A read that failed, or that names no spawn, is not known: never a kill, and
/// the report says why. Catches: a failed or empty read taken as a kill or as
/// proof of none, or a report that drops the reason.
#[test]
fn an_empty_or_failed_read_is_not_known() {
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    assert_eq!(
        background::system_end(Ok(""), &job),
        background::SystemEnd::NotKnown
    );
    let why = "log show gave nothing within 15s";
    assert_eq!(
        background::system_end(Err(why), &job),
        background::SystemEnd::NotKnown
    );
    assert_eq!(
        background::system_log_report(Err(why), &job, &[], TAKE_TURNS),
        format!("the system log read failed: {why}")
    );
    assert_eq!(
        background::system_log_report(Ok(""), &job, &[], TAKE_TURNS),
        format!("launchd spawned nothing under {job}")
    );
}

/// A spawn whose end has not reached the log yet proves nothing: it is not
/// known, so the read waits on, and the report says no end came. An exec
/// failure of another reason is an end, and no kill. Catches: a spawn alone
/// read as not killed (the read would stop before the kill lands), the note
/// dropped, or any namespace-9 end read as Gatekeeper's.
#[test]
fn a_spawn_with_no_end_yet_is_not_known_and_another_exec_failure_is_no_kill() {
    let job = background::job_label(TAKE_TURNS, 16369875, 16369879);
    let spawned = kill_log(&[2, 3]);
    let record = background::job_record(&spawned, &job);
    assert_eq!(record.spawned, [97986]);
    assert!(!record.ended);
    assert_eq!(
        background::system_end(Ok(spawned.as_str()), &job),
        background::SystemEnd::NotKnown
    );
    assert!(
        background::system_log_report(Ok(spawned.as_str()), &job, &[], TAKE_TURNS)
            .ends_with("\nno end of it reached the system log within the read"),
        "the report does not say no end came"
    );
    let bad_macho = format!(
        "{spawned}2026-11-25 05:24:46.086 Df runningboardd[655:7b13ec3] \
         [com.apple.runningboard:ttl] [app<{job}D36BCAD4-F124-41BA-96A6-0277C598B517(501)>:97986] \
         termination reported by launchd (9, 1, 9)\n"
    );
    assert_eq!(
        background::system_end(Ok(bad_macho.as_str()), &job),
        background::SystemEnd::NotKilled
    );
}

/// A launch has two more tries after its first kill, one after its second,
/// none after its third. Catches: a try counted twice or not at all, or a
/// count that lets a fourth launch run.
#[test]
fn each_kill_takes_one_try() {
    let left: Vec<u32> = (0..5).map(background::tries_left).collect();
    assert_eq!(left, [2, 1, 0, 0, 0]);
}

/// The two numbers a job label carries are the wrapper folder's file number,
/// then its executable's. Catches: the two swapped, or another file read.
#[cfg(target_os = "macos")]
#[test]
fn a_wrappers_files_are_its_folder_then_its_executable() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = tempfile::tempdir().expect("dir");
    let wrapper = dir.path().join("app.hylla.test.bg-files-1.app");
    let macos = wrapper.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).expect("folders");
    std::fs::write(macos.join("hylla-app"), b"").expect("executable");
    let number = |path: &Path| std::fs::metadata(path).expect("file number").ino();
    assert_eq!(
        background::wrapper_files(&wrapper),
        Ok((number(&wrapper), number(&macos.join("hylla-app"))))
    );
    assert!(background::wrapper_files(&dir.path().join("none.app")).is_err());
}

/// Every case of a launch whose `open` ended with no app: only an `open` that
/// ended well, with the app silent and the system's kill proven, launches
/// again, while tries are left; on the last try it fails. Catches: relaunching
/// an app that ran and ended, relaunching without proof, relaunching after an
/// `open` that failed, never failing after the last try, or a launch that ran
/// and ended read as failed.
#[test]
fn only_a_proven_kill_of_a_silent_app_launches_again() {
    use background::AfterGone::{Fail, LaunchAgain, Return};
    let mut seen = 0;
    for open_ok in [false, true] {
        for wrote in [false, true] {
            for killed in [false, true] {
                for tries_left in 0..=background::RELAUNCHES {
                    let want = match (open_ok, wrote, killed, tries_left) {
                        (false, false, _, _) => Fail,
                        (_, true, _, _) | (true, false, false, _) => Return,
                        (true, false, true, 0) => Fail,
                        (true, false, true, _) => LaunchAgain,
                    };
                    assert_eq!(
                        background::after_gone(open_ok, wrote, killed, tries_left),
                        want,
                        "open ok {open_ok}, the app wrote {wrote}, killed by the system \
                         {killed}, {tries_left} tries left"
                    );
                    seen += 1;
                }
            }
        }
    }
    assert_eq!(seen, 24);
    assert_eq!(
        background::RELAUNCHES,
        2,
        "a launch tries three times at most"
    );
}

/// Only another app blocks a relaunch after a kill: of what runs from the
/// wrapper, its daemon program, a daemon handed over from the earlier launch
/// and an older build's daemon run as the app's executable keep running beside
/// a relaunch by design, and another wrapper's app is not this one's. Catches:
/// the check counting every process in the wrapper's `Contents/MacOS`, as
/// [`background::owned_by`] does, so a relaunch beside a live handed-over
/// daemon panics instead of launching again.
#[test]
fn only_the_wrappers_app_blocks_a_relaunch() {
    let macos = PathBuf::from("/b/app.hylla.test.bg-x-1.app/Contents/MacOS");
    let exe = macos.join("hylla-app");
    let at = |name: &str| macos.join(name).to_string_lossy().into_owned();
    let table = [
        (21, at("hylla-app")),
        (22, at(background::DAEMON_PROGRAM)),
        (23, at(background::DAEMON_PROGRAM)),
        (24, at("hylla-app")),
        (25, at("hylla-app")),
        (
            26,
            "/b/app.hylla.test.bg-x-2.app/Contents/MacOS/hylla-app".to_owned(),
        ),
    ];
    // 23 and 24 are daemons the earlier launch handed over, 24 run as the
    // app's executable; 25 is an older build's daemon run so, never handed.
    let handed = [23, 24];
    let is_daemon = |pid: u32| pid == 25;
    assert_eq!(
        background::apps_from_wrapper(&table, &exe, &handed, is_daemon),
        [21]
    );
    // With the app gone, the daemons alone never block it.
    assert_eq!(
        background::apps_from_wrapper(&table[1..], &exe, &handed, is_daemon),
        Vec::<u32>::new()
    );
    // The control: everything the wrapper's folder runs holds every daemon.
    let (in_folder, _) = background::owned_by(&table[1..], std::slice::from_ref(&macos));
    assert_eq!(in_folder, [22, 23, 24, 25]);
}

/// The daemons the app's log names: the one it started, the one it moved its
/// terminals to, and the one a move finished in after the old one stopped,
/// and nothing from a line that only looks like one.
#[test]
fn the_daemons_the_app_logged_are_read_from_its_own_lines() {
    let log = "\
[INFO] terminal sessions: started daemon pid 4101 on /x/sessions.sock
[INFO] terminal sessions: moved every terminal from pid 4101 to this version's terminal service, pid 4202
[INFO] something about pid 999
[INFO] terminal sessions: started daemon pid  on nothing
[INFO] terminal sessions: the move to this version finished in pid 4303 after the old service stopped (gone)
";
    assert_eq!(background::logged_daemon_pids(log), [4101, 4202, 4303]);
}

/// Only a process running a file under one of the launch's own folders is
/// the launch's, whatever the file is called; a folder whose name merely
/// starts the same, a relative path and pid 1 are never.
#[test]
fn a_daemon_is_ours_only_by_the_folder_it_runs_from() {
    let roots = [
        PathBuf::from("/b/app.hylla.test.bg-x-1.app/Contents/MacOS"),
        PathBuf::from("/private/var/folders/t/qa123"),
    ];
    let candidates = [
        (
            11,
            "/b/app.hylla.test.bg-x-1.app/Contents/MacOS/hylla-sessions".to_owned(),
        ),
        (
            12,
            "/b/app.hylla.test.bg-x-1.app/Contents/MacOS/Hylla".to_owned(),
        ),
        (13, "/private/var/folders/t/qa123/Hylla".to_owned()),
        (14, "/private/var/folders/t/qa1234/Hylla".to_owned()),
        (
            15,
            "/Applications/Hylla.app/Contents/MacOS/hylla-sessions".to_owned(),
        ),
        (16, "Hylla".to_owned()),
        (1, "/private/var/folders/t/qa123/launchd".to_owned()),
        (17, "/private/var/folders/t/qa123".to_owned()),
    ];
    let (ours, theirs) = background::owned_by(&candidates, &roots);
    assert_eq!(ours, [11, 12, 13]);
    assert_eq!(
        theirs.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        [14, 15, 16, 1, 17]
    );
}

/// Held by [`a_process_named_like_the_app_in_a_wrapper_is_found_by_its_path`]
/// as a process of the test's own; returns at once unless asked to hold.
#[test]
fn hold_for_the_reap_check() {
    if std::env::var_os("HYLLA_HOLD_FOR_REAP_CHECK").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// A process of the test's own, named `Hylla` inside a wrapper's folder, is
/// found by that folder; one with the same name in another folder is not.
#[cfg(target_os = "macos")]
#[test]
fn a_process_named_like_the_app_in_a_wrapper_is_found_by_its_path() {
    let dir = tempfile::tempdir().expect("dir");
    let dir = std::fs::canonicalize(dir.path()).expect("canonical");
    let start = |folder: &Path| {
        std::fs::create_dir_all(folder).expect("folder");
        let exe = folder.join("Hylla");
        std::fs::copy(std::env::current_exe().expect("this test"), &exe).expect("copy");
        let child = std::process::Command::new(&exe)
            .args(["--exact", "hold_for_the_reap_check", "--nocapture"])
            .env("HYLLA_HOLD_FOR_REAP_CHECK", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start");
        struct Held(std::process::Child);
        impl Drop for Held {
            fn drop(&mut self) {
                // Best effort: the child is this test's own and may be gone.
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        Held(child)
    };
    let wrapper = dir.join("app.hylla.test.bg-reap-1.app");
    let inside = start(&wrapper.join("Contents/MacOS"));
    let outside = start(&dir.join("elsewhere"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let found = loop {
        let found = background::daemon_pids(&wrapper);
        if !found.is_empty() || std::time::Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(found, [inside.0.id()], "outside is pid {}", outside.0.id());
}

/// `/bin/sleep 30` children of the test's own, killed and reaped however the
/// test ends. Only they are ever signalled here.
#[cfg(target_os = "macos")]
struct Sleepers(Vec<std::process::Child>);

#[cfg(target_os = "macos")]
impl Sleepers {
    fn start(n: usize) -> Self {
        let mut held = Sleepers(Vec::new());
        for _ in 0..n {
            let child = std::process::Command::new("/bin/sleep")
                .arg("30")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("start /bin/sleep");
            held.0.push(child);
        }
        held
    }

    fn pid(&self, i: usize) -> u32 {
        self.0[i].id()
    }

    /// Whether child `i` still runs, read from its own status: no signal.
    fn running(&mut self, i: usize) -> bool {
        matches!(self.0[i].try_wait(), Ok(None))
    }

    /// Waits up to 10 s for child `i` to end, and reaps it.
    fn ended(&mut self, i: usize) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.running(i) {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }
}

#[cfg(target_os = "macos")]
impl Drop for Sleepers {
    fn drop(&mut self) {
        for child in &mut self.0 {
            // Best effort: the child is this test's own and may be gone.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn exit_probe_distinguishes_a_live_child_from_its_reaped_instance() {
    use background::{instance_present, token_of};
    let mut kids = Sleepers::start(2);
    let ended = token_of(kids.pid(0)).expect("first child's birth token");
    let live = token_of(kids.pid(1)).expect("second child's birth token");
    assert!(instance_present(&ended).expect("before exit"));
    kids.0[0].kill().expect("stop owned unreaped child");
    kids.0[0].wait().expect("reap owned child");
    assert!(!instance_present(&ended).expect("after exit"));
    assert!(instance_present(&live).expect("other child remains"));
}

/// The kernel delivers a signal through a token only to the very instance it
/// names. Every end the launcher sends rests on this; a macOS that changes it
/// fails here first. Catches: a token read wrongly (another field as the pid
/// or version), or a `signal_token` that reads any refusal as delivered.
#[cfg(target_os = "macos")]
#[test]
fn the_kernel_signals_only_the_instance_a_token_names() {
    use background::{signal_token, token_of, Signal};
    let mut kids = Sleepers::start(2);
    let (a, b) = (kids.pid(0), kids.pid(1));
    let ta = token_of(a).expect("the first child's token");
    let tb = token_of(b).expect("the second child's token");
    assert_eq!((ta.pid(), tb.pid()), (a, b), "the token names another pid");
    assert_ne!(ta, tb);

    let mut later = ta;
    later.0[7] = later.0[7].wrapping_add(1);
    assert!(
        !signal_token(&later, Signal::Term).expect("a refusal reads as gone"),
        "a token of another instance on the same pid was delivered"
    );
    let mut crossed = ta;
    crossed.0[5] = b;
    assert!(
        !signal_token(&crossed, Signal::Term).expect("a refusal reads as gone"),
        "a token carrying another child's pid was delivered"
    );
    assert!(
        kids.running(0) && kids.running(1),
        "a refused token ended a child"
    );

    assert!(
        signal_token(&ta, Signal::Term).expect("the true token"),
        "the true token was refused"
    );
    assert!(
        kids.ended(0),
        "TERM through the true token did not end the child"
    );
    assert!(
        kids.running(1),
        "TERM to the first child reached the second"
    );
    assert!(
        !signal_token(&ta, Signal::Term).expect("a refusal reads as gone"),
        "the token of a reaped child was delivered"
    );
}

/// A process is captured only when the file it runs lies inside the folder
/// given: a child running `/bin/sleep` is refused against an empty folder of
/// the test's own, and taken against `/bin`, the folder its program is really
/// in. Catches: a capture that skips the path check, or checks it as a string
/// prefix of an unresolved path.
#[cfg(target_os = "macos")]
#[test]
fn a_process_outside_the_shared_folder_is_never_captured() {
    let kids = Sleepers::start(1);
    let pid = kids.pid(0);
    let shared = tempfile::tempdir().expect("an empty shared folder");
    let refused = background::Proc::capture(pid, shared.path())
        .expect_err("a process running /bin/sleep was captured inside an empty folder");
    assert!(refused.contains(&format!("pid {pid}")), "{refused}");
    let found = background::Proc::capture(pid, Path::new("/bin"))
        .expect("a process running /bin/sleep is inside /bin")
        .expect("the child still runs");
    assert_eq!(found.pid, pid);
    assert_eq!(
        found.exe,
        std::fs::canonicalize("/bin/sleep").expect("/bin/sleep")
    );
}

/// An identity is alive only while its own instance runs: a token of another
/// instance on the same pid reads as gone while the child lives, and the
/// child's own reads as gone once it is reaped. Catches: an `alive` that asks
/// only whether the pid exists.
#[cfg(target_os = "macos")]
#[test]
fn an_identity_is_alive_only_while_its_instance_runs() {
    let mut kids = Sleepers::start(1);
    let found = background::Proc::capture(kids.pid(0), Path::new("/bin"))
        .expect("inside /bin")
        .expect("the child still runs");
    assert!(found.alive(), "a live child's identity reads as gone");
    let mut other = found.clone();
    other.token.0[7] = other.token.0[7].wrapping_add(1);
    assert!(!other.alive(), "another instance's identity reads as alive");
    let _ = kids.0[0].kill();
    let _ = kids.0[0].wait();
    assert!(!found.alive(), "a reaped child's identity reads as alive");
}

/// A wrapper whose program, `Contents/MacOS` or `Contents` links outside the
/// shared folder, or into another wrapper inside it, or that is itself a link
/// to another wrapper, gives no key to match a process by, even when the
/// program behind the link is gone; one with no link gives its resolved paths.
/// Catches: a bounds check made on the unresolved path, skipped when the file
/// no longer exists, or satisfied by any place inside the shared folder.
#[cfg(unix)]
#[test]
fn a_wrapper_path_that_links_anywhere_but_its_own_place_is_refused() {
    use std::os::unix::fs::symlink;
    let shared = tempfile::tempdir().expect("a shared folder");
    let outside = tempfile::tempdir().expect("a folder outside it");
    let foreign = outside.path().join("hylla-app");
    std::fs::write(&foreign, b"not a test app").expect("a file outside");
    let wrapper = |n: u32| {
        shared
            .path()
            .join(format!("app.hylla.test.bg-bound-{n}.app"))
    };

    let program = wrapper(1);
    std::fs::create_dir_all(program.join("Contents/MacOS")).expect("the wrapper");
    symlink(foreign, program.join("Contents/MacOS/hylla-app")).expect("a linked program");
    let refused = background::wrapper_bounds(&program, shared.path())
        .expect_err("a program linked outside was taken as a key");
    assert!(refused.contains("not to its own place"), "{refused}");

    let folder = wrapper(2);
    std::fs::create_dir_all(folder.join("Contents")).expect("the wrapper");
    symlink(outside.path(), folder.join("Contents/MacOS")).expect("a linked folder");
    background::wrapper_bounds(&folder, shared.path())
        .expect_err("a Contents/MacOS linked outside was taken as a key");

    let gone = wrapper(3);
    std::fs::create_dir_all(&gone).expect("the wrapper");
    symlink(outside.path(), gone.join("Contents")).expect("a linked Contents");
    background::wrapper_bounds(&gone, shared.path())
        .expect_err("a gone program behind a link outside was taken as a key");

    let own = wrapper(4);
    std::fs::create_dir_all(own.join("Contents/MacOS")).expect("the wrapper");
    std::fs::write(own.join("Contents/MacOS/hylla-app"), b"a test app").expect("its program");
    let keys = background::wrapper_bounds(&own, shared.path()).expect("a wrapper wholly inside");
    let real = std::fs::canonicalize(own.join("Contents/MacOS/hylla-app")).expect("resolves");
    assert_eq!(keys.exe, real);
    assert_eq!(keys.macos, real.parent().expect("its folder"));

    // Another test's wrapper is inside the shared folder too, and is as
    // foreign as anything outside it: a link into it gives no key either.
    let borrowed = wrapper(5);
    std::fs::create_dir_all(borrowed.join("Contents")).expect("the wrapper");
    symlink(own.join("Contents/MacOS"), borrowed.join("Contents/MacOS"))
        .expect("a folder linked into another wrapper");
    background::wrapper_bounds(&borrowed, shared.path())
        .expect_err("a Contents/MacOS linked into another wrapper was taken as a key");

    let lent = wrapper(6);
    std::fs::create_dir_all(lent.join("Contents/MacOS")).expect("the wrapper");
    symlink(
        own.join("Contents/MacOS/hylla-app"),
        lent.join("Contents/MacOS/hylla-app"),
    )
    .expect("a program linked into another wrapper");
    background::wrapper_bounds(&lent, shared.path())
        .expect_err("a program linked into another wrapper was taken as a key");

    let whole = wrapper(7);
    symlink(&own, &whole).expect("a wrapper that is a link to another wrapper");
    background::wrapper_bounds(&whole, shared.path())
        .expect_err("a wrapper linked to another wrapper was taken as a key");
}

fn fake_binary(dir: &Path) -> (PathBuf, Vec<u8>) {
    let bin = dir.join("hylla-app");
    let bytes: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&bin, &bytes).expect("write a fake binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    std::fs::write(dir.join(background::DAEMON_PROGRAM), b"the daemon")
        .expect("write a fake daemon program");
    (bin, bytes)
}

/// A wrapper is laid out as the bundle is: the daemon's own program beside
/// the app's executable, a file of its own, so the app's terminals start.
#[test]
fn a_wrapper_carries_the_daemon_program_beside_the_app() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, _) = fake_binary(dir.path());
    let wrapper = background::wrap_in(&bin, dir.path(), "app.hylla.test.bg-daemon");
    let program = wrapper
        .join("Contents/MacOS")
        .join(background::DAEMON_PROGRAM);
    assert_eq!(
        std::fs::read(&program).expect("the wrapped daemon program"),
        b"the daemon"
    );
    std::fs::remove_file(dir.path().join(background::DAEMON_PROGRAM)).expect("remove");
    let refused = std::panic::catch_unwind(|| {
        background::wrap_in(&bin, dir.path(), "app.hylla.test.bg-daemon")
    });
    assert!(
        refused.is_err(),
        "a wrapper was made with no daemon program"
    );
}

/// The leftover a killed test leaves: a wrapper of the same id, whose
/// executable may be a hard link to the binary. Re-wrapping must not write
/// through that link.
#[test]
fn a_leftover_hard_link_to_the_binary_leaves_it_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, bytes) = fake_binary(dir.path());
    let id = "app.hylla.test.bg-leftover";
    let first = background::wrap_in(&bin, dir.path(), id);
    let exe = first.join("Contents/MacOS/hylla-app");
    std::fs::remove_file(&exe).expect("remove the wrapped exe");
    std::fs::hard_link(&bin, &exe).expect("link the binary in its place");
    background::wrap_in(&bin, dir.path(), id);
    let kept = std::fs::read(&bin).expect("read the binary");
    assert!(
        kept == bytes,
        "replacing a leftover wrapper changed the binary: {} bytes, was {}",
        kept.len(),
        bytes.len()
    );
}

/// Each wrapper's executable is a file of its own. macOS names a running
/// executable by whichever of its links was last looked up, and assesses a
/// launch by that name: a shared file lets one test's teardown, removing its
/// wrapper, get another test's launch killed by Gatekeeper
/// (`background_exit.rs` reproduces that).
#[cfg(unix)]
#[test]
fn every_wrapper_owns_its_executable() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, bytes) = fake_binary(dir.path());
    let meta = |p: &Path| std::fs::metadata(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let a = background::wrap_in(&bin, dir.path(), "app.hylla.test.bg-1")
        .join("Contents/MacOS/hylla-app");
    let b = background::wrap_in(&bin, dir.path(), "app.hylla.test.bg-2")
        .join("Contents/MacOS/hylla-app");
    let inodes = [meta(&bin).ino(), meta(&a).ino(), meta(&b).ino()];
    assert!(
        inodes[0] != inodes[1] && inodes[0] != inodes[2] && inodes[1] != inodes[2],
        "the binary and two wrappers share a file: inodes {inodes:?}"
    );
    assert_eq!(meta(&bin).nlink(), 1, "the binary has another link");
    assert!(
        std::fs::read(&a).expect("read a") == bytes,
        "a's copy differs"
    );
    assert!(
        std::fs::read(&b).expect("read b") == bytes,
        "b's copy differs"
    );
}

/// A wrapper of the same id left by a killed test is replaced whole.
#[test]
fn a_leftover_wrapper_of_the_same_id_leaves_the_binary_whole() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, bytes) = fake_binary(dir.path());
    let id = "app.hylla.test.bg-leftover";
    let first = background::wrap_in(&bin, dir.path(), id);
    let second = background::wrap_in(&bin, dir.path(), id);
    assert_eq!(first, second);
    let kept = std::fs::read(&bin).expect("read the binary");
    assert!(
        kept == bytes,
        "replacing a leftover wrapper changed the binary: {} bytes, was {}",
        kept.len(),
        bytes.len()
    );
    let wrapped = std::fs::read(second.join("Contents/MacOS/hylla-app")).expect("read the copy");
    assert!(
        wrapped == bytes,
        "the wrapped binary is {} bytes",
        wrapped.len()
    );
}

/// Every launch's wrapper holds new files, even where a leftover of the same
/// id already holds the same bytes: macOS's check of each new app file
/// spaces a run's launches out, and with kept files every app of a real-app
/// run started at once and some failed their own setup.
#[cfg(unix)]
#[test]
fn every_wrap_makes_new_files_even_for_the_same_bytes() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, _) = fake_binary(dir.path());
    let id = "app.hylla.test.bg-fresh";
    let file = |w: &Path, name: &str| w.join("Contents/MacOS").join(name);
    let ino = |p: &Path| std::fs::metadata(p).expect("a wrapped file").ino();
    let first = background::wrap_in(&bin, dir.path(), id);
    // Held open, so neither number can be handed to a new file meanwhile.
    let held = [
        std::fs::File::open(file(&first, "hylla-app")).expect("the first copy"),
        std::fs::File::open(file(&first, background::DAEMON_PROGRAM)).expect("its program"),
    ];
    let before = held
        .each_ref()
        .map(|f| f.metadata().expect("a held file").ino());
    let again = background::wrap_in(&bin, dir.path(), id);
    let after = [
        ino(&file(&again, "hylla-app")),
        ino(&file(&again, background::DAEMON_PROGRAM)),
    ];
    assert!(
        before[0] != after[0] && before[1] != after[1],
        "a wrapper of the same bytes was kept: {before:?} then {after:?}"
    );
}

/// Every variable through which a program finds a home names the launch's
/// own, so the app reaches nothing of the developer's through any of them.
#[test]
fn every_home_variable_names_the_launch_home() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("launch.home");
    let vars = background::home_env(&home);
    let names: Vec<&str> = vars.iter().map(|(k, _)| *k).collect();
    for want in [
        "HOME",
        "CFFIXED_USER_HOME",
        "ZDOTDIR",
        "HISTFILE",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
    ] {
        assert!(names.contains(&want), "{want} is not set: {names:?}");
    }
    for (key, value) in &vars {
        assert!(
            Path::new(value).starts_with(&home),
            "{key}={value} is outside {}",
            home.display()
        );
        if *key != "HISTFILE" {
            assert!(Path::new(value).is_dir(), "{key}={value} was not made");
        }
    }
    let startup = [".zshenv", ".zprofile", ".zshrc", ".zlogin"];
    assert!(
        startup.iter().all(|f| !home.join(f).exists()),
        "ZDOTDIR holds a startup file"
    );
}

/// The cleanup steps for `id`, recorded instead of run: nothing here touches
/// a file or runs a program.
fn cleanup_steps(home: &Path, account: Option<&Path>, id: &str) -> Vec<background::Forget> {
    let mut steps = Vec::new();
    background::forget_bundle_state_with(home, account, id, &mut |step| steps.push(step));
    steps
}

/// A launch's cleanup names that launch's own id and nothing else: the
/// launch home's state, then its preferences through `defaults` and as the
/// one plist cfprefsd wrote under the account's home.
#[test]
fn the_cleanup_removes_only_the_launchs_own_state() {
    use background::Forget;
    let home = Path::new("/scratch/fake/app.hylla.test.bg-4242.home");
    let account = Path::new("/scratch/fake/account");
    let id = "app.hylla.test.bg-4242";
    let steps = cleanup_steps(home, Some(account), id);

    let runs: Vec<&Vec<String>> = steps
        .iter()
        .filter_map(|s| match s {
            Forget::Run(argv) => Some(argv),
            _ => None,
        })
        .collect();
    assert_eq!(
        runs,
        [&vec![
            "defaults".to_owned(),
            "delete".to_owned(),
            id.to_owned()
        ]]
    );

    let in_account: Vec<&PathBuf> = steps
        .iter()
        .filter_map(|s| match s {
            Forget::RemoveDir(p) | Forget::RemoveFile(p) if p.starts_with(account) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(
        in_account,
        [&account.join("Library/Preferences/app.hylla.test.bg-4242.plist")],
        "{steps:#?}"
    );

    let own = |name: &str| {
        name == id || name == format!("{id}.plist") || name == format!("{id}.savedState")
    };
    for step in &steps {
        if let Forget::RemoveDir(p) | Forget::RemoveFile(p) = step {
            assert!(
                p.starts_with(home.join("Library"))
                    || p.starts_with(account.join("Library/Preferences")),
                "{} is outside the launch home and the account's Preferences",
                p.display()
            );
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            assert!(own(name), "{} is not named by {id}", p.display());
        }
    }
}

/// Without an account home the preferences go through `defaults` only, and
/// an id `launch` never mints is never acted on: `defaults delete` takes any
/// domain, and a wrong one is another app's settings.
#[test]
fn the_cleanup_refuses_an_id_no_launch_made() {
    use background::Forget;
    let home = Path::new("/scratch/fake/launch.home");
    let account = Path::new("/scratch/fake/account");
    let steps = cleanup_steps(home, None, "app.hylla.test.bg-7");
    assert!(
        steps
            .iter()
            .all(|s| !matches!(s, Forget::RemoveFile(p) if p.starts_with(account))),
        "{steps:#?}"
    );
    assert!(
        steps.iter().any(|s| matches!(s, Forget::Run(_))),
        "{steps:#?}"
    );
    for id in [
        "com.apple.finder",
        "app.hylla.test.bg-",
        "app.hylla.test.bg-12/../x",
        "app.hylla.test.bg-12 -g",
        "app.hylla",
        "",
    ] {
        let steps = cleanup_steps(home, Some(account), id);
        assert!(steps.is_empty(), "{id:?} was acted on: {steps:#?}");
    }
}

/// A launch's id is the same on every run of its test, and the cleanup acts
/// on it: an id the cleanup refused would leave its preferences behind.
#[test]
fn a_launch_id_is_stable_per_test_and_the_cleanup_takes_it() {
    let id = background::launch_id_for("real_app::Board specs/opens_a_card", 0xbeef, 2);
    assert_eq!(
        id,
        "app.hylla.test.bg-real-app--board-specs-opens-a-card-0000beef-2"
    );
    assert_eq!(
        id,
        background::launch_id_for("real_app::Board specs/opens_a_card", 0xbeef, 2)
    );
    assert!(background::is_launch_id(&id), "{id}");
    let long = background::launch_id_for(&"x".repeat(500), 1, 0);
    assert!(long.len() < 100, "{long}");
    assert!(background::is_launch_id(&long), "{long}");
}

/// One test is one app wherever it was built: the Dock keeps a tile per id,
/// so an id or a wrapper folder that names the build dir gives every lane's
/// build dir a tile set of its own.
#[test]
fn one_test_is_one_app_in_every_build_dir() {
    let test = "real_app::Board specs/opens_a_card";
    let one = background::site("hylla-app::real_app", test, 0);
    assert_eq!(
        one,
        background::site("hylla-app::real_app", test, 0),
        "one test gave two apps"
    );
    // The id is a pure function of suite, test and launch count, pinned here
    // so nothing of the build dir can creep back into it.
    assert_eq!(
        one.id,
        background::launch_id_for(test, 0xaaaa_b85e, 0),
        "the id is no longer the suite and test alone"
    );
    let exe = std::env::current_exe().expect("this test's binary");
    let build = exe
        .ancestors()
        .nth(2)
        .expect("a test binary sits in <target>/<profile>/deps");
    assert!(
        !one.dir.starts_with(build),
        "the wrapper folder {} is inside this build dir {}",
        one.dir.display(),
        build.display()
    );
    assert_eq!(one.dir, background::shared_dir());
    assert!(
        one.dir.ends_with(background::SHARED_DIR),
        "{}",
        one.dir.display()
    );
    assert!(background::is_launch_id(&one.id), "{}", one.id);
    // Still one app per test, suite and launch.
    for other in [
        background::site("hylla-app::real_app", "real_app::other", 0),
        background::site("hylla-app::background_exit", test, 0),
        background::site("hylla-app::real_app", test, 1),
    ] {
        assert_ne!(other.id, one.id);
    }
}

/// Another process holding a claim; ended with the test however it leaves.
#[cfg(unix)]
struct Holder(std::process::Child);

#[cfg(unix)]
impl Drop for Holder {
    fn drop(&mut self) {
        // Best effort: it may have ended by itself already.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The claim file [`claim_holder`] locks; set only by [`hold_elsewhere`].
const HOLD_PATH: &str = "HYLLA_TEST_CLAIM_HOLD_PATH";
/// How many seconds [`claim_holder`] holds its claim; set only by [`hold_elsewhere`].
const HOLD_SECS: &str = "HYLLA_TEST_CLAIM_HOLD_SECS";
/// The line [`claim_holder`] prints once its lock is held.
const HELD_LINE: &str = "CLAIM-HELD";

/// Another process holding a claim for [`hold_elsewhere`], which runs this in a
/// copy of this suite's own binary.
#[cfg(unix)]
#[test]
#[ignore = "a child of hold_elsewhere, run only by it"]
fn claim_holder() {
    use std::io::Write as _;
    let path =
        std::env::var_os(HOLD_PATH).expect("run only by hold_elsewhere, which names the claim");
    let secs: f64 = std::env::var(HOLD_SECS)
        .expect("run only by hold_elsewhere, which names the hold")
        .parse()
        .expect("a hold in seconds");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&path)
        .expect("open the claim");
    file.lock().expect("lock the claim");
    let mut out = std::io::stdout();
    writeln!(out, "{HELD_LINE}").expect("say it is held");
    out.flush().expect("say it is held");
    std::thread::sleep(std::time::Duration::from_secs_f64(secs));
}

/// Holds an exclusive `flock` on `path` from another process, the way another
/// lane's test process holds its claim; returns once it is held.
#[cfg(unix)]
fn hold_elsewhere(path: &Path, secs: f64) -> Holder {
    use std::io::BufRead as _;
    let me = std::env::current_exe().expect("this suite's binary");
    let mut child = std::process::Command::new(background::this_suite(&me))
        .args(["claim_holder", "--exact", "--ignored", "--nocapture"])
        .env(HOLD_PATH, path)
        .env(HOLD_SECS, secs.to_string())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start a holder");
    let mut reader = std::io::BufReader::new(child.stdout.take().expect("its stdout"));
    let mut holder = Holder(child);
    // The test harness prints its own lines around the holder's.
    let mut held = false;
    let mut line = String::new();
    while !held && reader.read_line(&mut line).expect("read the holder") > 0 {
        held = line.contains(HELD_LINE);
        line.clear();
    }
    assert!(held, "the holder never took the lock");
    // Kept open, so the harness's last lines never meet a closed pipe.
    holder.0.stdout = Some(reader.into_inner());
    holder
}

/// Another lane running the same test holds its claim: this one waits until
/// it is let go, and says so; a wait past its bound fails loud, naming why.
#[cfg(unix)]
#[test]
fn a_launch_waits_for_another_lanes_run_of_the_same_test() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let id = "app.hylla.test.bg-take-turns-0";
    let mut other = hold_elsewhere(&background::claim_path(dir.path(), id), 2.0);
    let refused = background::claim(dir.path(), id, Duration::from_millis(300));
    let why = refused
        .err()
        .expect("a claim held elsewhere was taken at once");
    assert!(why.contains(id), "{why}");

    let started = Instant::now();
    let turn = background::claim(dir.path(), id, Duration::from_secs(60));
    let waited = started.elapsed();
    other.0.wait().expect("the holder ends");
    assert!(turn.is_ok(), "{:?}", turn.err());
    assert!(
        waited >= Duration::from_millis(1000),
        "the claim was taken after {waited:?}, while the other run still held it"
    );
}

/// An owner that died holding its claim (a killed run) never blocks the next.
#[cfg(unix)]
#[test]
fn a_dead_owners_claim_is_taken_at_once() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let id = "app.hylla.test.bg-dead-owner-0";
    let mut owner = hold_elsewhere(&background::claim_path(dir.path(), id), 600.0);
    assert!(
        background::claim(dir.path(), id, Duration::from_millis(300)).is_err(),
        "a live owner's claim was taken"
    );
    owner.0.kill().expect("kill the owner");
    owner.0.wait().expect("reap the owner");
    let started = Instant::now();
    let turn = background::claim(dir.path(), id, Duration::from_secs(10));
    assert!(turn.is_ok(), "{:?}", turn.err());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "a dead owner's claim took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_directory_the_suite_did_not_make_is_never_replaced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (bin, _) = fake_binary(dir.path());
    let id = "app.hylla.test.bg-foreign";
    let foreign = dir.path().join(format!("{id}.app"));
    std::fs::create_dir_all(foreign.join("Contents")).expect("a foreign bundle");
    std::fs::write(foreign.join("Contents/work.txt"), "someone's").expect("their file");
    let refused = std::panic::catch_unwind(|| background::wrap_in(&bin, dir.path(), id));
    assert!(
        refused.is_err(),
        "a foreign bundle of the same name was replaced"
    );
    assert_eq!(
        std::fs::read_to_string(foreign.join("Contents/work.txt")).expect("their file"),
        "someone's"
    );
}

/// The bundle id the park-loop tests hand the hook.
const PARK_BUNDLE: &str = "app.hylla.test.bg-park-0";

/// A window hook in `dir` that records each call's `$1 $2` as a line of
/// `dir/calls`, then runs the shell in `then`, where `$n` is this call's count.
/// macOS has already started it once, so each call's [`background::HOOK_TIMEOUT`]
/// bounds the parker and the hook, not the OS's check of a new file. That
/// start records no call.
#[cfg(unix)]
fn park_hook_script(dir: &Path, then: &str) -> PathBuf {
    use hylla_test_support::warm_up::{admit, ADMIT_ARG, SCRIPT_ADMIT_LINE};
    use std::os::unix::fs::PermissionsExt;
    let hook = dir.join("hook");
    let body = format!(
        "#!/bin/sh\n{SCRIPT_ADMIT_LINE}here=$(dirname \"$0\")\necho \"$1 $2\" >> \"$here/calls\"\n\
         n=$(wc -l < \"$here/calls\" | tr -d ' ')\n{then}\n"
    );
    std::fs::write(&hook, body).expect("write the hook");
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    admit(&hook, &[ADMIT_ARG]);
    assert_eq!(
        park_calls(dir),
        Vec::<String>::new(),
        "the warm-up start was recorded as a call"
    );
    hook
}

/// Every call the hook in `dir` recorded, in order.
fn park_calls(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Runs `background::park_loop` for pid 4242 on a thread of its own, polling
/// every 10ms; its log arrives on the channel once it returns.
fn spawn_park_loop(
    hook: PathBuf,
    alive: impl Fn() -> bool + Send + 'static,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::sync::mpsc::Receiver<std::io::Result<String>> {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut log = Vec::new();
        let every = std::time::Duration::from_millis(10);
        let ran = background::park_loop(&hook, 4242, PARK_BUNDLE, alive, &stop, every, &mut log);
        // The receiver is gone only once its test has already failed.
        let _ = done.send(ran.map(|()| String::from_utf8_lossy(&log).into_owned()));
    });
    ended
}

/// The loop's log, failing the test unless it returns within one hook call
/// and a margin.
fn park_loop_log(ended: &std::sync::mpsc::Receiver<std::io::Result<String>>) -> String {
    let bound = background::HOOK_TIMEOUT + std::time::Duration::from_secs(5);
    ended
        .recv_timeout(bound)
        .unwrap_or_else(|e| panic!("the park loop did not return within {bound:?}: {e}"))
        .expect("the park loop's log")
}

/// While the app lives, the parker calls the hook again and again with that
/// app's pid and bundle id and nothing else, logs each move the hook prints,
/// takes "no window yet" as no failure, and returns once the app is gone.
#[cfg(unix)]
#[test]
fn the_parker_calls_the_hook_for_its_own_app_while_it_lives() {
    let dir = tempfile::tempdir().expect("tempdir");
    let at = dir.path().to_path_buf();
    let hook = park_hook_script(
        &at,
        &format!(
            "if [ \"$n\" -le 1 ]; then exit {}; fi\necho \"moved window $n to D\"",
            background::HOOK_NO_WINDOW
        ),
    );
    let seen = at.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ended = spawn_park_loop(hook, move || park_calls(&seen).len() < 4, stop);
    let log = park_loop_log(&ended);
    let calls = park_calls(&at);
    assert_eq!(calls.len(), 4, "{calls:?}\n{log}");
    let want = format!("4242 {PARK_BUNDLE}");
    assert!(calls.iter().all(|c| *c == want), "{calls:?}");
    assert!(
        !log.contains("NOT PARKED"),
        "no window yet read as a failure:\n{log}"
    );
    for n in 2..=4 {
        assert!(
            log.contains(&format!("moved window {n} to D")),
            "move {n} not logged:\n{log}"
        );
    }
}

/// A stop ends the parker while its app still runs, so ending a launch never
/// leaves a thread calling the hook.
#[cfg(unix)]
#[test]
fn the_parker_ends_when_stopped() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().expect("tempdir");
    let hook = park_hook_script(dir.path(), "exit 0");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let ended = spawn_park_loop(hook, || true, std::sync::Arc::clone(&stop));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while park_calls(dir.path()).len() < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "the hook was not called twice"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    stop.store(true, Ordering::Relaxed);
    park_loop_log(&ended);
}

/// A failing hook is said once as `NOT PARKED`, however many calls fail the
/// same way, the parker keeps calling, and it says when calls succeed again:
/// the log shows every outage without a line per poll.
#[cfg(unix)]
#[test]
fn a_failing_hook_is_said_once_and_the_parker_keeps_calling() {
    let dir = tempfile::tempdir().expect("tempdir");
    let at = dir.path().to_path_buf();
    let hook = park_hook_script(
        &at,
        "if [ \"$n\" -le 3 ]; then echo 'the window manager is not answering' >&2; exit 3; fi",
    );
    let seen = at.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ended = spawn_park_loop(hook, move || park_calls(&seen).len() < 6, stop);
    let log = park_loop_log(&ended);
    assert_eq!(
        park_calls(&at).len(),
        6,
        "the parker stopped calling:\n{log}"
    );
    assert_eq!(log.matches("NOT PARKED").count(), 1, "{log}");
    assert!(
        log.contains("exited 3") && log.contains("the window manager is not answering"),
        "{log}"
    );
    assert_eq!(log.matches("recovered").count(), 1, "{log}");
    assert!(
        log.find("NOT PARKED") < log.find("recovered"),
        "recovered before the failure:\n{log}"
    );
}

/// Only an absolute path to an executable file is a declared hook; an unset or
/// empty value is none. Anything else is refused, naming the variable, so a
/// hook that cannot run never reads as nothing declared.
#[cfg(unix)]
#[test]
fn only_an_executable_absolute_path_is_a_declared_hook() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(background::park_hook(None), Ok(None));
    assert_eq!(
        background::park_hook(Some(std::ffi::OsStr::new(""))),
        Ok(None)
    );
    let hook = park_hook_script(dir.path(), "exit 0");
    assert_eq!(
        background::park_hook(Some(hook.as_os_str())),
        Ok(Some(hook.clone()))
    );
    let plain = dir.path().join("plain");
    std::fs::write(&plain, "#!/bin/sh\n").expect("write a plain file");
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    for refused in [
        PathBuf::from("hook"),
        plain,
        dir.path().join("missing"),
        dir.path().to_path_buf(),
    ] {
        let Err(why) = background::park_hook(Some(refused.as_os_str())) else {
            panic!("{} passed as a hook", refused.display());
        };
        assert!(why.contains(background::PARK_HOOK_VAR), "{why}");
    }
}
