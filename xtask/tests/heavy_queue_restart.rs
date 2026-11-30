//! A run's child outlives a kill of the real `heavy serve`, and the next `heavy serve` on the same
//! state folder finds it as a leftover that keeps its slot: the first test that restarts the
//! service across two real processes. A hang-up, and the end of the service's input, drain the
//! real service instead: the run goes on, a new submit is denied, and the service exits once the
//! run has ended. `quit force`, typed and confirmed at the service's console on a pseudo-terminal
//! of the test's own, ends the run's group and records why.
//!
//! The service admits a run only on a mounted build volume that holds its lock root and the lane's
//! own build folder, so the test attaches a small disk image of its own inside its temporary
//! folder, with no Finder window. It detaches the image by the device its attach named, and only
//! that device, before that folder goes; a detach that fails fails the test and names the device.
//! The lane is a linked worktree of a main checkout, written as git and the worktree hook leave
//! them. Its `cargo` is a stand-in script that prints its pid and then a line every 200 ms. The
//! config runs it under `run_env = "operator"`, with a home and a Cargo home inside the temporary
//! folder. Nothing touches the build volume, the home folder or the board.
//!
//! Admission still reads the machine's real 1-minute load and memory pressure. The load limit is
//! set far above any load, but a critical memory pressure holds the run, and the test then fails
//! at its patience. A mount and a result that hangs on the machine's state keep it out of a
//! default run and a gate round: its target sets `test = false` in `xtask/Cargo.toml`, so it
//! runs only by name, with `cargo test --locked -p xtask --test heavy_queue_restart`.
#![cfg(target_os = "macos")]

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_test_support::warm_up::{self, ADMISSION_BOUND};
use serde_json::Value;
use xtask::heavy_queue::file_issuer::read_credential_file;
use xtask::heavy_queue::identity::Credential;
use xtask::heavy_queue::protocol::{Client, Op, Reply};
use xtask::heavy_queue::service::{AUDIT_FILE, SOCKET_FILE};
use xtask::heavy_queue::store::{self, RunId, State};

/// The longest the test waits for any one thing, as the runner's own tests wait.
const PATIENCE: Duration = Duration::from_secs(20);
/// How long a bounded poll rests between two looks.
const POLL: Duration = Duration::from_millis(50);
/// The longest one client read may block, so a stuck service fails the test in seconds.
const READ_LIMIT: Duration = Duration::from_secs(15);
const HOLDER: &str = "ada";
/// The lane's folder name, which names its build folder on the volume.
const LANE: &str = "wt-hq-restart";
const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
/// The first run of a new state folder.
const RUN: RunId = RunId(1);
/// The longest socket path macOS can bind: `sun_path` holds 104 bytes with its closing zero.
const SOCKET_PATH_LIMIT: usize = 104;
/// What the service prints for the holder's secret file, before its path.
const CREDENTIAL_LINE: &str = "heavy: holder ada: HEAVY_CREDENTIAL_FILE=";
/// The stand-in cargo: its pid first, then a line every 200 ms, for at most one minute, so a
/// child the test fails to end still ends by itself soon after the test.
const STAND_IN: &str = "#!/bin/sh
echo \"pid $$\"
i=0
while [ \"$i\" -lt 300 ]; do
  echo \"tick $i\"
  i=$((i + 1))
  /bin/sleep 0.2
done
";

/// Polls `done` until it holds, within [`PATIENCE`]; past that the test fails naming `what`.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what}: not within {}s",
            PATIENCE.as_secs()
        );
        thread::sleep(POLL);
    }
}

/// Runs `command` to its end within the OS's own bound, with no input: its output on success,
/// its error output on a failure. Both are read only at the end, so it serves only tools whose
/// output fits a pipe's buffer, as `hdiutil`'s few lines do.
fn run_tool(command: &mut Command, shown: &str) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {shown}: {e}"))?;
    let deadline = Instant::now() + ADMISSION_BOUND;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{shown} did not end within {}s; this bounds the OS's tool, not the code \
                     under test",
                    ADMISSION_BOUND.as_secs()
                ));
            }
            Ok(None) => thread::sleep(POLL),
            Err(e) => return Err(format!("{shown} cannot be polled: {e}")),
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{shown} cannot be read: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(format!(
        "{shown} exited {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    ))
}

/// A disk image of the test's own, attached at `mount` with no Finder window, so the service
/// reads a mounted build volume. [`Volume::detach`] ends it at the test's end and fails the test
/// if it cannot; Drop detaches it only after an earlier panic. Both name only `device`.
struct Volume {
    mount: PathBuf,
    /// The whole disk `hdiutil attach` named for this image, such as `/dev/disk9`; `None` once
    /// it is detached.
    device: Option<String>,
}

/// The whole disk `hdiutil attach`'s plain output names, and whether a line names `mount` in
/// one of `spellings`. Each line reads `<device>\t<content hint>\t<mount point>`, each field
/// padded with spaces, and every line names a part of this one image: a partition such as
/// `/dev/disk9s1` gives its whole disk, `/dev/disk9`, so the detach ends every part. `None` when
/// no line names a `/dev/disk` device, or two lines name different whole disks.
fn attached_device(output: &str, spellings: &[&Path]) -> Option<(String, bool)> {
    let mut whole: Option<String> = None;
    let mut mounted = false;
    for line in output.lines() {
        let mut fields = line.split('\t').map(str::trim);
        let Some(number) = fields.next().and_then(|d| d.strip_prefix("/dev/disk")) else {
            continue;
        };
        let digits: String = number.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            continue;
        }
        let disk = format!("/dev/disk{digits}");
        if whole.as_ref().is_some_and(|seen| *seen != disk) {
            return None;
        }
        let point = fields.nth(1).map(Path::new);
        mounted |= point.is_some_and(|point| spellings.contains(&point));
        whole = Some(disk);
    }
    whole.map(|disk| (disk, mounted))
}

/// Detaches `device` alone: a plain detach, then one forced detach if that fails.
fn detach_device(device: &str) -> Result<(), String> {
    let detach = |force: bool| {
        let mut command = Command::new("/usr/bin/hdiutil");
        command.args(["detach", "-quiet"]);
        if force {
            command.arg("-force");
        }
        run_tool(command.arg(device), "hdiutil detach").map(drop)
    };
    let Err(first) = detach(false) else {
        return Ok(());
    };
    let Err(forced) = detach(true) else {
        return Ok(());
    };
    Err(format!("{first}; forced: {forced}"))
}

impl Volume {
    fn attach(base: &Path) -> Self {
        let image = base.join("volume.dmg");
        let mount = base.join("volume");
        fs::create_dir(&mount).unwrap();
        // hdiutil may print the mount point with its links resolved (`/private/var/...`).
        let canonical = fs::canonicalize(&mount).unwrap();
        run_tool(
            Command::new("/usr/bin/hdiutil")
                .args(["create", "-quiet", "-size", "16m", "-fs", "HFS+"])
                .args(["-volname", "hq-restart", "-layout", "NONE"])
                .arg(&image),
            "hdiutil create",
        )
        .unwrap();
        // No `-quiet`: the attach's own output names the device the detach must name.
        let attached = run_tool(
            Command::new("/usr/bin/hdiutil")
                .args(["attach", "-nobrowse", "-noautoopen", "-noverify"])
                .arg("-mountpoint")
                .arg(&mount)
                .arg(&image),
            "hdiutil attach",
        )
        .unwrap_or_else(|e| {
            panic!(
                "{e}; the image {} may still be attached at {}: card it and detach it by hand",
                image.display(),
                mount.display()
            )
        });
        let spellings = [mount.as_path(), canonical.as_path()];
        let Some((device, mounted)) = attached_device(&attached, &spellings) else {
            panic!(
                "hdiutil attach named no single /dev/disk device for {}, so the test cannot \
                 detach it; card it and detach it by hand: {attached:?}",
                mount.display()
            );
        };
        if !mounted {
            let detached = detach_device(&device);
            panic!(
                "hdiutil attach did not name {} as the mount of {device}; its detach: \
                 {detached:?}; the attach said: {attached:?}",
                mount.display()
            );
        }
        let volume = Self {
            mount,
            device: Some(device),
        };
        // Spotlight leaves the volume alone, so nothing of its holds the volume at the detach.
        fs::write(volume.mount.join(".metadata_never_index"), "").unwrap();
        volume
    }

    /// Detaches the image at the test's end, and fails the test, naming the device, if neither a
    /// plain nor a forced detach succeeds.
    fn detach(mut self) {
        let Some(device) = self.device.take() else {
            return;
        };
        if let Err(e) = detach_device(&device) {
            panic!(
                "cannot detach {device}, the test's image at {}: {e}",
                self.mount.display()
            );
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        if let Some(device) = self.device.take()
            && let Err(e) = detach_device(&device)
        {
            eprintln!(
                "cannot detach {device}, the test's image at {}: {e}",
                self.mount.display()
            );
        }
    }
}

/// The folders and files the services need, all inside the test's temporary folder or on its
/// volume.
struct Place {
    main: PathBuf,
    lane: PathBuf,
    state: PathBuf,
    config: PathBuf,
    home: PathBuf,
    cargo_home: PathBuf,
    /// The one slot's lock folder, under the volume's lock root.
    slot: PathBuf,
}

impl Place {
    /// Makes the main checkout with its lock root file, the lane as its linked worktree with the
    /// tracked cargo config and the hook's build file, the lane's build folder and the lock root
    /// on `volume`, the stand-in cargo, and the config.
    fn make(base: &Path, volume: &Path) -> Self {
        let main = base.join("main");
        let lane = base.join("lanes").join(LANE);
        let admin = main.join(".git").join("worktrees").join(LANE);
        fs::create_dir_all(&admin).unwrap();
        fs::write(
            admin.join("gitdir"),
            format!("{}\n", lane.join(".git").display()),
        )
        .unwrap();
        fs::write(admin.join("commondir"), "../..\n").unwrap();
        fs::create_dir_all(lane.join(".cargo")).unwrap();
        fs::create_dir_all(lane.join(".hylla")).unwrap();
        fs::write(lane.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        fs::write(
            lane.join(".cargo/config.toml"),
            "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n\n\
             [alias]\nxtask = \"run --quiet --package xtask --\"\n\n[build]\n",
        )
        .unwrap();
        let build = volume.join(format!("hylla-build-{LANE}"));
        fs::create_dir(&build).unwrap();
        fs::write(
            lane.join(".hylla/cargo-build.toml"),
            format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", build.display()),
        )
        .unwrap();
        let locks = volume.join("locks");
        fs::create_dir(&locks).unwrap();
        fs::create_dir_all(main.join(".hylla")).unwrap();
        fs::write(
            main.join(".hylla/heavy-run.toml"),
            format!("lock_root = \"{}\"\n", locks.display()),
        )
        .unwrap();
        let state = base.join("state");
        DirBuilder::new().mode(0o700).create(&state).unwrap();
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let cargo_home = base.join("cargo-home");
        fs::create_dir(&cargo_home).unwrap();
        fs::create_dir(base.join("bin")).unwrap();
        let cargo = base.join("bin").join("cargo");
        warm_up::write_admitted_script(&cargo, STAND_IN);
        // The real binary has no way to skip a sync, so a restart reads a state whose every write
        // was synced to the drive.
        let text = format!(
            "disk = \"{volume}\"\n\
             floor_gib = 0\n\
             gate_marker = \"{marker}\"\n\
             state_dir = \"{state}\"\n\
             path = \"/usr/bin:/bin\"\n\
             cargo = \"{cargo}\"\n\
             node_bin = \"{node}\"\n\
             ci_jobs = []\n\
             max_runs = 1\n\
             max_load_1m = 100000\n\
             run_env = \"operator\"\n\n\
             [holders]\n\
             {HOLDER} = \"{lane}\"\n\n\
             [notices.{HOLDER}]\n\
             session = \"ada-session\"\n\
             card = \"lane-ada\"\n",
            volume = volume.display(),
            marker = base.join("gate-e2e-running").display(),
            state = state.display(),
            cargo = cargo.display(),
            node = base.join("node-bin").display(),
            lane = lane.display(),
        );
        let config = base.join("heavy-queue.toml");
        fs::write(&config, text).unwrap();
        Self {
            main,
            lane,
            state,
            config,
            home,
            cargo_home,
            slot: locks.join("heavy-queue-1.lock"),
        }
    }

    fn socket(&self) -> PathBuf {
        self.state.join(SOCKET_FILE)
    }

    fn output(&self) -> PathBuf {
        store::output_path_in(&self.state, RUN)
    }
}

/// One real `heavy serve`, its input held open by the test and its outputs in files. Drop
/// kills and reaps a service the test did not stop.
struct Serve {
    child: Option<Child>,
    input: Option<ChildStdin>,
    stdout: PathBuf,
    stderr: PathBuf,
}

impl Serve {
    /// Starts the service in the main checkout with the config, in a cleared environment and a
    /// process group of its own; `n` names its output files.
    fn start(place: &Place, base: &Path, n: u32) -> Self {
        Self::start_on(place, base, n, Stdio::piped())
    }

    /// [`Self::start`], with `input` as the service's input.
    fn start_on(place: &Place, base: &Path, n: u32, input: Stdio) -> Self {
        let new_file = |path: &Path| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .unwrap()
        };
        let stdout = base.join(format!("serve-{n}.stdout"));
        let stderr = base.join(format!("serve-{n}.stderr"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_heavy"))
            .args(["serve", "--config"])
            .arg(&place.config)
            .current_dir(&place.main)
            .env_clear()
            .env("LANG", "C")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &place.home)
            .env("CARGO_HOME", &place.cargo_home)
            .stdin(input)
            .stdout(new_file(&stdout))
            .stderr(new_file(&stderr))
            .process_group(0)
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        Self {
            child: Some(child),
            input,
            stdout,
            stderr,
        }
    }

    /// The service's standard output, where its console writes, once it holds `part`, within
    /// [`PATIENCE`].
    fn wait_for_out(&self, part: &str) {
        eventually(&format!("the service's console printed {part:?}"), || {
            fs::read_to_string(&self.stdout).is_ok_and(|out| out.contains(part))
        });
    }

    fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }

    /// The service's error output once it holds `part`, within [`PATIENCE`].
    fn wait_for(&self, part: &str) -> String {
        eventually(&format!("the service printed {part:?}"), || {
            self.stderr().contains(part)
        });
        self.stderr()
    }

    /// The holder's credential, read from the file the service's start line names.
    fn credential(&self) -> Credential {
        let stderr = self.wait_for(CREDENTIAL_LINE);
        let path = stderr
            .lines()
            .find_map(|line| line.strip_prefix(CREDENTIAL_LINE))
            .unwrap();
        read_credential_file(Path::new(path)).unwrap()
    }

    /// Ends the service's input, which drains it, and gives its exit code once it has exited
    /// within [`PATIENCE`]: at once when no run of its own is live.
    fn stop(&mut self) -> Option<i32> {
        drop(self.input.take());
        self.exited()
    }

    /// The service's exit code once it has exited by itself, within [`PATIENCE`].
    fn exited(&mut self) -> Option<i32> {
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            let child = self.child.as_mut().unwrap();
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the service did not stop within {}s: {}",
                PATIENCE.as_secs(),
                self.stderr()
            );
            thread::sleep(POLL);
        };
        self.child = None;
        status.code()
    }

    /// Kills the service, as a crash ends it, and reaps it.
    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    /// Whether the service has not exited.
    fn lives(&mut self) -> bool {
        let child = self.child.as_mut().unwrap();
        child.try_wait().unwrap().is_none()
    }

    /// Sends the service `signal`, as its terminal does.
    fn signal(&self, signal: i32) {
        let pid = i32::try_from(self.child.as_ref().unwrap().id()).unwrap();
        // SAFETY: the signal goes only to the service this test started.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0, "signal {signal}");
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The run's process group, which outlives the service that started it, so no service of the
/// test reaps it. Drop ends what is left of it and waits, within [`PATIENCE`], for it to empty.
struct Group(i32);

impl Drop for Group {
    fn drop(&mut self) {
        if group_lives(self.0) {
            signal_group(self.0, libc::SIGKILL);
        }
        let deadline = Instant::now() + PATIENCE;
        while group_lives(self.0) && Instant::now() < deadline {
            thread::sleep(POLL);
        }
        if group_lives(self.0) {
            eprintln!("process group {} still lives", self.0);
        }
    }
}

/// Whether a process with `pid` lives.
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists; nothing is sent.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Whether group `pgid` has a member; a group that cannot be told counts as living.
fn group_lives(pgid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the group has a member; nothing is sent.
    if unsafe { libc::kill(-pgid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Sends `signal` to group `pgid` alone.
fn signal_group(pgid: i32, signal: i32) {
    // SAFETY: the signal goes only to the run's own group, which the test started through the
    // service and which runs nothing else.
    unsafe {
        libc::kill(-pgid, signal);
    }
}

/// One request to the service on `socket`, its reply read within [`READ_LIMIT`].
fn call(socket: &Path, op: &Op) -> Reply {
    let mut client = Client::connect(socket).unwrap();
    client.set_read_timeout(Some(READ_LIMIT)).unwrap();
    client.call(op).unwrap()
}

/// Blocks until the service takes `credential`: it refuses every one until its issuer is set.
fn wait_ready(socket: &Path, credential: &Credential) {
    let list = Op::List {
        credential: credential.clone(),
    };
    eventually("the service took the holder's credential", || {
        !matches!(call(socket, &list), Reply::Denied { .. })
    });
}

fn result_of(socket: &Path, credential: &Credential) -> Reply {
    let op = Op::RunResult {
        credential: credential.clone(),
        id: RUN,
    };
    call(socket, &op)
}

/// Whether the list's rows of runs a restart found live, whose slot is not yet free, name the
/// test's run.
fn listed_lost(socket: &Path, credential: &Credential) -> bool {
    let list = Op::List {
        credential: credential.clone(),
    };
    match call(socket, &list) {
        Reply::List { view } => view.lost.iter().any(|row| row.id == RUN),
        other => panic!("no list: {other:?}"),
    }
}

/// The pid the stand-in printed first, once it has.
fn child_pid(output: &Path) -> Option<i32> {
    let text = fs::read_to_string(output).ok()?;
    text.lines().next()?.strip_prefix("pid ")?.parse().ok()
}

fn output_len(output: &Path) -> u64 {
    fs::metadata(output).map_or(0, |meta| meta.len())
}

/// The run's output file grows past its present size, and its child still lives after it has.
fn assert_still_writing(output: &Path, pid: i32, when: &str) {
    let before = output_len(output);
    eventually(&format!("the run's output grew {when}"), || {
        output_len(output) > before
    });
    assert!(alive(pid), "the run's child {pid} died {when}");
}

/// Every audit line of `event` in the state folder.
fn audit_lines(state: &Path, event: &str) -> Vec<Value> {
    fs::read_to_string(state.join(AUDIT_FILE))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}

/// One real service with the test's run running under it, on a volume and in a folder of the
/// test's own. Its fields drop in this order: the service, then the run's group, then the
/// volume, then the folder, so every process the test started is gone before its folder goes.
struct Running {
    serve: Serve,
    group: Group,
    volume: Volume,
    place: Place,
    credential: Credential,
    base: PathBuf,
    tmp: tempfile::TempDir,
}

impl Running {
    /// Starts the first service, submits the run, and waits until it runs and its child has
    /// printed its pid.
    fn start() -> Self {
        Self::start_on(Stdio::piped())
    }

    /// [`Self::start`], with `input` as the first service's input.
    fn start_on(input: Stdio) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        // Checked before the image is attached, so a too-long TMPDIR fails at once.
        let socket = base.join("state").join(SOCKET_FILE);
        assert!(
            socket.as_os_str().len() < SOCKET_PATH_LIMIT,
            "the service's socket path {} is {} bytes, and macOS binds a socket path only below \
             {} bytes: run the test with a shorter TMPDIR",
            socket.display(),
            socket.as_os_str().len(),
            SOCKET_PATH_LIMIT
        );
        // Dropped in reverse order on a failure here: the service, then the run's group, then
        // the volume, then the folder.
        let volume = Volume::attach(&base);
        let place = Place::make(&base, &volume.mount);
        warm_up::admit(
            Path::new(env!("CARGO_BIN_EXE_heavy")),
            &["accept", "--help"],
        );
        // Declared here so it drops after the service and before the volume. It is taken as soon
        // as the child's pid is known, so a failure after that still ends the child.
        let mut group: Option<Group> = None;
        assert_eq!(place.socket(), socket);
        let output = place.output();

        let serve = Serve::start_on(&place, &base, 1, input);
        let credential = serve.credential();
        wait_ready(&socket, &credential);
        match call(&socket, &submit(&place, &credential, "k1")) {
            Reply::Submitted { id, .. } => assert_eq!(id, RUN),
            other => panic!("the submit was not taken: {other:?}\n{}", serve.stderr()),
        }
        eventually("the run is running and its child printed its pid", || {
            if group.is_none() {
                group = child_pid(&output).map(Group);
            }
            let running = matches!(
                result_of(&socket, &credential),
                Reply::NotFinished {
                    state: State::Running,
                    ..
                }
            );
            running && group.is_some()
        });
        let group = group.unwrap();
        // SAFETY: `getpgid` only reads the process table.
        assert_eq!(
            unsafe { libc::getpgid(group.0) },
            group.0,
            "the child leads its group"
        );
        assert!(place.slot.is_dir(), "the run holds the slot");
        Self {
            serve,
            group,
            volume,
            place,
            credential,
            base,
            tmp,
        }
    }

    /// The run's child, which leads its group.
    fn pid(&self) -> i32 {
        self.group.0
    }

    /// Ends what is left, in the order the fields drop, and detaches the volume by its own step,
    /// which fails the test if it cannot.
    fn end(self) {
        let Self {
            serve,
            group,
            volume,
            tmp,
            ..
        } = self;
        drop(serve);
        drop(group);
        volume.detach();
        drop(tmp);
    }
}

/// The holder's submit of the stand-in check under `key`.
fn submit(place: &Place, credential: &Credential, key: &str) -> Op {
    Op::Submit {
        credential: credential.clone(),
        holder: HOLDER.into(),
        key: key.into(),
        checkout: place.lane.clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    }
}

#[test]
fn a_run_outlives_a_kill_of_the_service_and_the_next_service_keeps_its_slot() {
    let mut running = Running::start();
    let socket = running.place.socket();
    let output = running.place.output();
    let pid = running.pid();

    running.serve.kill();
    assert_still_writing(&output, pid, "after the service was killed");

    let place = &running.place;
    let mut second = Serve::start(place, &running.base, 2);
    let kept = format!(
        "heavy: {RUN} ({HOLDER}) was found running by a restart and keeps slot {}",
        place.slot.display()
    );
    let started = second.wait_for(&kept);
    assert!(
        started.contains("the scheduler also frees it on its own on that proof"),
        "{started}"
    );
    let credential = second.credential();
    wait_ready(&socket, &credential);
    match result_of(&socket, &credential) {
        Reply::RunResult { run } => {
            assert_eq!(run.state, State::Lost, "{run:?}");
            // The held text names a claim that waits for an operator check. The scheduler frees
            // this one by itself, so the list shows it with the lost runs instead.
            assert_eq!(run.held, None, "{run:?}");
        }
        other => panic!("no result of the leftover: {other:?}"),
    }
    assert!(
        listed_lost(&socket, &credential),
        "the leftover is not listed as lost"
    );
    let leftovers = audit_lines(&place.state, "leftover");
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    assert_eq!(leftovers[0]["id"], RUN.to_string());
    assert_eq!(leftovers[0]["interrupted"], "running");
    assert_still_writing(&output, pid, "under the next service");
    assert!(place.slot.is_dir(), "the leftover keeps its slot");

    signal_group(pid, libc::SIGTERM);
    eventually("the run's group emptied", || !group_lives(pid));
    eventually("the next service freed the leftover's slot", || {
        !place.slot.exists()
    });
    eventually("the list no longer shows the leftover as lost", || {
        !listed_lost(&socket, &credential)
    });
    match result_of(&socket, &credential) {
        Reply::RunResult { run } => assert_eq!(run.held, None, "{run:?}"),
        other => panic!("no result of the freed run: {other:?}"),
    }
    // Nothing of this service's own is live, so its drain ends at once.
    assert_eq!(second.stop(), Some(0), "{}", second.stderr());
    drop(second);
    running.end();
}

/// The real service drains once `begin` has run: it lives on while its run runs, denies a new
/// submit with the draining text, never stops the run, and exits 0 by itself once the run has
/// ended.
fn drains_until_its_run_ends(begin: impl FnOnce(&mut Serve)) {
    let mut running = Running::start();
    let socket = running.place.socket();
    let output = running.place.output();
    let pid = running.pid();

    begin(&mut running.serve);
    let state = running.place.state.clone();
    eventually("the service began its drain", || {
        !audit_lines(&state, "quit-drain").is_empty()
    });
    assert!(running.serve.lives(), "{}", running.serve.stderr());
    match call(&socket, &submit(&running.place, &running.credential, "k2")) {
        Reply::Denied { reason } => {
            assert!(reason.contains("draining for a restart"), "{reason}");
        }
        other => panic!("a submit during the drain was not denied: {other:?}"),
    }
    assert_still_writing(&output, pid, "while the service drains");
    assert!(running.serve.lives(), "{}", running.serve.stderr());

    signal_group(pid, libc::SIGTERM);
    eventually("the run's group emptied", || !group_lives(pid));
    assert_eq!(
        running.serve.exited(),
        Some(0),
        "{}",
        running.serve.stderr()
    );
    let stopped = running.serve.stderr();
    assert!(
        stopped.contains("heavy: stopping; every run this service started has ended"),
        "{stopped}"
    );
    assert!(stopped.contains("heavy: stopped"), "{stopped}");
    assert_eq!(audit_lines(&state, "quit-drain").len(), 1);
    running.end();
}

#[test]
fn a_hang_up_drains_the_service_and_its_run_goes_on_to_its_end() {
    drains_until_its_run_ends(|serve| serve.signal(libc::SIGHUP));
}

#[test]
fn the_end_of_the_input_drains_the_service_and_its_run_goes_on_to_its_end() {
    drains_until_its_run_ends(|serve| drop(serve.input.take()));
}

/// A pseudo-terminal: the test types into its near end, and the service reads its far end, which
/// is a terminal, so the service's console reads it. Both ends close on exec, so no run inherits
/// them; the far end reaches the service only as its input.
fn terminal() -> (fs::File, OwnedFd) {
    let (mut near, mut far) = (-1, -1);
    // SAFETY: both pointers are valid for one int each, and no name, settings or size is asked.
    let opened = unsafe {
        libc::openpty(
            &mut near,
            &mut far,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(opened, 0, "openpty: {}", io::Error::last_os_error());
    for fd in [near, far] {
        // SAFETY: `fd` is open, and only its close-on-exec flag is set.
        let set = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        assert_eq!(set, 0, "fcntl: {}", io::Error::last_os_error());
    }
    // SAFETY: openpty opened both descriptors, and nothing else owns them.
    unsafe {
        (
            fs::File::from(OwnedFd::from_raw_fd(near)),
            OwnedFd::from_raw_fd(far),
        )
    }
}

#[test]
fn quit_force_confirmed_at_the_console_ends_the_runs_group_and_records_why() {
    let (mut typed, far) = terminal();
    let mut running = Running::start_on(Stdio::from(far));
    let pid = running.pid();
    let state = running.place.state.clone();

    typed.write_all(b"quit force\n").unwrap();
    running
        .serve
        .wait_for_out("type force again to stop them now");
    assert!(
        group_lives(pid),
        "the run ended before the force was confirmed"
    );
    typed.write_all(b"force\n").unwrap();
    eventually("the run's group emptied", || !group_lives(pid));
    assert_eq!(
        running.serve.exited(),
        Some(0),
        "{}",
        running.serve.stderr()
    );
    let ended = audit_lines(&state, "ended");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["id"], RUN.to_string(), "{ended:?}");
    assert_eq!(ended[0]["state"], State::Cancelled.as_str(), "{ended:?}");
    assert_eq!(
        ended[0]["reason"], "stopped by the operator's force quit of the run service",
        "{ended:?}"
    );
    assert_eq!(audit_lines(&state, "quit-force").len(), 1);
    let stopped = running.serve.stderr();
    assert!(
        stopped.contains("heavy: stopping; every run this service started has ended"),
        "{stopped}"
    );
    drop(typed);
    running.end();
}
