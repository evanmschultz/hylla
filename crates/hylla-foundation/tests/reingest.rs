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

/// Match the node version that existed when an edge opened, not a newer row
/// with the same path id: that newer row would hide a stale edge window.
fn open_edges_on_closed_versions(world: &Foundation) -> Vec<String> {
    let db = world.raw();
    let mut stmt = db
        .prepare(
            "SELECT e.from_id, e.to_id, e.relation_kind, e.version_start,
                n.node_id, n.version_start, n.version_end
         FROM edges e JOIN nodes n
           ON n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id
          AND n.branch = e.branch AND (n.node_id = e.from_id OR n.node_id = e.to_id)
          AND n.version_start <= e.version_start
          AND (n.version_end IS NULL OR e.version_start < n.version_end)
         WHERE e.version_end IS NULL AND n.version_end IS NOT NULL
         ORDER BY e.from_id, e.to_id, n.node_id",
        )
        .expect("prepare endpoint-version oracle");
    stmt.query_map([], |r| {
        Ok(format!(
            "{} -> {} [{}] edge@{} endpoint {} [{}..{})",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })
    .expect("read endpoint-version oracle")
    .collect::<Result<Vec<_>, _>>()
    .expect("decode endpoint-version oracle")
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_closes_edges_on_either_reversioned_endpoint() {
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
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "initial graph control"
    );
    let before = world.nodes().await;
    let caller = unit(&before, "src/lib.rs", "total_area");
    let callee = unit(&before, "src/shapes.rs", "area_sum");
    eprintln!(
        "caller {} callee {}; calls: {:?}",
        caller.core.id,
        callee.core.id,
        world
            .edges()
            .await
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("calls"))
            .map(|e| (&e.from, &e.to))
            .collect::<Vec<_>>()
    );
    assert!(
        world.edges().await.iter().any(|e| e.from == caller.core.id
            && e.to == callee.core.id
            && e.relation_kind.as_deref() == Some("calls")),
        "positive control: real LSP call from total_area to area_sum; {:?}",
        relations_summary(&world.edges().await)
    );
    let mut files = world.git.files(BRANCH);
    let body = files.get_mut("src/shapes.rs").expect("sample shapes");
    let changed = String::from_utf8(body.clone()).expect("utf8").replace(
        "sides.iter().map(|side| side * side).sum()",
        "sides.iter().map(|side| side.powi(2)).sum()",
    );
    assert_ne!(changed.as_bytes(), body, "edit changes callee bytes");
    *body = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "change callee body");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    let after = world.nodes().await;
    let new_callee = after
        .iter()
        .find(|n| n.core.id == callee.core.id)
        .expect("callee remains live");
    assert_ne!(
        new_callee.version.version_start, callee.version.version_start,
        "positive control: changed endpoint re-versions"
    );
    let new_caller = after
        .iter()
        .find(|n| n.core.id == caller.core.id)
        .expect("unchanged caller remains live");
    eprintln!(
        "controls: callee {:?}->{:?}; caller {:?}->{:?}",
        callee.version, new_callee.version, caller.version, new_caller.version
    );
    let historical: i64 = world
        .raw()
        .query_row(
            "SELECT count(*) FROM nodes WHERE node_id = ?1 AND version_end IS NOT NULL",
            [callee.core.id.as_str()],
            |r| r.get(0),
        )
        .expect("read historical endpoint control");
    assert!(historical > 0, "historical endpoint version survives");
    let edge_history: Vec<(i64, Option<i64>)> = world
        .raw()
        .prepare(
            "SELECT version_start, version_end FROM edges WHERE from_id = ?1 AND to_id = ?2
         AND relation_kind = 'calls' ORDER BY version_start",
        )
        .expect("prepare historical call oracle")
        .query_map([caller.core.id.as_str(), callee.core.id.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("read historical call windows")
        .collect::<Result<_, _>>()
        .expect("decode historical call windows");
    assert_eq!(edge_history.len(), 2, "old and new call windows survive");
    assert_eq!(
        edge_history[0],
        (
            callee.version.version_start.value(),
            Some(new_callee.version.version_start.value())
        )
    );
    assert_eq!(
        edge_history[1],
        (new_callee.version.version_start.value(), None)
    );
    let offenders = open_edges_on_closed_versions(&world);
    assert!(
        offenders.is_empty(),
        "open edges on closed endpoint versions: {offenders:#?}"
    );
    world.git.commit(
        BRANCH,
        None,
        world.git.files(BRANCH),
        "same bytes at later commit",
    );
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    let kept = world.nodes().await;
    assert_eq!(
        unit(&kept, "src/lib.rs", "total_area").version,
        new_caller.version,
        "positive control: unchanged rerun keeps caller version"
    );
    assert!(
        has_relation(
            &world.edges().await,
            &caller.core.id,
            &callee.core.id,
            "calls"
        ),
        "positive control: kept caller retains live call"
    );
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "kept caller edge oracle"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_reversions_rename_alias_source_window() {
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
    for (old, new) in [
        ("trimmed_len", "trimmed_size"),
        ("text.trim().len()", "text.len()"),
    ] {
        let mut files = world.git.files(BRANCH);
        let body = files.get_mut("src/lib.rs").expect("sample lib");
        let changed = String::from_utf8(body.clone())
            .expect("utf8")
            .replace(old, new);
        assert_ne!(changed.as_bytes(), body, "edit changes sample");
        *body = changed.into_bytes();
        world
            .git
            .commit(BRANCH, None, files, "change sample declaration");
        world.git.checkout(BRANCH);
        world.ingest_ok().await;
        assert!(
            world
                .edges()
                .await
                .iter()
                .any(|e| e.relation_kind.as_deref() == Some("renamed-to")),
            "positive control: real rename alias remains navigable"
        );
    }
    let offenders = open_edges_on_closed_versions(&world);
    assert!(
        offenders.is_empty(),
        "open edges on closed endpoint versions: {offenders:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn full_reingest_closes_deleted_caller_edges_and_preserves_history() {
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
        has_relation(
            &world.edges().await,
            &caller.core.id,
            &callee.core.id,
            "calls"
        ),
        "accepted real call before deletion"
    );
    let mut files = world.git.files(BRANCH);
    let body = files.get_mut("src/lib.rs").expect("sample lib");
    let text = String::from_utf8(body.clone()).expect("utf8");
    let declaration = "pub fn total_area(side: f64) -> f64 {\n    let square = Square { side };\n    describe(&square) + area_sum(&[side])\n}\n";
    assert!(
        text.contains(declaration),
        "sample deletion matches exact declaration"
    );
    *body = text.replace(declaration, "").into_bytes();
    world
        .git
        .commit(BRANCH, None, files, "delete sample caller");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    assert!(
        !world
            .nodes()
            .await
            .iter()
            .any(|n| n.core.id == caller.core.id),
        "caller deleted"
    );
    assert!(
        !world
            .edges()
            .await
            .iter()
            .any(|e| e.from == caller.core.id || e.to == caller.core.id),
        "deleted caller has no open incident edge"
    );
    let windows: Vec<(i64, Option<i64>)> = world
        .raw()
        .prepare(
            "SELECT version_start, version_end FROM edges WHERE from_id = ?1 AND to_id = ?2
         AND relation_kind = 'calls' ORDER BY version_start",
        )
        .expect("prepare deleted call history")
        .query_map([caller.core.id.as_str(), callee.core.id.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("read deleted call history")
        .collect::<Result<_, _>>()
        .expect("decode deleted call history");
    assert_eq!(
        windows,
        vec![(
            caller.version.version_start.value(),
            Some(world.head().await.value())
        )],
        "deleted call retains its closed historical window"
    );
    assert!(
        open_edges_on_closed_versions(&world).is_empty(),
        "delete endpoint oracle"
    );
}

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
