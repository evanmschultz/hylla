//! Ingest reads exactly the branch the checkout has checked out.

use crate::support;

use support::*;

/// A checkout on another branch is stored under that branch, never under
/// `main`: the branch is the checkout's, always.
#[tokio::test(flavor = "multi_thread")]
async fn ingest_stores_a_checkout_under_the_branch_it_has_checked_out() {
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
    let result = world.ingest().await;
    assert!(
        result.is_ok(),
        "ingest of a checkout on `feature` failed: {:?}",
        result.as_ref().err().map(|e| format!("{e:#}"))
    );
    let storage = world.storage().await;
    let on_feature = hylla_model::ArtifactRef::new(ARTIFACT_ID, "feature").expect("artifact ref");
    assert!(
        storage.get_artifact(&on_feature).await.is_ok(),
        "nothing stored under `feature`"
    );
    assert!(
        storage.get_artifact(&artifact()).await.is_err(),
        "a checkout on `feature` was stored under `{BRANCH}`"
    );
}

/// Bytes present only in the worktree are not part of the checked-out branch
/// and never reach the graph.
#[tokio::test(flavor = "multi_thread")]
async fn ingest_reads_checked_out_branch_objects_not_worktree() {
    let world = Foundation::new();
    let committed = String::from_utf8(world.git.files(BRANCH)["python/pkg/geometry.py"].clone())
        .expect("setup: fixture is utf8");
    world.git.write_uncommitted(
        "python/pkg/geometry.py",
        &format!("{committed}\n\ndef worktree_only_marker():\n    return 1\n"),
    );
    let result = world.ingest_with(true).await;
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
