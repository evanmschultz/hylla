//! Real board writes must distinguish an unknown lock holder from diagnostic history.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer};
use hylla_storage::StorageError;
use hylla_storage_sqlite::SqliteError;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkError, WorkGraph};

const CHILD_ADDRESS: &str = "HYLLA_LOCKDIAG_TEST_ADDRESS";
const CHILD_DATABASE: &str = "HYLLA_LOCKDIAG_TEST_DATABASE";
const CHILD_MODE: &str = "HYLLA_LOCKDIAG_TEST_MODE";
const CHILD_BOUND: Duration = Duration::from_secs(5);
const REFUSAL_BOUND: Duration = Duration::from_secs(1);

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(
        Layer::defaults(
            "[storage.write]\nbusy_timeout_ms = 20\nmax_attempts = 2\nbase_backoff_ms = 0\nmax_backoff_ms = 0\n",
        )
        .expect("short declared contention policy"),
    );
    cascade
}

fn card(key: &str) -> NewCard {
    NewCard {
        key: key.into(),
        author: Author::new("lockdiag-test").expect("author"),
        title: "Owned SQLite lock diagnostic probe".into(),
        column: "running".into(),
        body: "This card exists only in a fresh test-owned database.".into(),
        to: Vec::new(),
    }
}

// Socket deadlines bound lock holding after readiness, not arbitrary initialization.
// Observation never blocks in wait() and never signals an overdue child.
fn observe_exit(child: &mut Child) -> Result<std::process::ExitStatus, String> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        if started.elapsed() >= CHILD_BOUND {
            return Err(format!(
                "owned child {} has not exited; no kill fallback or universal deadline",
                child.id()
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Holder {
    child: Child,
    channel: TcpStream,
}

impl Drop for Holder {
    fn drop(&mut self) {
        // A closed socket also releases the child; it may already have self-released.
        let _release = self.channel.write_all(b"R");
        let _closed = self.channel.shutdown(Shutdown::Both);
        let result = observe_exit(&mut self.child);
        if !std::thread::panicking() {
            assert!(
                result.as_ref().is_ok_and(|status| status.success()),
                "lock-holder exit: {result:?}"
            );
        } else if !result.as_ref().is_ok_and(|status| status.success()) {
            // Preserve the original assertion failure even when reporting also fails.
            let _delivery = writeln!(
                std::io::stderr().lock(),
                "lock-holder exit during unwinding: {result:?}"
            );
        }
    }
}

fn start_holder(path: &Utf8PathBuf, mode: &str) -> Holder {
    let listener = TcpListener::bind("127.0.0.1:0").expect("owned loopback listener");
    listener.set_nonblocking(true).expect("bounded accept");
    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "lock_holder_child", "--nocapture"])
        .env(
            CHILD_ADDRESS,
            listener.local_addr().expect("address").to_string(),
        )
        .env(CHILD_DATABASE, path.as_str())
        .env(CHILD_MODE, mode)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn owned lock holder");
    let started = Instant::now();
    let channel = loop {
        match listener.accept() {
            Ok((channel, _)) => break channel,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if let Some(status) = child.try_wait().expect("check designated child entry") {
                    panic!("designated lock-holder entry exited before connecting: {status}");
                }
                if started.elapsed() >= CHILD_BOUND {
                    let exit = observe_exit(&mut child);
                    panic!("child did not connect within its observation bound; exit: {exit:?}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                let exit = observe_exit(&mut child);
                panic!("accept failed: {error}; child exit: {exit:?}");
            }
        }
    };
    let mut holder = Holder { child, channel };
    // Accepted sockets can inherit the listener's nonblocking mode on this host.
    // Deadlines constrain blocking I/O; they do not make nonblocking reads wait.
    holder
        .channel
        .set_nonblocking(false)
        .expect("blocking readiness channel");
    holder
        .channel
        .set_read_timeout(Some(CHILD_BOUND))
        .expect("read bound");
    holder
        .channel
        .set_write_timeout(Some(CHILD_BOUND))
        .expect("write bound");
    let mut signal = [0];
    holder
        .channel
        .read_exact(&mut signal)
        .expect("child acquired its real transaction");
    assert_eq!(
        signal, *b"H",
        "only a successfully acquired lock signals readiness"
    );
    holder
}

#[test]
fn lock_holder_child() {
    let Ok(address) = std::env::var(CHILD_ADDRESS) else {
        // The ordinary suite invocation is not a request to hold a lock.
        return;
    };
    let path = Utf8PathBuf::from(std::env::var(CHILD_DATABASE).expect("owned database"));
    let mode = std::env::var(CHILD_MODE).expect("declared child mode");
    let mut channel =
        TcpStream::connect_timeout(&address.parse().expect("parent address"), CHILD_BOUND)
            .expect("connect to parent");
    channel
        .set_read_timeout(Some(CHILD_BOUND))
        .expect("finite self-release");
    channel
        .set_write_timeout(Some(CHILD_BOUND))
        .expect("bounded ready signal");
    // Initialization precedes the handshake; only transaction holding is finite.
    let mut connection = rusqlite::Connection::open(path.as_std_path()).expect("owned participant");
    connection
        .busy_timeout(Duration::ZERO)
        .expect("no implicit child lock wait");
    if mode == "instrumented" {
        let transaction = hylla_sqlite::Conn::begin_immediate(&mut connection, "storage.apply")
            .expect("real instrumented acquisition");
        channel.write_all(b"H").expect("signal after publication");
        let mut release = [0];
        let _release = channel.read_exact(&mut release);
        transaction.rollback().expect("normal instrumented release");
        return;
    }
    match mode.as_str() {
        "writer" => connection
            .execute_batch("BEGIN IMMEDIATE")
            .expect("real writer lock"),
        "reader" => {
            connection
                .execute_batch("BEGIN DEFERRED")
                .expect("reader transaction");
            connection
                .query_row("SELECT count(node_id) FROM nodes", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect("establish real reader snapshot");
        }
        _ => panic!("unknown lock mode"),
    }
    channel
        .write_all(b"H")
        .expect("signal only after acquisition");
    let mut release = [0];
    // EOF, deadline and explicit release all end this child's own transaction.
    let _release = channel.read_exact(&mut release);
    connection
        .execute_batch("ROLLBACK")
        .expect("normal lock release");
}

fn publication_rows(path: &Utf8PathBuf) -> (i64, i64) {
    let connection =
        rusqlite::Connection::open(path.as_std_path()).expect("owned verification connection");
    connection
        .query_row(
            "SELECT (SELECT count(node_id) FROM nodes), (SELECT count(from_id) FROM edges)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read publication rows, including closed windows")
}

#[tokio::test]
async fn raw_cross_process_writer_reports_unknown_holder_without_partial_card() {
    let temporary = tempfile::tempdir().expect("fresh owned state");
    let path = Utf8PathBuf::from_path_buf(temporary.path().join("work.db")).expect("UTF-8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("preinitialize parent");
    let columns = DeclaredColumns::new(["running"]).expect("declared column");
    work.create_card(card("seed"), &columns)
        .await
        .expect("seed all normal card prerequisites");
    let before = publication_rows(&path);
    let holder = start_holder(&path, "writer");
    let started = Instant::now();
    let result = work.create_card(card("blocked"), &columns).await;
    let elapsed = started.elapsed();
    let during = publication_rows(&path);
    drop(holder);

    let error = result.expect_err("the child still owns the real write lock");
    assert!(
        elapsed < REFUSAL_BOUND,
        "short declared lock refusal took {elapsed:?}"
    );
    assert_eq!(
        during, before,
        "a refused card must publish no node or edge version"
    );
    let WorkError::Storage(StorageError::Backend(source)) = &error else {
        panic!("expected typed storage contention, got {error:?}");
    };
    let sqlite = source
        .downcast_ref::<SqliteError>()
        .expect("typed SQLite source");
    assert!(
        matches!(sqlite, SqliteError::WriteContention { database, attempts: 2, .. } if database == path.as_str()),
        "refusal must preserve database identity and declared attempt count: {sqlite:?}"
    );
    let made = work
        .create_card(card("blocked"), &columns)
        .await
        .expect("normal release permits retry of the same key");
    assert_eq!(
        work.node(&made.id).await.expect("durable retry").uuid,
        made.uuid
    );
    assert_eq!(
        work.nodes_of(hylla_work::WorkNodeKind::Card)
            .await
            .expect("cards")
            .len(),
        2
    );
    drop(work);
    let reopened = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("reopen after release");
    assert_eq!(
        reopened
            .node(&made.id)
            .await
            .expect("retry survives reopen")
            .uuid,
        made.uuid
    );
    assert_eq!(
        reopened
            .nodes_of(hylla_work::WorkNodeKind::Card)
            .await
            .expect("durable cards")
            .len(),
        2
    );

    // The fixture knows the child's PID; production does not. Never pass it in as attribution.
    let diagnostic = sqlite.to_string();
    let holders: Vec<_> = diagnostic.match_indices("holder:").collect();
    assert_eq!(
        holders.len(),
        1,
        "one unambiguous holder attribution is required: {diagnostic}"
    );
    let attribution = diagnostic[holders[0].0 + "holder:".len()..].trim_start();
    assert!(
        attribution.strip_prefix("unknown").is_some_and(|rest| {
            rest.chars()
                .next()
                .is_none_or(|next| !next.is_alphanumeric() && next != '_')
        }),
        "uninstrumented SQLite writer must report holder: unknown, not an inferred fixture PID; got {sqlite}"
    );
}

#[tokio::test]
async fn instrumented_cross_process_acquisition_is_history_not_current_ownership() {
    let temporary = tempfile::tempdir().expect("fresh owned state");
    let path = Utf8PathBuf::from_path_buf(temporary.path().join("work.db")).expect("UTF-8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("initialize before holding");
    let columns = DeclaredColumns::new(["running"]).unwrap();
    work.create_card(card("seed"), &columns).await.unwrap();
    let before = publication_rows(&path);
    let holder = start_holder(&path, "instrumented");
    let observed = hylla_sqlite::diagnostics::last_observed(path.as_str());
    assert!(
        observed.contains(&format!("pid={}", holder.child.id())),
        "{observed}"
    );
    assert!(observed.contains("storage.apply"), "{observed}");
    assert!(observed.contains("cleared=false"), "{observed}");
    let error = work
        .create_card(card("blocked-instrumented"), &columns)
        .await
        .unwrap_err();
    let diagnostic = error.to_string();
    assert!(diagnostic.contains("holder: unknown"), "{diagnostic}");
    assert!(
        diagnostic.contains("last observed acquisition:"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("storage.apply"), "{diagnostic}");
    assert_eq!(publication_rows(&path), before);
    drop(holder);
    let cleared = hylla_sqlite::diagnostics::last_observed(path.as_str());
    assert!(cleared.contains("cleared=true"), "{cleared}");
    let raw = start_holder(&path, "writer");
    let stale = work
        .create_card(card("blocked-raw"), &columns)
        .await
        .unwrap_err()
        .to_string();
    assert!(stale.contains("holder: unknown"), "{stale}");
    assert!(stale.contains("cleared=true"), "{stale}");
    assert!(stale.contains("may be stale"), "{stale}");
    drop(raw);
    work.create_card(card("blocked-instrumented"), &columns)
        .await
        .unwrap();
}

#[tokio::test]
async fn held_cross_process_reader_permits_real_card_publication() {
    let temporary = tempfile::tempdir().expect("fresh owned state");
    let path = Utf8PathBuf::from_path_buf(temporary.path().join("work.db")).expect("UTF-8");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("preinitialize parent");
    let columns = DeclaredColumns::new(["running"]).expect("declared column");
    work.create_card(card("seed"), &columns)
        .await
        .expect("seed card prerequisites");
    let holder = start_holder(&path, "reader");
    let started = Instant::now();
    let result = work.create_card(card("reader-control"), &columns).await;
    let elapsed = started.elapsed();
    drop(holder);
    assert!(
        elapsed < REFUSAL_BOUND,
        "reader control must finish before child self-release: {elapsed:?}"
    );
    let made = result.expect("a held WAL reader is not a writer-lock holder");
    assert_eq!(
        work.node(&made.id).await.expect("published card").uuid,
        made.uuid
    );
    drop(work);
    let reopened = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("reopen reader control");
    assert_eq!(
        reopened
            .node(&made.id)
            .await
            .expect("reader control survives reopen")
            .uuid,
        made.uuid
    );
}
