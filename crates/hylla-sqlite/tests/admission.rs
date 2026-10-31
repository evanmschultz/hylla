use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(2);
const SHORT: Duration = Duration::from_millis(60);

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().expect("owned child status").is_none() {
            self.0.kill().expect("end exact owned fixture");
        }
        self.0.wait().expect("reap exact owned fixture");
    }
}

fn child(root: &std::path::Path, mode: &str) -> OwnedChild {
    let mut child = OwnedChild(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "fixture_child", "--ignored", "--nocapture"])
            .env("HYLLA_ADMISSION_FIXTURE_ROOT", root)
            .env("HYLLA_ADMISSION_FIXTURE_MODE", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut output = BufReader::new(child.0.stdout.take().unwrap());
    let (ready, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            if output.read_line(&mut line).expect("fixture output") == 0 {
                return;
            }
            if line.trim() == "ADMITTED" {
                ready.send(()).expect("parent awaits admission");
                return;
            }
        }
    });
    received
        .recv_timeout(WAIT)
        .expect("bounded fixture admission");
    child
}

#[test]
#[ignore = "owned subprocess entry; exercised by parent cases"]
fn fixture_child() {
    let root = std::env::var_os("HYLLA_ADMISSION_FIXTURE_ROOT").expect("fixture root");
    let mode = std::env::var("HYLLA_ADMISSION_FIXTURE_MODE").unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let gate = RootAdmission::open(&root).unwrap();
            let (op, copy) = if mode == "operation" {
                (Some(gate.operation(WAIT, RETRY).await.unwrap()), None)
            } else {
                (None, Some(gate.exclusive_copy(WAIT, RETRY).await.unwrap()))
            };
            println!("ADMITTED");
            std::io::stdout().flush().unwrap();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            if line.trim() == "crash" {
                std::process::exit(37);
            }
            drop((op, copy));
        });
}

#[tokio::test]
async fn accepted_operations_span_sqlite_and_ancillary_files() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let op = gate.operation(WAIT, RETRY).await.unwrap();
    let nested = gate.nested(&op).unwrap();
    let path = dir.path().to_path_buf();
    nested
        .run_blocking(move |_| {
            let db = rusqlite::Connection::open(path.join("settings.db")).unwrap();
            db.execute_batch("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('accepted')")
                .unwrap();
            std::fs::write(path.join("ancillary"), b"accepted").unwrap();
        })
        .await
        .unwrap();
    assert!(matches!(
        gate.exclusive_copy(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    drop(op);
    let _copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
    let db = rusqlite::Connection::open(dir.path().join("settings.db")).unwrap();
    assert_eq!(
        db.query_row("SELECT v FROM t", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "accepted"
    );
    assert_eq!(
        std::fs::read(dir.path().join("ancillary")).unwrap(),
        b"accepted"
    );
}

#[tokio::test]
async fn copy_blocks_independent_descriptors_aliases_and_timeout_mutates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let _copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
    let aliases = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let other = {
        std::os::unix::fs::symlink(dir.path(), aliases.path().join("alias")).unwrap();
        RootAdmission::open(aliases.path().join("alias")).unwrap()
    };
    #[cfg(not(unix))]
    let other = RootAdmission::open(dir.path().join(".")).unwrap();
    assert!(matches!(
        other.operation(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    let attempt = async {
        let _permit = other.operation(SHORT, RETRY).await?;
        std::fs::write(dir.path().join("forbidden"), b"forbidden")?;
        Ok::<_, AdmissionError>(())
    };
    assert!(matches!(attempt.await, Err(AdmissionError::Busy)));
    assert!(!dir.path().join("forbidden").exists());
    assert!(matches!(
        other.exclusive_copy(Duration::ZERO, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    let independent = tempfile::tempdir().unwrap();
    let independent = RootAdmission::open(independent.path()).unwrap();
    let _op = independent.operation(Duration::ZERO, RETRY).await.unwrap();
}

#[tokio::test]
async fn closed_turnstile_drains_inflight_but_nested_operations_finish() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let op = gate.operation(WAIT, RETRY).await.unwrap();
    let copy = gate.exclusive_copy(WAIT, RETRY);
    tokio::pin!(copy);
    assert!(tokio::time::timeout(SHORT, &mut copy).await.is_err());
    assert!(matches!(
        gate.operation(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    let nested = gate.nested(&op).unwrap();
    drop(op);
    assert!(tokio::time::timeout(SHORT, &mut copy).await.is_err());
    drop(nested);
    let _copy = copy.await.unwrap();
}

#[tokio::test]
async fn cancelled_wait_releases_turnstile_and_wrong_root_refuses_nested() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let op = gate.operation(WAIT, RETRY).await.unwrap();
    assert!(
        tokio::time::timeout(SHORT, gate.exclusive_copy(WAIT, RETRY))
            .await
            .is_err()
    );
    let _next = gate.operation(Duration::ZERO, RETRY).await.unwrap();
    let other = tempfile::tempdir().unwrap();
    assert!(matches!(
        RootAdmission::open(other.path()).unwrap().nested(&op),
        Err(AdmissionError::WrongRoot)
    ));
}

#[tokio::test]
async fn abandoned_blocking_waiter_keeps_permit_until_closure_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let op = gate.operation(WAIT, RETRY).await.unwrap();
    let (started, running) = tokio::sync::oneshot::channel();
    let (release, finish) = std::sync::mpsc::channel();
    let (ended, done) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(op.run_blocking(move |argument| {
        drop(argument);
        started.send(()).unwrap();
        finish.recv_timeout(WAIT).unwrap();
        ended.send(()).unwrap();
    }));
    running.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(matches!(
        gate.exclusive_copy(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    release.send(()).unwrap();
    done.await.unwrap();
    let _copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
}

#[tokio::test]
async fn abandoned_copy_waiter_keeps_exclusion_until_copy_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
    let (started, running) = tokio::sync::oneshot::channel();
    let (release, finish) = std::sync::mpsc::channel();
    let (ended, done) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(copy.run_blocking(move || {
        started.send(()).unwrap();
        finish.recv_timeout(WAIT).unwrap();
        ended.send(()).unwrap();
    }));
    running.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(matches!(
        gate.operation(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    release.send(()).unwrap();
    done.await.unwrap();
    let _op = gate.operation(WAIT, RETRY).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn protocol_files_keep_their_identity_across_admission() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let identity = || {
        ["turn", "active"].map(|name| {
            let metadata =
                std::fs::metadata(dir.path().join(format!(".hylla-admission-{name}.lock")))
                    .unwrap();
            (metadata.dev(), metadata.ino())
        })
    };
    let before = identity();
    for _ in 0..3 {
        let op = gate.operation(WAIT, RETRY).await.unwrap();
        drop(op);
        let copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
        drop(copy);
    }
    assert_eq!(identity(), before);
}

#[tokio::test]
async fn independent_operations_remain_active_until_each_last_token_drops() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let other = RootAdmission::open(dir.path()).unwrap();
    let first = gate.operation(Duration::ZERO, RETRY).await.unwrap();
    let second = other.operation(Duration::ZERO, RETRY).await.unwrap();
    let nested = other.nested(&first).unwrap();
    drop(first);
    drop(second);
    assert!(matches!(
        gate.exclusive_copy(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    drop(nested);
    let copy = gate.exclusive_copy(Duration::ZERO, RETRY).await.unwrap();
    assert!(matches!(
        other.exclusive_copy(SHORT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    drop(copy);
    let _next = other.operation(Duration::ZERO, RETRY).await.unwrap();
}

#[tokio::test]
async fn cancelled_operation_waiter_and_expired_copy_leave_no_lock() {
    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
    assert!(
        tokio::time::timeout(SHORT, gate.operation(WAIT, Duration::ZERO))
            .await
            .is_err()
    );
    drop(copy);
    let op = gate.operation(Duration::ZERO, RETRY).await.unwrap();
    assert!(matches!(
        gate.exclusive_copy(SHORT, WAIT).await,
        Err(AdmissionError::Busy)
    ));
    let second = gate.operation(Duration::ZERO, RETRY).await.unwrap();
    drop((op, second));
    let _copy = gate.exclusive_copy(Duration::ZERO, RETRY).await.unwrap();
}

#[tokio::test]
async fn contended_attempt_cannot_succeed_after_deadline() {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    for copy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let gate = RootAdmission::open(dir.path()).unwrap();
        let held = gate.exclusive_copy(Duration::ZERO, RETRY).await.unwrap();
        let attempt = async {
            if copy {
                gate.exclusive_copy(SHORT, RETRY).await.map(drop)
            } else {
                gate.operation(SHORT, RETRY).await.map(drop)
            }
        };
        tokio::pin!(attempt);
        assert!(matches!(
            attempt
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending
        ));
        // A free lock after scheduler delay must not revive an expired wait.
        tokio::time::sleep(SHORT + RETRY).await;
        drop(held);
        let result = attempt.await;
        assert!(
            matches!(result, Err(AdmissionError::Busy)),
            "late lock success must be refused (copy={copy}): {result:?}"
        );
        let accepted = gate.operation(Duration::ZERO, RETRY).await.unwrap();
        drop(accepted);
        let _accepted = gate.exclusive_copy(Duration::ZERO, RETRY).await.unwrap();
    }
}

#[tokio::test]
async fn retry_sleep_is_bounded_by_remaining_wait() {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    let dir = tempfile::tempdir().unwrap();
    let gate = RootAdmission::open(dir.path()).unwrap();
    let _held = gate.exclusive_copy(Duration::ZERO, RETRY).await.unwrap();
    for copy in [false, true] {
        let attempt = async {
            if copy {
                gate.exclusive_copy(SHORT, WAIT).await.map(drop)
            } else {
                gate.operation(SHORT, WAIT).await.map(drop)
            }
        };
        tokio::pin!(attempt);
        assert!(matches!(
            attempt
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending
        ));
        let result = tokio::time::timeout(SHORT + SHORT, &mut attempt)
            .await
            .expect("long retry must not extend the short admission wait");
        assert!(matches!(result, Err(AdmissionError::Busy)));
    }
    assert!(matches!(
        gate.operation(Duration::ZERO, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    assert!(matches!(
        gate.exclusive_copy(Duration::ZERO, RETRY).await,
        Err(AdmissionError::Busy)
    ));
}

#[test]
fn roots_must_exist_and_be_directories() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        RootAdmission::open(dir.path().join("missing")),
        Err(AdmissionError::Io(_))
    ));
    let file = dir.path().join("file");
    std::fs::write(&file, b"not a directory").unwrap();
    assert!(matches!(
        RootAdmission::open(file),
        Err(AdmissionError::Io(_))
    ));
}

#[tokio::test]
async fn real_process_operations_and_copy_release_on_crash() {
    for mode in ["operation", "copy"] {
        let dir = tempfile::tempdir().unwrap();
        let mut owned = child(dir.path(), mode);
        let gate = RootAdmission::open(dir.path()).unwrap();
        assert!(matches!(
            gate.exclusive_copy(SHORT, RETRY).await,
            Err(AdmissionError::Busy)
        ));
        if mode == "copy" {
            assert!(matches!(
                gate.operation(SHORT, RETRY).await,
                Err(AdmissionError::Busy)
            ));
        } else {
            let _accepted = gate.operation(SHORT, RETRY).await.unwrap();
        }
        owned
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"crash\n")
            .unwrap();
        assert_eq!(owned.0.wait().unwrap().code(), Some(37));
        let _copy = gate.exclusive_copy(WAIT, RETRY).await.unwrap();
    }
}
