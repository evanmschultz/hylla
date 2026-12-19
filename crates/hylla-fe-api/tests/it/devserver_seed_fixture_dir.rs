//! `--seed-fixture-dir` names the tree `--seed-fixture` ingests, so a devserver built in one
//! checkout seeds the checkout it serves: a front-end lane runs main's prebuilt devserver, whose
//! compiled-in manifest dir is a build checkout that no longer exists.

use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

/// Runs the devserver until it exits. A run that would serve binds a free port, so an ignored flag
/// shows as a server still running at the deadline, never as a bind error.
fn run(args: &[&str], data: &std::path::Path) -> Output {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("a free loopback port")
        .port();
    let mut child = crate::devserver_command()
        .args(args)
        .env("HYLLA_FE_API_ADDR", format!("127.0.0.1:{port}"))
        .env("HYLLA_DATA_DIR", data)
        .env("HYLLA_MODELS__EMBED_CONTENT__MODEL", "fixture/embed")
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "8")
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", "32768")
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env(
            "HYLLA_PROVIDERS__FIXTURE__BASE_URL",
            "http://127.0.0.1:1/v1",
        )
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "2000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "1000")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("devserver binary spawns");
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().expect("devserver status").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill(); // best effort: the panic below names the hang
            let _ = child.wait();
            panic!("devserver {args:?} still ran after 60s instead of refusing");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    child.wait_with_output().expect("devserver output")
}

mod real_program {
    use super::*;

    /// The seed reads the named dir, not the compiled-in fixture: a dir that does not exist fails the
    /// start, naming it.
    #[test]
    fn seed_fixture_reads_the_named_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("named-fixture-dir-that-does-not-exist");
        let out = run(
            &[
                "--seed-fixture",
                "--seed-fixture-dir",
                missing.to_str().expect("utf-8 tempdir"),
            ],
            &tmp.path().join("data"),
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "seeding a missing dir started: {stderr}"
        );
        assert!(
            stderr.contains("named-fixture-dir-that-does-not-exist"),
            "the failure does not name the dir it was given: {stderr}"
        );
    }

    /// A location with nothing to seed is a usage error, never ignored.
    #[test]
    fn seed_fixture_dir_without_seed_fixture_is_refused() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let out = run(
            &["--seed-fixture-dir", "fixtures/e2e-seed"],
            &tmp.path().join("data"),
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "a lone --seed-fixture-dir started: {stderr}"
        );
        assert!(stderr.contains("--seed-fixture"), "{stderr}");
    }
}
