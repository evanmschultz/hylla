//! Embeddings PREFILTER over concept SUMMARIES (never bare labels) — the
//! cheap first stage of the required prefilter + LLM-pairwise-verdict
//! analogy pipeline (SPEC §4.3.2: "Analogy = embeddings PREFILTER + LLM
//! pairwise VERDICT (both), not slug-match"). Ranks candidate cross-domain
//! concept pairs by cosine similarity over their summary embeddings and
//! keeps only the top `budget` pairs at or above the per-model embed
//! threshold, so the expensive LLM judge only ever sees a bounded,
//! pre-narrowed set.

use smol_str::SmolStr;

use hylla_llm::Embedder;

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
    /// Stable concept identity (`ConceptSlug::as_str()`).
    pub slug: &'a str,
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
    /// The first concept's slug.
    pub a: SmolStr,
    /// The second concept's slug.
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
                    a: SmolStr::from(concepts[i].slug),
                    b: SmolStr::from(concepts[j].slug),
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
    })
}

/// Embeds every concept's `summary` via `embedder`, then ranks cross-domain
/// pairs with [`rank_pairs`] using the caller-supplied `embed_threshold`
/// (from `hylla_config::ModelThresholds::embed`, via
/// [`crate::analogy::threshold::thresholds_for`]) and `budget`.
///
/// # Errors
/// - [`AnalogyError::EmptyBatch`] if `concepts` is empty.
/// - [`AnalogyError::Llm`] if the embedder call fails.
/// - [`AnalogyError::EmbeddingCountMismatch`] if the embedder returns a
///   different vector count than the number of summaries sent — a
///   provider bug that must surface loudly rather than be silently
///   zipped/truncated away.
pub async fn embed_and_rank(
    embedder: &dyn Embedder,
    concepts: &[PrefilterConcept<'_>],
    embed_threshold: f64,
    budget: usize,
) -> Result<PrefilterOutcome, AnalogyError> {
    if concepts.is_empty() {
        return Err(AnalogyError::EmptyBatch);
    }
    let summaries: Vec<&str> = concepts.iter().map(|c| c.summary).collect();
    let embeddings = embedder.embed(&summaries).await?;
    // The mismatch check now lives in `rank_pairs` itself (it must guard its
    // own indexing regardless of caller), so this just propagates it.
    rank_pairs(concepts, &embeddings, embed_threshold, budget)
}

/// Standard cosine similarity. Returns `0.0` for a zero-length or
/// all-zero vector rather than dividing by zero — a degenerate/empty
/// embedding is not meaningfully similar to anything, not an error state
/// this pure function should propagate.
fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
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
    use pretty_assertions::assert_eq;

    use super::*;

    fn concepts() -> Vec<PrefilterConcept<'static>> {
        vec![
            PrefilterConcept {
                slug: "binary-search",
                domain: "rust-source",
                summary: "A search algorithm over sorted collections.",
            },
            PrefilterConcept {
                slug: "bisection-method",
                domain: "paper-pdf",
                summary: "A root-finding method that halves the search interval.",
            },
            PrefilterConcept {
                slug: "quick-sort",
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
                slug: "a",
                domain: "d1",
                summary: "s",
            },
            PrefilterConcept {
                slug: "b",
                domain: "d1",
                summary: "s",
            },
            PrefilterConcept {
                slug: "c",
                domain: "d2",
                summary: "s",
            },
            PrefilterConcept {
                slug: "d",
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

    #[tokio::test]
    async fn embed_and_rank_rejects_an_empty_batch_without_calling_the_embedder() {
        // Port 0 is never a valid connect target, so if this guard did NOT
        // short-circuit before calling `embed`, the error would be a
        // `Transport` failure, not `EmptyBatch` — this test discriminates
        // "the guard ran first" from "the embedder call itself was skipped
        // by luck", without a hand-rolled behavioral fake of the LLM port.
        let embedder = hylla_llm::OpenAiCompat::new("http://127.0.0.1:0", "any-model");
        let err = embed_and_rank(&embedder, &[], 0.0, 10).await.unwrap_err();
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
        let base_url =
            spawn_embeddings_fixture(r#"{"object":"list","data":[{"embedding":[1.0,0.0]}]}"#);
        let embedder = hylla_llm::OpenAiCompat::new(base_url, "any-model");
        let two_concepts = &concepts()[..2];
        let err = embed_and_rank(&embedder, two_concepts, 0.0, 10)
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
}
