//! The prefilter → verdict queue over a REAL SQLite store: senses are minted
//! through the production submit path, pairs are queued as candidate edges, a
//! verdict lands beside its candidate, and every narrowing is counted.
//!
//! The embedder is Hylla's own client against a local endpoint answering
//! fixed vectors, so the geometry is known; the request, the cosine, the
//! threshold, the budget and every write are the production code's.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::TryStreamExt;
use hylla_concept::analogy::{EmbedGuard, RejectReason};
use hylla_concept::handlers::verdict::PrefilterRun;
use hylla_concept::handlers::{
    ANALOGY_CANDIDATE, ANALOGY_REJECTED, ANALOGY_VERDICT_KIND, AnalogyPairId, AnalogyQueueError,
    SelectedSubmitConceptRequest, VerdictDecision, land_recorded_verdicts, pair_context,
    pending_pairs, plan_candidates, record_verdict, refine_concepts, submit_selected_concepts,
};
use hylla_concept::{ConceptSenseId, RefineOp, SenseMintKey, SenseSelection};
use hylla_llm::{BatchLimits, CL100K_BASE, GuardConfig, OpenAiCompat, TokenCounter, Verdict};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixture_server::{
    EmbeddingsCall, EmbeddingsReply, spawn_embeddings_server,
};
use pretty_assertions::assert_eq;
use smol_str::SmolStr;

mod engine_guard;
mod positions;

const EMBED_MODEL: &str = "test-embedder";

/// Generous enough that a local endpoint answers well inside it; a hang still
/// ends red instead of stalling the suite.
const MODEL_BOUND: Duration = Duration::from_secs(10);

/// Hylla's own embedding client against a local endpoint that answers each
/// text with `vector_for(text)`, or refuses the request when that is `None`.
/// Only the provider is stood in for; the request and the parse are Hylla's.
fn embedder_answering(
    vector_for: impl Fn(&str) -> Option<Vec<f32>> + Send + 'static,
) -> (OpenAiCompat, Arc<Mutex<Vec<EmbeddingsCall>>>) {
    let (base, log) = spawn_embeddings_server(move |call| {
        let vectors: Option<Vec<Vec<f32>>> =
            call.inputs.iter().map(|text| vector_for(text)).collect();
        match vectors {
            Some(vectors) => EmbeddingsReply::Vectors(vectors),
            None => EmbeddingsReply::Status(
                400,
                r#"{"error":{"message":"no fixed vector for a text"}}"#.to_owned(),
            ),
        }
    });
    let client = OpenAiCompat::new(
        format!("{base}/v1"),
        EMBED_MODEL,
        None,
        MODEL_BOUND,
        MODEL_BOUND,
    )
    .expect("timed client builds");
    (client, log)
}

/// An embedding endpoint that gives each summary a pre-set vector and logs
/// every request, so a test can prove the embedder was never reached.
struct FixedVectors {
    client: OpenAiCompat,
    log: Arc<Mutex<Vec<EmbeddingsCall>>>,
}

impl FixedVectors {
    fn new(pairs: &[(&'static str, [f32; 3])]) -> Self {
        let vectors: HashMap<&'static str, Vec<f32>> =
            pairs.iter().map(|(s, v)| (*s, v.to_vec())).collect();
        let (client, log) = embedder_answering(move |text| vectors.get(text).cloned());
        Self { client, log }
    }

    /// Requests the endpoint answered.
    fn calls(&self) -> usize {
        self.log.lock().expect("log").len()
    }
}

fn guard() -> EmbedGuard {
    EmbedGuard {
        config: GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
            batch: BatchLimits {
                max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
                max_batch_items: None,
                max_batch_bytes: None,
            },
        },
        counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k"),
        fallback_policy: "reject".into(),
        run_id: "analogy-queue-test".into(),
        resummarize_attempt: 1,
    }
}

async fn store() -> SqliteStorage {
    let s = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
    s.ensure_schema().await.expect("schema");
    s
}

fn artifact(id: &str) -> ArtifactRef {
    ArtifactRef::new(id, "main").unwrap()
}

fn member(artifact: &ArtifactRef, segment: &str) -> NodeId {
    NodeIdBuilder::new(artifact).segment(segment).build()
}

async fn seed_member(store: &SqliteStorage, artifact: &ArtifactRef, id: &NodeId) {
    store
        .apply(ChangeSet {
            position: positions::initial(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: id.clone(),
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "code.Function".into(),
                    name: "member".into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
                version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                enrichment: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed member");
}

/// Mints one fresh sense through the production submit path, expressed by one
/// member of `artifact` (or by nothing when `artifact` is `None`).
async fn sense(
    store: &SqliteStorage,
    artifact: Option<&ArtifactRef>,
    name: &str,
    summary: &str,
    key: u128,
) -> ConceptSenseId {
    let submitting = artifact
        .cloned()
        .unwrap_or_else(|| self::artifact("github.com/me/unexpressed"));
    let node_ids = match artifact {
        Some(a) => {
            let id = member(a, name);
            seed_member(store, a, &id).await;
            vec![id]
        }
        None => Vec::new(),
    };
    let mint_key = SenseMintKey::new(uuid::Uuid::from_u128(
        0x4d1c_2b3a_9f8e_4a7b_8c6d_0000_0000_0000 | key,
    ))
    .expect("v4");
    submit_selected_concepts(
        store,
        &submitting,
        Snapshot::committed(1).unwrap(),
        positions::initial(),
        positions::corpus(),
        vec![SelectedSubmitConceptRequest {
            name: SmolStr::from(name),
            summary: SmolStr::from(summary),
            domain: SmolStr::from("test"),
            node_ids,
            selection: SenseSelection::New(mint_key),
        }],
    )
    .await
    .expect("submit")
    .remove(0)
    .sense_id
}

async fn corpus_edges(store: &SqliteStorage, kind: &str) -> Vec<Edge> {
    store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from(kind)],
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("read edges")
}

fn run<'a>(
    embedder: &'a FixedVectors,
    guard: &'a EmbedGuard,
    threshold: f64,
    budget: usize,
) -> PrefilterRun<'a> {
    PrefilterRun {
        embedder: &embedder.client,
        embed_threshold: threshold,
        budget,
        guard,
    }
}

const SEARCH: &str = "halves a sorted range to find a key";
const BISECT: &str = "halves a bracketing interval to find a root";
const SORTING: &str = "orders items by repeated comparison";
const FAR_ONE: &str = "routes packets between networks";
const FAR_TWO: &str = "forwards frames between network segments";

fn geometry() -> FixedVectors {
    FixedVectors::new(&[
        (SEARCH, [1.0, 0.1, 0.0]),
        (BISECT, [0.9, 0.2, 0.0]),
        (SORTING, [0.0, 0.0, 1.0]),
        (FAR_ONE, [0.0, 1.0, 0.0]),
        (FAR_TWO, [0.0, 0.95, 0.05]),
    ])
}

/// Two artifacts; the submitted sense pairs with each sense of the OTHER
/// artifact, only the close one clears the threshold, and it is written once,
/// low → high, carrying its score and the embedding model.
#[tokio::test]
async fn a_cross_artifact_pair_above_threshold_is_queued_once_with_its_score() {
    let store = store().await;
    let code = artifact("github.com/me/code");
    let paper = artifact("github.com/me/paper");
    let search = sense(&store, Some(&code), "binary-search", SEARCH, 1).await;
    let bisect = sense(&store, Some(&paper), "bisection", BISECT, 2).await;
    let _sorting = sense(&store, Some(&paper), "sorting", SORTING, 3).await;

    let plan = plan_candidates(&store, std::slice::from_ref(&search))
        .await
        .expect("plan");
    assert_eq!(
        plan.pairs().len(),
        2,
        "one pair per sense of the other artifact"
    );

    let embedder = geometry();
    let guard = guard();
    let outcome = plan
        .queue(
            &store,
            &run(&embedder, &guard, 0.5, 10),
            positions::initial(),
        )
        .await
        .expect("queue");
    assert_eq!(outcome.queued.len(), 1);
    assert_eq!(outcome.below_threshold, 1);
    assert_eq!(outcome.considered, 1);
    assert!(!outcome.truncated);

    let expected = AnalogyPairId::new(search.clone(), bisect.clone()).unwrap();
    assert_eq!(outcome.queued[0].pair, expected);
    let edges = corpus_edges(&store, ANALOGY_CANDIDATE).await;
    assert_eq!(edges.len(), 1);
    let edge = &edges[0];
    assert_eq!(edge.from, *expected.low().as_node_id());
    assert_eq!(edge.to, *expected.high().as_node_id());
    assert_eq!(
        edge.algo_provenance.as_str(),
        "embedding-prefilter@test-embedder"
    );
    assert!((f64::from(edge.confidence) - outcome.queued[0].score).abs() < 1e-6);
    assert!(edge.confidence > 0.9, "{}", edge.confidence);
    assert_eq!(edge.confidence_tier, ConfidenceTier::Inferred);
}

/// Two senses of ONE artifact are never paired, and a plan with nothing to
/// score never reaches the embedder.
#[tokio::test]
async fn senses_of_one_artifact_are_never_paired_and_nothing_is_embedded() {
    let store = store().await;
    let code = artifact("github.com/me/code");
    let search = sense(&store, Some(&code), "binary-search", SEARCH, 1).await;
    let _bisect = sense(&store, Some(&code), "bisection", BISECT, 2).await;

    let plan = plan_candidates(&store, &[search]).await.expect("plan");
    assert!(plan.is_empty());
    let embedder = geometry();
    let guard = guard();
    let outcome = plan
        .queue(
            &store,
            &run(&embedder, &guard, 0.0, 10),
            positions::initial(),
        )
        .await
        .expect("queue");
    assert_eq!(embedder.calls(), 0, "the embedder was called");
    assert!(outcome.queued.is_empty());
    assert!(corpus_edges(&store, ANALOGY_CANDIDATE).await.is_empty());
}

/// A sense nothing expresses has no artifact, pairs with nothing, and is
/// reported rather than silently skipped.
#[tokio::test]
async fn an_unexpressed_sense_pairs_with_nothing_and_is_reported() {
    let store = store().await;
    let paper = artifact("github.com/me/paper");
    let lonely = sense(&store, None, "lonely", SEARCH, 1).await;
    let _bisect = sense(&store, Some(&paper), "bisection", BISECT, 2).await;

    let plan = plan_candidates(&store, std::slice::from_ref(&lonely))
        .await
        .expect("plan");
    assert!(plan.is_empty());
    assert_eq!(plan.unexpressed(), std::slice::from_ref(&lonely));
}

/// A pair already queued is not scored again on a later submission.
#[tokio::test]
async fn a_queued_pair_is_not_scored_again() {
    let store = store().await;
    let search = sense(&store, Some(&artifact("github.com/me/a")), "s", SEARCH, 1).await;
    let _bisect = sense(&store, Some(&artifact("github.com/me/b")), "b", BISECT, 2).await;
    let embedder = geometry();
    let guard = guard();
    plan_candidates(&store, std::slice::from_ref(&search))
        .await
        .unwrap()
        .queue(
            &store,
            &run(&embedder, &guard, 0.5, 10),
            positions::initial(),
        )
        .await
        .unwrap();

    let again = plan_candidates(&store, &[search]).await.expect("plan");
    assert!(again.is_empty());
    assert_eq!(again.already_queued(), 1);
}

/// The budget keeps the highest-scoring pairs and REPORTS the cut.
#[tokio::test]
async fn a_budget_cut_keeps_the_best_pair_and_is_reported() {
    let store = store().await;
    let search = sense(&store, Some(&artifact("github.com/me/a")), "s", SEARCH, 1).await;
    let bisect = sense(&store, Some(&artifact("github.com/me/b")), "b", BISECT, 2).await;
    let _sorting = sense(&store, Some(&artifact("github.com/me/c")), "o", SORTING, 3).await;
    let embedder = geometry();
    let guard = guard();

    let outcome = plan_candidates(&store, std::slice::from_ref(&search))
        .await
        .unwrap()
        .queue(
            &store,
            &run(&embedder, &guard, 0.0, 1),
            positions::initial(),
        )
        .await
        .expect("queue");
    assert_eq!(outcome.considered, 2);
    assert!(outcome.truncated);
    assert_eq!(outcome.queued.len(), 1);
    assert_eq!(
        outcome.queued[0].pair,
        AnalogyPairId::new(search, bisect).unwrap()
    );
    assert_eq!(corpus_edges(&store, ANALOGY_CANDIDATE).await.len(), 1);
}

/// A threshold outside [0, 1] is refused before the embedder is reached.
#[tokio::test]
async fn a_threshold_outside_the_unit_range_is_refused_before_embedding() {
    let store = store().await;
    let search = sense(&store, Some(&artifact("github.com/me/a")), "s", SEARCH, 1).await;
    let _bisect = sense(&store, Some(&artifact("github.com/me/b")), "b", BISECT, 2).await;
    let embedder = geometry();
    let guard = guard();
    let err = plan_candidates(&store, &[search])
        .await
        .unwrap()
        .queue(
            &store,
            &run(&embedder, &guard, -0.2, 10),
            positions::initial(),
        )
        .await
        .expect_err("negative threshold");
    assert!(
        matches!(
            err,
            AnalogyQueueError::InvalidThreshold { field: "embed", .. }
        ),
        "{err:?}"
    );
    assert_eq!(embedder.calls(), 0);
}

async fn queued_pair(store: &SqliteStorage) -> (AnalogyPairId, ConceptSenseId, ConceptSenseId) {
    let search = sense(
        store,
        Some(&artifact("github.com/me/code")),
        "binary-search",
        SEARCH,
        1,
    )
    .await;
    let bisect = sense(
        store,
        Some(&artifact("github.com/me/paper")),
        "bisection",
        BISECT,
        2,
    )
    .await;
    let embedder = geometry();
    let guard = guard();
    plan_candidates(store, std::slice::from_ref(&search))
        .await
        .unwrap()
        .queue(
            store,
            &run(&embedder, &guard, 0.5, 10),
            positions::initial(),
        )
        .await
        .unwrap();
    (
        AnalogyPairId::new(search.clone(), bisect.clone()).unwrap(),
        search,
        bisect,
    )
}

fn verdict(analogous: bool, confidence: f32) -> Verdict {
    Verdict {
        analogous,
        confidence,
        rationale: "both halve a range".to_owned(),
    }
}

/// The judge's whole loop: the pair is pending, its cards carry both grounded
/// summaries, an accepting verdict writes `analogous-to` beside the kept
/// candidate, and the pair leaves the queue.
#[tokio::test]
async fn an_accepted_verdict_writes_analogous_to_beside_its_candidate() {
    let store = store().await;
    let (pair, search, bisect) = queued_pair(&store).await;

    let pending = pending_pairs(&store, None).await.expect("pending");
    assert_eq!(pending.pending.len(), 1);
    assert_eq!(pending.pending[0].pair, pair);

    let ctx = pair_context(&store, &pair).await.expect("context");
    let summaries = [ctx.a.summary.as_str(), ctx.b.summary.as_str()];
    assert!(summaries.contains(&SEARCH) && summaries.contains(&BISECT));
    assert_eq!(ctx.prefilter.as_str(), "embedding-prefilter@test-embedder");

    let recorded = record_verdict(
        &store,
        &pair,
        &verdict(true, 0.9),
        0.7,
        "judge@sonnet",
        positions::initial(),
    )
    .await
    .expect("verdict");
    assert_eq!(recorded.decision, VerdictDecision::Accepted);

    let accepted = corpus_edges(&store, "analogous-to").await;
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].algo_provenance.as_str(), "judge@sonnet");
    assert_eq!(accepted[0].confidence, 0.9);
    let ends = [accepted[0].from.clone(), accepted[0].to.clone()];
    assert!(ends.contains(search.as_node_id()) && ends.contains(bisect.as_node_id()));
    assert_eq!(
        corpus_edges(&store, ANALOGY_CANDIDATE).await.len(),
        1,
        "the prefilter record stays beside the verdict"
    );

    let after = pending_pairs(&store, None).await.expect("pending");
    assert!(after.pending.is_empty());
    assert_eq!(after.judged, 1);
}

/// A "yes" below the per-model threshold and a plain "no" both land as a
/// recorded rejection carrying the judge's confidence — never dropped.
#[tokio::test]
async fn a_rejecting_verdict_is_recorded_not_dropped() {
    for (analogous, reason) in [
        (true, RejectReason::BelowThreshold),
        (false, RejectReason::NotAnalogous),
    ] {
        let store = store().await;
        let (pair, _, _) = queued_pair(&store).await;
        let recorded = record_verdict(
            &store,
            &pair,
            &verdict(analogous, 0.4),
            0.7,
            "judge@m",
            positions::initial(),
        )
        .await
        .expect("verdict");
        assert_eq!(recorded.decision, VerdictDecision::Rejected(reason));
        let rejected = corpus_edges(&store, ANALOGY_REJECTED).await;
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].confidence, 0.4);
        assert!(corpus_edges(&store, "analogous-to").await.is_empty());
        assert!(
            pending_pairs(&store, None)
                .await
                .unwrap()
                .pending
                .is_empty()
        );
    }
}

/// One pair, one verdict: a second is refused and writes nothing.
#[tokio::test]
async fn a_second_verdict_on_a_judged_pair_is_refused() {
    let store = store().await;
    let (pair, _, _) = queued_pair(&store).await;
    record_verdict(
        &store,
        &pair,
        &verdict(false, 0.8),
        0.7,
        "judge@m",
        positions::initial(),
    )
    .await
    .expect("first");
    let err = record_verdict(
        &store,
        &pair,
        &verdict(true, 0.95),
        0.7,
        "judge@m",
        positions::initial(),
    )
    .await
    .expect_err("second");
    assert!(
        matches!(err, AnalogyQueueError::NotPending { .. }),
        "{err:?}"
    );
    assert!(corpus_edges(&store, "analogous-to").await.is_empty());
}

/// A pair nothing queued is refused; so is a confidence outside [0, 1].
#[tokio::test]
async fn an_unqueued_pair_or_an_out_of_range_confidence_is_refused() {
    let store = store().await;
    let (pair, search, _) = queued_pair(&store).await;
    let other = sense(&store, Some(&artifact("github.com/me/x")), "o", SORTING, 9).await;
    let unqueued = AnalogyPairId::new(search, other).unwrap();
    let err = record_verdict(
        &store,
        &unqueued,
        &verdict(true, 0.9),
        0.7,
        "judge@m",
        positions::initial(),
    )
    .await
    .expect_err("unqueued");
    assert!(
        matches!(err, AnalogyQueueError::NotPending { .. }),
        "{err:?}"
    );

    for bad in [1.5_f32, -0.1, f32::NAN] {
        let err = record_verdict(
            &store,
            &pair,
            &verdict(true, bad),
            0.7,
            "judge@m",
            positions::initial(),
        )
        .await
        .expect_err("out of range");
        assert!(
            matches!(err, AnalogyQueueError::InvalidConfidence { .. }),
            "{err:?}"
        );
    }
    assert!(corpus_edges(&store, "analogous-to").await.is_empty());
    assert!(corpus_edges(&store, ANALOGY_REJECTED).await.is_empty());
}

/// Scoped to one artifact, the queue lists only pairs one of whose ends that
/// artifact expresses.
#[tokio::test]
async fn pending_within_an_artifact_lists_only_its_pairs() {
    let store = store().await;
    let (pair, _, _) = queued_pair(&store).await;
    let far_a = sense(
        &store,
        Some(&artifact("github.com/me/far-a")),
        "fa",
        FAR_ONE,
        7,
    )
    .await;
    let _far_b = sense(
        &store,
        Some(&artifact("github.com/me/far-b")),
        "fb",
        FAR_TWO,
        8,
    )
    .await;
    let embedder = geometry();
    let guard = guard();
    let far = plan_candidates(&store, &[far_a])
        .await
        .unwrap()
        .queue(
            &store,
            &run(&embedder, &guard, 0.9, 10),
            positions::initial(),
        )
        .await
        .unwrap();
    assert_eq!(far.queued.len(), 1, "only the two far senses pair: {far:?}");

    let all = pending_pairs(&store, None).await.unwrap();
    assert_eq!(all.pending.len(), 2, "{all:?}");
    let within = pending_pairs(&store, Some(&artifact("github.com/me/code")))
        .await
        .unwrap();
    let listed: Vec<_> = within.pending.iter().map(|p| p.pair.clone()).collect();
    assert_eq!(listed, vec![pair]);
}

/// A human-curated `analogous-to` already on the pair means the pair is not
/// offered to a machine judge at all — whichever way round the human wrote
/// it, and whatever the judge would have said.
#[tokio::test]
async fn a_human_curated_pair_is_not_offered_for_a_verdict() {
    for low_to_high in [true, false] {
        for analogous in [true, false] {
            let store = store().await;
            let (pair, _, _) = queued_pair(&store).await;
            let (from, to) = if low_to_high {
                (pair.low(), pair.high())
            } else {
                (pair.high(), pair.low())
            };
            store
                .apply(ChangeSet {
                    position: positions::initial(),
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges: vec![Edge {
                        from: from.as_node_id().clone(),
                        to: to.as_node_id().clone(),
                        edge_family: EdgeFamily::DependsOn,
                        relation_kind: Some("analogous-to".into()),
                        scope: Scope::Corpus,
                        algo_provenance: "human-curated".into(),
                        confidence: 1.0,
                        confidence_tier: ConfidenceTier::Extracted,
                        veracity: None,
                        span: None,
                        axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
                        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                    }],
                })
                .await
                .expect("human edge");
            let queue = pending_pairs(&store, None).await.unwrap();
            assert!(queue.pending.is_empty(), "low_to_high={low_to_high}");
            assert_eq!(queue.judged, 1);
            let err = record_verdict(
                &store,
                &pair,
                &verdict(analogous, 0.9),
                0.7,
                "judge@m",
                positions::initial(),
            )
            .await
            .expect_err("judged");
            assert!(
                matches!(err, AnalogyQueueError::NotPending { .. }),
                "{err:?}"
            );
            assert!(corpus_edges(&store, ANALOGY_REJECTED).await.is_empty());
            assert_eq!(corpus_edges(&store, "analogous-to").await.len(), 1);
        }
    }
}

/// Judges racing on one pair: exactly one verdict lands, the rest are
/// refused as not pending, and the pair never carries two verdicts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_verdicts_on_one_pair_land_exactly_one() {
    for trial in 0..10 {
        let store = std::sync::Arc::new(store().await);
        let (pair, _, _) = queued_pair(&store).await;
        let racers: Vec<_> = (0..4)
            .map(|i| {
                let store = store.clone();
                let pair = pair.clone();
                tokio::spawn(async move {
                    record_verdict(
                        store.as_ref(),
                        &pair,
                        &verdict(i % 2 == 0, 0.9),
                        0.7,
                        "judge@m",
                        positions::initial(),
                    )
                    .await
                })
            })
            .collect();
        let mut landed = 0;
        for racer in racers {
            match racer.await.expect("joined") {
                Ok(_) => landed += 1,
                Err(AnalogyQueueError::NotPending { .. }) => {}
                Err(other) => panic!("trial {trial}: {other:?}"),
            }
        }
        assert_eq!(landed, 1, "trial {trial}");
        let verdicts = corpus_edges(&store, "analogous-to").await.len()
            + corpus_edges(&store, ANALOGY_REJECTED).await.len();
        assert_eq!(verdicts, 1, "trial {trial}");
    }
}

/// A writer stopped between the verdict's record and its edge leaves the pair
/// judged, counted, and finishable from the record alone.
#[tokio::test]
async fn a_recorded_verdict_without_its_edge_is_counted_and_landed() {
    let first = store().await;
    let (pair, _, _) = queued_pair(&first).await;
    record_verdict(
        &first,
        &pair,
        &verdict(true, 0.9),
        0.7,
        "judge@m",
        positions::initial(),
    )
    .await
    .expect("verdict");
    let record: Vec<Node> = first
        .nodes(hylla_model::NodeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![ANALOGY_VERDICT_KIND.into()],
            ..Default::default()
        })
        .try_collect()
        .await
        .unwrap();
    assert_eq!(record.len(), 1);

    // The same queue in a second store, holding the record and not its edge.
    let second = store().await;
    let (same, _, _) = queued_pair(&second).await;
    assert_eq!(same, pair);
    second
        .apply(ChangeSet {
            position: positions::initial(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: record,
            edges: Vec::new(),
        })
        .await
        .expect("record only");
    let queue = pending_pairs(&second, None).await.unwrap();
    assert!(queue.pending.is_empty());
    assert_eq!((queue.judged, queue.unlanded), (1, 1));
    let err = record_verdict(
        &second,
        &pair,
        &verdict(false, 0.9),
        0.7,
        "judge@other",
        positions::initial(),
    )
    .await
    .expect_err("already recorded");
    assert!(
        matches!(err, AnalogyQueueError::NotPending { .. }),
        "{err:?}"
    );
    assert!(corpus_edges(&second, ANALOGY_REJECTED).await.is_empty());
    assert_eq!(
        corpus_edges(&second, "analogous-to").await,
        corpus_edges(&first, "analogous-to").await,
        "the refusal finished the recorded verdict, not its own"
    );
    assert_eq!(pending_pairs(&second, None).await.unwrap().unlanded, 0);
    assert_eq!(
        land_recorded_verdicts(&second, positions::initial())
            .await
            .unwrap(),
        0
    );
}

/// A pair one of whose senses was merged away since it was queued is stale:
/// counted, never offered, and neither its context nor a verdict is served —
/// a verdict on it would land on a retired sense.
#[tokio::test]
async fn a_pair_with_a_retired_sense_is_stale_and_refused() {
    let store = store().await;
    let (pair, search, _) = queued_pair(&store).await;
    let survivor = sense(
        &store,
        Some(&artifact("github.com/me/code")),
        "search",
        SEARCH,
        5,
    )
    .await;
    refine_concepts(
        &store,
        &RefineOp::Merge {
            from: search.clone(),
            to: survivor,
        },
        Snapshot::committed(2).unwrap(),
        &positions::refine([&artifact("github.com/me/code")]),
    )
    .await
    .expect("merge");

    let queue = pending_pairs(&store, None).await.unwrap();
    assert!(queue.pending.is_empty());
    assert_eq!(queue.stale, 1);
    for err in [
        pair_context(&store, &pair).await.expect_err("context"),
        record_verdict(
            &store,
            &pair,
            &verdict(true, 0.9),
            0.7,
            "judge@m",
            positions::initial(),
        )
        .await
        .expect_err("verdict"),
    ] {
        assert!(
            matches!(&err, AnalogyQueueError::NotLive { sense_id, .. } if *sense_id == search),
            "{err:?}"
        );
    }
    assert!(corpus_edges(&store, "analogous-to").await.is_empty());
    assert!(corpus_edges(&store, ANALOGY_REJECTED).await.is_empty());
}

/// An endpoint whose vector width depends on the summary, so the widths can
/// be made to disagree.
fn ragged() -> OpenAiCompat {
    embedder_answering(|text| {
        Some(if text == SEARCH {
            vec![1.0, 0.0]
        } else {
            vec![1.0, 0.0, 0.0]
        })
    })
    .0
}

/// Two widths in one run are refused before any score: a cosine over a
/// common prefix would fabricate one.
#[tokio::test]
async fn embeddings_of_different_widths_are_refused_and_nothing_is_queued() {
    let store = store().await;
    let search = sense(&store, Some(&artifact("github.com/me/a")), "s", SEARCH, 1).await;
    let _bisect = sense(&store, Some(&artifact("github.com/me/b")), "b", BISECT, 2).await;
    let guard = guard();
    let ragged = ragged();
    let err = plan_candidates(&store, &[search])
        .await
        .unwrap()
        .queue(
            &store,
            &PrefilterRun {
                embedder: &ragged,
                embed_threshold: 0.0,
                budget: 10,
                guard: &guard,
            },
            positions::initial(),
        )
        .await
        .expect_err("ragged widths");
    assert!(
        matches!(err, AnalogyQueueError::EmbeddingWidthMismatch { .. }),
        "{err:?}"
    );
    assert!(corpus_edges(&store, ANALOGY_CANDIDATE).await.is_empty());
}
