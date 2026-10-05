//! Starts the desktop app for a test WITHOUT taking the developer's front app.
//!
//! On macOS a binary exec'd straight from a test is not launched in the
//! background, and tao activates the app as it finishes launching: its window
//! jumps in front of whatever he is typing into. So the app is placed in a
//! minimal `.app` beside itself and launched with `open -g`, which the system
//! denies activation. Elsewhere it is spawned directly.
//!
//! Every suite that runs the app binary as the APP (a window, an event loop)
//! goes through [`launch`]. A suite that runs it as a server, the CLI or the
//! gate, or that refuses before the event loop exists, registers no app with
//! LaunchServices and may exec it directly; `background_launch.rs` holds that
//! list and fails on a suite in neither.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Variables `open` must forward: it hands the app launchd's environment, not
/// this process's, and the app refuses a test launch it cannot recognise.
const FORWARDED: [&str; 3] = ["PATH", "NEXTEST", "HYLLA_TEST_NO_REAL_DATA_DIR"];

/// Kills the app however the test leaves, and removes its wrapper and the state
/// macOS kept under the wrapper's bundle id.
pub struct Reaped {
    /// None until the launched app is found; nothing is signalled before then.
    pub pid: Option<u32>,
    /// Set when the app is this test's own child.
    child: Option<Child>,
    /// The launch wrapper and the bundle id macOS keeps the app's state under.
    wrapper: Option<(PathBuf, String)>,
}

impl Reaped {
    pub fn alive(&mut self) -> bool {
        match (&mut self.child, self.pid) {
            (Some(child), _) => matches!(child.try_wait(), Ok(None)),
            (None, Some(pid)) => signal("-0", pid),
            (None, None) => false,
        }
    }

    /// The exit code once the app has exited, when this process can observe
    /// it. `None` for a background launch: the app is launchd's child, and no
    /// API reports another parent's child's status.
    pub fn exit_code(&mut self) -> Option<Option<i32>> {
        let child = self.child.as_mut()?;
        child.try_wait().ok().flatten().map(|status| status.code())
    }
}

/// `kill <sig> <pid>`; whether it was delivered. Refuses pid 0 and 1: `kill 0`
/// signals this whole process group.
fn signal(sig: &str, pid: u32) -> bool {
    if pid <= 1 {
        return false;
    }
    Command::new("kill")
        .args([sig, &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

impl Drop for Reaped {
    fn drop(&mut self) {
        // Best effort throughout: the process may already be gone, and a drop cannot fail.
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        } else if let Some(pid) = self.pid {
            signal("-TERM", pid);
            let deadline = Instant::now() + Duration::from_secs(10);
            while self.alive() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            if self.alive() {
                signal("-KILL", pid);
            }
        }
        if let Some((wrapper, id)) = &self.wrapper {
            // The app's terminal-session daemon outlives the app by design; this
            // launch's copy runs this wrapper's own executable, so the exact path
            // names it and no other test's.
            for pid in pids_running(&wrapper.join("Contents/MacOS/hylla-app")) {
                signal("-TERM", pid);
            }
            let _ = std::fs::remove_dir_all(wrapper);
            forget_bundle_state(id);
        }
    }
}

/// Pids whose executable is exactly `exe`, never a prefix or substring match.
fn pids_running(exe: &Path) -> Vec<u32> {
    let Ok(out) = Command::new("ps").args(["-axo", "pid=,comm="]).output() else {
        return Vec::new();
    };
    let want = exe.to_string_lossy();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, comm) = line.trim_start().split_once(' ')?;
            (comm.trim() == want).then(|| pid.parse().ok()).flatten()
        })
        .collect()
}

/// What macOS kept under a launch's own bundle id, outside the data dir.
fn forget_bundle_state(id: &str) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let lib = home.join("Library");
    for dir in [
        "Application Support",
        "Caches",
        "Logs",
        "WebKit",
        "HTTPStorages",
    ] {
        let _ = std::fs::remove_dir_all(lib.join(dir).join(id));
    }
    let _ = std::fs::remove_file(lib.join("Preferences").join(format!("{id}.plist")));
    let _ = std::fs::remove_dir_all(
        lib.join("Saved Application State")
            .join(format!("{id}.savedState")),
    );
}

pub fn free_port() -> u16 {
    let sock = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    sock.local_addr().expect("local addr").port()
}

/// Starts `bin` as the app, in the background, with `env` on top of what it
/// inherits; stdout and stderr go to `log`, or nowhere.
#[cfg(target_os = "macos")]
pub fn launch(bin: &Path, env: &[(&str, String)], log: Option<&Path>) -> Reaped {
    // One bundle id per launch: nextest runs tests in parallel, and the pid is
    // found by the id LaunchServices tracks the app under.
    let id = format!("app.hylla.test.bg-{}", free_port());
    // An app already running under this id would make the pid a guess, and its
    // wrapper must not be replaced under it.
    let running = app_pids(&id);
    assert!(
        running.is_empty(),
        "{id} already runs as {running:?}; refusing"
    );
    let wrapper = wrap(bin, &id);
    let out = log.map_or_else(|| PathBuf::from("/dev/null"), Path::to_path_buf);
    let mut open = Command::new("open");
    open.args(["-g", "-n", "-a"]).arg(&wrapper);
    open.arg("--stdout").arg(&out).arg("--stderr").arg(&out);
    for (key, value) in env {
        open.arg("--env").arg(format!("{key}={value}"));
    }
    for key in FORWARDED {
        if env.iter().any(|(k, _)| *k == key) {
            continue;
        }
        if let Ok(value) = std::env::var(key) {
            open.arg("--env").arg(format!("{key}={value}"));
        }
    }
    let status = open.status().expect("run open");
    let mut app = Reaped {
        pid: None,
        child: None,
        wrapper: Some((wrapper, id.clone())),
    };
    assert!(status.success(), "open -g {}: {status}", bin.display());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match app_pids(&id).as_slice() {
            [pid] => {
                app.pid = Some(*pid);
                return app;
            }
            [] => assert!(
                Instant::now() < deadline,
                "{} did not start within 60s",
                bin.display()
            ),
            many => panic!("one launch started {} apps as {id}: {many:?}", many.len()),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn launch(bin: &Path, env: &[(&str, String)], log: Option<&Path>) -> Reaped {
    let sink = || match log {
        Some(path) => Stdio::from(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        ),
        None => Stdio::null(),
    };
    let mut command = Command::new(bin);
    // What `open` never forwards on macOS, so both paths start the app alike.
    for key in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "RUST_LOG"] {
        command.env_remove(key);
    }
    let child = command
        .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
        .stdin(Stdio::null())
        .stdout(sink())
        .stderr(sink())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {}: {e}", bin.display()));
    Reaped {
        pid: Some(child.id()),
        child: Some(child),
        wrapper: None,
    }
}

/// A minimal `.app` around `bin`, because `open` launches bundles only. Placed
/// beside the binary, and beside its bundle when it already sits in one, so the
/// hard link stays on the binary's volume and no bundle nests another.
pub fn wrap(bin: &Path, id: &str) -> PathBuf {
    let bin = std::fs::canonicalize(bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
    let mut dir = bin.parent().expect("a binary has a parent").to_path_buf();
    while let Some(app) = dir
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
    {
        dir = app.parent().expect("a bundle has a parent").to_path_buf();
    }
    wrap_in(&bin, &dir, id)
}

/// [`wrap`] into `dir`. A leftover wrapper of the same id is removed first:
/// its executable is a hard link to `bin`, and copying `bin` onto it would
/// truncate `bin` itself to nothing.
pub fn wrap_in(bin: &Path, dir: &Path, id: &str) -> PathBuf {
    let wrapper = dir.join(format!("{id}.app"));
    let plist_path = wrapper.join("Contents/Info.plist");
    let plist = info_plist(id);
    if wrapper.symlink_metadata().is_ok() {
        let ours = !wrapper.is_symlink()
            && std::fs::read_to_string(&plist_path).is_ok_and(|text| text == plist);
        assert!(
            ours,
            "{} exists and is not a wrapper this suite made; refusing",
            wrapper.display()
        );
        std::fs::remove_dir_all(&wrapper)
            .unwrap_or_else(|e| panic!("remove the leftover {}: {e}", wrapper.display()));
    }
    let macos = wrapper.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).expect("create the wrapper");
    let exe = macos.join("hylla-app");
    if let Err(link) = std::fs::hard_link(bin, &exe) {
        // Across volumes a link cannot be made; the copy then writes a file of
        // the wrapper's own, never through a name that already reaches `bin`.
        assert!(
            exe.symlink_metadata().is_err(),
            "{} exists after a failed link ({link}); copying onto it could truncate {}",
            exe.display(),
            bin.display()
        );
        std::fs::copy(bin, &exe).expect("copy the binary into the wrapper");
    }
    std::fs::write(&plist_path, plist).expect("write Info.plist");
    wrapper
}

fn info_plist(id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>hylla-app</string>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleName</key><string>hylla-app</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#
    )
}

/// Pids of the apps LaunchServices runs as `id`. Never matched by executable
/// path: the app's terminal-session daemon runs the same executable.
#[cfg(target_os = "macos")]
pub fn app_pids(id: &str) -> Vec<u32> {
    let found = Command::new("lsappinfo")
        .args(["find", &format!("bundleid={id}")])
        .output()
        .expect("run lsappinfo find");
    let text = String::from_utf8_lossy(&found.stdout).into_owned();
    let mut pids = Vec::new();
    for token in text.split_whitespace() {
        let Some(asn) = token.strip_prefix("ASN:") else {
            continue;
        };
        // `ASN:0x0-0x1a2b3c-"Name":` -> `ASN:0x0-0x1a2b3c:`
        let bare: String = asn.split(['"', ':']).next().unwrap_or("").to_owned();
        let bare = bare.trim_end_matches('-');
        let info = Command::new("lsappinfo")
            .args(["info", "-only", "pid", &format!("ASN:{bare}:")])
            .output()
            .expect("run lsappinfo info");
        let info = String::from_utf8_lossy(&info.stdout).into_owned();
        let pid = pid_from_info(&info);
        pids.push(pid.unwrap_or_else(|| panic!("lsappinfo gave no pid for {token}: {info}")));
    }
    pids
}

/// The pid in `lsappinfo info -only pid` output, which macOS has printed both as
/// `"pid"=N` and as `pid = N` inside a record of NULL fields. Read only where a
/// line starts with the key: the full record also carries `token=[… pid=…]`.
pub fn pid_from_info(info: &str) -> Option<u32> {
    info.lines().find_map(|line| {
        let line = line.trim_start();
        let rest = line
            .strip_prefix("\"pid\"")
            .or_else(|| line.strip_prefix("pid"))?;
        let value = rest.trim_start().strip_prefix('=')?;
        value.split_whitespace().next()?.parse().ok()
    })
}
