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

/// An uncommitted edit to a tracked file is not part of the checked-out
/// branch: ingest refuses the tree before any write and names the file, so
/// the edit never reaches the graph.
#[tokio::test(flavor = "multi_thread")]
async fn ingest_refuses_an_uncommitted_edit_naming_it_and_stores_nothing() {
    const EDITED: &str = "python/pkg/geometry.py";
    let world = Foundation::new();
    let committed =
        String::from_utf8(world.git.files(BRANCH)[EDITED].clone()).expect("setup: fixture is utf8");
    world.git.write_uncommitted(
        EDITED,
        &format!("{committed}\n\ndef worktree_only_marker():\n    return 1\n"),
    );
    let refusal = match world.ingest().await {
        Ok(_) => panic!("ingest of a tree with an uncommitted edit must be refused"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        refusal.contains("is dirty") && refusal.contains(EDITED),
        "the refusal must name the uncommitted file: {refusal}"
    );
    let storage = world.storage().await;
    assert!(
        storage.get_artifact(&artifact()).await.is_err(),
        "a refused ingest stored `{BRANCH}`"
    );
}
