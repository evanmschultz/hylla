//! Ingest reads exactly the DECLARED branch (DL-348 item 5, DL-345 (4)).

mod support;

use support::*;

/// `text` names `branch` as a whole token (bare or as `refs/heads/<branch>`).
/// A substring match would let `main` be satisfied by `domain` or `mainline`.
fn names_branch(text: &str, branch: &str) -> bool {
    let full_ref = format!("refs/heads/{branch}");
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '.')))
        .map(|token| token.trim_end_matches('.'))
        .any(|token| token == branch || token == full_ref)
}

#[tokio::test(flavor = "multi_thread")]
async fn ingest_refuses_when_checked_out_branch_differs() {
    let world = Foundation::new();
    let mut feature = world.git.files(BRANCH);
    feature.insert(
        "python/pkg/feature.py".to_owned(),
        b"def feature_only():\n    return 1\n".to_vec(),
    );
    world
        .git
        .commit("feature", Some(BRANCH), feature, "feature work");
    world.git.checkout("feature");
    let result = world.ingest_with(BRANCH, false).await;
    let refused_naming_both = result.as_ref().err().is_some_and(|e| {
        let text = format!("{e:#}");
        names_branch(&text, "feature") && names_branch(&text, BRANCH)
    });
    assert!(
        refused_naming_both,
        "ingest declared `{BRANCH}` while `feature` is checked out and did not refuse naming \
         both branches; got {:?}",
        result
            .map(|r| r.ingest.nodes_written)
            .map_err(|e| format!("{e:#}"))
    );
}

/// Bytes present only in the worktree are not part of the declared branch and
/// never reach the graph.
#[tokio::test(flavor = "multi_thread")]
async fn ingest_reads_declared_branch_objects_not_worktree() {
    let world = Foundation::new();
    let committed = String::from_utf8(world.git.files(BRANCH)["python/pkg/geometry.py"].clone())
        .expect("setup: fixture is utf8");
    world.git.write_uncommitted(
        "python/pkg/geometry.py",
        &format!("{committed}\n\ndef worktree_only_marker():\n    return 1\n"),
    );
    let result = world.ingest_with(BRANCH, true).await;
    let leaked = match &result {
        Ok(_) => world
            .nodes()
            .await
            .iter()
            .any(|n| n.core.name == "worktree_only_marker"),
        Err(_) => false,
    };
    assert!(
        result.is_ok() && !leaked,
        "ingest of `{BRANCH}` must read its committed objects: ok={}, uncommitted \
         `worktree_only_marker` in graph={leaked}, error={:?}",
        result.is_ok(),
        result.as_ref().err().map(|e| format!("{e:#}"))
    );
}
