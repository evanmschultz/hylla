//! Real-Ollama integration tier for the concept-analogy pipeline
//! (`hylla-concept`'s `analogy` module).
//!
//! Gated behind `HYLLA_TEST_OLLAMA=1` (never run by default — a skipped
//! tier must report SKIP, never a false PASS) because it needs a live
//! `ollama serve` on `localhost:11434` with an embedding-capable and a
//! chat-capable model pulled. Run explicitly:
//!
//! ```text
//! HYLLA_TEST_OLLAMA=1 cargo nextest run -p hylla-concept --run-ignored ignored-only analogy
//! ```

use hylla_concept::analogy::{ChatAnalogyJudge, PrefilterConcept, embed_and_rank};
use hylla_llm::{AnalogyJudge, ConceptCard, OpenAiCompat};

/// Bails out loudly (not silently) when the live-Ollama tier isn't opted
/// in, so a bare `cargo nextest run -p hylla-concept` still marks this
/// `#[ignore]`d and a deliberately-run one without the env var fails with a
/// clear reason rather than silently no-op'ing.
fn require_ollama_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_OLLAMA").as_deref(),
        Ok("1"),
        "HYLLA_TEST_OLLAMA=1 must be set to run the real-Ollama tier (needs `ollama serve` on \
         localhost:11434 with qwen3-embedding:8b and qwen3:30b pulled)"
    );
}

/// The embeddings prefilter, over real summaries, against a real embedding
/// model — proves `embed_and_rank`'s HTTP + ranking path end to end, not
/// just the pure `rank_pairs` logic the fast tier already covers.
#[tokio::test]
#[ignore = "needs a live `ollama serve` on localhost:11434; set HYLLA_TEST_OLLAMA=1 to run"]
async fn prefilter_ranks_real_embeddings_from_live_ollama() {
    require_ollama_opt_in();

    let embedder = OpenAiCompat::new("http://localhost:11434/v1", "qwen3-embedding:8b");
    let concepts = vec![
        PrefilterConcept {
            slug: "binary-search",
            domain: "rust-source",
            summary: "A search algorithm that repeatedly halves a sorted range.",
        },
        PrefilterConcept {
            slug: "bisection-method",
            domain: "paper-pdf",
            summary: "A root-finding method that repeatedly halves a bracketing interval.",
        },
        PrefilterConcept {
            slug: "unrelated-topic",
            domain: "paper-pdf",
            summary: "A discussion of 18th century maritime trade routes.",
        },
    ];

    let outcome = embed_and_rank(&embedder, &concepts, -1.0, 10)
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
#[ignore = "needs a live `ollama serve` on localhost:11434; set HYLLA_TEST_OLLAMA=1 to run"]
async fn chat_analogy_judge_round_trips_against_real_ollama() {
    require_ollama_opt_in();

    let chat = OpenAiCompat::new("http://localhost:11434/v1", "qwen3:30b");
    let judge = ChatAnalogyJudge::new(chat, "qwen3:30b", "v0.1.0");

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
        .expect("judge against live ollama");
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
