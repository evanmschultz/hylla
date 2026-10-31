//! Live integration tiers for the concept-analogy pipeline
//! (`hylla-concept`'s `analogy` module). Every one is ignored by default — a
//! skipped tier must report SKIP, never a false PASS — and a deliberate run
//! without its prerequisite FAILS naming it.
//!
//! - the prefilter over a local `ollama serve` (`HYLLA_TEST_OLLAMA=1`, with an
//!   embedding-capable model pulled);
//! - the pairwise judge on the declared dev chat route, GLM 5.3 Flash through
//!   OpenRouter pinned to Together AI (`OPENROUTER_API_KEY`; spends money);
//! - the guarded prefilter against real OpenAI embeddings (`OPENAI_API_KEY`).
//!
//! ```text
//! HYLLA_TEST_OLLAMA=1 OPENROUTER_API_KEY=… OPENAI_API_KEY=… \
//!   cargo nextest run -p hylla-concept --run-ignored ignored-only
//! ```

use std::num::NonZeroUsize;
use std::time::Duration;

use hylla_concept::analogy::{ChatAnalogyJudge, EmbedGuard, PrefilterConcept, embed_and_rank};
use hylla_llm::{
    AnalogyJudge, BatchLimits, CL100K_BASE, ConceptCard, GuardConfig, OpenAiCompat, TokenCounter,
};
use hylla_test_support::dev_route::{
    DEV_CHAT_BASE_URL, DEV_CHAT_KEY_ENV_VAR, DEV_CHAT_MODEL, DEV_CHAT_REQUEST_EXTRA,
};

/// A cold model load or hosted round trip can be slow; the bound only has to
/// end a hang.
const LIVE_BOUND: Duration = Duration::from_secs(600);

fn live(
    base_url: impl Into<String>,
    model: impl Into<String>,
    key: Option<String>,
) -> OpenAiCompat {
    OpenAiCompat::new(base_url, model, key, LIVE_BOUND, LIVE_BOUND).expect("timed client builds")
}

/// Declared aggregate budget wide enough that every survivor rides ONE request,
/// so this tier keeps measuring the live provider path, never the partition.
fn one_request_limits() -> BatchLimits {
    BatchLimits {
        max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
        max_batch_items: None,
        max_batch_bytes: None,
    }
}

/// A permissive Em1 guard (huge cap, real cl100k counter) — nothing is rejected
/// pre-flight, so the live prefilter path behaves as it did before the guard was
/// wired. `resummarize` = the concept-summary SUMMARY-phase policy.
fn permissive_guard() -> EmbedGuard {
    EmbedGuard {
        config: GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
            batch: one_request_limits(),
            flow: hylla_ingest::testing::shipped_flow(),
        },
        counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
        fallback_policy: "resummarize".into(),
        run_id: "analogy-llm-test".into(),
        resummarize_attempt: 1,
    }
}

/// Bails out loudly (not silently) when the live-Ollama tier isn't opted
/// in, so a bare `cargo nextest run -p hylla-concept` still marks this
/// `#[ignore]`d and a deliberately-run one without the env var fails with a
/// clear reason rather than silently no-op'ing.
fn require_ollama_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_OLLAMA").as_deref(),
        Ok("1"),
        "HYLLA_TEST_OLLAMA=1 must be set to run the real-Ollama tier (needs `ollama serve` on \
         localhost:11434 with qwen3-embedding:8b pulled)"
    );
}

fn require_openrouter_key() -> String {
    match std::env::var(DEV_CHAT_KEY_ENV_VAR) {
        Ok(key) if !key.is_empty() => key,
        _ => panic!("{DEV_CHAT_KEY_ENV_VAR} must be set to run the OpenRouter judge tier"),
    }
}

/// Loud gate for the real-OpenAI embeddings tier (DL-41): a deliberately-run
/// `--run-ignored` invocation without `OPENAI_API_KEY` FAILS with a clear
/// reason rather than silently no-op'ing (a missing key must never masquerade
/// as a PASS). The bare-run SKIP is enforced by `#[ignore]` on the test, not by
/// an early return here.
fn require_openai_api_key() -> String {
    match std::env::var("OPENAI_API_KEY") {
        Ok(key) if !key.is_empty() => key,
        _ => panic!(
            "OPENAI_API_KEY must be set to run the real-OpenAI embeddings tier (DL-41: OUR \
             embeddings tests hit the OpenAI API, never Ollama)"
        ),
    }
}

/// The embeddings prefilter, over real summaries, against a real embedding
/// model — proves `embed_and_rank`'s HTTP + ranking path end to end, not
/// just the pure `rank_pairs` logic the fast tier already covers.
#[tokio::test]
#[ignore = "needs a live `ollama serve` on localhost:11434; set HYLLA_TEST_OLLAMA=1 to run"]
async fn prefilter_ranks_real_embeddings_from_live_ollama() {
    require_ollama_opt_in();

    let embedder = live("http://localhost:11434/v1", "qwen3-embedding:8b", None);
    let concepts = vec![
        PrefilterConcept {
            id: "binary-search",
            domain: "rust-source",
            summary: "A search algorithm that repeatedly halves a sorted range.",
        },
        PrefilterConcept {
            id: "bisection-method",
            domain: "paper-pdf",
            summary: "A root-finding method that repeatedly halves a bracketing interval.",
        },
        PrefilterConcept {
            id: "unrelated-topic",
            domain: "paper-pdf",
            summary: "A discussion of 18th century maritime trade routes.",
        },
    ];

    let outcome = embed_and_rank(&embedder, &concepts, -1.0, 10, &permissive_guard())
        .await
        .expect("embed and rank against live ollama");

    assert_eq!(outcome.pairs.len(), 2, "two cross-domain pairs expected");
    // The genuinely related pair (halving-based search vs. halving-based
    // root-finding) should score higher than the unrelated pair — this is
    // the actual product signal the prefilter exists to produce.
    let related_score = outcome
        .pairs
        .iter()
        .find(|p| {
            (p.a == "binary-search" && p.b == "bisection-method")
                || (p.a == "bisection-method" && p.b == "binary-search")
        })
        .expect("related pair present")
        .score;
    let unrelated_score = outcome
        .pairs
        .iter()
        .find(|p| p.a == "unrelated-topic" || p.b == "unrelated-topic")
        .expect("unrelated pair present")
        .score;
    assert!(
        related_score > unrelated_score,
        "related pair ({related_score}) should score above the unrelated pair ({unrelated_score})"
    );
}

/// The LLM pairwise verdict, via `ChatAnalogyJudge` wrapping a real chat
/// model — proves the prompt/parse round trip against a real provider, not
/// just the fixed-reply fast tier.
#[tokio::test]
#[ignore = "spends money on OpenRouter; set OPENROUTER_API_KEY and run ignored"]
async fn chat_analogy_judge_round_trips_against_the_declared_dev_route() {
    let chat = live(
        DEV_CHAT_BASE_URL,
        DEV_CHAT_MODEL,
        Some(require_openrouter_key()),
    )
    .with_request_extra(DEV_CHAT_REQUEST_EXTRA)
    .expect("the Together pin is a usable request_extra");
    // The SHIPPED body, read from the same asset the seeding pass writes into
    // settings.db — this tier's value is that the body a production caller
    // passes round-trips against a real provider.
    let shipped = hylla_workflow::shipped_rendered_prompts().expect("shipped rendered prompts");
    let row = shipped
        .iter()
        .find(|p| p.node_type == "concept" && p.action == "analogy_judge")
        .expect("the analogy-judge body ships as a declared row");
    let template = hylla_llm::Template {
        body: row.template.clone().into(),
        prompt_version: "shipped-asset".into(),
    };
    let judge = ChatAnalogyJudge::new(chat, DEV_CHAT_MODEL, template);

    let a = ConceptCard {
        slug: "binary-search",
        domain: "rust-source",
        summary: "A search algorithm that repeatedly halves a sorted range to find a target.",
    };
    let b = ConceptCard {
        slug: "bisection-method",
        domain: "paper-pdf",
        summary: "A root-finding method that repeatedly halves a bracketing interval.",
    };

    let verdict = judge
        .judge(&a, &b)
        .await
        .expect("judge against the declared dev route");
    assert!(
        (0.0..=1.0).contains(&verdict.confidence),
        "confidence must be a valid probability, got {}",
        verdict.confidence
    );
    assert!(
        !verdict.rationale.trim().is_empty(),
        "judge must give a non-empty rationale"
    );
}

/// EM1WB acceptance against the REAL OpenAI embeddings API (DL-41: OUR
/// embeddings tests hit OpenAI, never Ollama). Gated on `OPENAI_API_KEY` →
/// SKIP-loud when unset, NEVER a false PASS. Proves the guarded prefilter path
/// end-to-end: an over-cap concept summary is rejected pre-flight (real cl100k
/// count > cap) and surfaced as a single REPORTED fallback event, while its
/// under-cap cross-domain siblings still embed + rank at the real provider.
#[tokio::test]
#[ignore = "needs OPENAI_API_KEY (real OpenAI embeddings tier, DL-41); set it to run"]
async fn guarded_prefilter_reports_over_cap_concept_against_real_openai() {
    let api_key = require_openai_api_key();
    let url = std::env::var("HYLLA_EMBED_GUARD_LIVE_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1".to_string());
    let model = std::env::var("HYLLA_EMBED_GUARD_MODEL")
        .unwrap_or_else(|_| "text-embedding-3-small".to_string());
    let embedder = live(url, model.clone(), Some(api_key));

    let long = "word ".repeat(500); // >> 100 cl100k tokens
    let concepts = vec![
        PrefilterConcept {
            id: "keep-a",
            domain: "rust-source",
            summary: "A search algorithm that repeatedly halves a sorted range.",
        },
        PrefilterConcept {
            id: "too-long",
            domain: "paper-pdf",
            summary: long.as_str(),
        },
        PrefilterConcept {
            id: "keep-b",
            domain: "paper-pdf",
            summary: "A root-finding method that repeatedly halves an interval.",
        },
    ];
    let guard = EmbedGuard {
        config: GuardConfig {
            max_input_tokens: 100,
            margin: 0,
            batch: one_request_limits(),
            flow: hylla_ingest::testing::shipped_flow(),
        },
        counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
        fallback_policy: "resummarize".into(),
        run_id: "openai-guard-test".into(),
        resummarize_attempt: 1,
    };

    let outcome = embed_and_rank(&embedder, &concepts, -1.0, 10, &guard)
        .await
        .expect("guarded embed_and_rank against real OpenAI");

    // Exactly one over-cap concept reported; it appears in no ranked pair.
    assert_eq!(outcome.fallback_events.len(), 1);
    assert_eq!(outcome.fallback_events[0].node, "too-long");
    assert_eq!(outcome.fallback_events[0].model, model);
    assert!(
        !outcome
            .pairs
            .iter()
            .any(|p| p.a == "too-long" || p.b == "too-long"),
        "over-cap concept must never rank"
    );
    // The two under-cap siblings still embedded and formed their cross-domain pair.
    assert_eq!(outcome.pairs.len(), 1);
}
