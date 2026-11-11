//! The prefilter → verdict queue against REAL models: the canonical embedding
//! model scores the pairs production submits, and the declared dev chat model
//! renders the verdict a judge records. Ignored by default — a skipped tier
//! reports SKIP, never PASS — and a deliberate run without the key FAILS
//! naming it. Spends money.
//!
//! ```text
//! OPENROUTER_API_KEY=… cargo nextest run -p hylla-concept \
//!   --run-ignored ignored-only -E 'binary(analogy_queue_live)'
//! ```

use std::num::NonZeroUsize;
use std::time::Duration;

use hylla_concept::analogy::{ChatAnalogyJudge, EmbedGuard};
use hylla_concept::handlers::{
    AnalogyPairId, PrefilterRun, SelectedSubmitConceptRequest, VerdictDecision, pair_context,
    pending_pairs, plan_candidates, record_verdict, submit_selected_concepts,
};
use hylla_concept::{ConceptSenseId, SenseMintKey, SenseSelection};
use hylla_llm::{
    AnalogyJudge, BatchLimits, CL100K_BASE, ConceptCard, GuardConfig, OpenAiCompat, TokenCounter,
};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::dev_route::{
    DEV_CHAT_BASE_URL, DEV_CHAT_KEY_ENV_VAR, DEV_CHAT_MODEL, DEV_CHAT_REQUEST_EXTRA,
};
use smol_str::SmolStr;

mod engine_guard;
mod positions;

/// The canonical embedding model for Hylla's own evidence, on the same
/// OpenRouter endpoint as the dev chat route.
const EMBED_MODEL: &str = "openai/text-embedding-3-small";

/// Ends a hang; a hosted round trip is never this slow.
const LIVE_BOUND: Duration = Duration::from_secs(120);

const SEARCH: &str = concat!(
    "Binary search finds a target in a sorted array by repeatedly halving the range ",
    "that can still contain it, comparing against the middle element each step."
);
const BISECT: &str = concat!(
    "The bisection method finds a root of a continuous function by repeatedly halving ",
    "an interval whose endpoints bracket a sign change, keeping the half that still ",
    "brackets it."
);
const TRADE: &str = concat!(
    "Eighteenth-century Atlantic trade routes moved sugar, tobacco and manufactured ",
    "goods between European ports and American colonies along prevailing winds."
);

fn card<'a>(c: &'a hylla_concept::handlers::PairCard, domain: &'a str) -> ConceptCard<'a> {
    ConceptCard {
        slug: c.slug.as_str(),
        domain,
        summary: c.summary.as_str(),
    }
}

fn require_key() -> String {
    match std::env::var(DEV_CHAT_KEY_ENV_VAR) {
        Ok(key) if !key.is_empty() => key,
        _ => panic!("{DEV_CHAT_KEY_ENV_VAR} must be set to run the live analogy-queue tier"),
    }
}

fn client(model: &str, key: String) -> OpenAiCompat {
    OpenAiCompat::new(DEV_CHAT_BASE_URL, model, Some(key), LIVE_BOUND, LIVE_BOUND)
        .expect("timed client builds")
}

fn guard() -> EmbedGuard {
    EmbedGuard {
        config: GuardConfig {
            max_input_tokens: 8_000,
            margin: 0,
            batch: BatchLimits {
                max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
                max_batch_items: None,
                max_batch_bytes: None,
            },
        },
        counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k"),
        fallback_policy: "reject".into(),
        run_id: "analogy-queue-live".into(),
        resummarize_attempt: 1,
    }
}

/// Mints one sense through the production submit path, expressed by one
/// member of `artifact`.
async fn sense(
    store: &SqliteStorage,
    artifact: &ArtifactRef,
    name: &str,
    summary: &str,
    key: u128,
) -> ConceptSenseId {
    let member = NodeIdBuilder::new(artifact).segment(name).build();
    store
        .apply(ChangeSet {
            position: positions::initial(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: member.clone(),
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "code.Function".into(),
                    name: name.into(),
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
    submit_selected_concepts(
        store,
        artifact,
        Snapshot::committed(1).unwrap(),
        positions::initial(),
        positions::corpus(),
        vec![SelectedSubmitConceptRequest {
            name: SmolStr::from(name),
            summary: SmolStr::from(summary),
            domain: SmolStr::from("live"),
            node_ids: vec![member],
            selection: SenseSelection::New(
                SenseMintKey::new(uuid::Uuid::from_u128(
                    0x4d1c_2b3a_9f8e_4a7b_8c6d_0000_0000_0000 | key,
                ))
                .expect("v4"),
            ),
        }],
    )
    .await
    .expect("submit")
    .remove(0)
    .sense_id
}

/// The binary-search sense from a code artifact, and a paper's bisection and
/// trade-route senses. The real embedder must rank the analogous pair first,
/// so a budget of one queues exactly that pair.
async fn queued_by_real_embeddings(
    store: &SqliteStorage,
    key: &str,
) -> (ConceptSenseId, ConceptSenseId, ConceptSenseId) {
    let code = ArtifactRef::new("github.com/me/search-code", "main").unwrap();
    let paper = ArtifactRef::new("github.com/me/numerics-paper", "main").unwrap();
    let search = sense(store, &code, "binary-search", SEARCH, 1).await;
    let bisect = sense(store, &paper, "bisection-method", BISECT, 2).await;
    let trade = sense(store, &paper, "atlantic-trade", TRADE, 3).await;

    let embedder = client(EMBED_MODEL, key.to_owned());
    let guard = guard();
    let outcome = plan_candidates(store, std::slice::from_ref(&search))
        .await
        .expect("plan")
        .queue(
            store,
            &PrefilterRun {
                embedder: &embedder,
                embed_threshold: 0.0,
                budget: 1,
                guard: &guard,
            },
            positions::initial(),
        )
        .await
        .expect("queue against the real embedder");
    // The measured scores are the evidence this tier exists to record.
    eprintln!(
        "prefilter {EMBED_MODEL}: kept {:?}, considered {}, truncated {}",
        outcome
            .queued
            .iter()
            .map(|q| (q.pair.to_string(), q.score))
            .collect::<Vec<_>>(),
        outcome.considered,
        outcome.truncated
    );
    assert_eq!(outcome.considered, 2, "{outcome:?}");
    assert!(outcome.truncated, "{outcome:?}");
    assert_eq!(
        outcome.queued[0].pair,
        AnalogyPairId::new(search.clone(), bisect.clone()).unwrap(),
        "the real embedder did not rank the halving pair first: {outcome:?}"
    );
    (search, bisect, trade)
}

/// Real embeddings pick the analogous pair; the declared dev chat model then
/// judges it analogous from the cards the judge context carries, and the
/// verdict lands beside its candidate. Run twice, since one agreeing sample
/// of a model proves little.
#[tokio::test]
#[ignore = "spends money on OpenRouter; set OPENROUTER_API_KEY and run ignored"]
async fn real_embeddings_queue_the_analogous_pair_and_a_real_judge_accepts_it() {
    let key = require_key();
    let shipped = hylla_workflow::shipped_rendered_prompts().expect("shipped rendered prompts");
    let row = shipped
        .iter()
        .find(|p| p.node_type == "concept" && p.action == "analogy_judge")
        .expect("the analogy-judge body ships");

    for run in 1..=2 {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        let (search, bisect, _trade) = queued_by_real_embeddings(&store, &key).await;
        let pair = AnalogyPairId::new(search, bisect).unwrap();
        let pending = pending_pairs(&store, None).await.expect("pending");
        assert_eq!(pending.pending.len(), 1, "run {run}: {pending:?}");

        let ctx = pair_context(&store, &pair).await.expect("context");
        let chat = client(DEV_CHAT_MODEL, key.clone())
            .with_request_extra(DEV_CHAT_REQUEST_EXTRA)
            .expect("the Together pin is a usable request_extra");
        let judge = ChatAnalogyJudge::new(
            chat,
            DEV_CHAT_MODEL,
            hylla_llm::Template {
                body: row.template.clone().into(),
                prompt_version: "shipped-asset".into(),
            },
        );
        let verdict = judge
            .judge(&card(&ctx.a, "code"), &card(&ctx.b, "paper"))
            .await
            .expect("the dev chat model judges");
        eprintln!("run {run} verdict {DEV_CHAT_MODEL}: {verdict:?}");
        assert!(
            verdict.analogous,
            "run {run}: the dev model did not find halving search and bisection analogous: {verdict:?}"
        );

        let recorded = record_verdict(
            &store,
            &pair,
            &verdict,
            0.5,
            &format!("dev-judge@{}", AnalogyJudge::model_id(&judge)),
            positions::initial(),
        )
        .await
        .expect("record the verdict");
        assert_eq!(
            recorded.decision,
            VerdictDecision::Accepted,
            "run {run}: {verdict:?}"
        );
        assert!(
            pending_pairs(&store, None)
                .await
                .expect("pending")
                .pending
                .is_empty(),
            "run {run}: the judged pair left the queue"
        );
    }
}
