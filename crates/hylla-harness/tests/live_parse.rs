//! Live integration (H5 ↔ H4): drive REAL captured CLI fixtures through the
//! actual spawn engine via [`parser_for_mode`], proving the [`LineParser`] impls
//! wire up end-to-end (no mocks — a real `cat` process tees the fixture bytes
//! through the engine's stdout drain into the parser).
//!
//! [`LineParser`]: hylla_harness::LineParser

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_harness::rundir::RunDir;
use hylla_harness::{OutcomeStatus, OutputMode, SpawnEngine, SpawnRequest, parser_for_mode};
use tokio_util::sync::CancellationToken;

/// Absolute path to a committed fixture.
fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/{name}",
        hylla_test_support::test_package_dir_str()
    )
}

/// `cat <fixture>` through a fresh seeded run dir + the mode's parser.
async fn run_fixture(mode: OutputMode, name: &str) -> hylla_harness::RunOutcome {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let dir = RunDir::new(&base, "live-parse").seed().await.expect("seed");

    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    let req = SpawnRequest {
        argv: vec!["cat".to_string(), fixture(name)],
        env,
        cwd: dir.workspace(),
        timeout_ms: 10_000,
        transcript: dir.transcript(),
        output: hylla_harness::spawn::TranscriptOptions::default(),
    };

    SpawnEngine::new(2)
        .run(req, parser_for_mode(mode), CancellationToken::new())
        .await
        .expect("run")
}

#[tokio::test]
async fn claude_stream_json_fixture_runs_to_success_with_result_text() {
    let out = run_fixture(OutputMode::ClaudeJson, "claude_stream_json_hi.jsonl").await;
    assert_eq!(out.status, OutcomeStatus::Success);
    assert_eq!(out.result_text.as_deref(), Some("hi"));
    // Engine rolled usage up from the parser's terminal RunEvent::Usage.
    let usage = out.usage.expect("usage rolled up");
    assert_eq!(usage.output_tokens, 14);
}

#[tokio::test]
async fn codex_jsonl_fixture_runs_to_success_with_result_text() {
    let out = run_fixture(OutputMode::CodexJsonl, "codex_jsonl_hi.jsonl").await;
    assert_eq!(out.status, OutcomeStatus::Success);
    assert_eq!(out.result_text.as_deref(), Some("hi"));
}

#[tokio::test]
async fn text_fixture_runs_to_single_result_at_eof() {
    let out = run_fixture(OutputMode::Text, "text_omp_hi.txt").await;
    assert_eq!(out.status, OutcomeStatus::Success);
    assert_eq!(
        out.result_text.as_deref(),
        Some("Hi! How can I assist you today?")
    );
}
