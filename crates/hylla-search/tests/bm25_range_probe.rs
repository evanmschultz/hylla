//! The measured bm25 range the keyword leg's DECLARED normalisation bound is
//! set against, and the property that bound must keep across it.
//!
//! `weights.relevance_half_saturation` is a declared default with no golden
//! query set behind it (DL-374 item 4), so what can be asserted is not that the
//! value is right but that the SHAPE is: the adapter's relevance is unbounded
//! above, the squash never clamps it, and order survives the whole measured
//! range. A bound read off the returned page instead would make one hit's score
//! a function of which others came back.

use hylla_model::{
    ArtifactRef, BaseScale, ChangeSet, Node, NodeCore, NodeIdBuilder, PositiveWeight, Scope,
    SearchQuery, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;

/// The shipped declared defaults, not invented values.
const HALF_SATURATION_F64: f64 = 10.0;
const BASE_SCALE_F64: f64 = 10.0;

fn half_saturation() -> PositiveWeight {
    PositiveWeight::new(HALF_SATURATION_F64).unwrap()
}

fn base_scale() -> BaseScale {
    BaseScale::new(BASE_SCALE_F64).unwrap()
}

fn node(artifact: &ArtifactRef, segment: &str, name: &str, content: &str) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: "code.Function".into(),
            name: name.into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
    }
}

#[tokio::test]
async fn the_declared_squash_keeps_order_across_the_whole_measured_bm25_range() {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .unwrap();
    storage.ensure_schema().await.unwrap();
    storage.ensure_search_schema().await.unwrap();
    let artifact = ArtifactRef::new("github.com/hylla-io/bm25range", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let term = "bm25rangeterm";

    // bm25 is dominated by INVERSE DOCUMENT FREQUENCY, so a term every document
    // carries scores near zero however often it repeats. A real range needs a
    // RARE term: most of this corpus does not contain it, and among those that
    // do, repetition and body length spread the score.
    let filler = "unrelated filler words carrying no query term at all ";
    let mut nodes = Vec::new();
    for i in 0..600usize {
        let body = if i % 200 == 0 {
            format!(
                "{} {}",
                std::iter::repeat_n(term, i % 9 + 1)
                    .collect::<Vec<_>>()
                    .join(" "),
                filler.repeat(i % 7)
            )
        } else {
            filler.repeat(i % 11 + 1)
        };
        nodes.push(node(
            &artifact,
            &format!("r{i}.rs"),
            &format!("rangesym{i}"),
            &body,
        ));
    }
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        })
        .await
        .unwrap();

    let page = storage
        .search(SearchQuery {
            query: term.to_string(),
            scope: Some(scope),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut raw: Vec<f32> = page.items.iter().map(|h| h.score).collect();
    raw.sort_by(|a, b| a.partial_cmp(b).expect("no NaN relevance"));
    let (low, high) = (raw[0], raw[raw.len() - 1]);

    assert!(
        f64::from(high) > HALF_SATURATION_F64,
        "precondition: the measured range must reach past the declared bound, got {low}..{high}"
    );
    assert!(
        low >= 0.0,
        "the adapter's relevance is non-negative, got {low}"
    );

    // ORDER, over every adjacent pair in the measured range: a squash that
    // clamped anywhere would tie two of them.
    let normalised: Vec<f32> = raw
        .iter()
        .map(|r| hylla_search::normalize_relevance(*r, half_saturation(), base_scale()))
        .collect();
    for pair in normalised.windows(2) {
        assert!(
            pair[1] >= pair[0],
            "the squash inverted a pair: {} then {}",
            pair[0],
            pair[1]
        );
    }
    for (r, n) in raw.iter().zip(&normalised) {
        if *r > 0.0 {
            assert!(
                *n > 0.0 && f64::from(*n) < BASE_SCALE_F64,
                "raw {r} left the shared range at {n}"
            );
        }
    }

    // The bound is a REFERENCE POINT: a hit scoring exactly it lands at half
    // the shared range, and a hit orders of magnitude above it is still ranked
    // strictly higher, never clamped to the top.
    #[allow(clippy::cast_possible_truncation)]
    let at_bound = hylla_search::normalize_relevance(
        HALF_SATURATION_F64 as f32,
        half_saturation(),
        base_scale(),
    );
    assert!(
        (f64::from(at_bound) - BASE_SCALE_F64 / 2.0).abs() < 1e-5,
        "a hit at the declared bound must land at half the range, got {at_bound}"
    );
    let far = hylla_search::normalize_relevance(1_000.0, half_saturation(), base_scale());
    let further = hylla_search::normalize_relevance(10_000.0, half_saturation(), base_scale());
    assert!(
        further > far && f64::from(further) < BASE_SCALE_F64,
        "above the bound nothing is clamped: {far} then {further}"
    );
}
