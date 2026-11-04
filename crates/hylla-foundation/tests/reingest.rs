//! Ingest reads the repository and writes nothing into it, so the same
//! repository ingests twice.
//!
//! The dirty-tree refusal is ratified and stays: a work tree that matches no
//! commit may not be stamped with one. What may not happen is ingest TRIPPING
//! THAT GUARD ITSELF — a language server rooted at the user's checkout
//! materialises build state there (rust-analyzer lands `Cargo.lock` and a
//! whole `target/` tree), and the next ingest of that repository is refused.

mod support;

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
async fn full_reingest_keeps_unchanged_caller_generation_when_callee_changes() {
    require_server("rust");
    let files = fixture_files()
        .into_iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix("rust/")
                .map(|path| (path.to_owned(), bytes))
        })
        .collect();
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let before = world.nodes().await;
    let caller = unit(&before, "src/lib.rs", "total_area");
    let callee = unit(&before, "src/shapes.rs", "area_sum");
    assert!(
        world.edges().await.iter().any(|edge| {
            edge.from == caller.core.id
                && edge.to == callee.core.id
                && edge.relation_kind.as_deref() == Some("calls")
        }),
        "initial real LSP call must exist"
    );
    let caller_uuid: String = world.raw().query_row(
        "SELECT uuid FROM nodes WHERE artifact_id = ?1 AND branch = ?2 AND node_id = ?3 AND version_end IS NULL",
        [ARTIFACT_ID, BRANCH, caller.core.id.as_str()], |row| row.get(0),
    ).expect("initial caller generation");

    let mut files = world.git.files(BRANCH);
    let body = files.get_mut("src/shapes.rs").expect("callee source");
    let changed = String::from_utf8(body.clone()).unwrap().replace(
        "sides.iter().map(|side| side * side).sum()",
        "sides.iter().map(|side| side.powi(2)).sum()",
    );
    assert_ne!(changed.as_bytes(), body, "callee bytes must change");
    *body = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "change callee only");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    let after = world.nodes().await;
    let new_callee = unit(&after, "src/shapes.rs", "area_sum");
    assert_ne!(
        new_callee.version.version_start,
        callee.version.version_start
    );
    let new_caller = unit(&after, "src/lib.rs", "total_area");
    let current: (String, i64, Option<i64>) = world.raw().query_row(
        "SELECT uuid, version_start, version_end FROM nodes WHERE artifact_id = ?1 AND branch = ?2 AND node_id = ?3 AND version_end IS NULL",
        [ARTIFACT_ID, BRANCH, caller.core.id.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).expect("current caller generation");
    assert_eq!(
        current,
        (caller_uuid, caller.version.version_start.value(), None),
        "unchanged caller must keep its stored generation and open window"
    );
    assert_eq!(new_caller.version, caller.version);
    let connection = world.raw();
    let mut query = connection.prepare(
        "SELECT version_start, version_end FROM edges WHERE artifact_id = ?1 AND branch = ?2 AND from_id = ?3 AND to_id = ?4 AND relation_kind = 'calls' ORDER BY version_start",
    ).unwrap();
    let windows: Vec<(i64, Option<i64>)> = query
        .query_map(
            [
                ARTIFACT_ID,
                BRANCH,
                caller.core.id.as_str(),
                callee.core.id.as_str(),
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        windows,
        vec![
            (
                callee.version.version_start.value(),
                Some(new_callee.version.version_start.value())
            ),
            (new_callee.version.version_start.value(), None),
        ],
        "edge must follow the changed endpoint without restating its caller"
    );
    world
        .git
        .commit(BRANCH, None, world.git.files(BRANCH), "unchanged control");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    assert_eq!(
        unit(&world.nodes().await, "src/lib.rs", "total_area").version,
        caller.version
    );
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
