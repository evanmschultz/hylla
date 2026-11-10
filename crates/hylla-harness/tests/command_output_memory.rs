//! A command's whole stdout lands in its file while this process's memory stays flat — for a
//! stream of many lines and for ONE line with no newline at all.
//!
//! Its own test binary, because the measure is the process's peak resident size, which any other
//! test in the same process would move.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_audit::AuditDb;
use hylla_harness::{CommandRunMeta, CommandStepRunner, ResolvedCommand, SpawnEngine};
use hylla_workflow::CancelToken;
use xxhash_rust::xxh64::Xxh64;

const SIZE: u64 = 64 * 1024 * 1024;

/// Growth of this process's PEAK resident size the two runs may cause, together. Far below
/// `SIZE`, so holding either stream in memory fails it.
const PEAK_GROWTH_BOUND: u64 = 16 * 1024 * 1024;

/// This process's peak resident size, in bytes.
fn peak_rss() -> u64 {
    // SAFETY: `getrusage` writes into the zeroed struct it is handed and reads nothing else.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut usage), 0);
        usage
    };
    let raw = u64::try_from(usage.ru_maxrss).expect("non-negative");
    // macOS reports bytes, Linux kibibytes.
    if cfg!(target_os = "macos") {
        raw
    } else {
        raw * 1024
    }
}

/// xxh64 (hex) of `pattern` repeated to `len` bytes, computed in chunks.
fn expected_hash(pattern: &[u8], len: u64) -> String {
    let mut chunk = Vec::with_capacity(64 * 1024);
    while chunk.len() + pattern.len() <= 64 * 1024 {
        chunk.extend_from_slice(pattern);
    }
    let mut hasher = Xxh64::new(0);
    let mut left = len;
    while left > 0 {
        let n = left.min(chunk.len() as u64) as usize;
        hasher.update(&chunk[..n]);
        left -= n as u64;
    }
    format!("{:016x}", hasher.digest())
}

fn command(cwd: &Utf8PathBuf, script: &str) -> ResolvedCommand {
    ResolvedCommand {
        argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
        env: BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
        cwd: cwd.clone(),
        timeout_ms: 120_000,
    }
}

fn meta(step: &str) -> CommandRunMeta {
    CommandRunMeta {
        workflow_id: "wf-memory".into(),
        workflow_run_id: "run-memory".into(),
        step_key: step.into(),
        command_id: "big-output".into(),
        applied_policy_json: r#"{"deny":[]}"#.into(),
        attempt: 1,
        prior_attempts: Vec::new(),
    }
}

#[tokio::test]
async fn multi_megabyte_stdout_is_stored_whole_with_flat_memory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let output_root = root.join("command-output");
    let audit = AuditDb::open_in_memory().await.expect("audit");
    let runner = CommandStepRunner::new(SpawnEngine::new(1), audit.clone(), output_root.clone());

    let baseline = peak_rss();
    let cases = [
        ("lines", format!("yes | head -c {SIZE}"), b"y\n".as_slice()),
        (
            "one-line",
            format!("head -c {SIZE} /dev/zero | tr '\\0' a"),
            b"a".as_slice(),
        ),
    ];
    for (step, script, pattern) in cases {
        let run = runner
            .run(command(&root, &script), meta(step), CancelToken::new())
            .await
            .expect("run");
        let out = &run.outcome;
        assert!(out.passed, "{step}: {out:?}");
        assert_eq!(out.stdout.bytes, SIZE, "{step}");
        assert_eq!(out.stdout.xxh64, expected_hash(pattern, SIZE), "{step}");
        let file = output_root.join(&out.stdout.id);
        assert_eq!(
            std::fs::metadata(file.as_std_path())
                .expect("stdout file")
                .len(),
            SIZE,
            "{step}"
        );
        assert_eq!(out.stderr.bytes, 0, "{step}");
        let row = audit
            .run(&run.audit_run_id)
            .await
            .expect("audit read")
            .expect("one audit row per run");
        assert_eq!(row.run_kind, "command");
        assert_eq!(row.output_bytes, Some(SIZE as i64));
        assert_eq!(row.transcript_xxh64, out.stdout.xxh64);
    }
    let growth = peak_rss().saturating_sub(baseline);
    assert!(
        growth < PEAK_GROWTH_BOUND,
        "peak resident size grew {growth} bytes for {SIZE}-byte outputs"
    );
}
