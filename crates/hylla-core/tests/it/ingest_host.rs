//! The core daemon's ingest host, run for real with stand-in language servers: what it keeps,
//! what its drop closes, and which recorded servers its start ends.
//!
//! Every server here is `hylla_test_support`'s `recording_lsp_server`, started by this test in
//! a temporary folder, never a real language server; one test starts it through `/bin/sh`, which
//! execs it. Each test ends what it started: the host's drop ends the servers its pool started,
//! and a server the test started itself is its own child, ended through its handle or when its
//! input ends.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_core::server_record::{
    Instance, LANGUAGE_SERVER_MARK_VAR, Owner, Processes, Reaped, Records, ServerRecord,
    SystemClock, SystemProcesses, fresh_nonce, mark_value, prune, reap_orphans,
};
use hylla_core::{IngestHost, REAP_BOUNDS, Recording};
use hylla_ingest::{
    DetectedServer, LspSessionPool, ProjectDirs, ServerCandidate, SessionBounds, SessionKey,
    SessionLease, SessionPoolPolicy, SourceTree,
};
use hylla_model::ArtifactRef;

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);

fn utf8(path: &Path) -> Utf8PathBuf {
    Utf8Path::from_path(path)
        .expect("a UTF-8 temporary folder")
        .to_owned()
}

/// Short everywhere: the stand-in answers at once.
fn bounds() -> SessionBounds {
    SessionBounds {
        initialize_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(10),
        rename_deadline: Duration::from_secs(5),
        rename_retry: Duration::from_millis(50),
        query_deadline: Duration::from_secs(5),
        query_retry: Duration::from_millis(50),
        ready_deadline: Duration::from_secs(5),
        ready_retry: Duration::from_millis(50),
        shutdown_timeout: Duration::from_secs(2),
        exit_deadline: Duration::from_secs(2),
        exit_poll: Duration::from_millis(20),
        process_id: None,
        initialization_options: None,
        experimental_capabilities: None,
        ready_failures: Vec::new(),
        ready_signals: Vec::new(),
        missing_executable_patterns: Vec::new(),
        diagnostic_failures: Vec::new(),
        hover_content_format: SessionBounds::default().hover_content_format,
        stderr_tail_bytes: 16 * 1024,
    }
}

pub(crate) fn keep(idle_timeout: Duration) -> SessionPoolPolicy {
    SessionPoolPolicy {
        idle_timeout,
        max_idle: 4,
        query_parallelism: std::num::NonZeroUsize::MIN,
        query_in_flight: std::num::NonZeroUsize::MIN,
    }
}

/// A folder of sources, a base for the servers' workspace copies and the stand-in's dump, kept
/// for as long as the servers rooted in them.
pub(crate) struct Place {
    sources: tempfile::TempDir,
    base: tempfile::TempDir,
    stand_in: PathBuf,
}

impl Place {
    pub(crate) fn new() -> Self {
        Self {
            sources: tempfile::TempDir::new().expect("a folder for the sources"),
            base: tempfile::TempDir::new().expect("a folder for the workspace copies"),
            stand_in: hylla_test_support::build_recording_lsp_server(),
        }
    }

    fn dump(&self) -> String {
        self.base
            .path()
            .join("initialize.jsonl")
            .display()
            .to_string()
    }

    /// Leases one stand-in server for the source folder `name`.
    pub(crate) async fn lease(
        &self,
        pool: &Arc<LspSessionPool>,
        name: &str,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let root = self.sources.path().join(name);
        std::fs::create_dir_all(&root).expect("a source folder");
        let root = utf8(&root.canonicalize().expect("a canonical source folder"));
        self.lease_tree(pool, root.clone(), &SourceTree::dir(root), policy)
            .await
    }

    /// Leases one stand-in server for the git repository `name`, made on its first lease with
    /// one commit on `main`. A source at a commit is what lets the pool reuse a warm server.
    pub(crate) async fn lease_git(
        &self,
        pool: &Arc<LspSessionPool>,
        name: &str,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let root = self.sources.path().join(name);
        if !root.exists() {
            std::fs::create_dir_all(&root).expect("a source folder");
            hylla_ingest::testing::git_repo::GitRepo::init(&root).commit(
                "main",
                None,
                &[("lib.rs", b"fn a() {}\n")],
            );
        }
        let root = utf8(&root.canonicalize().expect("a canonical source folder"));
        let tree = SourceTree::open(&root, "main").expect("the repository's main tree");
        self.lease_tree(pool, root, &tree, policy).await
    }

    async fn lease_tree(
        &self,
        pool: &Arc<LspSessionPool>,
        root: Utf8PathBuf,
        tree: &SourceTree,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let detected = [DetectedServer {
            language: "rust".to_owned(),
            server: ServerCandidate::new(self.stand_in.display().to_string(), vec![self.dump()]),
        }];
        pool.acquire(
            SessionKey {
                artifact: ArtifactRef::new("github.com/me/host", "main").expect("an artifact"),
                source_root: root.clone(),
            },
            tree,
            &utf8(self.base.path()),
            &detected,
            bounds(),
            policy,
            &ProjectDirs::new(),
        )
        .await
        .expect("a ready stand-in server")
    }
}

/// Whether `pid` names a process. Signal 0 delivers nothing; it only asks.
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .expect("run kill -0")
        .success()
}

/// Whether `pid` is gone within [`BOUND`]. Each look runs `kill -0`, which paces the wait.
fn gone_within_bound(pid: u32) -> bool {
    let give_up = std::time::Instant::now() + BOUND;
    while alive(pid) {
        if std::time::Instant::now() >= give_up {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// This process as the owner of the servers its hosts start.
fn this_process() -> Owner {
    let pid = std::process::id();
    Owner {
        pid,
        instance: SystemProcesses
            .instance(pid)
            .expect("this process's own instance"),
    }
}

/// A daemon that no process is: this process's pid at a version it does not have.
fn gone_daemon() -> Owner {
    let mut owner = this_process();
    owner.instance.0[7] = owner.instance.0[7].wrapping_add(1);
    owner
}

/// A host that records in `records` as `owner`, and the channel its start's pass reports on.
fn host(
    records: &Records,
    owner: Owner,
    owner_wait: Duration,
) -> (IngestHost, mpsc::Receiver<Reaped>) {
    let (tx, rx) = mpsc::channel();
    let recording = Recording {
        records: records.clone(),
        processes: Arc::new(SystemProcesses),
        clock: Arc::new(SystemClock),
        owner,
        bounds: hylla_core::server_record::ReapBounds {
            owner_wait,
            ..REAP_BOUNDS
        },
    };
    let host = IngestHost::start(
        Some(recording),
        |_| {},
        Box::new(move |reaped| {
            // The test reads it; a test that already failed reads nothing.
            let _ = tx.send(reaped);
        }),
    )
    .expect("an ingest host");
    (host, rx)
}

fn record_files(records: &Records) -> Vec<ServerRecord> {
    let Ok(entries) = std::fs::read_dir(records.dir()) else {
        return Vec::new();
    };
    let mut read: Vec<ServerRecord> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .map(|path| {
            serde_json::from_slice(&std::fs::read(&path).expect("a record"))
                .expect("a whole record")
        })
        .collect();
    read.sort_by_key(|record| record.pid);
    read
}

fn records_in(dir: &tempfile::TempDir) -> Records {
    Records::new(dir.path().join("lsp-servers"))
}

/// The daemon drops its kept value when it serves no more: every server the host holds ends,
/// the warm ones and the one an ingest in flight still leases, and their records go. Before that,
/// each server was recorded, owned by this daemon, and runs with the mark its record names beside
/// the environment it inherits. Catches: a drop that leaves a warm server or misses the lease in
/// flight, a record left behind, or a server started without its mark or with only its mark.
#[test]
fn daemon_shutdown_reaps_every_kept_server() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Arc::new(Place::new());
    let (host, reaped) = host(&records, this_process(), Duration::ZERO);
    assert_eq!(
        reaped.recv_timeout(BOUND).expect("the start's pass"),
        Reaped::default()
    );
    let pool = host.pool();

    let mut pids: Vec<u32> = host.handle().block_on(async {
        let mut pids = Vec::new();
        for name in ["one", "two"] {
            let lease = place
                .lease(&pool, name, keep(Duration::from_secs(600)))
                .await;
            pids.extend(lease.server_pids());
            assert!(lease.release().await.is_empty());
        }
        pids
    });
    let (held, in_flight) = mpsc::channel();
    let flight_pool = Arc::clone(&pool);
    let flight_place = Arc::clone(&place);
    drop(host.handle().spawn(async move {
        let lease = flight_place
            .lease(&flight_pool, "three", keep(Duration::from_secs(600)))
            .await;
        let _ = held.send(lease.server_pids());
        // An ingest that never ends: only the runtime's shutdown ends it.
        std::future::pending::<()>().await;
        drop((lease, flight_place));
    }));
    pids.extend(in_flight.recv_timeout(BOUND).expect("the lease in flight"));
    drop(pool);
    assert_eq!(pids.len(), 3, "{pids:?}");
    assert!(pids.iter().all(|&pid| alive(pid)), "{pids:?}");
    let recorded = record_files(&records);
    assert_eq!(recorded.iter().map(|r| r.pid).collect::<Vec<_>>(), {
        let mut sorted = pids.clone();
        sorted.sort_unstable();
        sorted
    });
    let inherits_path = std::env::var_os("PATH").is_some();
    for record in &recorded {
        assert_eq!(record.owner, this_process(), "{record:?}");
        let entries = SystemProcesses
            .environment(record.pid)
            .expect("a server's environment");
        let mark = format!(
            "{LANGUAGE_SERVER_MARK_VAR}={}",
            mark_value(&record.owner, &record.nonce)
        )
        .into_bytes();
        assert!(entries.contains(&mark), "{record:?} runs without its mark");
        assert!(
            !inherits_path || entries.iter().any(|entry| entry.starts_with(b"PATH=")),
            "{record:?} lost the environment it inherits"
        );
    }

    drop(host);

    // The lease in flight is a task the runtime's shutdown drops on a worker, which may come
    // after the drop's own prune; so the test waits for each server and prunes once more.
    let left: Vec<u32> = pids
        .into_iter()
        .filter(|&pid| !gone_within_bound(pid))
        .collect();
    assert_eq!(left, Vec::<u32>::new(), "servers outlived the drop");
    prune(&records, &SystemProcesses);
    assert_eq!(
        record_files(&records),
        Vec::new(),
        "records outlived their servers"
    );
}

/// A handover's new daemon starts while the old one still runs: its start leaves the old
/// daemon's servers and their records alone, and its own pool starts cold. The old daemon drops
/// its kept value before it exits, as a handover does, and that drop ends its servers. Catches: a
/// new daemon that ends servers the old one still serves with, or an old daemon whose servers
/// outlive it.
#[test]
fn handover_closes_the_old_daemons_servers() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Place::new();
    let (old, _) = host(&records, this_process(), Duration::ZERO);
    let pool = old.pool();
    let pids = old.handle().block_on(async {
        let lease = place
            .lease(&pool, "kept", keep(Duration::from_secs(600)))
            .await;
        let pids = lease.server_pids();
        assert!(lease.release().await.is_empty());
        pids
    });
    drop(pool);
    assert_eq!(pids.len(), 1);

    let new_daemon = Owner {
        pid: this_process().pid,
        instance: Instance([u32::MAX; 8]),
    };
    let (new, reaped) = host(&records, new_daemon, Duration::ZERO);
    let reaped = reaped.recv_timeout(BOUND).expect("the new daemon's pass");
    assert_eq!(reaped.owner_alive, pids, "{reaped:?}");
    assert!(
        alive(pids[0]),
        "the new daemon ended the old daemon's server"
    );
    assert_eq!(record_files(&records).len(), 1);
    assert!(
        new.pool().warm().is_empty(),
        "the new daemon did not start cold"
    );

    drop(old);

    assert!(!alive(pids[0]), "the old daemon's server outlived its drop");
    assert_eq!(record_files(&records), Vec::new());
    drop(new);
}

/// A stand-in server this test starts and owns, as a daemon that died would have left it: its
/// stdin stays open, so it runs until a signal or the test ends it. `mark` is the owner and nonce
/// it is marked with, when it is.
fn own_stand_in(place: &Place, mark: Option<(&Owner, &str)>) -> Child {
    let mut command = Command::new(&place.stand_in);
    command
        .arg(place.dump())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some((owner, nonce)) = mark {
        command.env(LANGUAGE_SERVER_MARK_VAR, mark_value(owner, nonce));
    }
    command.spawn().expect("start a stand-in server")
}

/// The record a gone daemon wrote of the server `pid` it marked with `nonce`.
fn gone_record(pid: u32, nonce: &str) -> ServerRecord {
    ServerRecord {
        pid,
        nonce: nonce.to_owned(),
        owner: gone_daemon(),
        boot: SystemProcesses.boot().expect("the boot time"),
    }
}

fn nonce() -> String {
    fresh_nonce().expect("a nonce")
}

/// The pass over `records` this process runs as the next daemon would.
fn reap_as_next_daemon(records: &Records) -> Reaped {
    reap_orphans(
        records,
        &SystemProcesses,
        &SystemClock,
        this_process(),
        REAP_BOUNDS,
        &AtomicBool::new(false),
    )
}

/// Waits for `child` on a thread of its own, so it is reaped as soon as it ends and the pass sees
/// it gone at once; the receiver gives its status.
fn reaped_when_it_ends(
    mut child: Child,
) -> mpsc::Receiver<std::io::Result<std::process::ExitStatus>> {
    let (exited, ended) = mpsc::channel();
    std::thread::spawn(move || {
        // The test reads it; a test that already failed reads nothing.
        let _ = exited.send(child.wait());
    });
    ended
}

/// Real processes: a gone daemon's server that runs with the exact mark its record names ends by
/// the TERM the pass sends. Records naming a process with no mark, a process with another nonce,
/// and a server marked by a daemon that still runs while the record names a gone one, all signal
/// nothing, and those processes run on. Every record goes. Catches: a pass that lets a written
/// record end a process no Hylla daemon marked, or another daemon's live server.
#[test]
fn a_real_orphan_with_its_mark_is_ended_and_records_without_it_signal_nothing() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Place::new();
    let gone = gone_daemon();
    let here = this_process();
    let (mine, other, theirs, shared) = (nonce(), nonce(), nonce(), nonce());
    let mut orphan = own_stand_in(&place, Some((&gone, &mine)));
    // Ended and reaped on every path, a failed assertion's too.
    let mut kids = Owned(Vec::new());
    kids.0.push(own_stand_in(&place, None));
    kids.0.push(own_stand_in(&place, Some((&gone, &other))));
    kids.0.push(own_stand_in(&place, Some((&here, &shared))));
    let orphan_record = gone_record(orphan.id(), &mine);
    for record in [
        &orphan_record,
        &gone_record(kids.0[0].id(), &nonce()),
        &gone_record(kids.0[1].id(), &theirs),
        &gone_record(kids.0[2].id(), &shared),
    ] {
        records.write(record).expect("write a record");
    }
    // Its stdin stays open here: a wait closes the stdin it holds, and the stand-in leaves when
    // its input ends.
    let _input = orphan.stdin.take();
    let ended = reaped_when_it_ends(orphan);

    let reaped = reap_as_next_daemon(&records);

    let status = ended
        .recv_timeout(BOUND)
        .unwrap_or_else(|_| panic!("the orphan still ran: {reaped:?}"))
        .expect("the orphan's status");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{reaped:?}");
    assert_eq!(reaped.ended, vec![orphan_record.pid], "{reaped:?}");
    let mut stale = reaped.stale.clone();
    stale.sort_unstable();
    let mut expected: Vec<u32> = kids.0.iter().map(Child::id).collect();
    expected.sort_unstable();
    assert_eq!(stale, expected, "{reaped:?}");
    for (kid, case) in kids
        .0
        .iter_mut()
        .zip(["no mark", "another nonce", "a live daemon's mark"])
    {
        assert!(
            kid.try_wait().expect("a status read").is_none(),
            "a process with {case} was ended"
        );
    }
    assert_eq!(record_files(&records), Vec::new());
}

#[test]
fn a_server_with_closed_output_exits_before_the_reap() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Place::new();
    let mark = nonce();
    let mut child = Command::new(&place.stand_in)
        .arg(place.dump())
        .env(LANGUAGE_SERVER_MARK_VAR, mark_value(&gone_daemon(), &mark))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the stand-in");
    let pid = child.id();
    let mut input = child.stdin.take().expect("the server's input");
    // A concurrent fork could briefly hold the reader (card cb7cc45a-c43a-4bfd-8598-a58c8a767741).
    drop(child.stdout.take().expect("the server's output"));
    let ended = reaped_when_it_ends(child);
    records
        .write(&gone_record(pid, &mark))
        .expect("write a record");
    let shutdown = r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#;
    write!(
        input,
        "Content-Length: {}\r\n\r\n{shutdown}",
        shutdown.len()
    )
    .expect("send shutdown");
    let status = ended
        .recv_timeout(BOUND)
        .expect("the server exits with its input still open")
        .expect("the server's status");
    assert_eq!(status.code(), Some(32), "closed reply pipe: {status}");
    let reaped = reap_as_next_daemon(&records);
    // A reused pid lacks this child's mark (card cb7cc45a-c43a-4bfd-8598-a58c8a767741).
    assert_eq!(reaped.stale, vec![pid], "{reaped:?}");
    assert!(
        reaped.ended.is_empty() && reaped.killed.is_empty(),
        "{reaped:?}"
    );
}

/// A launcher that execs the real server, as a toolchain proxy or an `env` script does, keeps
/// its pid and its environment, so the server after the exec carries the launcher's mark and a
/// gone daemon's record of the launcher ends it. The exec makes a new instance: the instance read
/// at the spawn no longer names the server. Catches: a server leaked because its record named
/// the launcher's instance rather than the mark it was started with.
#[test]
fn a_server_that_execs_again_keeps_its_mark_and_its_leftover_is_ended() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Place::new();
    let mark = nonce();
    let mut launcher = Command::new("/bin/sh")
        .arg("-c")
        // Held on its first line, so the instance read after the spawn is the launcher's.
        .arg("read go; exec \"$0\" \"$@\"")
        .arg(&place.stand_in)
        .arg(place.dump())
        .env(LANGUAGE_SERVER_MARK_VAR, mark_value(&gone_daemon(), &mark))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start a launcher");
    let pid = launcher.id();
    let mut input = launcher.stdin.take().expect("the launcher's input");
    let mut output = launcher.stdout.take().expect("the launcher's output");
    // Ends when its input does, if an assertion fails before the pass.
    let ended = reaped_when_it_ends(launcher);
    let at_spawn = SystemProcesses
        .instance(pid)
        .expect("the launcher's instance");

    let shutdown = r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#;
    write!(
        input,
        "go\nContent-Length: {}\r\n\r\n{shutdown}",
        shutdown.len()
    )
    .and_then(|()| input.flush())
    .expect("write to the launcher");
    // Only the stand-in answers, so an answer proves the exec landed.
    let (answered, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let mut first = [0u8; 16];
        // The test reads it; a test that already failed reads nothing.
        let _ = answered.send((output.read(&mut first), output));
    });
    // Keep the read end open while the stand-in finishes writing its reply.
    let (first_read, _output) = answer
        .recv_timeout(BOUND)
        .expect("the stand-in must answer");
    assert!(first_read.expect("read the answer") > 0, "empty answer");
    let server = SystemProcesses
        .instance(pid)
        .expect("the server's instance");
    assert_ne!(server, at_spawn, "the exec kept the launcher's instance");
    records
        .write(&gone_record(pid, &mark))
        .expect("write a record");

    let reaped = reap_as_next_daemon(&records);

    let status = ended
        .recv_timeout(BOUND)
        .unwrap_or_else(|_| panic!("the server still ran: {reaped:?}"))
        .expect("the server's status");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}; {reaped:?}");
    assert_eq!(reaped.ended, vec![pid], "{status}; {reaped:?}");
    assert_eq!(record_files(&records), Vec::new());
    drop(input);
}

/// Children this test started, killed and reaped when it ends, however it ends. They stay
/// unreaped until then, so their pids name no one else.
struct Owned(Vec<Child>);

impl Drop for Owned {
    fn drop(&mut self) {
        for child in &mut self.0 {
            // The test's own children: already gone is fine.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A released server's idle timer runs on the host's runtime, so it fires after the ask that
/// released the server has returned. The control arm runs the same ask on a runtime of its own,
/// as an ask that built one would: once that runtime is gone the timer is gone with it and the
/// server is never expired. Catches: a host whose pool's timers die with each ask.
#[test]
fn expiry_timers_outlive_one_ask() {
    let place = Place::new();
    let host = IngestHost::start(None, |_| {}, Box::new(|_| {})).expect("an ingest host");
    let pool = host.pool();
    let idle = Duration::from_millis(1);

    let pid = host.handle().block_on(async {
        let lease = place.lease(&pool, "warm", keep(idle)).await;
        let pids = lease.server_pids();
        assert!(lease.release().await.is_empty());
        pids[0]
    });
    let expired = host.handle().block_on(async {
        tokio::time::timeout(BOUND, async {
            while !pool.warm().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
    });
    assert!(
        expired.is_ok(),
        "the idle timer never fired on the host's runtime"
    );

    // Its servers end on a runtime that still runs, a failed assertion's path too.
    let own = OnRuntime(Some(LspSessionPool::new()), host.handle());
    let ask = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime of the ask's own");
    ask.block_on(async {
        let lease = place.lease(own.pool(), "control", keep(idle)).await;
        assert!(lease.release().await.is_empty());
    });
    drop(ask);
    assert_eq!(
        own.pool().warm().len(),
        1,
        "the control's timer outlived its runtime"
    );
    drop(own);

    drop(pool);
    drop(host);
    // Its close may still run on a worker when the runtime's shutdown drops it.
    assert!(
        gone_within_bound(pid),
        "the expired server outlived the host"
    );
}

/// A pool whose drop runs inside a runtime that still runs, so the servers it holds are ended
/// there.
struct OnRuntime(Option<Arc<LspSessionPool>>, tokio::runtime::Handle);

impl OnRuntime {
    fn pool(&self) -> &Arc<LspSessionPool> {
        self.0.as_ref().expect("the pool lives until the drop")
    }
}

impl Drop for OnRuntime {
    fn drop(&mut self) {
        let _inside = self.1.enter();
        drop(self.0.take());
    }
}
