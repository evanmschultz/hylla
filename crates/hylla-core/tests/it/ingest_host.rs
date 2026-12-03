//! The core daemon's ingest host, run for real with stand-in language servers: what it keeps,
//! what its drop closes, and which recorded servers its start ends.
//!
//! Every server here is `hylla_test_support`'s `recording_lsp_server`, started by this test in
//! a temporary folder, never a real language server. Each test ends what it started: the host's
//! drop ends the servers its pool started, and a server the test started itself is its own
//! child, ended through its handle.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_core::server_record::{
    Instance, Owner, Processes, Reaped, Records, ServerRecord, SystemClock, SystemProcesses,
    reap_orphans,
};
use hylla_core::{IngestHost, REAP_BOUNDS, Recording};
use hylla_ingest::{
    DetectedServer, LspSessionPool, ProjectDirs, ServerCandidate, SessionBounds, SessionKey,
    SessionLease, SessionPoolPolicy, SourceTree,
};
use hylla_model::ArtifactRef;
use hylla_sessions::serve::KEPT_DROP_BOUND;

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

fn keep(idle_timeout: Duration) -> SessionPoolPolicy {
    SessionPoolPolicy {
        idle_timeout,
        max_idle: 4,
        query_parallelism: std::num::NonZeroUsize::MIN,
        query_in_flight: std::num::NonZeroUsize::MIN,
    }
}

/// A folder of sources, a base for the servers' workspace copies and the stand-in's dump, kept
/// for as long as the servers rooted in them.
struct Place {
    sources: tempfile::TempDir,
    base: tempfile::TempDir,
    stand_in: PathBuf,
}

impl Place {
    fn new() -> Self {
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

    /// The stand-in's argument list, as its process shows it.
    fn command(&self) -> Vec<String> {
        vec![self.stand_in.display().to_string(), self.dump()]
    }

    /// Leases one stand-in server for the source folder `name`.
    async fn lease(
        &self,
        pool: &Arc<LspSessionPool>,
        name: &str,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let root = self.sources.path().join(name);
        std::fs::create_dir_all(&root).expect("a source folder");
        let root = utf8(&root.canonicalize().expect("a canonical source folder"));
        let detected = [DetectedServer {
            language: "rust".to_owned(),
            server: ServerCandidate::new(self.stand_in.display().to_string(), vec![self.dump()]),
        }];
        pool.acquire(
            SessionKey {
                artifact: ArtifactRef::new("github.com/me/host", "main").expect("an artifact"),
                source_root: root.clone(),
            },
            &SourceTree::dir(root),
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
/// the warm ones and the one an ingest in flight still leases, within the daemon's bound on that
/// drop, and their records go. Before that, each server was recorded with its own command, owned
/// by this daemon. Catches: a drop that leaves a warm server, misses the lease in flight, blocks
/// past the bound, or leaves a record behind.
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
    for record in &recorded {
        assert_eq!(record.command, place.command(), "{record:?}");
        assert_eq!(record.owner, this_process(), "{record:?}");
    }

    let dropped = Instant::now();
    drop(host);
    let took = dropped.elapsed();

    assert!(took < KEPT_DROP_BOUND, "the drop took {took:?}");
    let left: Vec<u32> = pids.into_iter().filter(|&pid| alive(pid)).collect();
    assert_eq!(left, Vec::<u32>::new(), "servers outlived the drop");
    assert_eq!(
        record_files(&records),
        Vec::new(),
        "records outlived their servers"
    );
}

/// A handover's new daemon starts while the old one still runs: its start leaves the old
/// daemon's servers and their records alone, and its own pool starts cold. The old daemon drops
/// its kept value before it exits, as a handover does, and that drop ends its servers within the
/// daemon's bound. Catches: a new daemon that ends servers the old one still serves with, or an
/// old daemon whose servers outlive it.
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

    let dropped = Instant::now();
    drop(old);
    let took = dropped.elapsed();

    assert!(
        took < KEPT_DROP_BOUND,
        "the old daemon's drop took {took:?}"
    );
    assert!(!alive(pids[0]), "the old daemon's server outlived its drop");
    assert_eq!(record_files(&records), Vec::new());
    drop(new);
}

/// A stand-in server this test starts and owns, as a daemon that died would have left it: its
/// stdin stays open, so it runs until a signal or the test ends it.
fn own_stand_in(place: &Place) -> Child {
    Command::new(&place.stand_in)
        .arg(place.dump())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start a stand-in server")
}

/// The record of `child` as a gone daemon's, once its exec has landed: its command shows.
fn record_of(child: &Child, place: &Place) -> ServerRecord {
    let pid = child.id();
    let deadline = Instant::now() + BOUND;
    loop {
        let instance = SystemProcesses
            .instance(pid)
            .expect("an owned child's instance");
        let command = SystemProcesses.command(pid);
        if command.as_ref() == Some(&place.command())
            && SystemProcesses.instance(pid) == Some(instance)
        {
            return ServerRecord {
                pid,
                command: place.command(),
                instance,
                owner: gone_daemon(),
                boot: SystemProcesses.boot().expect("the boot time"),
            };
        }
        assert!(
            Instant::now() < deadline,
            "the stand-in never showed its command"
        );
        std::thread::yield_now();
    }
}

/// Real processes: a gone daemon's server whose pid, command and instance match its record ends
/// by the TERM the pass sends. A record of a live server at another instance of its pid, as a
/// reused pid shows, and one naming another command, signal nothing. Every record goes. Catches:
/// a pass that signals by pid alone, or trusts a record the process table no longer bears out.
#[test]
fn a_real_orphan_is_ended_by_term_and_records_that_do_not_match_signal_nothing() {
    let state = tempfile::TempDir::new().expect("a data root");
    let records = records_in(&state);
    let place = Place::new();
    let orphan = own_stand_in(&place);
    // Ended and reaped on every path, a failed assertion's too.
    let mut kids = Owned(vec![own_stand_in(&place), own_stand_in(&place)]);
    let orphan_record = record_of(&orphan, &place);
    let mut reused_record = record_of(&kids.0[0], &place);
    reused_record.instance.0[7] = reused_record.instance.0[7].wrapping_add(1);
    let mut other_record = record_of(&kids.0[1], &place);
    other_record.command = vec!["/usr/bin/vim".to_owned()];
    for record in [&orphan_record, &reused_record, &other_record] {
        records.write(record).expect("write a record");
    }
    // Reaped as soon as it ends, so the pass sees it gone at once. Its stdin stays open here:
    // a wait closes the stdin it holds, and the stand-in leaves when its input ends.
    let mut orphan = orphan;
    let _input = orphan.stdin.take();
    let (exited, ended) = mpsc::channel();
    std::thread::spawn(move || {
        // The test reads it; a test that already failed reads nothing.
        let _ = exited.send(orphan.wait());
    });

    let reaped = reap_orphans(
        &records,
        &SystemProcesses,
        &SystemClock,
        this_process(),
        REAP_BOUNDS,
        &AtomicBool::new(false),
    );

    let status = ended
        .recv_timeout(BOUND)
        .unwrap_or_else(|_| panic!("the orphan still ran: {reaped:?}"))
        .expect("the orphan's status");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{reaped:?}");
    assert_eq!(reaped.ended, vec![orphan_record.pid], "{reaped:?}");
    let mut stale = reaped.stale.clone();
    stale.sort_unstable();
    let mut expected = vec![kids.0[0].id(), kids.0[1].id()];
    expected.sort_unstable();
    assert_eq!(stale, expected, "{reaped:?}");
    assert!(
        kids.0[0].try_wait().expect("a status read").is_none(),
        "a reused pid was ended"
    );
    assert!(
        kids.0[1].try_wait().expect("a status read").is_none(),
        "another command was ended"
    );
    assert_eq!(record_files(&records), Vec::new());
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
    assert!(!alive(pid), "the expired server outlived the host");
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
