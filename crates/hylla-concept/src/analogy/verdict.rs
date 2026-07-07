//! LLM pairwise VERDICT — the second, expensive stage of the required
//! prefilter + verdict analogy pipeline (SPEC §4.3.2). [`judge_pairs`]
//! judges every pair the embeddings prefilter kept, applies the per-model
//! judge threshold, and records BOTH accepted and rejected pairs — rejected
//! pairs are kept (never discarded) because precision evaluation against
//! the analogy pipeline needs the near-miss population, not just the
//! winners.
//!
//! [`ChatAnalogyJudge`] is the one concrete [`AnalogyJudge`] this crate
//! ships: a thin prompt-and-parse wrapper over any `hylla_llm::ChatModel`
//! (e.g. `hylla_llm::OpenAiCompat`, which already implements `ChatModel`
//! against Ollama's `/v1/chat/completions`). It exists here, not in
//! `hylla-llm`, because building and parsing the analogy prompt is a
//! `hylla-concept` concern (the prompt's shape is tied to `ConceptCard`,
//! `Verdict`, and this crate's `algo_provenance`/`prompt_version` usage),
//! while `ChatModel` itself stays a generic, prompt-agnostic transport.

use serde::Deserialize;
use smol_str::SmolStr;

use hylla_llm::{AnalogyJudge, ChatModel, ConceptCard, LlmError, Verdict};

/// An accepted pairwise analogy: the judge said `analogous` AND its
/// confidence cleared the per-model judge threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedPair {
    /// The first concept's slug.
    pub a: SmolStr,
    /// The second concept's slug.
    pub b: SmolStr,
    /// The judge's verdict for this pair.
    pub verdict: Verdict,
}

/// Why a candidate pair was rejected — distinguishes "the judge said no"
/// from "the judge said yes but wasn't confident enough", since these mean
/// different things when tuning the judge threshold against precision-eval
/// data (SPEC §4.3.2 acceptance: "rejected pairs recorded for precision
/// eval").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// The judge explicitly considered the pair not analogous.
    NotAnalogous,
    /// The judge said `analogous`, but `confidence` fell below the
    /// per-model judge threshold.
    BelowThreshold,
}

/// A rejected pairwise analogy, retained (never discarded) for precision
/// evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct RejectedPair {
    /// The first concept's slug.
    pub a: SmolStr,
    /// The second concept's slug.
    pub b: SmolStr,
    /// The judge's verdict for this pair.
    pub verdict: Verdict,
    /// Why it was rejected.
    pub reason: RejectReason,
}

/// The outcome of judging a batch of prefiltered pairs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VerdictOutcome {
    /// Pairs the judge confirmed analogous, at or above the judge
    /// threshold — ready to mint as `analogous-to` edges.
    pub accepted: Vec<AcceptedPair>,
    /// Pairs the judge rejected, or accepted below threshold — recorded,
    /// never dropped, for precision evaluation.
    pub rejected: Vec<RejectedPair>,
}

/// Pure accept/reject decision for one already-issued [`Verdict`] against
/// `judge_threshold`. Split out of [`judge_pairs`] so the threshold
/// branching itself is unit-testable with zero IO and no LLM double of any
/// kind — it is plain arithmetic over already-known inputs.
fn classify(verdict: &Verdict, judge_threshold: f64) -> Option<RejectReason> {
    if verdict.analogous && f64::from(verdict.confidence) >= judge_threshold {
        None
    } else if verdict.analogous {
        Some(RejectReason::BelowThreshold)
    } else {
        Some(RejectReason::NotAnalogous)
    }
}

/// Judges every `(a, b)` pair in `pairs` with `judge`, splitting the result
/// into [`VerdictOutcome::accepted`] and [`VerdictOutcome::rejected`] via
/// [`classify`].
///
/// `judge_threshold` should come from a caller-resolved
/// `hylla_config::ModelThresholds::judge` (see
/// [`crate::analogy::threshold::thresholds_for`]) — this function takes a
/// bare `f64` rather than the config type so it stays decoupled from
/// `hylla-config`'s shape, but it never invents the number itself.
///
/// # Errors
/// Propagates the first [`LlmError`] any `judge.judge` call returns; a
/// mid-batch failure aborts the whole batch rather than returning a partial
/// result silently mixed with the failure, since a caller could not
/// otherwise tell which pairs were actually judged.
pub async fn judge_pairs(
    judge: &dyn AnalogyJudge,
    pairs: &[(ConceptCard<'_>, ConceptCard<'_>)],
    judge_threshold: f64,
) -> Result<VerdictOutcome, LlmError> {
    let mut outcome = VerdictOutcome::default();
    for (a, b) in pairs {
        let verdict = judge.judge(a, b).await?;
        let a_slug = SmolStr::from(a.slug);
        let b_slug = SmolStr::from(b.slug);
        match classify(&verdict, judge_threshold) {
            None => outcome.accepted.push(AcceptedPair {
                a: a_slug,
                b: b_slug,
                verdict,
            }),
            Some(reason) => outcome.rejected.push(RejectedPair {
                a: a_slug,
                b: b_slug,
                verdict,
                reason,
            }),
        }
    }
    Ok(outcome)
}

/// The exact JSON shape [`ChatAnalogyJudge`] asks the model to reply with.
#[derive(Debug, Deserialize)]
struct RawVerdict {
    analogous: bool,
    confidence: f32,
    rationale: String,
}

/// An [`AnalogyJudge`] built from any [`ChatModel`]: formats a fixed
/// analogy-judgment prompt for a `ConceptCard` pair, sends it through
/// `chat.generate`, and parses the reply as [`RawVerdict`] JSON.
///
/// One instance is bound to one `(model_id, prompt_version)` pair so
/// `algo_provenance` values derived from it are truthful (SPEC §4.1:
/// `algo_provenance` is `<algo-name>@<semver>`) — changing either requires
/// constructing a new judge, never mutating one in place.
pub struct ChatAnalogyJudge<C: ChatModel> {
    chat: C,
    model_id: String,
    prompt_version: String,
}

impl<C: ChatModel> ChatAnalogyJudge<C> {
    /// Builds a judge over `chat`, tagging every verdict with `model_id`
    /// and `prompt_version` for provenance.
    pub fn new(chat: C, model_id: impl Into<String>, prompt_version: impl Into<String>) -> Self {
        Self {
            chat,
            model_id: model_id.into(),
            prompt_version: prompt_version.into(),
        }
    }
}

/// Builds the analogy-judgment prompt for a pair of concept cards.
///
/// A free function (not a method) so the fast unit tests below can assert
/// on the exact prompt text without constructing a `ChatAnalogyJudge`.
fn build_prompt(a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> String {
    format!(
        "You are judging whether two concepts from different domains are analogous.\n\n\
         Concept A (domain: {}): {}\n\n\
         Concept B (domain: {}): {}\n\n\
         Respond with ONLY a JSON object of the exact shape: \
         {{\"analogous\": <bool>, \"confidence\": <number 0.0-1.0>, \"rationale\": \"<string>\"}}",
        a.domain, a.summary, b.domain, b.summary,
    )
}

#[async_trait::async_trait]
impl<C: ChatModel> AnalogyJudge for ChatAnalogyJudge<C> {
    async fn judge(&self, a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> Result<Verdict, LlmError> {
        let prompt = build_prompt(a, b);
        let raw = self.chat.generate(&prompt).await?;
        let parsed: RawVerdict = serde_json::from_str(raw.trim())
            .map_err(|e| LlmError::Decode(format!("analogy judge response: {e}")))?;
        Ok(Verdict {
            analogous: parsed.analogous,
            confidence: parsed.confidence,
            rationale: parsed.rationale,
        })
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn prompt_version(&self) -> &str {
        &self.prompt_version
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn verdict(analogous: bool, confidence: f32) -> Verdict {
        Verdict {
            analogous,
            confidence,
            rationale: "because".to_string(),
        }
    }

    #[test]
    fn analogous_above_threshold_is_accepted() {
        assert_eq!(classify(&verdict(true, 0.9), 0.8), None);
    }

    #[test]
    fn analogous_exactly_at_threshold_is_accepted() {
        assert_eq!(classify(&verdict(true, 0.8), 0.8), None);
    }

    #[test]
    fn analogous_below_threshold_is_rejected_as_below_threshold() {
        assert_eq!(
            classify(&verdict(true, 0.5), 0.8),
            Some(RejectReason::BelowThreshold)
        );
    }

    #[test]
    fn not_analogous_is_rejected_regardless_of_confidence() {
        assert_eq!(
            classify(&verdict(false, 0.99), 0.8),
            Some(RejectReason::NotAnalogous)
        );
    }

    #[test]
    fn prompt_embeds_both_domains_and_summaries_never_bare_labels() {
        let a = ConceptCard {
            slug: "binary-search",
            domain: "rust-source",
            summary: "A search algorithm over sorted collections.",
        };
        let b = ConceptCard {
            slug: "bisection-method",
            domain: "paper-pdf",
            summary: "A root-finding method that halves the search interval.",
        };
        let prompt = build_prompt(&a, &b);
        assert!(prompt.contains("rust-source"));
        assert!(prompt.contains("A search algorithm over sorted collections."));
        assert!(prompt.contains("paper-pdf"));
        assert!(prompt.contains("A root-finding method that halves the search interval."));
    }

    /// A minimal `ChatModel` that returns a fixed string, used ONLY to
    /// drive `ChatAnalogyJudge`'s prompt-building + JSON-parsing path in
    /// the fast tier — it performs no reasoning and branches on nothing, so
    /// it is a transport-level stand-in analogous to the loopback-HTTP
    /// fixture servers used elsewhere in this workspace (`openai_compat`'s
    /// own tests), not a behavioral fake of an LLM's judgment.
    struct FixedReply(&'static str);

    #[async_trait::async_trait]
    impl ChatModel for FixedReply {
        async fn generate(&self, _prompt: &str) -> Result<String, LlmError> {
            Ok(self.0.to_string())
        }
    }

    #[tokio::test]
    async fn chat_analogy_judge_parses_a_well_formed_reply() {
        let judge = ChatAnalogyJudge::new(
            FixedReply(r#"{"analogous": true, "confidence": 0.87, "rationale": "both search"}"#),
            "qwen3:30b",
            "v0.1.0",
        );
        let a = ConceptCard {
            slug: "binary-search",
            domain: "rust-source",
            summary: "A search algorithm.",
        };
        let b = ConceptCard {
            slug: "bisection-method",
            domain: "paper-pdf",
            summary: "A root-finding method.",
        };
        let verdict = judge.judge(&a, &b).await.expect("parse well-formed reply");
        assert!(verdict.analogous);
        assert_eq!(verdict.confidence, 0.87);
        assert_eq!(verdict.rationale, "both search");
        assert_eq!(AnalogyJudge::model_id(&judge), "qwen3:30b");
        assert_eq!(judge.prompt_version(), "v0.1.0");
    }

    #[tokio::test]
    async fn chat_analogy_judge_surfaces_malformed_json_as_a_decode_error() {
        let judge = ChatAnalogyJudge::new(FixedReply("not json at all"), "qwen3:30b", "v0.1.0");
        let a = ConceptCard {
            slug: "a",
            domain: "d1",
            summary: "s1",
        };
        let b = ConceptCard {
            slug: "b",
            domain: "d2",
            summary: "s2",
        };
        let err = judge.judge(&a, &b).await.unwrap_err();
        assert!(matches!(err, LlmError::Decode(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn judge_pairs_splits_accepted_and_rejected_across_a_batch() {
        // Each call returns a different canned reply in sequence via a
        // simple round-robin over `replies`; this drives `judge_pairs`'s
        // batching/branching without a fake that "decides" anything about
        // analogy — the decision is baked into fixed reply text per call.
        struct SequencedReplies {
            replies: std::sync::Mutex<std::collections::VecDeque<&'static str>>,
        }
        #[async_trait::async_trait]
        impl ChatModel for SequencedReplies {
            async fn generate(&self, _prompt: &str) -> Result<String, LlmError> {
                Ok(self
                    .replies
                    .lock()
                    .expect("lock replies")
                    .pop_front()
                    .expect("enough canned replies for the batch")
                    .to_string())
            }
        }

        let chat = SequencedReplies {
            replies: std::sync::Mutex::new(
                vec![
                    r#"{"analogous": true, "confidence": 0.95, "rationale": "clear match"}"#,
                    r#"{"analogous": false, "confidence": 0.1, "rationale": "unrelated"}"#,
                    r#"{"analogous": true, "confidence": 0.4, "rationale": "weak match"}"#,
                ]
                .into(),
            ),
        };
        let judge = ChatAnalogyJudge::new(chat, "qwen3:30b", "v0.1.0");

        let card = |slug, domain, summary| ConceptCard {
            slug,
            domain,
            summary,
        };
        let pairs = vec![
            (card("a1", "rust-source", "s"), card("a2", "paper-pdf", "s")),
            (card("b1", "rust-source", "s"), card("b2", "paper-pdf", "s")),
            (card("c1", "rust-source", "s"), card("c2", "paper-pdf", "s")),
        ];

        let outcome = judge_pairs(&judge, &pairs, 0.8).await.expect("judge batch");
        assert_eq!(outcome.accepted.len(), 1);
        assert_eq!(outcome.accepted[0].a, "a1");
        assert_eq!(outcome.rejected.len(), 2);
        assert_eq!(outcome.rejected[0].reason, RejectReason::NotAnalogous);
        assert_eq!(outcome.rejected[1].reason, RejectReason::BelowThreshold);
    }
}
