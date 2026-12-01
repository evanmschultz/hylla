//! Ingest reads the repository and writes nothing into it, so the same
//! repository ingests twice.
//!
//! The dirty-tree refusal is ratified and stays: a work tree that matches no
//! commit may not be stamped with one. What may not happen is ingest TRIPPING
//! THAT GUARD ITSELF — a language server rooted at the user's checkout
//! materialises build state there (rust-analyzer lands `Cargo.lock` and a
//! whole `target/` tree), and the next ingest of that repository is refused.

use crate::support;

use support::*;

/// The same repository, a commit later. Re-ingesting the IDENTICAL commit is
/// separately refused — one git hash maps to one snapshot, write-once — so the
/// second ingest gets a new commit, which is the case every re-ingest of a
/// worked-on repository actually is.
#[tokio::test(flavor = "multi_thread")]
async fn same_repository_ingests_again_after_a_commit() {
    let world = Foundation::new();
    world.ingest_ok().await;

    let mut files = world.git.files(BRANCH);
    files.insert(
        "rust/src/added.rs".to_owned(),
        b"pub fn added() {}\n".into(),
    );
    world.git.commit(BRANCH, None, files, "add a file");
    world.git.checkout(BRANCH);

    if let Err(e) = world.ingest().await {
        panic!("the second ingest of the same repository was refused: {e:#}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_writes_no_file_into_the_repository_it_reads() {
    let world = Foundation::new();
    let before = world.git.worktree_files();
    world.ingest_ok().await;
    let after = world.git.worktree_files();
    let written: Vec<&String> = after.difference(&before).collect();
    assert!(
        written.is_empty(),
        "ingest wrote {} file(s) into the checkout it was reading: {written:#?}",
        written.len()
    );
}
