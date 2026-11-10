use super::*;
use crate::projection::{ProjectionError, normalized_hash, position};
use hylla_model::{PlacementSelection, PlacementSelector};
use hylla_storage::{CandidatePlacementEffect, CandidatePlacementTarget, PlacementCoordinates};

fn located_simple(pin: Snapshot) -> ChangeSet {
    let mut changes = simple(pin);
    for node in &mut changes.nodes {
        let locator = node.core.locator.as_mut().unwrap();
        locator.file_norm_hash = normalized_hash(b"abcd");
        let start = locator.start_byte as usize;
        let end = locator.end_byte as usize;
        locator.region_hash = normalized_hash(&b"abcd"[start..end]);
        locator.start_line = 1;
        locator.start_col = start as u32;
        locator.end_line = 1;
        locator.end_col = end as u32;
    }
    changes
}

async fn publish(s: &SqliteStorage, base: Option<Snapshot>, pin: Snapshot, changes: ChangeSet) {
    let mut request = candidate(s, base, pin, changes).await;
    request.geometry_effects = request.changes.nodes.iter().filter_map(|n| {
        let l = n.core.locator.as_ref()?;
        Some(CandidatePlacementEffect {
            target: CandidatePlacementTarget::CandidateNew(n.core.id.clone()), expected: None,
            coordinates: PlacementCoordinates {
                file_path: l.file_path.to_string(), start_byte: l.start_byte, end_byte: l.end_byte,
                start_line: l.start_line, start_col: l.start_col, end_line: l.end_line, end_col: l.end_col,
            },
            valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(pin)).unwrap(),
        })
    }).collect();
    s.apply_ingest_candidate(request).await.unwrap();
    finalize(s, pin).await;
}

async fn projection_store() -> SqliteStorage {
    let s = SqliteStorage::open_in_memory().await.unwrap();
    s.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap()).unwrap();
    s.ensure_schema().await.unwrap();
    publish(&s, None, at(1), located_simple(at(1))).await;
    s
}

fn selected(projection: hylla_model::NodeProjection) -> hylla_model::SelectedPlacement {
    let PlacementSelection::Selected(selected) = projection.placement else { panic!("not selected") };
    selected
}

async fn publish_moved_retained_b(s: &SqliteStorage) {
    let scope = Scope::Artifact(artifact());
    let windows = s.node_windows(&scope, &id("b")).await.unwrap();
    let live = windows.iter().find(|w| w.end.is_none()).unwrap();
    let guard = hylla_storage::CandidateGenerationGuard {
        node_id: id("b"), expected_uuid: live.uuid.clone(),
        expected_version_start: s.get_mutation_node(&scope, &id("b")).await.unwrap().version.version_start,
    };
    let expected = s.candidate_placement(&artifact(), &guard).await.unwrap().unwrap();
    let mut changes = located_simple(at(2));
    changes.nodes.retain(|n| n.core.id != id("b"));
    for node in &mut changes.nodes {
        let l = node.core.locator.as_mut().unwrap();
        l.file_raw_hash = hash("xabcd");
        l.file_norm_hash = normalized_hash(b"xabcd");
        if node.core.id == id("file") {
            l.end_byte = 5; l.end_col = 5;
            l.region_hash = normalized_hash(b"xabcd");
        } else {
            node.core.content = Some("xab".into());
            l.end_byte = 3; l.end_col = 3;
            l.region_hash = normalized_hash(b"xab");
        }
    }
    changes.edges = vec![edge("file", "a", 0, 0..3, at(2)), edge("file", "b", 1, 3..5, at(2))];
    let mut request = candidate(s, Some(at(1)), at(2), changes).await;
    for n in &request.changes.nodes {
        let l = n.core.locator.as_ref().unwrap();
        request.geometry_effects.push(CandidatePlacementEffect {
            target: CandidatePlacementTarget::CandidateNew(n.core.id.clone()), expected: None,
            coordinates: PlacementCoordinates { file_path: l.file_path.to_string(),
                start_byte: l.start_byte, end_byte: l.end_byte, start_line: l.start_line,
                start_col: l.start_col, end_line: l.end_line, end_col: l.end_col },
            valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(at(2))).unwrap(),
        });
    }
    request.geometry_effects.push(CandidatePlacementEffect {
        target: CandidatePlacementTarget::Existing(guard), expected: Some(expected),
        coordinates: PlacementCoordinates { file_path: "src/lib.rs".into(), start_byte: 3, end_byte: 5,
            start_line: 1, start_col: 3, end_line: 1, end_col: 5 },
        valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(at(2))).unwrap(),
    });
    s.apply_ingest_candidate(request).await.unwrap();
    finalize(s, at(2)).await;
}

#[tokio::test]
async fn moved_retained_target_and_child_use_stored_cas_anchors_and_refuse_real_drift() {
    use std::collections::BTreeMap;
    use hylla_storage::{CasExpectation, CasIntent};
    let s = projection_store().await;
    publish_moved_retained_b(&s).await;
    let scope = Scope::Artifact(artifact());
    let served = s.get_node(&scope, &id("b")).await.unwrap();
    let raw = s.get_mutation_node(&scope, &id("b")).await.unwrap();
    assert_eq!(served.core.locator.as_ref().unwrap().start_byte, 3);
    assert_eq!(raw.core.locator.as_ref().unwrap().start_byte, 2);
    assert_ne!(served.core.content_fingerprint(), raw.core.content_fingerprint());
    submit_summary(&s, &raw).await;
    let a = s.get_mutation_node(&scope, &id("a")).await.unwrap();
    submit_summary(&s, &a).await;
    let parent = s.get_mutation_node(&scope, &id("file")).await.unwrap();
    let mut completed = parent.clone();
    completed.enrichment = s.get_mutation_node(&scope, &id("b")).await.unwrap().enrichment;
    let mut children = BTreeMap::new();
    for name in ["a", "b"] {
        let child = s.get_mutation_node(&scope, &id(name)).await.unwrap();
        children.insert(child.core.id.clone(), hylla_storage::traits::EnrichmentChildAnchor {
            expected_version_start: child.version.version_start,
            expected_content_hash: child.core.content_fingerprint(),
            expected_prior_enrichment: child.enrichment,
        });
    }
    let expectation = CasExpectation { node_id: id("file"), expected_version_start: parent.version.version_start,
        intent: CasIntent::EnrichmentSubmit { expected_content_fingerprint: parent.core.content_fingerprint(),
            expected_prior_enrichment: parent.enrichment.clone(), children } };
    let changes = ChangeSet { scope: scope.clone(), nodes: vec![completed], edges: vec![], evict_file_paths: vec![] };
    s.apply_enrichment_submit(changes.clone(), expectation.clone(), vec![0.8, 0.1, 0.2]).await.unwrap();
    assert!(s.apply_enrichment_submit(changes, expectation, vec![0.8, 0.1, 0.2]).await.is_err(),
        "a concurrent summary must still drift the exact prior enrichment");
    let stale = s.get_mutation_node(&scope, &id("b")).await.unwrap();
    let next = Snapshot::committed(s.get_artifact(&artifact()).await.unwrap().latest_version.band() + 1).unwrap();
    let mut replacement = stale.clone();
    replacement.version = SnapshotWindow::open(next);
    replacement.core.content = Some("ce".into());
    replacement.core.locator.as_mut().unwrap().region_hash = normalized_hash(b"ce");
    s.apply(ChangeSet { scope: scope.clone(), nodes: vec![replacement], edges: vec![], evict_file_paths: vec![] }).await.unwrap();
    let mut updated = stale.clone();
    updated.enrichment.as_mut().unwrap().summary = "stale summary".into();
    assert!(s.apply_enrichment_submit(ChangeSet { scope, nodes: vec![updated], edges: vec![], evict_file_paths: vec![] },
        CasExpectation { node_id: id("b"), expected_version_start: stale.version.version_start,
            intent: CasIntent::EnrichmentSubmit { expected_content_fingerprint: stale.core.content_fingerprint(),
                expected_prior_enrichment: stale.enrichment, children: BTreeMap::new() } }, vec![0.8, 0.1, 0.2]).await.is_err());
}

#[tokio::test]
async fn legacy_point_remains_readable_after_geometry_backed_replacement() {
    let s = SqliteStorage::open_in_memory().await.unwrap();
    s.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap()).unwrap();
    s.ensure_schema().await.unwrap();
    let first = candidate(&s, None, at(1), located_simple(at(1))).await;
    s.apply_ingest_candidate(first).await.unwrap();
    finalize(&s, at(1)).await;
    let scope = Scope::Artifact(artifact());
    let legacy = s.get_node_at(&scope, &id("b"), at(1)).await.unwrap();
    publish(&s, Some(at(1)), at(2), located_simple(at(2))).await;
    assert_eq!(s.get_node_at(&scope, &id("b"), at(1)).await.unwrap().core, legacy.core);
    assert_eq!(s.get_node_at(&scope, &id("b"), at(2)).await.unwrap().version.version_start, at(2));
    s.get_node(&scope, &id("b")).await.unwrap();
    corrupt(&s, "DELETE FROM placement_geometry WHERE node_id LIKE '%/b'").await;
    assert!(s.get_node_at(&scope, &id("b"), at(2)).await.is_err());
    assert!(s.get_node(&scope, &id("b")).await.is_err());
    assert_eq!(s.get_node_at(&scope, &id("b"), at(1)).await.unwrap().core, legacy.core);
}

#[tokio::test]
async fn repeated_summary_owner_geometry_retires_on_delete_or_content_replacement() {
    for replace in [false, true] {
        let s = projection_store().await;
        let (base, _, original) = linked_summary_successor(&s).await;
        let next = Snapshot::committed(base.band() + 1).unwrap();
        let scope = Scope::Artifact(artifact());
        if replace {
            let mut changes = located_simple(next);
            for node in &mut changes.nodes {
                let l = node.core.locator.as_mut().unwrap();
                l.file_raw_hash = hash("abce");
                l.file_norm_hash = normalized_hash(b"abce");
                if node.core.id == id("b") {
                    node.core.content = Some("ce".into());
                    l.region_hash = normalized_hash(b"ce");
                } else if node.core.id == id("file") {
                    l.region_hash = normalized_hash(b"abce");
                }
            }
            publish(&s, Some(base), next, changes).await;
            let new = selected(s.node_projection_at(&artifact(), &id("b"), next).await.unwrap());
            assert_ne!(new.geometry.content_generation, original.geometry.content_generation);
            assert_eq!(s.get_node(&scope, &id("b")).await.unwrap().core.content.as_deref(), Some("ce"));
        } else {
            let request = candidate(&s, Some(base), next, ChangeSet {
                scope: scope.clone(), nodes: vec![], edges: vec![],
                evict_file_paths: vec!["src/lib.rs".into()],
            }).await;
            s.apply_ingest_candidate(request).await.unwrap();
            finalize(&s, next).await;
            assert!(s.get_node(&scope, &id("b")).await.is_err());
        }
        let owner = original.geometry.content_generation.as_str().to_owned();
        let endpoints: Vec<i64> = s.conn.with_read(move |c| {
            let mut stmt = c.prepare("SELECT snapshot_end FROM placement_geometry WHERE content_uuid=?1 ORDER BY snapshot_start")?;
            Ok(stmt.query_map([owner.as_str()], |r| r.get(0))?.collect::<std::result::Result<Vec<_>, _>>()?)
        }).await.unwrap();
        assert_eq!(endpoints.last(), Some(&next.value()));
        assert!(!endpoints.contains(&i64::MAX));
        let historical = selected(s.node_projection_at(&artifact(), &id("b"), base).await.unwrap());
        assert_eq!(historical.geometry.content_generation, original.geometry.content_generation);
    }
}

#[tokio::test]
async fn repeated_summary_latest_working_close_does_not_retire_geometry() {
    for working_close in [true, false] {
        let s = projection_store().await;
        let (base, _, original) = linked_summary_successor(&s).await;
        let scope = Scope::Artifact(artifact());
        let prior = s.get_node(&scope, &id("b")).await.unwrap();
        let invalidated_at = Snapshot::committed(base.band() + 1).unwrap();
        let mut request = candidate(&s, Some(base), invalidated_at, ChangeSet {
            scope: scope.clone(), nodes: vec![], edges: vec![], evict_file_paths: vec![],
        }).await;
        request.retained_summary_invalidations.push(hylla_storage::RetainedSummaryInvalidation {
            node_id: prior.core.id.clone(), expected_uuid: open_row_uuid(&s, &prior).await,
            expected_version_start: prior.version.version_start,
            expected_content_fingerprint: prior.core.content_fingerprint(),
        });
        s.apply_ingest_candidate(request).await.unwrap();
        finalize(&s, invalidated_at).await;
        let pending = s.get_node(&scope, &id("b")).await.unwrap();
        submit_summary(&s, &pending).await;
        let current = s.get_node(&scope, &id("b")).await.unwrap();
        assert!(current.version.version_start > prior.version.version_start);
        let base = s.get_artifact(&artifact()).await.unwrap().latest_version;
        let next = Snapshot::committed(base.band() + 1).unwrap();
        let end = if working_close {
            Snapshot::working(base.band(), 1).unwrap()
        } else {
            next
        };
        let owner = original.geometry.content_generation.as_str().to_owned();
        s.conn.with_conn(move |c| {
            let a = artifact();
            let owners = crate::placement::open_geometry_owners(
                c, "artifact", a.artifact_id.as_str(), a.branch.as_str(),
            )?;
            assert!(owners.contains(&owner));
            let prior_ends: i64 = c.query_row(
                "SELECT COUNT(*) FROM nodes WHERE node_id=?1 AND version_end IS NOT NULL AND version_end<?2",
                rusqlite::params![id("b").as_str(), end.value()], |r| r.get(0),
            )?;
            assert!(prior_ends >= 2, "earlier committed summary endpoints must be present");
            assert_eq!(c.execute(
                "UPDATE nodes SET version_end=?1 WHERE node_id=?2 AND version_end IS NULL",
                rusqlite::params![end.value(), id("b").as_str()],
            )?, 1);
            crate::placement::close_newly_retired_geometry(
                c, a.artifact_id.as_str(), a.branch.as_str(), std::slice::from_ref(&owner),
            )?;
            let observed: i64 = c.query_row(
                "SELECT snapshot_end FROM placement_geometry WHERE content_uuid=?1",
                [owner.as_str()], |r| r.get(0),
            )?;
            assert_eq!(observed, if working_close { i64::MAX } else { next.value() });
            Ok::<_, SqliteError>(())
        }).await.unwrap();
        let historical = selected(s.node_projection_at(&artifact(), &id("b"), base).await.unwrap());
        assert_eq!(historical.geometry.content_generation, original.geometry.content_generation);
    }
}

#[tokio::test]
async fn serving_points_refuse_missing_managed_locator_but_accept_geometryless_legacy() {
    let scope = Scope::Artifact(artifact());
    let s = projection_store().await;
    let valid = s.get_node(&scope, &id("b")).await.unwrap();
    assert_eq!(s.get_node_at(&scope, &id("b"), at(1)).await.unwrap().core, valid.core);
    assert_eq!(valid.core.locator.as_ref().unwrap().start_byte, 2);
    corrupt(&s, "UPDATE nodes SET locator_json=NULL WHERE node_id LIKE '%/b'").await;
    assert!(matches!(s.get_node(&scope, &id("b")).await, Err(SqliteError::PlacementConflict(_))));
    assert!(matches!(s.get_node_at(&scope, &id("b"), at(1)).await, Err(SqliteError::PlacementConflict(_))));

    let legacy = SqliteStorage::open_in_memory().await.unwrap();
    legacy.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap()).unwrap();
    legacy.ensure_schema().await.unwrap();
    let mut changes = located_simple(at(1));
    changes.nodes.iter_mut().find(|n| n.core.id == id("b")).unwrap().core.locator = None;
    let request = candidate(&legacy, None, at(1), changes).await;
    legacy.apply_ingest_candidate(request).await.unwrap();
    finalize(&legacy, at(1)).await;
    for served in [
        legacy.get_node(&scope, &id("b")).await.unwrap(),
        legacy.get_node_at(&scope, &id("b"), at(1)).await.unwrap(),
    ] {
        assert!(served.core.locator.is_none());
        assert_eq!(served.core.content.as_deref(), Some("cd"));
    }
}

#[tokio::test]
async fn first_publication_preserves_request_source_uuid_and_exact_geometry() {
    let s = projection_store().await;
    let p = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    assert_eq!(p.requested, PlacementSelector::SnapshotAt(at(1)));
    assert_eq!(p.selected_at.as_snapshot(), at(1));
    assert_eq!((p.geometry.start_byte, p.geometry.end_byte), (2, 4));
    assert_eq!((p.geometry.start_line, p.geometry.start_col, p.geometry.end_line, p.geometry.end_col), (1, 2, 1, 4));
    let expected = s.conn.with_read(|c| Ok(c.query_row("SELECT uuid FROM nodes WHERE node_id='source-reconstruction@main/file'", [], |r| r.get::<_, String>(0))?)).await.unwrap();
    assert_eq!(p.source_generation.as_str(), expected);
    assert_eq!(p.valid_during.as_snapshot(), SnapshotWindow::open(at(1)));
}

#[tokio::test]
async fn genuine_nonaddressability_and_missing_geometry_are_distinct() {
    let s = projection_store().await;
    corrupt(&s, "DELETE FROM placement_geometry WHERE node_id LIKE '%/b'").await;
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), at(1)).await,
        Err(ProjectionError::History { id: bad, part: "addressable geometry", .. }) if bad == id("b")));
    corrupt(&s, "UPDATE nodes SET locator_json=NULL WHERE node_id LIKE '%/b'").await;
    assert_eq!(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap().placement, PlacementSelection::NonAddressable);
}

#[tokio::test]
async fn missing_locator_with_out_of_point_published_geometry_is_not_nonaddressable() {
    for (pin, sql) in [
        (at(1), "UPDATE nodes SET locator_json=NULL WHERE node_id LIKE '%/b'; UPDATE placement_geometry SET snapshot_start=2000000 WHERE node_id LIKE '%/b'"),
        (at(2), "UPDATE nodes SET locator_json=NULL WHERE node_id LIKE '%/b'; UPDATE placement_geometry SET snapshot_end=2000000 WHERE node_id LIKE '%/b'"),
    ] {
        let s = projection_store().await;
        s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap();
        let scope = Scope::Artifact(artifact());
        s.get_node(&scope, &id("b")).await.unwrap();
        s.get_node_at(&scope, &id("b"), pin).await.unwrap();
        corrupt(&s, sql).await;
        assert!(matches!(s.node_projection_at(&artifact(), &id("b"), pin).await,
            Err(ProjectionError::History { artifact: bad_artifact, id: bad_id, at: bad_pin, part: "original locator", .. })
                if bad_artifact == artifact() && bad_id == id("b") && bad_pin == pin));
        assert!(matches!(s.get_node(&scope, &id("b")).await, Err(SqliteError::PlacementConflict(_))));
        assert!(matches!(s.get_node_at(&scope, &id("b"), pin).await, Err(SqliteError::PlacementConflict(_))));
    }
}

#[tokio::test]
async fn applied_point_refuses_unchanged_node_file_and_genuine_nonaddressable_node() {
    let s = SqliteStorage::open_in_memory().await.unwrap();
    s.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap()).unwrap();
    s.ensure_schema().await.unwrap();
    let mut changes = located_simple(at(1));
    let mut semantic = node("semantic", Some("semantic content"), 0..4, "abcd", at(1));
    semantic.core.locator = None;
    changes.nodes.push(semantic);
    publish(&s, None, at(1), changes).await;
    let original_node = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    let original_file = selected(s.node_projection_at(&artifact(), &id("file"), at(1)).await.unwrap());
    assert_eq!(s.node_projection_at(&artifact(), &id("semantic"), at(1)).await.unwrap().placement, PlacementSelection::NonAddressable);

    let mut unrelated = node("unrelated", Some("unrelated content"), 0..4, "abcd", at(2));
    unrelated.core.locator = None;
    let request = candidate(&s, Some(at(1)), at(2), ChangeSet {
        scope: Scope::Artifact(artifact()), nodes: vec![unrelated], edges: vec![], evict_file_paths: vec![],
    }).await;
    s.apply_ingest_candidate(request).await.unwrap();
    for name in ["b", "file", "semantic"] {
        assert!(matches!(s.node_projection_at(&artifact(), &id(name), at(2)).await,
            Err(ProjectionError::PendingPublication { artifact: bad_artifact, id: bad_id, at: bad_pin })
                if bad_artifact == artifact() && bad_id == id(name) && bad_pin == at(2)));
    }
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap()).geometry, original_node.geometry);
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("file"), at(1)).await.unwrap()).source_generation, original_file.source_generation);
    assert_eq!(s.node_projection_at(&artifact(), &id("semantic"), at(1)).await.unwrap().placement, PlacementSelection::NonAddressable);
    finalize(&s, at(2)).await;
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("b"), at(2)).await.unwrap()).geometry, original_node.geometry);
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("file"), at(2)).await.unwrap()).source_generation, original_file.source_generation);
    assert_eq!(s.node_projection_at(&artifact(), &id("semantic"), at(2)).await.unwrap().placement, PlacementSelection::NonAddressable);
    assert_eq!(s.node_projection_at(&artifact(), &id("unrelated"), at(2)).await.unwrap().node.core.content.as_deref(), Some("unrelated content"));
}

#[tokio::test]
async fn repeated_real_summary_successors_use_selected_visibility_not_closed_owner_window() {
    let s = projection_store().await;
    let initial = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    for _ in 0..3 {
        let prior = s.get_node(&Scope::Artifact(artifact()), &id("b")).await.unwrap();
        submit_summary(&s, &prior).await;
        let pin = s.get_artifact(&artifact()).await.unwrap().latest_version;
        let projection = s.node_projection_at(&artifact(), &id("b"), pin).await.unwrap();
        let result = selected(projection);
        assert_eq!(result.geometry.content_generation, initial.geometry.content_generation);
        assert_eq!(result.selected_at.as_snapshot(), pin);
        assert_eq!(result.source_generation, initial.source_generation);
        let base = pin;
        let next = Snapshot::committed(base.value() / Snapshot::SCALE + 1).unwrap();
        let current = s.get_node(&Scope::Artifact(artifact()), &id("b")).await.unwrap();
        let mut request = candidate(&s, Some(base), next, ChangeSet { scope: Scope::Artifact(artifact()), nodes: vec![], edges: vec![], evict_file_paths: vec![] }).await;
        request.retained_summary_invalidations.push(hylla_storage::RetainedSummaryInvalidation {
            node_id: id("b"), expected_uuid: open_row_uuid(&s, &current).await,
            expected_version_start: current.version.version_start,
            expected_content_fingerprint: current.core.content_fingerprint(),
        });
        s.apply_ingest_candidate(request).await.unwrap();
        finalize(&s, next).await;
    }
}

async fn linked_summary_successor(s: &SqliteStorage) -> (Snapshot, Snapshot, hylla_model::SelectedPlacement) {
    let scope = Scope::Artifact(artifact());
    let original = s.get_node(&scope, &id("b")).await.unwrap();
    let owner_start = original.version.version_start;
    let initial = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    submit_summary(s, &original).await;
    let prior = s.get_node(&scope, &id("b")).await.unwrap();
    let base = s.get_artifact(&artifact()).await.unwrap().latest_version;
    let next = Snapshot::committed(base.value() / Snapshot::SCALE + 1).unwrap();
    let mut request = candidate(s, Some(base), next, ChangeSet {
        scope: scope.clone(), nodes: vec![], edges: vec![], evict_file_paths: vec![],
    }).await;
    request.retained_summary_invalidations.push(hylla_storage::RetainedSummaryInvalidation {
        node_id: prior.core.id.clone(), expected_uuid: open_row_uuid(s, &prior).await,
        expected_version_start: prior.version.version_start,
        expected_content_fingerprint: prior.core.content_fingerprint(),
    });
    s.apply_ingest_candidate(request).await.unwrap();
    finalize(s, next).await;
    let pending = s.get_node(&scope, &id("b")).await.unwrap();
    submit_summary(s, &pending).await;
    let pin = s.get_artifact(&artifact()).await.unwrap().latest_version;
    let current = s.get_node(&scope, &id("b")).await.unwrap();
    let successor_start = current.version.version_start;
    assert_ne!(successor_start, owner_start);
    let control = selected(s.node_projection_at(&artifact(), &id("b"), pin).await.unwrap());
    assert_eq!(control.geometry.content_generation, initial.geometry.content_generation);
    let owner_uuid = control.geometry.content_generation.as_str().to_owned();
    s.conn.with_read(move |c| {
        let owner: (String, Option<i64>, Option<String>, Option<i64>) = c.query_row(
            "SELECT uuid, version_end, content, content_source_version FROM nodes WHERE node_id='source-reconstruction@main/b' AND version_start=?1",
            [owner_start.value()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(owner.0, owner_uuid);
        assert!(owner.1.is_some());
        assert_eq!(owner.2.as_deref(), Some("cd"));
        assert_eq!(owner.3, None);
        let successor: (String, Option<String>, Option<i64>) = c.query_row(
            "SELECT uuid, content, content_source_version FROM nodes WHERE node_id='source-reconstruction@main/b' AND version_start=?1",
            [successor_start.value()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_ne!(successor.0, owner.0);
        assert_eq!(successor.1, None);
        assert_eq!(successor.2, Some(owner_start.value()));
        Ok(())
    }).await.unwrap();
    (pin, owner_start, control)
}

#[tokio::test]
async fn existing_geometry_guards_selected_summary_generation_not_closed_byte_owner() {
    let s = projection_store().await;
    let (base, _, original) = linked_summary_successor(&s).await;
    let scope = Scope::Artifact(artifact());
    let current = s.get_node(&scope, &id("b")).await.unwrap();
    let windows = s.node_windows(&scope, &id("b")).await.unwrap();
    let live = windows.iter().find(|row| row.end.is_none()).unwrap();
    let guard = hylla_storage::CandidateGenerationGuard {
        node_id: id("b"), expected_uuid: live.uuid.clone(),
        expected_version_start: current.version.version_start,
    };
    let expected = s.candidate_placement(&artifact(), &guard).await.unwrap().unwrap();
    assert_eq!(expected.placement.geometry.content_generation, original.geometry.content_generation);
    let next = Snapshot::committed(base.value() / Snapshot::SCALE + 1).unwrap();
    let mut request = candidate(&s, Some(base), next, ChangeSet {
        scope: scope.clone(), nodes: vec![], edges: vec![], evict_file_paths: vec![],
    }).await;
    let g = &expected.placement.geometry;
    request.geometry_effects.push(CandidatePlacementEffect {
        target: CandidatePlacementTarget::Existing(guard.clone()),
        coordinates: PlacementCoordinates {
            file_path: g.file_path.to_string(), start_byte: g.start_byte, end_byte: g.end_byte,
            start_line: g.start_line, start_col: g.start_col, end_line: g.end_line, end_col: g.end_col,
        }, expected: Some(expected.clone()),
        valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(next)).unwrap(),
    });
    let before = s.get_node(&scope, &id("b")).await.unwrap();
    let epoch = s.artifact_mutation_epoch(&artifact()).await.unwrap();
    let mut stale = request.clone();
    if let CandidatePlacementTarget::Existing(stale_guard) = &mut stale.geometry_effects[0].target {
        stale_guard.expected_uuid = original.geometry.content_generation.as_str().into();
    }
    assert!(s.apply_ingest_candidate(stale).await.is_err());
    assert_eq!(s.artifact_mutation_epoch(&artifact()).await.unwrap(), epoch);
    assert_eq!(s.get_node(&scope, &id("b")).await.unwrap(), before);
    assert_eq!(s.candidate_placement(&artifact(), &guard).await.unwrap(), Some(expected.clone()));
    s.apply_ingest_candidate(request).await.unwrap();
    finalize(&s, next).await;
    assert_eq!(s.candidate_placement(&artifact(), &guard).await.unwrap(), Some(expected));
    assert_eq!(s.node_windows(&scope, &id("b")).await.unwrap(), windows);
    assert_eq!(s.get_node_at(&scope, &id("b"), next).await.unwrap(), before);
}

#[tokio::test]
async fn real_summary_successor_rejects_duplicate_local_bytes_with_unlinked_owner() {
    let s = projection_store().await;
    let (pin, owner_start, control) = linked_summary_successor(&s).await;
    s.conn.with_conn(move |c| {
        let changed = c.execute(
            "UPDATE nodes SET content='cd' WHERE node_id='source-reconstruction@main/b' AND content_source_version=?1",
            [owner_start.value()],
        )?;
        assert_eq!(changed, 1);
        let owner: (Option<i64>, Option<String>) = c.query_row(
            "SELECT content_source_version, content FROM nodes WHERE node_id='source-reconstruction@main/b' AND version_start=?1",
            [owner_start.value()], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(owner, (None, Some("cd".into())));
        Ok(())
    }).await.unwrap();
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), pin).await,
        Err(ProjectionError::History { artifact: bad_artifact, id: bad_id, at: bad_pin, generation, part: "unlinked original byte ownership" })
            if bad_artifact == artifact() && bad_id == id("b") && bad_pin == pin
                && generation == control.geometry.content_generation.as_str()));
}

#[tokio::test]
async fn real_summary_successor_rejects_linked_original_without_local_duplicate() {
    let s = projection_store().await;
    let (pin, owner_start, control) = linked_summary_successor(&s).await;
    s.conn.with_conn(move |c| {
        let local: Option<String> = c.query_row(
            "SELECT content FROM nodes WHERE node_id='source-reconstruction@main/b' AND content_source_version=?1",
            [owner_start.value()], |r| r.get(0),
        )?;
        assert_eq!(local, None);
        let changed = c.execute(
            "UPDATE nodes SET content_source_version=?1 WHERE node_id='source-reconstruction@main/b' AND version_start=?1",
            [owner_start.value()],
        )?;
        assert_eq!(changed, 1);
        Ok(())
    }).await.unwrap();
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), pin).await,
        Err(ProjectionError::History { artifact: bad_artifact, id: bad_id, at: bad_pin, generation, part: "unlinked original byte ownership" })
            if bad_artifact == artifact() && bad_id == id("b") && bad_pin == pin
                && generation == control.geometry.content_generation.as_str()));
}

#[tokio::test]
async fn simultaneous_visible_source_paths_select_only_requested_file() {
    let s = SqliteStorage::open_in_memory().await.unwrap();
    s.configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap()).unwrap();
    s.ensure_schema().await.unwrap();
    let mut changes = located_simple(at(1));
    let mut foreign = node("foreign-file", Some("wxyz"), 0..4, "wxyz", at(1));
    foreign.core.kind = "file.Source".into();
    let locator = foreign.core.locator.as_mut().unwrap();
    locator.file_path = "src/foreign.rs".into();
    locator.file_norm_hash = normalized_hash(b"wxyz");
    locator.region_hash = normalized_hash(b"wxyz");
    locator.start_line = 1;
    locator.start_col = 0;
    locator.end_line = 1;
    locator.end_col = 4;
    changes.nodes.push(foreign);
    publish(&s, None, at(1), changes).await;
    assert_eq!(s.reconstruct_code_source_at(&artifact(), &id("file"), at(1)).await.unwrap().text, "abcd");
    assert_eq!(s.reconstruct_code_source_at(&artifact(), &id("foreign-file"), at(1)).await.unwrap().text, "wxyz");
    let expected_source = s.conn.with_read(|c| Ok(c.query_row(
        "SELECT uuid FROM nodes WHERE node_id='source-reconstruction@main/file' AND version_start=1000000",
        [], |r| r.get::<_, String>(0),
    )?)).await.unwrap();
    let result = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    assert_eq!(result.source_generation.as_str(), expected_source);
    assert_eq!(result.geometry.file_path.as_str(), "src/lib.rs");
    assert_eq!((result.geometry.start_byte, result.geometry.end_byte), (2, 4));
    let foreign_result = selected(s.node_projection_at(&artifact(), &id("foreign-file"), at(1)).await.unwrap());
    assert_eq!(foreign_result.geometry.file_path.as_str(), "src/foreign.rs");
    assert_ne!(foreign_result.source_generation, result.source_generation);
}

#[tokio::test]
async fn malformed_geometry_and_hash_controls_reject_after_accepted_read() {
    for sql in [
        "UPDATE placement_geometry SET end_byte=5 WHERE node_id LIKE '%/b'",
        "UPDATE placement_geometry SET start_byte=1 WHERE node_id LIKE '%/b'",
        "UPDATE placement_geometry SET start_col=1 WHERE node_id LIKE '%/b'",
        "UPDATE placement_geometry SET file_path='other.rs' WHERE node_id LIKE '%/b'",
        "UPDATE nodes SET locator_json=json_set(locator_json,'$.region_hash','0000000000000000') WHERE node_id LIKE '%/b'",
        "UPDATE nodes SET locator_json=json_set(locator_json,'$.file_norm_hash','0000000000000000') WHERE node_id LIKE '%/file'",
        "UPDATE nodes SET content=NULL,content_source_version=9000000 WHERE node_id LIKE '%/b'",
        "UPDATE placement_geometry SET node_id='source-reconstruction@main/foreign' WHERE node_id LIKE '%/b'",
    ] {
        let s = projection_store().await;
        s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap();
        corrupt(&s, sql).await;
        assert!(s.node_projection_at(&artifact(), &id("b"), at(1)).await.is_err(), "accepted {sql}");
    }
}

#[tokio::test]
async fn pending_explicit_point_does_not_serve_predecessor_and_finalize_selects_new_uuid() {
    let s = projection_store().await;
    let old = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    let mut changes = located_simple(at(2));
    changes.nodes[0].core.locator.as_mut().unwrap().file_raw_hash = hash("abce");
    changes.nodes[0].core.locator.as_mut().unwrap().file_norm_hash = normalized_hash(b"abce");
    changes.nodes[2].core.content = Some("ce".into());
    changes.nodes[2].core.locator.as_mut().unwrap().region_hash = normalized_hash(b"ce");
    let mut request = candidate(&s, Some(at(1)), at(2), changes).await;
    request.changes.evict_file_paths = vec!["src/lib.rs".into()];
    s.apply_ingest_candidate(request).await.unwrap();
    assert!(s.node_projection_at(&artifact(), &id("b"), at(2)).await.is_err());
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap()).source_generation, old.source_generation);
    finalize(&s, at(2)).await;
    // A genuinely replaced generation cannot reuse its predecessor's geometry.
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), at(2)).await,
        Err(ProjectionError::History { part: "addressable geometry", .. })));
}

#[tokio::test]
async fn equal_geometry_new_source_then_moved_geometry_keeps_original_owner() {
    let s = projection_store().await;
    let first = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    for (pin, text, cut) in [(at(2), "xbcd", 2_u64), (at(3), "xabcd", 3_u64)] {
        let mut file = node("file", None, 0..text.len() as u64, text, pin);
        let mut a = node("a", Some(&text[..cut as usize]), 0..cut, text, pin);
        for n in [&mut file, &mut a] {
            let l = n.core.locator.as_mut().unwrap();
            l.file_norm_hash = normalized_hash(text.as_bytes());
            l.region_hash = normalized_hash(&text.as_bytes()[l.start_byte as usize..l.end_byte as usize]);
            l.start_line = 1; l.start_col = l.start_byte as u32;
            l.end_line = 1; l.end_col = l.end_byte as u32;
        }
        let changes = ChangeSet {
            scope: Scope::Artifact(artifact()), nodes: vec![file, a],
            edges: vec![edge("file", "a", 0, 0..cut, pin), edge("file", "b", 1, cut..text.len() as u64, pin)],
            evict_file_paths: vec![],
        };
        s.apply(changes).await.unwrap();
        if cut == 3 {
            s.conn.with_conn(|c| {
                c.execute("UPDATE placement_geometry SET snapshot_end=3000000 WHERE node_id='source-reconstruction@main/b'", [])?;
                c.execute("INSERT INTO placement_geometry(artifact_id,branch,node_id,content_uuid,file_path,start_byte,end_byte,start_line,start_col,end_line,end_col,snapshot_start,snapshot_end) SELECT artifact_id,branch,node_id,content_uuid,file_path,3,5,1,3,1,5,3000000,9223372036854775807 FROM placement_geometry WHERE node_id='source-reconstruction@main/b' AND snapshot_start=1000000", [])?;
                Ok(())
            }).await.unwrap();
        }
        let current = selected(s.node_projection_at(&artifact(), &id("b"), pin).await.unwrap());
        assert_eq!(current.geometry.content_generation, first.geometry.content_generation);
        assert_ne!(current.source_generation, first.source_generation);
        assert_eq!((current.geometry.start_byte, current.geometry.end_byte), (cut, cut + 2));
        assert_eq!(current.selected_at.as_snapshot(), pin);
        let scope = Scope::Artifact(artifact());
        for served in [
            s.get_node_at(&scope, &id("b"), pin).await.unwrap(),
            s.get_node(&scope, &id("b")).await.unwrap(),
        ] {
            let locator = served.core.locator.as_ref().unwrap();
            assert_eq!((locator.start_byte, locator.end_byte), (cut, cut + 2));
            assert_eq!(locator.file_raw_hash, hash(text));
            assert_eq!(locator.file_norm_hash, normalized_hash(text.as_bytes()));
            assert_eq!(served.core.content.as_deref(), Some("cd"));
            assert_eq!(served.version.version_start, at(1));
        }
        let historical_node = s.get_node_at(&scope, &id("b"), at(1)).await.unwrap();
        let locator = historical_node.core.locator.as_ref().unwrap();
        assert_eq!((locator.start_byte, locator.end_byte), (2, 4));
        assert_eq!(locator.file_raw_hash, hash("abcd"));
        let historical = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
        assert_eq!(historical.geometry, first.geometry);
        assert_eq!(historical.source_generation, first.source_generation);
    }
}

#[tokio::test]
async fn abandon_restores_original_projection_and_deleted_successor_is_not_served() {
    let s = projection_store().await;
    let before = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    let mut changes = located_simple(at(2));
    changes.nodes[2].core.content = Some("ce".into());
    changes.nodes[2].core.locator.as_mut().unwrap().region_hash = normalized_hash(b"ce");
    changes.nodes[0].core.locator.as_mut().unwrap().file_raw_hash = hash("abce");
    changes.nodes[0].core.locator.as_mut().unwrap().file_norm_hash = normalized_hash(b"abce");
    let pending = candidate(&s, Some(at(1)), at(2), changes).await;
    s.apply_ingest_candidate(pending).await.unwrap();
    assert!(s.node_projection_at(&artifact(), &id("b"), at(2)).await.is_err());
    s.abandon_ingest_candidate(&artifact(), at(2)).await.unwrap();
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("b"), at(2)).await.unwrap()).source_generation, before.source_generation);
    let prior = s.get_node(&Scope::Artifact(artifact()), &id("b")).await.unwrap();
    submit_summary(&s, &prior).await;
    corrupt(&s, "UPDATE nodes SET version_end=4000000 WHERE node_id LIKE '%/b' AND version_end IS NULL").await;
    assert!(s.node_projection_at(&artifact(), &id("b"), at(4)).await.is_err());
    assert_eq!(selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap()).geometry.content_generation, before.geometry.content_generation);
}

#[tokio::test]
async fn utf8_crlf_roundtrip_rejects_split_codepoint_with_accepted_counterpart() {
    let s = store().await;
    let text = "é\r\nβ";
    let mut changes = ChangeSet {
        scope: Scope::Artifact(artifact()),
        nodes: vec![node("file", None, 0..6, text, at(1)), node("a", Some("é\r\n"), 0..4, text, at(1)), node("b", Some("β"), 4..6, text, at(1))],
        edges: vec![edge("file", "a", 0, 0..4, at(1)), edge("file", "b", 1, 4..6, at(1))],
        evict_file_paths: vec![],
    };
    for n in &mut changes.nodes {
        let l = n.core.locator.as_mut().unwrap();
        l.file_norm_hash = normalized_hash(text.as_bytes());
        l.region_hash = normalized_hash(&text.as_bytes()[l.start_byte as usize..l.end_byte as usize]);
        let (line, col) = position(text, l.start_byte as usize);
        l.start_line = line as u32; l.start_col = col as u32;
        let (line, col) = position(text, l.end_byte as usize);
        l.end_line = line as u32; l.end_col = col as u32;
    }
    publish(&s, None, at(1), changes).await;
    let p = selected(s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap());
    assert_eq!((p.geometry.start_byte, p.geometry.end_byte), (4, 6));
    assert_eq!((p.geometry.start_line, p.geometry.start_col, p.geometry.end_line, p.geometry.end_col), (2, 0, 2, 2));
    corrupt(&s, "UPDATE placement_geometry SET start_byte=5 WHERE node_id LIKE '%/b'").await;
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), at(1)).await,
        Err(ProjectionError::History { part: "byte bounds or UTF-8 boundary", .. })));
}

#[tokio::test]
async fn wrong_scope_and_uncommitted_pin_never_fall_back() {
    let s = projection_store().await;
    let other = ArtifactRef::new("source-reconstruction", "other").unwrap();
    assert!(matches!(s.node_projection_at(&other, &id("b"), at(1)).await,
        Err(ProjectionError::Storage(SqliteError::NodeNotFound { .. }))));
    let working = Snapshot::new(at(1).value() + 1);
    assert!(matches!(s.node_projection_at(&artifact(), &id("b"), working).await,
        Err(ProjectionError::UncommittedSnapshot { at: pin }) if pin == working));
    s.node_projection_at(&artifact(), &id("b"), at(1)).await.unwrap();
}

#[test]
fn normalized_anchor_matches_pinned_bage_parity_and_byte_columns() {
    assert_eq!(normalized_hash(b"a \t\r\nb\r\n\xef\xbb\xbfc  \n").as_str(), "eff696b098387009");
    assert_eq!(normalized_hash(b"\xef\xbb\xbf\xef\xbb\xbfhello \t\r\n"), normalized_hash(b"hello\n"));
    assert_eq!(position("é\r\nβ", 4), (2, 0));
    assert_eq!(position("é\r\nβ", 6), (2, 2));
}
