//! Exclusive root admission must outlive every handle to a CLI-opened corpus.

use std::time::Duration;

use hylla_cli::cmd::common::{HostEnv, open_corpus_with_cascade, resolve_dirs};
use hylla_sqlite::admission::{AdmissionError, RootAdmission};

// A refusal should not require a long-running copy or touch any live data.
const COPY_WAIT: Duration = Duration::from_millis(60);
const COPY_RETRY: Duration = Duration::from_millis(2);

async fn assert_copy_busy(gate: &RootAdmission, state: &str) {
    match gate.exclusive_copy(COPY_WAIT, COPY_RETRY).await {
        Ok(copied) => panic!("a copy of a live corpus's data root succeeded ({state}): {copied:?}"),
        Err(AdmissionError::Busy) => {}
        Err(other) => panic!("a live corpus refuses a copy with Busy ({state}), got {other:?}"),
    }
}

#[tokio::test]
async fn a_live_corpus_open_refuses_an_exclusive_copy_of_its_data_root() {
    let dir = tempfile::tempdir().expect("a temp data root");
    let root = camino::Utf8PathBuf::from_path_buf(dir.path().join("state")).expect("utf8 root");
    let env = HostEnv::with_data_dir(&root);

    // Admission must cover the root resolved by the production opener.
    let dirs = resolve_dirs(&env).await.expect("resolve the data dirs");
    assert_eq!(dirs.root.path, root, "the injected dir is the data root");
    let (corpus, _cascade, _embedding_dim) = open_corpus_with_cascade(&env)
        .await
        .expect("the production path opens a real corpus");
    let gate = RootAdmission::open(&dirs.root.path).expect("the root's admission files");

    assert_copy_busy(&gate, "the original corpus handle is alive").await;

    let remaining = corpus.clone();
    drop(corpus);
    assert_copy_busy(&gate, "only the cloned corpus handle remains").await;

    drop(remaining);
    let copied = gate
        .exclusive_copy(COPY_WAIT, COPY_RETRY)
        .await
        .expect("exclusive copy admission succeeds after the final corpus handle drops");
    drop(copied);
}

#[tokio::test]
async fn a_closed_corpus_accepts_exclusive_copy_admission() {
    let dir = tempfile::tempdir().expect("a temp data root");
    let root = camino::Utf8PathBuf::from_path_buf(dir.path().join("state")).expect("utf8 root");
    let env = HostEnv::with_data_dir(&root);
    let dirs = resolve_dirs(&env).await.expect("resolve the data dirs");
    assert_eq!(dirs.root.path, root, "the injected dir is the data root");
    let (corpus, _cascade, _embedding_dim) = open_corpus_with_cascade(&env)
        .await
        .expect("the production path opens a real corpus");
    let gate = RootAdmission::open(&dirs.root.path).expect("the root's admission files");
    drop(corpus);

    // This control uses the same real opener so setup errors cannot explain a refusal.
    let copied = gate
        .exclusive_copy(COPY_WAIT, COPY_RETRY)
        .await
        .expect("an otherwise identical closed corpus accepts copy admission");
    drop(copied);
}
