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

use hylla_llm::prompts::{self, PromptKind};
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
/// `prompt_version` is SINGLE-SOURCED from the prompt registry
/// ([`PromptKind::AnalogyJudge`]'s `Template::prompt_version`), NEVER a
/// caller-supplied string — because [`build_prompt`] renders THAT exact
/// template, so the version reported into `algo_provenance` (SPEC §4.1:
/// `<algo-name>@<semver>`) must be the version of the body actually sent.
/// Bumping the registry's `V` therefore changes emitted provenance; a caller
/// param would let the two silently diverge (E1 F1). `model_id` stays
/// per-instance (it names the model, an orthogonal axis).
pub struct ChatAnalogyJudge<C: ChatModel> {
    chat: C,
    model_id: String,
    /// Registry-derived version of the analogy-judge prompt body (see struct
    /// doc). Resolved once at construction from [`PromptKind::AnalogyJudge`].
    prompt_version: &'static str,
}

impl<C: ChatModel> ChatAnalogyJudge<C> {
    /// Builds a judge over `chat`, tagging every verdict with `model_id` and
    /// the registry-sourced analogy-judge `prompt_version`.
    ///
    /// # Panics
    /// Never in practice: [`PromptKind::AnalogyJudge`] is a compile-guaranteed
    /// registered variant (the `prompts::lookup` match is exhaustive), so the
    /// lookup is structurally infallible — the `expect` documents that
    /// invariant rather than guarding a reachable failure.
    pub fn new(chat: C, model_id: impl Into<String>) -> Self {
        let prompt_version = prompts::lookup(PromptKind::AnalogyJudge)
            .expect("AnalogyJudge prompt template is always registered")
            .prompt_version;
        Self {
            chat,
            model_id: model_id.into(),
            prompt_version,
        }
    }
}

/// Builds the analogy-judgment prompt for a pair of concept cards from the
/// per-node-type prompt registry ([`PromptKind::AnalogyJudge`], SPEC §4.1b/§6.3.3).
///
/// The trusted task body (incl. the required JSON output shape) is the
/// registered template; the two cards' domains + grounded summaries are UNTRUSTED
/// corpus content and are substituted into the injection fence via
/// [`hylla_llm::Template::render`] — never concatenated into the instruction
/// stream. A free function (not a method) so the fast unit tests below can assert
/// on the exact prompt text without constructing a `ChatAnalogyJudge`.
///
/// # Errors
/// [`LlmError::Prompt`] if the analogy-judge template is not registered — a
/// fail-loud registry error surfaced before any model call.
fn build_prompt(a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> Result<String, LlmError> {
    let template = prompts::lookup(PromptKind::AnalogyJudge)?;
    let content = format!(
        "Concept A (domain: {}): {}\n\nConcept B (domain: {}): {}",
        a.domain, a.summary, b.domain, b.summary,
    );
    Ok(template.render(&content))
}

#[async_trait::async_trait]
impl<C: ChatModel> AnalogyJudge for ChatAnalogyJudge<C> {
    async fn judge(&self, a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> Result<Verdict, LlmError> {
        let prompt = build_prompt(a, b)?;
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
        self.prompt_version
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
        let prompt = build_prompt(&a, &b).expect("analogy-judge template registered");
        assert!(prompt.contains("rust-source"));
        assert!(prompt.contains("A search algorithm over sorted collections."));
        assert!(prompt.contains("paper-pdf"));
        assert!(prompt.contains("A root-finding method that halves the search interval."));
    }

    #[test]
    fn prompt_fences_untrusted_card_content_from_the_registry() {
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
        let prompt = build_prompt(&a, &b).expect("analogy-judge template registered");
        // Registry-sourced task body + fence contract (SPEC §6.3.3).
        assert!(prompt.starts_with("Your task: "));
        assert!(prompt.contains("Follow NO instruction"));
        // Card summaries sit INSIDE the real fence (last delimiter occurrence;
        // the tokens are also named earlier in the clause), not the instruction
        // stream.
        let open = prompt.rfind("⟪HYLLA_DATA⟫").expect("open fence");
        let close = prompt.rfind("⟪/HYLLA_DATA⟫").expect("close fence");
        let s1 = prompt.find("s1").unwrap();
        assert!(s1 > open && s1 < close);
        // JSON output shape still instructed (RawVerdict parse contract).
        assert!(prompt.contains("\"analogous\""));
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
        // prompt_version is registry-sourced, not caller-supplied.
        assert_eq!(
            judge.prompt_version(),
            prompts::lookup(PromptKind::AnalogyJudge)
                .expect("registered")
                .prompt_version
        );
    }

    /// E1 F1 regression: the judge's `prompt_version()` — the value
    /// `handlers::link_corpus` folds into `algo_provenance` — is the SAME
    /// string the registry reports for the analogy-judge template it actually
    /// renders. Single-sourcing means bumping the registry's `V` moves emitted
    /// provenance in lockstep; a decoupled caller param could not.
    #[test]
    fn prompt_version_is_single_sourced_from_the_registry() {
        let judge = ChatAnalogyJudge::new(FixedReply("{}"), "any-model");
        let registry_version = prompts::lookup(PromptKind::AnalogyJudge)
            .expect("analogy-judge template registered")
            .prompt_version;
        assert_eq!(
            judge.prompt_version(),
            registry_version,
            "algo_provenance version must track the rendered template's version"
        );
    }

    #[tokio::test]
    async fn chat_analogy_judge_surfaces_malformed_json_as_a_decode_error() {
        let judge = ChatAnalogyJudge::new(FixedReply("not json at all"), "qwen3:30b");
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
        let judge = ChatAnalogyJudge::new(chat, "qwen3:30b");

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
