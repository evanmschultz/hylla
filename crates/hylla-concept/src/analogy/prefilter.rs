//! Embeddings PREFILTER over concept SUMMARIES (never bare labels) — the
//! cheap first stage of the required prefilter + LLM-pairwise-verdict
//! analogy pipeline (SPEC §4.3.2: "Analogy = embeddings PREFILTER + LLM
//! pairwise VERDICT (both), not slug-match"). Ranks candidate cross-domain
//! concept pairs by cosine similarity over their summary embeddings and
//! keeps only the top `budget` pairs at or above the per-model embed
//! threshold, so the expensive LLM judge only ever sees a bounded,
//! pre-narrowed set.

use smol_str::SmolStr;

use hylla_llm::{
    EmbedOutcome, Embedder, FallbackEvent, FallbackField, GuardConfig, TokenCounter, guard_embed,
    resolve_fallback,
};

use super::AnalogyError;

/// One concept as seen by the prefilter: its identity plus the grounded
/// summary text the embedder runs over.
///
/// Deliberately a distinct type from `hylla_llm::ConceptCard` even though
/// the fields mirror it — the prefilter's input is "concepts with
/// summaries to embed", not yet a judge-ready pairwise card, and keeping
/// them separate means a future divergence in either shape doesn't force a
/// cross-module edit.
#[derive(Debug, Clone, Copy)]
pub struct PrefilterConcept<'a> {
    /// Exact concept identity. Never a slug: homonym senses share one, and a
    /// pair keyed by slug cannot say which sense it names.
    pub id: &'a str,
    /// The domain this concept instance was extracted from — only
    /// cross-domain pairs are analogy candidates; same-domain slug matches
    /// are the cheap floor this pipeline is not for (SPEC §4.3.2).
    pub domain: &'a str,
    /// The grounded, containment-summarized text embedded for similarity —
    /// NEVER the bare label (SPEC-delta CHANGE: label-only
    /// embeddings-as-verdict is the exact degenerate baseline the analogy
    /// design forbids).
    pub summary: &'a str,
}

/// A candidate pair that survived the prefilter, ranked by cosine
/// similarity, ready for the LLM pairwise verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedPair {
    /// The first concept's [`PrefilterConcept::id`].
    pub a: SmolStr,
    /// The second concept's [`PrefilterConcept::id`].
    pub b: SmolStr,
    /// Cosine similarity between the two concepts' summary embeddings, in
    /// `[-1.0, 1.0]`.
    pub score: f64,
}

/// The prefilter's output: the ranked, budget-truncated pairs plus explicit
/// truncation reporting.
///
/// §1.1.22 NO SILENT CAPS: `budget` is the one explicit truncation this
/// pipeline applies, and it must always be reported, never hidden inside a
/// shortened `Vec` a caller has no way to distinguish from "there were
/// simply no more candidates".
#[derive(Debug, Clone, PartialEq)]
pub struct PrefilterOutcome {
    /// Cross-domain pairs at or above the embed threshold, sorted by
    /// descending score, truncated to at most `budget` entries.
    pub pairs: Vec<RankedPair>,
    /// How many cross-domain pairs cleared the embed threshold BEFORE the
    /// `budget` truncation was applied.
    pub considered: usize,
    /// `true` exactly when `considered > pairs.len()`, i.e. `budget`
    /// actually cut candidates that had cleared the threshold.
    pub truncated: bool,
    /// Every over-cap concept the embeddings guard rejected (pre-flight OR
    /// provider-isolated), as a REPORTED [`FallbackEvent`] (§1.1.22 NO SILENT
    /// CAPS): an over-cap summary is EXCLUDED from ranking (its siblings still
    /// rank) but never silently dropped. Empty for the pure [`rank_pairs`] path
    /// (no embedding, no cap enforcement); populated by [`embed_and_rank`].
    pub fallback_events: Vec<FallbackEvent>,
}

/// The Em1/EM1WB pre-flight guard wiring [`embed_and_rank`] needs to enforce the
/// per-model input cap and REPORT every over-cap concept (§6.3.2, §1.1.22).
///
/// Resolved by the wiring caller from `hylla_config` (this crate stays the
/// pipeline; config resolution stays at the seam) — the cap/margin come from
/// `ModelEntry::require_max_input_tokens`/`margin_tokens`, the counter from
/// `TokenCounter::resolve` over `models.<algo>.tokenizer`, the policy token from
/// `hylla_config::FallbackPolicy::as_str()`.
#[derive(Debug, Clone)]
pub struct EmbedGuard {
    /// Per-model cap + safety margin enforced before any input reaches the wire.
    pub config: GuardConfig,
    /// Real per-model token counter driving the pre-flight estimate.
    pub counter: TokenCounter,
    /// Canonical over-cap fallback policy token, stamped into each event and fed
    /// to the §6.3.2.3 phase matrix (concept summaries = the SUMMARY phase).
    pub fallback_policy: SmolStr,
    /// Correlates every emitted [`FallbackEvent`] back to the caller's run/pass.
    pub run_id: SmolStr,
    /// Caller-supplied 1-based resummarize attempt for THIS pass (finding S4).
    ///
    /// Threaded from the caller (`LinkCorpusParams.resummarize_attempt`) so the
    /// §6.3.2.3 terminal-reject boundary is REACHABLE: a re-run after `N` shorter
    /// regenerations passes `N+1`, and once it exceeds
    /// [`hylla_llm::MAX_RESUMMARIZE_ATTEMPTS`] the resolved outcome becomes
    /// terminal `Reject` instead of an unbounded loop of `Resummarize { attempt:
    /// 1 }`. Must be ≥ 1 (validated at the wire seam); a `0` fails loud via
    /// [`hylla_llm::FallbackMatrixError::AttemptBelowOne`] rather than coercing.
    pub resummarize_attempt: u8,
}

/// Ranks cross-domain candidate pairs by cosine similarity over
/// already-computed embeddings (pure, deterministic, no IO) — split out
/// from [`embed_and_rank`] so the ranking/truncation/reporting logic is
/// unit-testable on fixed vectors without a live embedder.
///
/// `rank_pairs` is public precisely so callers can drive it directly with
/// independently-sourced embeddings (e.g. cached/precomputed vectors), so a
/// length mismatch between `concepts` and `embeddings` is a reportable
/// caller-input error, never an unchecked index panic.
///
/// # Errors
/// - [`AnalogyError::EmbeddingCountMismatch`] if `embeddings.len() !=
///   concepts.len()`.
/// - [`AnalogyError::EmbeddingWidthMismatch`] if any two vectors differ in
///   length.
pub fn rank_pairs(
    concepts: &[PrefilterConcept<'_>],
    embeddings: &[Vec<f32>],
    embed_threshold: f64,
    budget: usize,
) -> Result<PrefilterOutcome, AnalogyError> {
    if embeddings.len() != concepts.len() {
        return Err(AnalogyError::EmbeddingCountMismatch {
            expected: concepts.len(),
            actual: embeddings.len(),
        });
    }
    if let (Some(first), Some(first_vec)) = (concepts.first(), embeddings.first())
        && let Some((other, other_vec)) = concepts
            .iter()
            .zip(embeddings)
            .find(|(_, v)| v.len() != first_vec.len())
    {
        return Err(AnalogyError::EmbeddingWidthMismatch {
            first: SmolStr::from(first.id),
            first_width: first_vec.len(),
            other: SmolStr::from(other.id),
            other_width: other_vec.len(),
        });
    }
    let mut scored: Vec<RankedPair> = Vec::new();
    for i in 0..concepts.len() {
        for j in (i + 1)..concepts.len() {
            if concepts[i].domain == concepts[j].domain {
                // Same-domain matches are the cheap slug-match floor, not
                // what this cross-domain analogy pipeline exists for.
                continue;
            }
            let score = cosine_similarity(&embeddings[i], &embeddings[j]);
            if score >= embed_threshold {
                scored.push(RankedPair {
                    a: SmolStr::from(concepts[i].id),
                    b: SmolStr::from(concepts[j].id),
                    score,
                });
            }
        }
    }
    // Descending by score, ties broken lexically by (a, b) so ranking is
    // fully deterministic for tests, never order-of-insertion-dependent.
    scored.sort_by(|x, y| {
        y.score
            .partial_cmp(&x.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| x.a.cmp(&y.a))
            .then_with(|| x.b.cmp(&y.b))
    });

    let considered = scored.len();
    let truncated = considered > budget;
    scored.truncate(budget);

    Ok(PrefilterOutcome {
        pairs: scored,
        considered,
        truncated,
        // Pure ranking runs no embedder and enforces no cap, so it fires no
        // fallbacks; the guarded `embed_and_rank` fills this.
        fallback_events: Vec::new(),
    })
}

/// Embeds every concept's `summary` through the Em1 input-cap GUARD, then ranks
/// the successfully-embedded cross-domain pairs with [`rank_pairs`].
///
/// The `guard` enforces the per-model cap BEFORE any input reaches the wire
/// (§1.1.22 NO SILENT CAPS): each over-cap concept — rejected pre-flight OR
/// isolated by the provider — is EXCLUDED from ranking and surfaced as a
/// [`FallbackEvent`] in [`PrefilterOutcome::fallback_events`], while its
/// under-cap siblings still embed and rank. Concept summaries are the SUMMARY
/// phase (§6.3.2.3), so each event's action is resolved via the phase matrix
/// with the guard's configured policy.
///
/// # Errors
/// - [`AnalogyError::EmptyBatch`] if `concepts` is empty.
/// - [`AnalogyError::Llm`] if a batch-fatal embedder fault occurs (transport,
///   non-length status, decode, count mismatch) — an over-length input is a
///   per-item fallback, never a call failure.
/// - [`AnalogyError::Fallback`] if the configured policy is invalid for the
///   summary phase (e.g. an unknown policy token).
/// - [`AnalogyError::EmbeddingCountMismatch`] is propagated from [`rank_pairs`]
///   for defense-in-depth, though the guarded path builds matched-length
///   slices by construction.
pub async fn embed_and_rank(
    embedder: &dyn Embedder,
    concepts: &[PrefilterConcept<'_>],
    embed_threshold: f64,
    budget: usize,
    guard: &EmbedGuard,
) -> Result<PrefilterOutcome, AnalogyError> {
    if concepts.is_empty() {
        return Err(AnalogyError::EmptyBatch);
    }
    let guarded = embed_guarded(embedder, concepts, guard).await?;

    // `rank_pairs` tolerates empty slices (every concept over-cap → no pairs),
    // and guards its own length invariant, so this stays correct even when
    // ranking sees a shorter batch than the caller supplied.
    let mut outcome = rank_pairs(
        &guarded.concepts,
        &guarded.embeddings,
        embed_threshold,
        budget,
    )?;
    outcome.fallback_events = guarded.fallback_events;
    Ok(outcome)
}

/// The concepts that embedded, index-aligned with their vectors, plus a
/// REPORTED event for every one the guard held back.
pub(crate) struct GuardedEmbeddings<'a> {
    /// Concepts whose summary embedded, in input order.
    pub(crate) concepts: Vec<PrefilterConcept<'a>>,
    /// One vector per entry of [`Self::concepts`].
    pub(crate) embeddings: Vec<Vec<f32>>,
    /// Every over-cap concept, excluded from the vectors but never dropped.
    pub(crate) fallback_events: Vec<FallbackEvent>,
}

/// Embeds every concept's summary through the input-cap guard.
///
/// Shared by [`embed_and_rank`], which ranks every cross-domain pair of a
/// batch, and the verdict queue, which scores only the pairs it was asked
/// about — one guard, so both report an over-cap summary the same way.
///
/// # Errors
/// [`AnalogyError::Llm`] on a batch-fatal embedder fault;
/// [`AnalogyError::Fallback`] if the policy is invalid for the summary phase.
pub(crate) async fn embed_guarded<'a>(
    embedder: &dyn Embedder,
    concepts: &[PrefilterConcept<'a>],
    guard: &EmbedGuard,
) -> Result<GuardedEmbeddings<'a>, AnalogyError> {
    let summaries: Vec<&str> = concepts.iter().map(|c| c.summary).collect();
    let counter = guard.counter;
    // A link pass is cancelled as a whole by its caller, so the embed inside
    // it carries no cancel of its own.
    let outcomes = guard_embed(
        embedder,
        &summaries,
        &guard.config,
        |s| counter.count(s),
        &hylla_llm::NeverCancelled,
    )
    .await?
    .outcomes;

    // `guard_embed` guarantees one outcome per concept, in order.
    let mut guarded = GuardedEmbeddings {
        concepts: Vec::new(),
        embeddings: Vec::new(),
        fallback_events: Vec::new(),
    };
    for (concept, outcome) in concepts.iter().zip(outcomes) {
        match outcome {
            EmbedOutcome::Embedded(vec) => {
                guarded.concepts.push(*concept);
                guarded.embeddings.push(vec);
            }
            EmbedOutcome::TooLong { tokens, cap } => {
                guarded.fallback_events.push(over_cap_event(
                    concept,
                    tokens,
                    cap,
                    embedder.model_id(),
                    guard,
                )?);
            }
        }
    }
    Ok(guarded)
}

/// Builds the REPORTED [`FallbackEvent`] for one over-cap concept summary.
///
/// `tokens` is the guard's diagnostic count: `Some` when pre-flight rejected,
/// `None` when the provider isolated it (no fabricated number — mirrors
/// `EmbedOutcome::TooLong`). The `usize → u64` widening is lossless on 64-bit
/// targets, so the REAL count is carried verbatim — never a `u32::MAX` clamp
/// that would fabricate a bogus number on the very field meant to report the
/// over-cap honestly (finding S6). The outcome is the SUMMARY-phase action the
/// §6.3.2.3 matrix resolves for the guard's policy at the caller-supplied
/// `guard.resummarize_attempt` (finding S4 — a 1-based, boundary-reachable
/// attempt, not a hardcoded `1` that could never reach terminal reject).
fn over_cap_event(
    concept: &PrefilterConcept<'_>,
    tokens: Option<usize>,
    cap: usize,
    model: &str,
    guard: &EmbedGuard,
) -> Result<FallbackEvent, AnalogyError> {
    let outcome = resolve_fallback(
        FallbackField::Summary,
        guard.fallback_policy.as_str(),
        guard.resummarize_attempt,
    )?;
    Ok(FallbackEvent {
        node: concept.id.to_owned(),
        field: FallbackField::Summary,
        model: model.to_owned(),
        tokens: tokens.map(|t| t as u64),
        cap,
        policy: guard.fallback_policy.to_string(),
        outcome,
        run_id: guard.run_id.to_string(),
    })
}

/// Standard cosine similarity over two vectors [`rank_pairs`] has already held
/// to one width. Returns `0.0` for a zero-length or all-zero vector rather than
/// dividing by zero — a degenerate/empty embedding is not meaningfully similar
/// to anything, not an error state this pure function should propagate.
pub(crate) fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let norm_a: f64 = a.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    let norm_b: f64 = b.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    dot / (norm_a * norm_b)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use hylla_llm::{BatchLimits, CL100K_BASE, FallbackAction};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Generous for a loopback fixture; a hang still ends red.
    const TEST_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

    fn timed(base_url: impl Into<String>, model: &str) -> hylla_llm::OpenAiCompat {
        hylla_llm::OpenAiCompat::new(base_url, model, None, TEST_BOUND, TEST_BOUND)
            .expect("timed client builds")
    }

    /// Declared aggregate budget wide enough that every survivor rides ONE
    /// request, so these tests keep asserting the per-item cap and the ranking,
    /// never the partition.
    fn one_request_limits() -> BatchLimits {
        BatchLimits {
            max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
            max_batch_items: None,
            max_batch_bytes: None,
        }
    }

    /// A permissive guard (huge cap, real cl100k counter) — nothing is rejected
    /// pre-flight, so it exercises the guarded `embed_and_rank` while preserving
    /// the pre-guard ranking behavior the count-mismatch / empty-batch tests
    /// assert on. `resummarize` policy = the SUMMARY-phase default.
    fn permissive_guard() -> EmbedGuard {
        EmbedGuard {
            config: GuardConfig {
                max_input_tokens: 1_000_000,
                margin: 0,
                batch: one_request_limits(),
                flow: hylla_ingest::testing::shipped_flow(),
            },
            counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
            fallback_policy: SmolStr::from("resummarize"),
            run_id: SmolStr::from("test-run"),
            resummarize_attempt: 1,
        }
    }

    fn concepts() -> Vec<PrefilterConcept<'static>> {
        vec![
            PrefilterConcept {
                id: "binary-search",
                domain: "rust-source",
                summary: "A search algorithm over sorted collections.",
            },
            PrefilterConcept {
                id: "bisection-method",
                domain: "paper-pdf",
                summary: "A root-finding method that halves the search interval.",
            },
            PrefilterConcept {
                id: "quick-sort",
                domain: "rust-source",
                summary: "A divide-and-conquer sorting algorithm.",
            },
        ]
    }

    #[test]
    fn ranks_cross_domain_pairs_by_descending_similarity() {
        let embeddings = vec![
            vec![1.0, 0.0], // binary-search (rust-source)
            vec![1.0, 0.0], // bisection-method (paper-pdf) -> identical to 0, sim 1.0
            vec![0.0, 1.0], // quick-sort (rust-source) -> orthogonal to 1, sim 0.0
        ];
        let outcome = rank_pairs(&concepts(), &embeddings, 0.0, 10).expect("matched lengths");
        assert_eq!(
            outcome.pairs,
            vec![
                RankedPair {
                    a: SmolStr::from("binary-search"),
                    b: SmolStr::from("bisection-method"),
                    score: 1.0,
                },
                RankedPair {
                    a: SmolStr::from("bisection-method"),
                    b: SmolStr::from("quick-sort"),
                    score: 0.0,
                },
            ]
        );
    }

    #[test]
    fn excludes_same_domain_pairs_even_at_perfect_similarity() {
        let embeddings = vec![vec![1.0, 0.0], vec![1.0, 0.0], vec![1.0, 0.0]];
        let outcome = rank_pairs(&concepts(), &embeddings, 0.0, 10).expect("matched lengths");
        assert!(
            !outcome
                .pairs
                .iter()
                .any(|p| (p.a == "binary-search" && p.b == "quick-sort")
                    || (p.a == "quick-sort" && p.b == "binary-search")),
            "binary-search and quick-sort share a domain and must never pair"
        );
    }

    #[test]
    fn filters_below_embed_threshold() {
        let embeddings = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0], // orthogonal to 0 -> similarity 0.0, cross-domain
            vec![1.0, 0.0],
        ];
        let outcome = rank_pairs(&concepts(), &embeddings, 0.5, 10).expect("matched lengths");
        assert!(outcome.pairs.is_empty());
        assert_eq!(outcome.considered, 0);
        assert!(!outcome.truncated);
    }

    #[test]
    fn budget_truncates_and_reports_truncation() {
        let concepts = vec![
            PrefilterConcept {
                id: "a",
                domain: "d1",
                summary: "s",
            },
            PrefilterConcept {
                id: "b",
                domain: "d1",
                summary: "s",
            },
            PrefilterConcept {
                id: "c",
                domain: "d2",
                summary: "s",
            },
            PrefilterConcept {
                id: "d",
                domain: "d2",
                summary: "s",
            },
        ];
        // Identical vectors -> every cross-domain pair scores 1.0: (a,c)
        // (a,d) (b,c) (b,d) = 4 candidates clearing a budget of 2.
        let embeddings = vec![
            vec![1.0, 0.0],
            vec![1.0, 0.0],
            vec![1.0, 0.0],
            vec![1.0, 0.0],
        ];
        let outcome = rank_pairs(&concepts, &embeddings, 0.0, 2).expect("matched lengths");
        assert_eq!(outcome.pairs.len(), 2);
        assert_eq!(outcome.considered, 4);
        assert!(outcome.truncated);
    }

    #[test]
    fn no_truncation_reported_when_budget_is_not_exceeded() {
        let embeddings = vec![vec![1.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]];
        let outcome = rank_pairs(&concepts(), &embeddings, -1.0, 10).expect("matched lengths");
        assert!(!outcome.truncated);
        assert_eq!(outcome.pairs.len(), outcome.considered);
    }

    #[test]
    fn ranking_is_deterministic_across_repeat_calls() {
        let embeddings = vec![vec![1.0, 0.0], vec![0.8, 0.2], vec![0.5, 0.5]];
        let a = rank_pairs(&concepts(), &embeddings, -1.0, 10).expect("matched lengths");
        let b = rank_pairs(&concepts(), &embeddings, -1.0, 10).expect("matched lengths");
        assert_eq!(a, b);
    }

    #[test]
    fn zero_vector_embedding_yields_zero_similarity_not_a_panic() {
        let embeddings = vec![vec![0.0, 0.0], vec![1.0, 0.0], vec![0.0, 1.0]];
        let outcome = rank_pairs(&concepts(), &embeddings, -1.0, 10).expect("matched lengths");
        let pair = outcome
            .pairs
            .iter()
            .find(|p| p.a == "binary-search" && p.b == "bisection-method")
            .expect("cross-domain pair present");
        assert_eq!(pair.score, 0.0);
    }

    #[test]
    fn rank_pairs_rejects_a_length_mismatch_instead_of_indexing_out_of_bounds() {
        // Regression: `rank_pairs` is public and callable directly with
        // independently-sourced embeddings (not only via `embed_and_rank`),
        // so a shorter `embeddings` slice than `concepts` must surface the
        // existing `EmbeddingCountMismatch` variant, never panic on an
        // unchecked `embeddings[i]`/`embeddings[j]` index.
        let three_concepts = concepts();
        let one_embedding = vec![vec![1.0, 0.0]];
        let err = rank_pairs(&three_concepts, &one_embedding, 0.0, 10).unwrap_err();
        assert!(matches!(
            err,
            AnalogyError::EmbeddingCountMismatch {
                expected: 3,
                actual: 1,
            }
        ));
    }

    /// A zip over a 3-wide and a 2-wide vector would score only the shared
    /// prefix — here a perfect 1.0 — so ragged widths must refuse instead.
    #[test]
    fn rank_pairs_refuses_vectors_of_different_widths() {
        let embeddings = vec![vec![1.0, 0.0, 5.0], vec![1.0, 0.0], vec![1.0, 0.0, 5.0]];
        let err = rank_pairs(&concepts(), &embeddings, -1.0, 10).unwrap_err();
        assert!(
            matches!(
                &err,
                AnalogyError::EmbeddingWidthMismatch {
                    first,
                    first_width: 3,
                    other,
                    other_width: 2,
                } if first == "binary-search" && other == "bisection-method"
            ),
            "got {err:?}"
        );
    }

    /// End to end over a real client that declares no width: the provider's
    /// ragged answer still fails the prefilter.
    #[tokio::test]
    async fn embed_and_rank_refuses_a_ragged_answer_with_no_declared_width() {
        let base_url = spawn_embeddings_fixture(
            r#"{"object":"list","data":[{"index":0,"embedding":[1.0,0.0,5.0]},{"index":1,"embedding":[1.0,0.0]}]}"#,
        );
        let embedder = timed(base_url, "any-model");
        let err = embed_and_rank(&embedder, &concepts()[..2], -1.0, 10, &permissive_guard())
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                AnalogyError::EmbeddingWidthMismatch {
                    first_width: 3,
                    other_width: 2,
                    ..
                }
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn embed_and_rank_rejects_an_empty_batch_without_calling_the_embedder() {
        // Port 0 is never a valid connect target, so if this guard did NOT
        // short-circuit before calling `embed`, the error would be a
        // `Transport` failure, not `EmptyBatch` — this test discriminates
        // "the guard ran first" from "the embedder call itself was skipped
        // by luck", without a hand-rolled behavioral fake of the LLM port.
        let embedder = timed("http://127.0.0.1:0", "any-model");
        let err = embed_and_rank(&embedder, &[], 0.0, 10, &permissive_guard())
            .await
            .unwrap_err();
        assert!(matches!(err, AnalogyError::EmptyBatch));
    }

    /// Spins up a one-shot loopback HTTP server replaying `body` verbatim,
    /// mirroring the fixture technique in `hylla_llm::openai_compat`'s own
    /// tests: it never branches on request content, so it is not a
    /// behavioral fake of an embedding provider's semantics, only a
    /// transport-level byte replay that lets `embed_and_rank` run its real
    /// HTTP + JSON-decode path against a real `Embedder` impl.
    fn spawn_embeddings_fixture(body: &'static str) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
        let addr = listener.local_addr().expect("read bound addr");
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap_or(0);
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                }
            }
            let mut discard = vec![0u8; content_length];
            let _ = reader.read_exact(&mut discard);

            let mut stream = stream;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn embed_and_rank_surfaces_a_vector_count_mismatch_loudly() {
        // Two concepts sent, only one embedding vector in the response.
        let base_url = spawn_embeddings_fixture(
            r#"{"object":"list","data":[{"index":0,"embedding":[1.0,0.0]}]}"#,
        );
        let embedder = timed(base_url, "any-model");
        let two_concepts = &concepts()[..2];
        let err = embed_and_rank(&embedder, two_concepts, 0.0, 10, &permissive_guard())
            .await
            .unwrap_err();
        // The adapter itself guards short vector batches with
        // `LlmError::EmptyResult` before this pipeline's own mismatch check
        // could ever see a length disagreement — both are "surfaced
        // loudly, never silently truncated", so either typed variant is an
        // acceptable, non-silent outcome here.
        assert!(
            matches!(err, AnalogyError::Llm(hylla_llm::LlmError::EmptyResult(_)))
                || matches!(err, AnalogyError::EmbeddingCountMismatch { .. }),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn guard_rejects_an_over_cap_concept_preflight_and_ranks_its_siblings() {
        // EM1WB acceptance (a)/(b)/(c): the over-cap concept never reaches the
        // wire (pre-flight), is REPORTED as a single fallback event with all 8
        // fields, and its two under-cap siblings STILL embed + rank. The fixture
        // returns exactly 2 vectors — one per sendable sibling — so a leaked
        // over-cap input would desync the count and fail loudly instead.
        let counter = TokenCounter::resolve(CL100K_BASE).expect("cl100k wired");
        let long = "tokenization ".repeat(10); // > cap 5 cl100k tokens
        let expected_tokens = counter.count(&long);
        assert!(expected_tokens > 5, "fixture assumes over-cap");

        let concepts = vec![
            PrefilterConcept {
                id: "keep-a",
                domain: "d1",
                summary: "a",
            },
            PrefilterConcept {
                id: "too-long",
                domain: "d2",
                summary: long.as_str(),
            },
            PrefilterConcept {
                id: "keep-b",
                domain: "d2",
                summary: "b",
            },
        ];

        let base_url = spawn_embeddings_fixture(
            r#"{"object":"list","data":[{"index":0,"embedding":[1.0,0.0]},{"index":1,"embedding":[1.0,0.0]}]}"#,
        );
        let embedder = timed(base_url, "text-embedding-3-small");
        let guard = EmbedGuard {
            config: GuardConfig {
                max_input_tokens: 5,
                margin: 0,
                batch: one_request_limits(),
                flow: hylla_ingest::testing::shipped_flow(),
            },
            counter,
            fallback_policy: SmolStr::from("resummarize"),
            run_id: SmolStr::from("run-42"),
            resummarize_attempt: 1,
        };

        let outcome = embed_and_rank(&embedder, &concepts, 0.0, 10, &guard)
            .await
            .expect("guarded embed_and_rank");

        // Siblings ranked: the only cross-domain pair among the kept concepts is
        // (keep-a d1, keep-b d2); the over-cap concept appears in NO pair.
        assert_eq!(outcome.pairs.len(), 1);
        assert_eq!(outcome.pairs[0].a, SmolStr::from("keep-a"));
        assert_eq!(outcome.pairs[0].b, SmolStr::from("keep-b"));
        assert!(
            !outcome
                .pairs
                .iter()
                .any(|p| p.a == "too-long" || p.b == "too-long"),
            "over-cap concept must never be ranked"
        );

        // Exactly one REPORTED fallback, all 8 fields, pre-flight token count.
        assert_eq!(outcome.fallback_events.len(), 1);
        let ev = &outcome.fallback_events[0];
        assert_eq!(ev.node, "too-long");
        assert_eq!(ev.field, FallbackField::Summary);
        assert_eq!(ev.model, "text-embedding-3-small");
        assert_eq!(ev.tokens, Some(expected_tokens as u64));
        assert_eq!(ev.cap, 5);
        assert_eq!(ev.policy, "resummarize");
        assert_eq!(ev.outcome, FallbackAction::Resummarize { attempt: 1 });
        assert_eq!(ev.run_id, "run-42");
    }

    #[tokio::test]
    async fn every_concept_over_cap_reports_all_fallbacks_and_ranks_nothing() {
        // Sibling-isolation edge: effective cap 0 → every concept is TooLong, so
        // ranking sees an empty batch (no pairs, considered 0) yet every over-cap
        // concept is still surfaced — a fully-capped batch is REPORTED, not a
        // silent empty result. The dead-port embedder is never called.
        let concepts = concepts();
        let embedder = timed("http://127.0.0.1:0", "dead-model");
        let guard = EmbedGuard {
            config: GuardConfig {
                max_input_tokens: 1,
                margin: 1, // effective cap 0
                batch: one_request_limits(),
                flow: hylla_ingest::testing::shipped_flow(),
            },
            counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
            fallback_policy: SmolStr::from("reject"),
            run_id: SmolStr::from("run-0"),
            resummarize_attempt: 1,
        };

        let outcome = embed_and_rank(&embedder, &concepts, -1.0, 10, &guard)
            .await
            .expect("all rejected pre-flight, embedder never called");
        assert!(outcome.pairs.is_empty());
        assert_eq!(outcome.considered, 0);
        assert!(!outcome.truncated);
        assert_eq!(outcome.fallback_events.len(), concepts.len());
        for ev in &outcome.fallback_events {
            assert_eq!(ev.cap, 0);
            assert_eq!(ev.policy, "reject");
            assert_eq!(ev.outcome, FallbackAction::Reject);
        }
    }

    #[tokio::test]
    async fn threaded_resummarize_attempt_past_the_bound_reports_terminal_reject() {
        // Finding S4 regression: BEFORE the fix `over_cap_event` hardcoded
        // attempt 1, so a `resummarize` policy could NEVER report terminal reject
        // — the §6.3.2.3 bound was unreachable. With the caller-supplied attempt
        // threaded through `EmbedGuard`, a pass that already exhausted the bound
        // (attempt = MAX + 1) resolves the SUMMARY-phase `resummarize` policy to
        // terminal `Reject`, proving the boundary is now reachable end to end.
        let concepts = concepts();
        let embedder = timed("http://127.0.0.1:0", "dead-model");
        let guard = EmbedGuard {
            config: GuardConfig {
                max_input_tokens: 1,
                margin: 1, // effective cap 0 → every concept over-cap pre-flight
                batch: one_request_limits(),
                flow: hylla_ingest::testing::shipped_flow(),
            },
            counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
            fallback_policy: SmolStr::from("resummarize"),
            run_id: SmolStr::from("run-bound"),
            resummarize_attempt: hylla_llm::MAX_RESUMMARIZE_ATTEMPTS + 1,
        };

        let outcome = embed_and_rank(&embedder, &concepts, -1.0, 10, &guard)
            .await
            .expect("all rejected pre-flight, embedder never called");
        assert_eq!(outcome.fallback_events.len(), concepts.len());
        for ev in &outcome.fallback_events {
            assert_eq!(ev.policy, "resummarize");
            assert_eq!(
                ev.outcome,
                FallbackAction::Reject,
                "attempt past the bound must resolve to terminal reject"
            );
        }
    }

    #[tokio::test]
    async fn zero_resummarize_attempt_fails_loud_not_coerced() {
        // Finding S5 at the pipeline seam: a guard carrying a 0 attempt (a
        // mis-initialized 1-based counter) surfaces the typed matrix error rather
        // than silently resolving as "try 1".
        let concepts = concepts();
        let embedder = timed("http://127.0.0.1:0", "dead-model");
        let guard = EmbedGuard {
            config: GuardConfig {
                max_input_tokens: 1,
                margin: 1,
                batch: one_request_limits(),
                flow: hylla_ingest::testing::shipped_flow(),
            },
            counter: TokenCounter::resolve(CL100K_BASE).expect("cl100k wired"),
            fallback_policy: SmolStr::from("resummarize"),
            run_id: SmolStr::from("run-zero"),
            resummarize_attempt: 0,
        };
        let err = embed_and_rank(&embedder, &concepts, -1.0, 10, &guard)
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                AnalogyError::Fallback(hylla_llm::FallbackMatrixError::AttemptBelowOne)
            ),
            "got {err:?}"
        );
    }
}
