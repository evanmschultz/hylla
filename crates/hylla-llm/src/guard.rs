//! Embedding input-cap guard (Em1) — enforces the NO SILENT CAPS invariant
//! for the embeddings seam.
//!
//! Why: an over-length input must NEVER be silently truncated nor sink the whole
//! batch. [`guard_embed`] embeds every input it can and reports each over-cap
//! input as a TYPED, index-preserving [`EmbedOutcome::TooLong`] slot — siblings
//! still embed. `result[i]` always corresponds to `inputs[i]`.
//!
//! Two enforcement layers, deliberately independent:
//!   1. PRE-FLIGHT (cheap, best-effort): an INJECTED `count_tokens` estimates
//!      each input against [`GuardConfig::effective_cap`]; over-cap inputs are
//!      never sent. The counter is injected (NOT a bundled tokenizer dep) so the
//!      per-model tokenizer wires in via config (Em3) — this crate takes no
//!      tokenizer dependency and no `hylla-config` dependency. The survivors are
//!      then partitioned by [`crate::batch::plan_batches`] into sub-batches that
//!      each fit the declared aggregate budget, and the partition is REPORTED
//!      before the first request.
//!   2. PROVIDER-AUTHORITATIVE (exact): the provider is ground truth. On a
//!      length-class rejection the guard bisects the sub-batch and retries
//!      halves, isolating the offender to a singleton slot. This backstops
//!      tokenizer MISMATCH and STALE CAP without needing an accurate local
//!      count — pre-flight is the optimization, the bisect is the guarantee.
//!
//! Scope boundary: downstream fallback ACTIONS (resummarize via `ChatModel`,
//! node-split Em2, terminal reject flag / run-report event) are the CONSUMER's
//! job (hylla-enrich / Em2 / storage E4). This primitive supplies the typed
//! tokens/cap/outcome the consumer's phase matrix branches on; it does not
//! itself resummarize, split, or persist.

use std::future::Future;
use std::pin::Pin;

use crate::batch::{BatchLimits, BatchPlan, ItemCost, plan_batches};
use crate::traits::{Embedder, LlmError};

/// Per-model cap the guard enforces before embedding (thresholds are per-model,
/// never a universal constant). Constructed by the caller from
/// config (Em3); this struct carries no `hylla-config` dependency.
///
/// No `Default`: an undeclared aggregate budget must never resolve to an
/// unlimited batch, so there is no construction path that yields a
/// bound the operator did not declare.
///
/// ```compile_fail
/// let _ = hylla_llm::GuardConfig::default();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardConfig {
    /// The model's hard input-token limit.
    pub max_input_tokens: usize,
    /// Safety margin subtracted from the hard limit — absorbs counter drift so
    /// pre-flight rejects a hair early rather than round-tripping a doomed call.
    pub margin: usize,
    /// Aggregate bounds on ONE request. Sits beside the per-item cap because
    /// both are per-model thresholds the caller declares — but they answer
    /// different questions: the cap REJECTS an input, this only shapes how many
    /// requests carry the survivors.
    pub batch: BatchLimits,
}

impl GuardConfig {
    /// Effective cap = `max_input_tokens − margin`, saturating at 0. A margin
    /// ≥ the limit yields cap 0 (every input reported `TooLong` — loud, never
    /// silent); that is a config defect the Em3 layer fails loud on, not a
    /// panic here.
    #[must_use]
    pub fn effective_cap(&self) -> usize {
        self.max_input_tokens.saturating_sub(self.margin)
    }
}

/// Per-input embedding outcome — the typed, index-preserving slot that makes the
/// cap non-silent. Either a vector or an explicit over-cap report; never a
/// truncated vector and never a dropped slot.
#[derive(Debug, Clone, PartialEq)]
pub enum EmbedOutcome {
    /// The provider embedded this input.
    Embedded(Vec<f32>),
    /// This input exceeded the cap. The SLOT itself is the authoritative
    /// over-cap signal; `tokens` is only a diagnostic count:
    ///   - `Some(n)` — pre-flight rejection: `n` is the local counter estimate
    ///     that WAS the rejection basis (`n > cap`).
    ///   - `None` — provider-isolated rejection: the provider is ground truth
    ///     and no authoritative local count exists (a stale/mismatched local
    ///     counter must NOT feed a fabricated number into the fallback run-report
    ///     event; absence is reported honestly instead of a bogus estimate).
    TooLong {
        /// Local counter estimate iff pre-flight rejected; `None` when the
        /// provider isolated the offender (count not locally authoritative).
        tokens: Option<usize>,
        /// [`GuardConfig::effective_cap`] in force for this call.
        cap: usize,
    },
}

/// Embeds `inputs` under `config`, returning one [`EmbedOutcome`] per input in
/// order. Over-cap inputs (pre-flight OR provider-isolated) become `TooLong`
/// slots; every other input is embedded. Returns `Err` only for batch-fatal,
/// non-length faults (transport, non-length status, decode, count mismatch) —
/// an over-length input is a per-item outcome, not a call failure.
///
/// FAILURE-INDEPENDENT DETECTION REPORTING (findings S2/S3; no silent caps):
/// each over-cap detection is emitted as a structured `tracing::warn!` at the
/// MOMENT it is detected — pre-flight, and again per provider-isolated singleton
/// — BEFORE any later fault (a transport error on a sibling sub-batch, or a
/// downstream judge/storage failure in the caller) can discard the returned
/// slots. So an over-cap input is REPORTED at least once even when the call as a
/// whole later returns `Err` and the caller never sees the per-item `TooLong`.
/// Detection is idempotent: a retried call re-counts and RE-EMITS the same
/// detections, so the log is a superset-across-retries record, never a lost one.
///
/// Survivors are sent as PLANNED SUB-BATCHES, never one unbounded request:
/// [`GuardConfig::batch`] is the declared aggregate budget and
/// [`crate::batch::plan_batches`] partitions against it, so an aggregate
/// overflow is prevented pre-flight instead of arriving as a provider fault the
/// bisect then mis-attributes to a per-item `TooLong`. Sub-batches are issued
/// STRICTLY SERIALLY: they write into one shared slot vector, and serial issue
/// keeps provider request order identical to the reported partition order —
/// there is no fire-and-forget task and nothing to bound.
pub async fn guard_embed<F>(
    embedder: &dyn Embedder,
    inputs: &[&str],
    config: &GuardConfig,
    count_tokens: F,
) -> Result<Vec<EmbedOutcome>, LlmError>
where
    F: Fn(&str) -> usize,
{
    let mut out = vec![None; inputs.len()];
    guard_embed_into(embedder, inputs, config, count_tokens, &mut out).await?;
    Ok(out
        .into_iter()
        .map(|slot| slot.expect("every input answered"))
        .collect())
}

/// Like [`guard_embed`], but leaves completed slots with the caller even on
/// error or cancellation. The caller supplies one empty slot per input.
///
/// # Panics
/// If the slots do not match the inputs or are not empty.
///
/// # Errors
/// Returns the first batch-fatal error, as [`guard_embed`] does.
pub async fn guard_embed_into<F>(
    embedder: &dyn Embedder,
    inputs: &[&str],
    config: &GuardConfig,
    count_tokens: F,
    out: &mut [Option<EmbedOutcome>],
) -> Result<(), LlmError>
where
    F: Fn(&str) -> usize,
{
    assert_eq!(out.len(), inputs.len());
    assert!(out.iter().all(Option::is_none));
    let cap = config.effective_cap();

    // Pre-flight partition: over-cap inputs never leave the machine.
    let mut sendable: Vec<(usize, &str)> = Vec::with_capacity(inputs.len());
    let mut counts: Vec<ItemCost> = Vec::with_capacity(inputs.len());
    for (i, &text) in inputs.iter().enumerate() {
        let tokens = count_tokens(text);
        if tokens > cap {
            // REPORT at detection (S2/S3): loud, failure-independent — this fires
            // even if a later sibling sub-batch errors and the whole `Vec` is
            // dropped, or the caller fails downstream before returning the slots.
            tracing::warn!(
                index = i,
                tokens,
                cap,
                model = embedder.model_id(),
                basis = "preflight",
                "embedding input over cap: reported at detection"
            );
            // Pre-flight basis is a real local estimate → carry it.
            out[i] = Some(EmbedOutcome::TooLong {
                tokens: Some(tokens),
                cap,
            });
        } else {
            sendable.push((i, text));
            counts.push(ItemCost {
                tokens,
                bytes: text.len(),
            });
        }
    }

    let budget = config.batch.max_batch_tokens.get();
    let plan = plan_batches(&counts, config.batch);
    report_partition(embedder, &plan, &counts, config.batch);

    for range in plan {
        // Serial by construction: each sub-batch reborrows `out`, so the next
        // request cannot start until this one has recorded its slots.
        embed_bisect(embedder, sendable[range].to_vec(), cap, budget, out).await?;
    }
    Ok(())
}

/// Emits the pre-flight partition BEFORE the first sub-batch request leaves the
/// machine: a split the operator cannot see is the same NO SILENT CAPS
/// violation as a truncation the operator cannot see. Emitted AT PARTITION TIME
/// in the same failure-independent style as the over-cap warning, so a
/// batch-fatal fault on a later sub-batch cannot erase the record that the input
/// set was split at all.
///
/// A single-range plan is not a split and is not reported: a warning on every
/// unsplit call would bury the over-cap warnings this same contract exists to
/// make visible.
fn report_partition(
    embedder: &dyn Embedder,
    plan: &BatchPlan,
    counts: &[ItemCost],
    limits: BatchLimits,
) {
    if plan.len() < 2 {
        return;
    }
    let totals: Vec<usize> = plan
        .iter()
        .map(|range| counts[range.clone()].iter().map(|c| c.tokens).sum())
        .collect();
    let byte_totals: Vec<usize> = plan
        .iter()
        .map(|range| counts[range.clone()].iter().map(|c| c.bytes).sum())
        .collect();
    tracing::warn!(
        batches = plan.len(),
        budget = limits.max_batch_tokens.get(),
        byte_budget = ?limits.max_batch_bytes.map(std::num::NonZeroUsize::get),
        totals = ?totals,
        byte_totals = ?byte_totals,
        model = embedder.model_id(),
        basis = "preflight_partition",
        "embedding batch split into sub-requests: reported before the first request"
    );
}

/// Embeds `batch` (original-index-tagged) in one request; on a length-class
/// provider rejection, bisects and retries halves until the offender is a
/// singleton slot. Non-length faults propagate. Boxed future = async recursion.
///
/// A provider-isolated singleton records `TooLong { tokens: None, .. }` — the
/// provider, not the local counter, made the call, so no local estimate is
/// asserted (finding Em2-5#5: no bogus count into the run-report event).
///
/// `+ Send` on the boxed future is load-bearing: consumers await `guard_embed`
/// inside `Send` futures (the async MCP `#[tool]` path via
/// `hylla_link_corpus`), so a non-`Send` recursion future would poison the
/// whole call chain. `Embedder: Send + Sync`, so the async block is `Send`.
///
/// `budget` is the DECLARED aggregate bound, carried only so a provider
/// rejection of the request AS A WHOLE can name the declaration that was wrong.
fn embed_bisect<'a>(
    embedder: &'a dyn Embedder,
    mut batch: Vec<(usize, &'a str)>,
    cap: usize,
    budget: usize,
    out: &'a mut [Option<EmbedOutcome>],
) -> Pin<Box<dyn Future<Output = Result<(), LlmError>> + Send + 'a>> {
    Box::pin(async move {
        if batch.is_empty() {
            return Ok(());
        }
        let texts: Vec<&str> = batch.iter().map(|(_, t)| *t).collect();
        match embedder.embed(&texts).await {
            Ok(vecs) => {
                if vecs.len() != batch.len() {
                    // Count mismatch = provider bug; surface loud, never zip/truncate.
                    return Err(LlmError::EmptyResult(format!(
                        "expected {} embedding vectors, got {}",
                        batch.len(),
                        vecs.len()
                    )));
                }
                for ((orig, _), v) in batch.iter().zip(vecs) {
                    out[*orig] = Some(EmbedOutcome::Embedded(v));
                }
                Ok(())
            }
            Err(e) if classify_length_fault(&e) == Some(LengthFault::Aggregate) => {
                // Batch-fatal on purpose: the request as a whole was refused, so
                // no input here is over-cap and marking one `TooLong` would flag
                // an innocent node. The declaration is what is wrong, so name the
                // budget loudly and let the provider's own body propagate.
                tracing::error!(
                    budget,
                    items = batch.len(),
                    model = embedder.model_id(),
                    basis = "aggregate_request_cap",
                    "provider refused the whole request against its per-request token cap: declared batch budget is wrong or stale"
                );
                Err(e)
            }
            Err(e) if is_length_error(&e) => {
                if batch.len() == 1 {
                    let (orig, _text) = batch[0];
                    // REPORT at detection (S2/S3): the provider is the arbiter, so
                    // no local count — but the over-cap FACT is logged here, loud
                    // and failure-independent, regardless of any downstream fault.
                    tracing::warn!(
                        index = orig,
                        cap,
                        model = embedder.model_id(),
                        basis = "provider_isolated",
                        "embedding input over cap: reported at detection"
                    );
                    out[orig] = Some(EmbedOutcome::TooLong { tokens: None, cap });
                    return Ok(());
                }
                let mid = batch.len() / 2;
                let right = batch.split_off(mid);
                let left = batch;
                embed_bisect(embedder, left, cap, budget, out).await?;
                embed_bisect(embedder, right, cap, budget, out).await
            }
            // Non-length fault (transport, other status, decode) is batch-fatal.
            Err(e) => Err(e),
        }
    })
}

/// OpenAI-compatible error envelope (`{"error":{"code":..,"type":..,"message":..}}`),
/// parsed so classification keys off the STRUCTURED discriminant first (a typed
/// discriminant is preferred over loose string-matching) and falls back to
/// message markers wherever the typed fields decide nothing — a provider that
/// omits them, or a discriminant that is no code we know.
#[derive(serde::Deserialize)]
struct ProviderError {
    error: ProviderErrorBody,
}

/// Inner error object; every field optional — providers vary. `code` and `type`
/// are BOTH typed discriminants: OpenAI routinely sends `code: null` with the
/// discriminant in `type`, so reading only one loses the classification.
#[derive(serde::Deserialize)]
struct ProviderErrorBody {
    #[serde(default, deserialize_with = "de_discriminant")]
    code: Option<String>,
    #[serde(default, rename = "type", deserialize_with = "de_discriminant")]
    kind: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// Reads a discriminant that providers spell as either a string or a NUMBER —
/// a gateway puts its own HTTP status in `code` as the integer 400 — rendering
/// a number as its decimal text. A strict `Option<String>` rejects the WHOLE
/// envelope on such a body, taking every other typed field down with it and
/// leaving the classifier nothing but raw bytes to read.
///
/// JSON null never reaches the enum at all — the `Option<Discriminant>` read
/// here resolves it to `None` ahead of the untagged arms; where the key is
/// PRESENT this reader, not the field's own `Option<String>`, decides the shape.
/// A MISSING key never reaches it at all — `serde(default)` answers first, so
/// the absent field costs no deserializer. The third arm absorbs every
/// REMAINING non-string, non-number
/// shape — boolean, array, object — as ABSENT, so an unreadable discriminant
/// costs ONE FIELD instead of the whole envelope and its siblings, reopening the
/// loss above. Not infallible: bytes that are no value at all still error
/// through the `?`.
fn de_discriminant<'de, D>(de: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Discriminant {
        Text(String),
        Number(serde_json::Number),
        Unreadable(serde::de::IgnoredAny),
    }

    Ok(
        Option::<Discriminant>::deserialize(de)?.and_then(|d| match d {
            Discriminant::Text(s) => Some(s),
            Discriminant::Number(n) => Some(n.to_string()),
            Discriminant::Unreadable(_) => None,
        }),
    )
}

/// Which length bound a provider rejection blames. The two are NOT
/// interchangeable: a per-ITEM rejection names one offending input and is
/// recoverable by bisecting to a singleton `TooLong` slot, while an AGGREGATE
/// rejection blames the request AS A WHOLE and names no input at all. Lowering
/// an aggregate fault into a per-item slot would flag an innocent, under-cap
/// node as rejected, so the discriminant exists to keep that impossible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LengthFault {
    /// One input exceeds the model's per-input cap.
    Item,
    /// The request's summed tokens exceed the provider's per-request cap — the
    /// declared aggregate budget is wrong or stale, not any single input.
    Aggregate,
}

/// Structured `error.code` values that authoritatively mean INPUT length
/// (not output/`max_tokens`). Extend as providers are verified against real
/// captured bodies — never guess.
const LENGTH_CODES: [&str; 1] = ["context_length_exceeded"];

/// True iff the typed envelope field `field` IS a per-input length code.
/// EQUALITY, never substring, so `batch_context_length_exceeded` — a different
/// code we have never seen — cannot pass as the one we know. This is the
/// STRONGEST evidence for the silent per-item arm, not the only door to it:
/// tier 3 opens the same arm from prose or from a per-item code surviving only
/// as text, ranked below the batch-fatal arm precisely because it is weaker.
fn is_input_code(field: &str) -> bool {
    LENGTH_CODES
        .iter()
        .any(|c| field.trim().eq_ignore_ascii_case(c))
}

/// True iff lowercased `text` names `token` as a whole identifier. An adjacent
/// `[a-z0-9_]` means a DIFFERENT identifier borrowed our spelling, and reading
/// it as ours would classify an unknown code.
fn mentions_code_token(text: &str, token: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(token).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(ident)
            && !text[i + token.len()..].chars().next().is_some_and(ident)
    })
}

/// True iff `text` carries the provider's TYPED per-request code, quoted from
/// the EB-P1 capture of the real OpenRouter-relayed rejection
/// (`docs/evidence/EB_P1_CAPTURE.txt:237` at commit 54510fe6e) — never guessed. Substring, not
/// equality, because the caller feeds this the MESSAGE and the whole raw body
/// as well as the typed fields, and at those two ends the code sits INSIDE
/// longer text — escaped relayed JSON, prose around it — which equality could
/// never match. A typed field that IS the code matches either way.
///
/// Deliberately NOT a prose marker: "tokens per request" is ordinary wording a
/// per-ITEM refusal may carry, and the aggregate arm is batch-fatal, so a
/// prose match would cost a whole ingest the bisect could have salvaged.
fn marks_aggregate_request(text: &str) -> bool {
    const AGGREGATE_CODE: &str = "max_tokens_per_request";
    text.to_ascii_lowercase().contains(AGGREGATE_CODE)
}

/// True iff `text` MENTIONS an input-length refusal — prose wording, or a
/// per-input code surviving only as text, which is a report of a refusal rather
/// than the provider's own discriminant. Deliberately input-specific: bare
/// `"too long"` / `"reduce the length"` are EXCLUDED because they also match
/// output/`max_tokens` rejections (e.g. `"output too long; reduce the length of
/// max_tokens"`), which would misclassify a config fault as a per-item
/// `TooLong` and swallow the real error.
fn marks_input_length(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    const MARKERS: [&str; 4] = [
        "maximum context length",
        "maximum input length",
        "input is too large",
        "reduce the length of your input",
    ];
    MARKERS.iter().any(|m| t.contains(m)) || LENGTH_CODES.iter().any(|c| mentions_code_token(&t, c))
}

/// The upstream envelope a gateway relayed as JSON TEXT inside `message`, or
/// `None` when the message carries no envelope. The upstream's own typed
/// discriminant survives ONLY here — the gateway's outer fields describe the
/// relay, not the refusal. Scanned from the first `{` so a prepended prefix
/// (`HTTP 400: `) does not hide it, and unwrapped ONE level: a relay of a relay
/// is not a shape any captured body shows, and guessing deeper would let
/// arbitrarily nested prose outrank the fields we can actually attribute.
fn relayed_envelope(message: &str) -> Option<ProviderError> {
    let start = message.find('{')?;
    serde_json::from_str::<ProviderError>(&message[start..]).ok()
}

/// Classifies a 400/413 by which length bound it blames, or `None` when length
/// is not the cause. Matched against real OpenAI `invalid_request_error` bodies
/// (see `tests/fixtures`); the env-gated live test asserts the real provider
/// path end-to-end.
///
/// FOUR TIERS, asymmetric by consequence: `Item` silently flags one node
/// rejected, `Aggregate` fails the batch loudly, so the silent arm demands the
/// strongest evidence and every ambiguity below it falls to the loud one.
/// (1) a typed envelope field (`code`, `type`) EQUAL to a per-item length code
/// → `Item` — equality, and fields only, because a code quoted in prose or
/// buried in a longer identifier is not the provider's discriminant. The fields
/// read are the RELAYED envelope's when that envelope types anything, since the
/// gateway's own fields describe the relay rather than the refusal, and the
/// OUTER envelope's otherwise;
/// (2) the per-request code anywhere, fields or raw body, substring, so a
/// relayed upstream code no field lookup reaches still counts → `Aggregate`;
/// (3) an input-length mention anywhere — prose, or a per-item code token
/// surviving only as text → `Item`; (4) `None`. One ladder: an unparseable
/// envelope contributes no fields and is decided by the same tiers. Locked by
/// `tests::typed_code_equality_opens_item_and_ambiguity_resolves_to_aggregate`
/// `tests::relayed_envelope_decides_by_its_own_typed_fields_and_a_numeric_code_still_parses`
/// and `tests::a_lone_inner_type_decides_and_a_non_scalar_code_degrades_to_none`.
fn classify_length_fault(err: &LlmError) -> Option<LengthFault> {
    let LlmError::Status { status, body } = err else {
        return None;
    };
    if *status != 400 && *status != 413 {
        return None;
    }
    let envelope = serde_json::from_str::<ProviderError>(body).ok();
    let message = envelope.as_ref().and_then(|pe| pe.error.message.as_deref());
    let relayed = message.and_then(relayed_envelope);
    let inner: [Option<&str>; 2] = relayed.as_ref().map_or([None; 2], |pe| {
        [pe.error.code.as_deref(), pe.error.kind.as_deref()]
    });
    let outer: [Option<&str>; 2] = envelope.as_ref().map_or([None; 2], |pe| {
        [pe.error.code.as_deref(), pe.error.kind.as_deref()]
    });
    let typed = if inner.iter().any(Option::is_some) {
        inner
    } else {
        outer
    };
    if typed.into_iter().flatten().any(is_input_code) {
        return Some(LengthFault::Item);
    }
    // The raw body is CHAINED unconditionally below, and read only where the
    // typed fields and the message decide nothing, because a gateway may relay
    // the upstream JSON as escaped message text.
    let text = || {
        typed
            .into_iter()
            .flatten()
            .chain(message)
            .chain(std::iter::once(body.as_str()))
    };
    if text().any(marks_aggregate_request) {
        return Some(LengthFault::Aggregate);
    }
    text().any(marks_input_length).then_some(LengthFault::Item)
}

/// True iff `err` is a provider rejection attributable to a single over-length
/// INPUT — the only class the bisect may act on. An aggregate rejection is
/// excluded HERE, at the gate, so the recursion that ends in a `TooLong` slot
/// can never be entered by a fault that blames no particular input.
fn is_length_error(err: &LlmError) -> bool {
    classify_length_fault(err) == Some(LengthFault::Item)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use hylla_test_support::fixture_server::{
        spawn_fixture_server, spawn_repeating_fixture_server,
    };
    use tracing::field::{Field, Visit};
    use tracing::{Event, Metadata, span};

    use super::*;
    use crate::openai_compat::OpenAiCompat;

    /// Generous for a loopback fixture; a hang still ends red.
    const TEST_BOUND: std::time::Duration = std::time::Duration::from_secs(10);

    fn timed(base_url: impl Into<String>, model: &str) -> OpenAiCompat {
        OpenAiCompat::new(base_url, model, None, TEST_BOUND, TEST_BOUND)
            .expect("timed client builds")
    }

    /// Budget wide enough that every survivor rides ONE request — the shape the
    /// per-item-cap tests below were written against, kept unchanged so the
    /// aggregate budget is not silently under test where the per-item cap is.
    fn one_request_limits() -> BatchLimits {
        BatchLimits {
            max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
            max_batch_items: None,
            max_batch_bytes: None,
        }
    }

    fn limits(tokens: usize, items: Option<usize>) -> BatchLimits {
        BatchLimits {
            max_batch_tokens: NonZeroUsize::new(tokens).expect("test budget is non-zero"),
            max_batch_items: items.map(|i| NonZeroUsize::new(i).expect("test item cap non-zero")),
            max_batch_bytes: None,
        }
    }

    /// Provider double enforcing the per-request cap the way the FD-B3 refusal
    /// shows OpenAI does: `sum(utf8_bytes) / 4` against 300,000, answered with
    /// the provider's own aggregate body. Every issued request is recorded as
    /// `(items, cl100k_tokens, bytes)` so a test can read what left the machine.
    struct ByteEstimatingProvider {
        requests: Mutex<Vec<(usize, usize, usize)>>,
    }

    #[async_trait]
    impl Embedder for ByteEstimatingProvider {
        async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
            let counter = crate::TokenCounter::resolve(crate::CL100K_BASE).expect("cl100k");
            let tokens: usize = inputs.iter().map(|t| counter.count(t)).sum();
            let bytes: usize = inputs.iter().map(|t| t.len()).sum();
            self.requests
                .lock()
                .expect("requests")
                .push((inputs.len(), tokens, bytes));
            if bytes.div_ceil(4) > 300_000 {
                return Err(LlmError::Status {
                    status: 400,
                    body: format!(
                        "{{\"error\":{{\"message\":\"Requested {} tokens, max 300000 tokens per request\",\"type\":\"max_tokens_per_request\",\"param\":null,\"code\":\"max_tokens_per_request\"}}}}",
                        bytes.div_ceil(4)
                    ),
                });
            }
            Ok(inputs.iter().map(|_| vec![0.0]).collect())
        }

        fn model_id(&self) -> &str {
            "byte-estimating-double"
        }
    }

    /// English scientific prose: the shape FD-B3 SciFact fed the guard, where
    /// cl100k runs ~4.7 bytes per token and the provider's bytes/4 figure
    /// therefore exceeds the true token count.
    const PROSE: &str = "Alterations of the architecture of cerebral white matter in the developing human brain can affect cortical development and result in functional disabilities. A line scan diffusion-weighted magnetic resonance imaging sequence with diffusion tensor analysis was applied to measure the apparent diffusion coefficient.";

    fn prose_batch(n: usize) -> Vec<&'static str> {
        vec![PROSE; n]
    }

    #[tokio::test]
    async fn token_only_budget_admits_a_request_the_byte_estimating_provider_refuses() {
        // The FD-B3 failure, replayed offline: a batch within 300,000 cl100k
        // tokens is refused because the provider counts bytes/4.
        let counter = crate::TokenCounter::resolve(crate::CL100K_BASE).expect("cl100k");
        let per_item = counter.count(PROSE);
        assert!(
            PROSE.len().div_ceil(4) > per_item,
            "prose must be byte-heavy"
        );
        let n = 300_000 / per_item;
        let provider = ByteEstimatingProvider {
            requests: Mutex::new(Vec::new()),
        };
        // No item bound: at this item size 2048 items would bind first and hide
        // the token-versus-byte gap under test.
        let cfg = GuardConfig {
            max_input_tokens: 8191,
            margin: 0,
            batch: limits(300_000, None),
        };
        let err = guard_embed(&provider, &prose_batch(n), &cfg, |t| counter.count(t))
            .await
            .expect_err("token-only planning sends a request over the provider's byte estimate");
        assert_eq!(classify_length_fault(&err), Some(LengthFault::Aggregate));
    }

    #[tokio::test]
    async fn declared_byte_budget_keeps_every_request_inside_the_provider_cap() {
        let counter = crate::TokenCounter::resolve(crate::CL100K_BASE).expect("cl100k");
        let per_item = counter.count(PROSE);
        let n = 300_000 / per_item;
        let provider = ByteEstimatingProvider {
            requests: Mutex::new(Vec::new()),
        };
        let mut batch = limits(300_000, None);
        batch.max_batch_bytes = Some(NonZeroUsize::new(1_200_000).expect("non-zero"));
        let cfg = GuardConfig {
            max_input_tokens: 8191,
            margin: 0,
            batch,
        };
        let out = guard_embed(&provider, &prose_batch(n), &cfg, |t| counter.count(t))
            .await
            .expect("every planned request fits the provider's byte estimate");
        assert_eq!(out.len(), n);
        let requests = provider.requests.lock().expect("requests").clone();
        assert!(requests.len() >= 2, "byte axis must split: {requests:?}");
        for (_, tokens, bytes) in &requests {
            assert!(*bytes <= 1_200_000, "request over byte budget: {bytes}");
            assert!(*tokens <= 300_000, "request over token budget: {tokens}");
        }
        assert_eq!(requests.iter().map(|r| r.0).sum::<usize>(), n);
    }

    #[tokio::test]
    async fn byte_budget_boundary_is_inclusive_and_one_byte_over_splits() {
        // Two inputs whose bytes sum to exactly the budget ride one request; one
        // byte more splits them. Tokens are far under their own budget, so only
        // the byte axis can decide.
        let a = "a".repeat(600);
        let b = "b".repeat(400);
        let c = "c".repeat(401);
        let counter = crate::TokenCounter::resolve(crate::CL100K_BASE).expect("cl100k");
        let mut batch = limits(1_000_000, None);
        batch.max_batch_bytes = Some(NonZeroUsize::new(1000).expect("non-zero"));
        let cfg = GuardConfig {
            max_input_tokens: 8191,
            margin: 0,
            batch,
        };
        for (inputs, expected) in [
            (vec![a.as_str(), b.as_str()], vec![2usize]),
            (vec![a.as_str(), c.as_str()], vec![1, 1]),
        ] {
            let provider = ByteEstimatingProvider {
                requests: Mutex::new(Vec::new()),
            };
            guard_embed(&provider, &inputs, &cfg, |t| counter.count(t))
                .await
                .expect("small requests embed");
            let shape: Vec<usize> = provider
                .requests
                .lock()
                .expect("requests")
                .iter()
                .map(|r| r.0)
                .collect();
            assert_eq!(shape, expected);
        }
    }

    /// ONE ordered timeline shared by the tracing subscriber and the embedder
    /// double, so "reported BEFORE the first request" is an ordering assertion
    /// over real interleaved entries rather than two independent recordings.
    type Timeline = Arc<Mutex<Vec<String>>>;

    /// Flattens an event's fields into `name=value` text; the guard's contract is
    /// the STRUCTURED fields, so the recorder keeps them rather than the
    /// formatted message alone.
    #[derive(Default)]
    struct FieldText(String);

    impl Visit for FieldText {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.push_str(&format!("{}={:?} ", field.name(), value));
        }
    }

    struct Recorder {
        timeline: Timeline,
    }

    impl tracing::Subscriber for Recorder {
        fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}
        fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}
        fn event(&self, event: &Event<'_>) {
            let mut fields = FieldText::default();
            event.record(&mut fields);
            // Level is part of the contract, not decoration: a detection
            // downgraded below WARN is invisible at operator log settings, which
            // is the same silence the NO SILENT CAPS invariant forbids.
            self.timeline.lock().expect("timeline").push(format!(
                "event level={} {}",
                event.metadata().level(),
                fields.0.trim_end()
            ));
        }
        fn enter(&self, _span: &span::Id) {}
        fn exit(&self, _span: &span::Id) {}
    }

    /// Records every request the guard actually issues, in order, and can fail a
    /// chosen one so a batch-fatal fault on a LATER sub-batch is observable.
    struct RecordingEmbedder {
        timeline: Timeline,
        calls: AtomicUsize,
        fail_on: Option<usize>,
        length_offender: Option<&'static str>,
        fatal_text: Option<&'static str>,
    }

    impl RecordingEmbedder {
        fn new(timeline: Timeline, fail_on: Option<usize>) -> Self {
            Self {
                timeline,
                calls: AtomicUsize::new(0),
                fail_on,
                length_offender: None,
                fatal_text: None,
            }
        }

        /// Faults keyed by CONTENT, not call ordinal: the bisect re-issues the
        /// same text under a halved batch, so only a content key rejects that
        /// text on every re-issue and drives the recursion to its singleton arm.
        fn rejecting(mut self, length_offender: &'static str, fatal_text: &'static str) -> Self {
            self.length_offender = Some(length_offender);
            self.fatal_text = Some(fatal_text);
            self
        }
    }

    #[async_trait]
    impl Embedder for RecordingEmbedder {
        async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            self.timeline
                .lock()
                .expect("timeline")
                .push(format!("request[{n}] {inputs:?}"));
            if self.fail_on == Some(n) {
                return Err(LlmError::Transport("sub-batch transport fault".into()));
            }
            if self.length_offender.is_some_and(|t| inputs.contains(&t)) {
                // Real captured OpenAI 400 body, so classification runs through
                // the production `is_length_error` rather than a hand-shaped one.
                return Err(LlmError::Status {
                    status: 400,
                    body: include_str!("../tests/fixtures/openai_input_too_long_400.json")
                        .to_string(),
                });
            }
            if self.fatal_text.is_some_and(|t| inputs.contains(&t)) {
                return Err(LlmError::Transport(
                    "later sub-batch transport fault".into(),
                ));
            }
            // Vector value = input length, so a reordered or dropped slot is
            // detectable from the returned outcomes alone.
            Ok(inputs
                .iter()
                .map(|t| vec![t.chars().count() as f32])
                .collect())
        }

        fn model_id(&self) -> &str {
            "recording-double"
        }
    }

    #[tokio::test]
    async fn bisect_isolates_every_offender_deterministically_without_api_key() {
        // Em1w acceptance (stale-cap / aggregate-limit / tokenizer-mismatch,
        // provider-authoritative leg) as an ALWAYS-ON test — no OPENAI_API_KEY,
        // so it never SKIPs and never false-PASSes the way the live test's
        // early-return does. The provider replays a REAL captured 400
        // context-length body to every sub-batch, so `embed_bisect` must recurse
        // batch → halves → singletons and isolate each input to its own slot.
        //
        // The pre-flight counter deliberately UNDER-counts (`|_| 0`, i.e. a
        // stale/mismatched local tokenizer that wrongly says "fits"): every input
        // is sendable, yet the provider backstops via the bisect — proving the
        // guarantee layer does not depend on an accurate local count.
        let body = include_bytes!("../tests/fixtures/openai_input_too_long_400.json").to_vec();
        let base_url = spawn_repeating_fixture_server(400, body);
        let adapter = timed(base_url, "text-embedding-3-small");
        // Cap huge + counter 0 → nothing rejected pre-flight; the provider is the
        // sole arbiter and rejects the whole batch on length.
        let cfg = GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
            batch: one_request_limits(),
        };
        let inputs = ["alpha", "beta", "gamma"];
        let out = guard_embed(&adapter, &inputs, &cfg, |_| 0)
            .await
            .expect("length rejections are per-item outcomes, never a call failure");

        // Index-preserving: one slot per input, every one provider-isolated with
        // NO fabricated local count (finding Em2-5#5), the effective cap echoed.
        assert_eq!(out.len(), 3);
        for slot in &out {
            assert_eq!(
                *slot,
                EmbedOutcome::TooLong {
                    tokens: None,
                    cap: 1_000_000
                },
            );
        }
    }

    #[test]
    fn effective_cap_saturates_at_zero_when_margin_exceeds_limit() {
        assert_eq!(
            GuardConfig {
                max_input_tokens: 100,
                margin: 10,
                batch: one_request_limits()
            }
            .effective_cap(),
            90
        );
        assert_eq!(
            GuardConfig {
                max_input_tokens: 8,
                margin: 20,
                batch: one_request_limits()
            }
            .effective_cap(),
            0
        );
    }

    #[test]
    fn is_length_error_matches_real_openai_length_body_only() {
        let body = include_str!("../tests/fixtures/openai_input_too_long_400.json")
            .as_bytes()
            .to_vec();
        let length_err = LlmError::Status {
            status: 400,
            body: String::from_utf8(body).unwrap(),
        };
        assert!(
            is_length_error(&length_err),
            "real length body must classify"
        );

        // A 400 that is NOT a length problem must not misclassify.
        let other_400 = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"invalid model","type":"invalid_request_error"}}"#
                .to_string(),
        };
        assert!(!is_length_error(&other_400));

        // Regression (finding Em2-5#2): an OUTPUT/max_tokens 400 whose message
        // contains bare "too long" / "reduce the length" must NOT be
        // misclassified as an input-length error (which would swallow the real
        // config fault by isolating a spurious `TooLong` slot).
        let output_400 = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"output too long; reduce the length of max_tokens","type":"invalid_request_error"}}"#
                .to_string(),
        };
        assert!(
            !is_length_error(&output_400),
            "output/max_tokens 400 must not classify as input-length"
        );
        // `is_length_error` is Item-only, so it cannot see an output rejection
        // lowered into the batch-fatal Aggregate arm — assert the full
        // classification, not just the per-item half of it.
        assert_eq!(
            classify_length_fault(&output_400),
            None,
            "output/max_tokens 400 is no length fault at all"
        );

        // A structured length CODE classifies even if the message is terse.
        let coded = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"too many tokens","code":"context_length_exceeded"}}"#
                .to_string(),
        };
        assert!(
            is_length_error(&coded),
            "structured length code must classify"
        );

        // A 500 is never a length classification.
        let five_hundred = LlmError::Status {
            status: 500,
            body: "maximum context length".to_string(),
        };
        assert!(!is_length_error(&five_hundred));

        // Transport faults are never length.
        assert!(!is_length_error(&LlmError::Transport("refused".into())));
    }

    /// Verbatim provider 400 body from `docs/evidence/EB_P1_CAPTURE.txt:237`
    /// (commit 54510fe6e) —
    /// the aggregate per-request refusal, relayed by OpenRouter with the
    /// upstream JSON nested as a string and an INTEGER outer `code`.
    const EB_P1_AGGREGATE_400_BODY: &str = r#"{"error":{"message":"HTTP 400: {\n    \"error\": {\n        \"message\": \"Requested 8359489 tokens, max 300000 tokens per request\",\n        \"type\": \"max_tokens_per_request\",\n        \"param\": null,\n        \"code\": \"max_tokens_per_request\"\n    }\n}\n","code":400}}"#;

    #[test]
    fn captured_aggregate_400_classifies_aggregate_while_per_item_body_stays_item() {
        let aggregate = LlmError::Status {
            status: 400,
            body: EB_P1_AGGREGATE_400_BODY.to_string(),
        };
        assert_eq!(
            classify_length_fault(&aggregate),
            Some(LengthFault::Aggregate),
            "captured per-request refusal must classify as an aggregate fault"
        );
        assert!(
            !is_length_error(&aggregate),
            "an aggregate fault must never open the per-item bisect"
        );

        // Control: a genuine per-item over-length body still classifies Item, so
        // the aggregate arm did not simply swallow every length rejection.
        let per_item = LlmError::Status {
            status: 400,
            body: include_str!("../tests/fixtures/openai_input_too_long_400.json").to_string(),
        };
        assert_eq!(
            classify_length_fault(&per_item),
            Some(LengthFault::Item),
            "real per-input over-length body must still classify as per-item"
        );
        assert!(is_length_error(&per_item));
    }

    /// The aggregate arm is the batch-fatal one, so anything that reaches it
    /// costs the WHOLE request. Only the provider's typed per-request code may
    /// open it: the phrase "tokens per request" is ordinary provider prose that
    /// a per-item refusal can carry verbatim, and lowering such a body to
    /// Aggregate would abort an ingest the bisect could have salvaged.
    #[test]
    fn per_request_prose_without_the_typed_code_never_classifies_aggregate() {
        let prose_only = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"maximum request size is 300000 tokens per request","type":"invalid_request_error"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&prose_only),
            None,
            "per-request prose with no typed code must not classify"
        );

        // Same prose with no envelope at all, so only the last-resort raw scan
        // can see it — the arm where a loose prose marker would do its damage.
        // NOT the arm the captured body lands in: that one stops on a typed
        // field, below.
        let raw_prose = LlmError::Status {
            status: 400,
            body: "maximum request size is 300000 tokens per request".to_string(),
        };
        assert_eq!(
            classify_length_fault(&raw_prose),
            None,
            "unenveloped per-request prose with no typed code must not classify"
        );

        let prose_with_item_code = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"maximum context length is 8192 tokens per request","code":"context_length_exceeded"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&prose_with_item_code),
            Some(LengthFault::Item),
            "the typed per-item code outranks per-request prose"
        );
        assert!(is_length_error(&prose_with_item_code));

        // The captured body still reaches Aggregate through a TYPED field, not
        // this raw scan: its numeric outer `code` parses, the relayed inner
        // envelope types the per-request code, and typed fields are read first.
        let captured = LlmError::Status {
            status: 400,
            body: EB_P1_AGGREGATE_400_BODY.to_string(),
        };
        assert_eq!(
            classify_length_fault(&captured),
            Some(LengthFault::Aggregate),
            "the captured per-request refusal must still classify as aggregate"
        );
    }

    /// The captured relay body reaches Aggregate through the RELAYED envelope's
    /// typed per-request code, never through the outer `code`'s shape — numeric
    /// or string, the outer envelope parses either way. Where the discriminant
    /// SITS is an accident of one gateway version, so the typed code must still
    /// decide when it moves: a string outer code, or the discriminant in `type`
    /// with `code` null, which is OpenAI's own shape.
    #[test]
    fn typed_per_request_code_reaches_aggregate_in_every_envelope_shape() {
        // (a) The captured relay body, byte-identical except the outer `code` is
        // a STRING naming something else: its shape AND its value both move, the
        // verdict does not — it stays with the relayed typed code.
        let string_outer_code = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\n    \"error\": {\n        \"message\": \"Requested 8359489 tokens, max 300000 tokens per request\",\n        \"type\": \"max_tokens_per_request\",\n        \"param\": null,\n        \"code\": \"max_tokens_per_request\"\n    }\n}\n","code":"upstream_error"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&string_outer_code),
            Some(LengthFault::Aggregate),
            "a parsed envelope nesting the typed code must still classify aggregate"
        );

        // (b) OpenAI-canonical: discriminant in `type`, `code` null.
        let type_only = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"Requested 8359489 tokens, max 300000 tokens per request","type":"max_tokens_per_request","code":null}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&type_only),
            Some(LengthFault::Aggregate),
            "the typed discriminant may live in `type` with a null `code`"
        );

        // A per-item message marker beside the aggregate discriminant: the
        // aggregate tier sits ABOVE the prose tier, so the marker must not move
        // the verdict. These bytes cannot separate a typed read from a raw scan
        // — the raw body carries the aggregate code either way. The body that
        // CAN is arm (4) of
        // `relayed_envelope_decides_by_its_own_typed_fields_and_a_numeric_code_still_parses`,
        // where `Item` is unreachable without a field lookup.
        let type_outranks_message_marker = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"This model's maximum context length is 8192 tokens","type":"max_tokens_per_request","code":null}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&type_outranks_message_marker),
            Some(LengthFault::Aggregate),
            "the typed discriminant decides before any message marker"
        );

        // (c) Control: the per-item typed code is untouched by either change.
        let per_item_code = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"too many tokens","code":"context_length_exceeded"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&per_item_code),
            Some(LengthFault::Item),
            "the per-item typed code must still classify as per-item"
        );

        // (d) Control: falling through the message arm must not invent a fault
        // for a body carrying no typed code at all.
        let prose_only = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"maximum request size is 300000 tokens per request","type":"invalid_request_error"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&prose_only),
            None,
            "prose alone must not classify once the message arm falls through"
        );

        // GUARD, the safe direction: a per-item typed code outranks the
        // aggregate code appearing anywhere else in the body. Lowering this to
        // Aggregate would abort a batch the bisect could salvage.
        let item_code_with_aggregate_prose = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"rejected by max_tokens_per_request accounting","code":"context_length_exceeded"}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&item_code_with_aggregate_prose),
            Some(LengthFault::Item),
            "the per-item typed code must never be lowered to the batch-fatal arm"
        );
    }

    /// Provider PROSE is the weakest evidence there is — relayed text carries
    /// the upstream wording of a DIFFERENT refusal — so a typed envelope FIELD
    /// decides where it EQUALS a known per-item code, or where it carries the
    /// per-request token; a field naming neither (`upstream_error`) decides
    /// nothing and the ladder reads on to the raw bytes, then to prose. WHICH
    /// envelope supplies those fields (see `classify_length_fault`): the
    /// relayed one when it types anything, else the outer one; arm (ii) nests a
    /// field-less envelope and is that ELSE.
    /// The per-item field outranks the aggregate one because lowering
    /// an aggregate fault into a per-item slot flags an innocent node, while
    /// every weaker ambiguity falls the other way, to the loud batch-fatal arm.
    #[test]
    fn typed_evidence_outranks_prose_in_both_arms() {
        // (i) A relay whose OUTER message carries per-item prose while nesting
        // the typed per-request code: the typed code is the real evidence.
        let prose_relaying_typed_aggregate = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\",\"type\":\"max_tokens_per_request\"}}","code":"upstream_error"}}"#
                .to_string(),
        };

        // (ii) Control: the same outer prose with no typed code anywhere.
        let prose_without_typed_code = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\"}}","code":"upstream_error"}}"#
                .to_string(),
        };

        // (iii) Control: a typed per-item code with aggregate PROSE beside it.
        let typed_item_with_aggregate_prose = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"maximum request size is 300000 tokens per request","code":"context_length_exceeded"}}"#
                .to_string(),
        };

        // (iv) Control: no envelope at all, both codes present as raw bytes —
        // the raw arm obeys the same ordering the parsed arm does.
        let raw_body_carrying_both_codes = LlmError::Status {
            status: 400,
            body: "context_length_exceeded; max_tokens_per_request".to_string(),
        };

        let observed = [
            classify_length_fault(&prose_relaying_typed_aggregate),
            classify_length_fault(&prose_without_typed_code),
            classify_length_fault(&typed_item_with_aggregate_prose),
            classify_length_fault(&raw_body_carrying_both_codes),
        ];
        assert_eq!(
            observed,
            [
                Some(LengthFault::Aggregate),
                Some(LengthFault::Item),
                Some(LengthFault::Item),
                Some(LengthFault::Aggregate),
            ],
            "one ordering for both arms: a typed field equal to the per-item code, then the per-request code anywhere, then prose"
        );
    }

    /// A per-item classification silently flags one node `TooLong`, while an
    /// aggregate one is batch-fatal and loud, so only the provider's own typed
    /// discriminant — an envelope field EQUAL to a known code — may open the
    /// silent arm, and every ambiguity below it resolves to the loud one.
    #[test]
    fn typed_code_equality_opens_item_and_ambiguity_resolves_to_aggregate() {
        // (1) The typed field is the aggregate code; the per-item code is only
        // MENTIONED in prose. A mention is not a discriminant.
        let aggregate_code_mentioning_item_code = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"Requested 8359489 tokens; this is not context_length_exceeded, reduce the number of inputs","type":"max_tokens_per_request","code":"max_tokens_per_request"}}"#
                .to_string(),
        };

        // (2) A DIFFERENT code that merely contains the known one as a
        // substring, with no length prose anywhere: unknown, so no fault.
        let superstring_code_without_prose = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"request rejected by the gateway","type":"invalid_request_error","code":"batch_context_length_exceeded"}}"#
                .to_string(),
        };

        // (3) The typed field IS the per-item code; aggregate-sounding prose
        // beside it cannot lower it into the batch-fatal arm.
        let item_code_with_aggregate_prose = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"Requested 8359489 tokens, max 300000 tokens per request","code":"context_length_exceeded"}}"#
                .to_string(),
        };

        // (4) No envelope at all: both tokens are raw bytes, neither is a typed
        // field, so the fail-loud reading wins.
        let raw_body_naming_both_codes = LlmError::Status {
            status: 400,
            body: "upstream refused: context_length_exceeded and max_tokens_per_request"
                .to_string(),
        };

        // (5) A relay whose outer prose is per-item while it nests the typed
        // aggregate code: the nested code is evidence, the outer wording is not.
        let per_item_prose_relaying_typed_aggregate = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\",\"type\":\"max_tokens_per_request\"}}","code":"upstream_error"}}"#
                .to_string(),
        };

        let observed = [
            classify_length_fault(&aggregate_code_mentioning_item_code),
            classify_length_fault(&superstring_code_without_prose),
            classify_length_fault(&item_code_with_aggregate_prose),
            classify_length_fault(&raw_body_naming_both_codes),
            classify_length_fault(&per_item_prose_relaying_typed_aggregate),
        ];
        assert_eq!(
            observed,
            [
                Some(LengthFault::Aggregate),
                None,
                Some(LengthFault::Item),
                Some(LengthFault::Aggregate),
                Some(LengthFault::Aggregate),
            ],
            "only a typed field EQUAL to a per-item code opens the silent arm"
        );
    }

    /// A gateway relays the upstream rejection as JSON TEXT inside `message` and
    /// puts its own HTTP status in `code` as a NUMBER, so on the route we ship
    /// against the upstream's typed discriminant survives only in the nested
    /// envelope and a strict string `code` rejects the whole outer body. The
    /// inner envelope's typed fields are therefore the evidence; when it types
    /// nothing the OUTER fields are read next — the numeric `code` keeps them
    /// readable — and the raw-body scan is what remains after those.
    #[test]
    fn relayed_envelope_decides_by_its_own_typed_fields_and_a_numeric_code_still_parses() {
        // (0) Precondition for every arm below: an outer envelope with a
        // numeric code and nothing nested still parses, so its remaining typed
        // fields survive to be read.
        let numeric_code_no_relay =
            r#"{"error":{"code":400,"type":"invalid_request_error","message":"bad request"}}"#;
        let parsed = serde_json::from_str::<ProviderError>(numeric_code_no_relay)
            .expect("a numeric code must not reject the whole envelope");
        assert_eq!(
            [parsed.error.code.as_deref(), parsed.error.kind.as_deref()],
            [Some("400"), Some("invalid_request_error")],
            "a numeric code reads as its decimal text and leaves the other typed fields intact"
        );

        // (0') Same precondition on the SIBLING discriminant. `code` and `type`
        // share one reader, so only a non-string `type` observes the second
        // field's attribute: a gateway that puts its status in `type` would
        // otherwise reject the whole envelope and take `code` down with it.
        let numeric_type =
            r#"{"error":{"code":"context_length_exceeded","type":400,"message":"m"}}"#;
        let parsed = serde_json::from_str::<ProviderError>(numeric_type)
            .expect("a numeric type must not reject the whole envelope");
        assert_eq!(
            [parsed.error.code.as_deref(), parsed.error.kind.as_deref()],
            [Some("context_length_exceeded"), Some("400")],
            "a numeric type reads as its decimal text and leaves the sibling code intact"
        );

        // (1) The captured relay: outer `code` is the number 400, the inner
        // typed fields carry the per-request code.
        let canonical = LlmError::Status {
            status: 400,
            body: EB_P1_AGGREGATE_400_BODY.to_string(),
        };

        // (2) In these bytes the aggregate token occurs ONLY as the inner
        // envelope's `type`/`code`, so masking it OUTSIDE the inner envelope is
        // a no-op: the raw body contains that envelope verbatim, so the
        // aggregate direction cannot separate inner-typed evidence from the raw
        // scan. Masking it INSIDE is the control that can — the verdict
        // collapses, proving those exact bytes were the whole of the evidence.
        let masked_inside = LlmError::Status {
            status: 400,
            body: EB_P1_AGGREGATE_400_BODY.replace("max_tokens_per_request", "upstream_rejected"),
        };

        // (3) A relay that DOES name the aggregate token outside the inner
        // envelope: the inner typed field agrees, so the verdict stands
        // whichever of the two the ladder read.
        let outer_mention = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: gateway saw max_tokens_per_request: {\"error\":{\"type\":\"max_tokens_per_request\",\"message\":\"Requested 8359489 tokens\"}}","code":400}}"#
                .to_string(),
        };

        // (4) THE DISCRIMINATOR: the inner typed code is per-item while the
        // outer bytes name the aggregate code. Only the inner typed field can
        // produce `Item` here — the raw-body scan reads `Aggregate`.
        let inner_per_item_under_aggregate_bytes = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: rejected under max_tokens_per_request accounting: {\"error\":{\"type\":\"context_length_exceeded\",\"code\":\"context_length_exceeded\",\"message\":\"This model's maximum context length is 8192 tokens\"}}","code":400}}"#
                .to_string(),
        };

        // (5) The typed field is the aggregate code and the per-item code is the
        // whole MESSAGE. Message equality must not open the silent arm.
        let aggregate_code_with_item_code_as_message = LlmError::Status {
            status: 400,
            body:
                r#"{"error":{"code":"max_tokens_per_request","message":"context_length_exceeded"}}"#
                    .to_string(),
        };

        let observed = [
            classify_length_fault(&canonical),
            classify_length_fault(&masked_inside),
            classify_length_fault(&outer_mention),
            classify_length_fault(&inner_per_item_under_aggregate_bytes),
            classify_length_fault(&aggregate_code_with_item_code_as_message),
        ];
        assert_eq!(
            observed,
            [
                Some(LengthFault::Aggregate),
                None,
                Some(LengthFault::Aggregate),
                Some(LengthFault::Item),
                Some(LengthFault::Aggregate),
            ],
            "the relayed envelope's own typed fields decide, and a code equal to a per-item length value only counts as a field"
        );
        assert!(is_length_error(&inner_per_item_under_aggregate_bytes));
        assert!(!is_length_error(&canonical));
    }

    /// The relayed envelope is the evidence when it types ANYTHING, not only
    /// when it types every field: upstreams routinely send `type` alone, and
    /// demanding both would hand those verdicts back to the gateway's own
    /// bytes, which describe the relay rather than the refusal. Separately, a
    /// `code` spelled as a non-scalar must cost only that field — rejecting the
    /// whole envelope on it destroys the sibling discriminant and is the exact
    /// loss the discriminant reader exists to prevent.
    #[test]
    fn a_lone_inner_type_decides_and_a_non_scalar_code_degrades_to_none() {
        // The inner envelope carries ONLY `type`, per-item, while the outer
        // bytes name the aggregate code: reading the inner fields as evidence
        // only when ALL of them are typed would answer Aggregate here.
        let lone_inner_type_under_aggregate_bytes = LlmError::Status {
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: rejected under max_tokens_per_request accounting: {\"error\":{\"type\":\"context_length_exceeded\",\"message\":\"This model's maximum context length is 8192 tokens\"}}","code":400}}"#
                .to_string(),
        };
        assert_eq!(
            classify_length_fault(&lone_inner_type_under_aggregate_bytes),
            Some(LengthFault::Item),
            "one typed inner field is enough to make the relayed envelope the evidence"
        );

        // A null, boolean, array or object `code` is no discriminant we can
        // read, so it degrades to absent while the sibling `type` still
        // classifies. Null takes a different route than the rest — the
        // `Option` read, not the ignoring arm — so it is enumerated here and
        // not left to the fixtures, whose raw bytes classify either way.
        for body in [
            r#"{"error":{"code":null,"type":"context_length_exceeded","message":"m"}}"#,
            r#"{"error":{"code":true,"type":"context_length_exceeded","message":"m"}}"#,
            r#"{"error":{"code":[],"type":"context_length_exceeded","message":"m"}}"#,
            r#"{"error":{"code":{},"type":"context_length_exceeded","message":"m"}}"#,
        ] {
            let parsed = serde_json::from_str::<ProviderError>(body)
                .expect("a non-scalar code must not reject the whole envelope");
            assert_eq!(
                [parsed.error.code.as_deref(), parsed.error.kind.as_deref()],
                [None, Some("context_length_exceeded")],
                "an unreadable code reads as absent and the other typed fields survive"
            );
        }
    }

    #[tokio::test]
    async fn captured_aggregate_400_is_batch_fatal_and_marks_no_input_too_long() {
        let base_url =
            spawn_repeating_fixture_server(400, EB_P1_AGGREGATE_400_BODY.as_bytes().to_vec());
        let adapter = timed(base_url, "text-embedding-3-small");
        let cfg = GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
            batch: one_request_limits(),
        };
        let inputs = ["alpha", "beta", "gamma"];
        let err = guard_embed(&adapter, &inputs, &cfg, |_| 0)
            .await
            .expect_err("an aggregate refusal is batch-fatal, never a per-item outcome");
        match err {
            LlmError::Status { status, body } => {
                assert_eq!(status, 400);
                assert!(
                    body.contains("max 300000 tokens per request"),
                    "the provider's own body must propagate verbatim, got {body}"
                );
            }
            other => panic!("expected the provider status to propagate, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn preflight_rejects_over_cap_and_preserves_index_of_siblings() {
        // Fixture returns exactly 2 vectors; craft 3 inputs where input[1] is
        // over-cap so exactly 2 (indices 0,2) are sent → count matches fixture.
        let fixture = include_str!("../tests/fixtures/embeddings_response.json");
        let base_url = spawn_fixture_server(200, fixture.as_bytes().to_vec());
        let adapter = timed(base_url, "qwen3-embedding:8b");
        let cfg = GuardConfig {
            max_input_tokens: 10,
            margin: 0,
            batch: one_request_limits(),
        };
        // Counter: char count. input[1] (len 40) > cap 10 → TooLong pre-flight.
        let long = "x".repeat(40);
        let refs: Vec<&str> = vec!["short", long.as_str(), "tiny"];

        let out = guard_embed(&adapter, &refs, &cfg, |s| s.chars().count())
            .await
            .expect("guard_embed");

        assert_eq!(out.len(), 3);
        assert!(matches!(out[0], EmbedOutcome::Embedded(_)));
        assert_eq!(
            out[1],
            EmbedOutcome::TooLong {
                tokens: Some(40),
                cap: 10
            }
        );
        assert!(matches!(out[2], EmbedOutcome::Embedded(_)));
    }

    #[tokio::test]
    async fn all_over_cap_reports_every_slot_without_touching_provider() {
        // effective_cap 0 → every input TooLong; sendable is empty so the
        // adapter (pointed at a dead port) is never called. Proves no silent
        // pass-through and no spurious network round-trip.
        let adapter = timed("http://127.0.0.1:0", "qwen3-embedding:8b");
        let cfg = GuardConfig {
            max_input_tokens: 5,
            margin: 5,
            batch: one_request_limits(),
        };
        let refs = ["a", "bb", "ccc"];
        let out = guard_embed(&adapter, &refs, &cfg, |s| s.chars().count())
            .await
            .expect("no call, all rejected");
        assert_eq!(
            out,
            vec![
                EmbedOutcome::TooLong {
                    tokens: Some(1),
                    cap: 0
                },
                EmbedOutcome::TooLong {
                    tokens: Some(2),
                    cap: 0
                },
                EmbedOutcome::TooLong {
                    tokens: Some(3),
                    cap: 0
                },
            ]
        );
    }

    #[tokio::test]
    async fn real_cl100k_counter_drives_preflight_rejection() {
        // Em1w acceptance (tokenizer-mismatch class, pre-flight leg): the guard
        // is wired to the REAL cl100k counter (not the char-count stand-in the
        // other tests use). An input whose REAL token count exceeds the cap is
        // rejected pre-flight with that exact token count carried into the slot,
        // while a short sibling embeds — proving `TokenCounter` is the authority
        // for the local estimate, and the count is BPE tokens, not chars.
        let counter =
            crate::token_counter::TokenCounter::resolve(crate::token_counter::CL100K_BASE)
                .expect("cl100k wired");
        // One vector returned → exactly one input must be sendable (the short one).
        let base_url = spawn_fixture_server(
            200,
            br#"{"object":"list","data":[{"embedding":[1.0,0.0]}]}"#.to_vec(),
        );
        let adapter = timed(base_url, "text-embedding-3-small");
        let long = "tokenization ".repeat(20); // many BPE tokens, > cap 5
        let refs: Vec<&str> = vec!["hi", long.as_str()];
        let cfg = GuardConfig {
            max_input_tokens: 5,
            margin: 0,
            batch: one_request_limits(),
        };
        let expected_tokens = counter.count(long.as_str());
        assert!(
            expected_tokens > 5,
            "fixture assumes long input exceeds cap"
        );

        let out = guard_embed(&adapter, &refs, &cfg, |s| counter.count(s))
            .await
            .expect("guard_embed");

        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], EmbedOutcome::Embedded(_)));
        assert_eq!(
            out[1],
            EmbedOutcome::TooLong {
                tokens: Some(expected_tokens),
                cap: 5,
            }
        );
    }

    #[tokio::test]
    async fn empty_inputs_yield_empty_outcomes() {
        let adapter = timed("http://127.0.0.1:0", "m");
        let cfg = GuardConfig {
            max_input_tokens: 100,
            margin: 0,
            batch: one_request_limits(),
        };
        let out = guard_embed(&adapter, &[], &cfg, |s| s.len())
            .await
            .expect("empty");
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn non_length_status_error_propagates_as_err() {
        // A 500 (non-length) must fail the call, not become a TooLong slot.
        let base_url = spawn_fixture_server(500, b"internal error".to_vec());
        let adapter = timed(base_url, "m");
        let cfg = GuardConfig {
            max_input_tokens: 100,
            margin: 0,
            batch: one_request_limits(),
        };
        let err = guard_embed(&adapter, &["ok"], &cfg, |s| s.len())
            .await
            .expect_err("500 must propagate");
        assert!(matches!(err, LlmError::Status { status: 500, .. }));
    }

    /// Env-gated live bisect against the REAL OpenAI embeddings API (OUR
    /// embeddings tests hit the OpenAI API, NEVER Ollama). Bearer auth is wired
    /// ([`OpenAiCompat::new`]'s `api_key`), so this exercises the authed hosted
    /// path end-to-end: a genuinely over-length input isolated to a
    /// provider-decided `TooLong { tokens: None, .. }` slot while short siblings
    /// embed. `HYLLA_EMBED_GUARD_LIVE_URL`/`_MODEL` override the endpoint/model
    /// for a compatible authed gateway; defaults = OpenAI.
    ///
    /// GATE: SKIP-loud when `OPENAI_API_KEY` is unset **OR** the
    /// DECLARED endpoint is unreachable (`Transport`/`Timeout`); FAIL on any
    /// other error and on a semantic violation of the three outcomes. WHY:
    /// presence of a credential is NOT evidence of reachability, and
    /// reachability of one provider says nothing about the declared one — a key
    /// without OpenAI-direct egress previously turned a HEALTHY tree red, which
    /// teaches the process to discount red gates and disarms every true red.
    /// Transport-vs-semantic is a TYPED distinction ([`LlmError`]), never a
    /// string match; variants are enumerated with NO catch-all so
    /// an auth reject / 4xx-5xx / malformed body stays a REAL failure.
    #[tokio::test]
    async fn live_bisect_isolates_over_length_offender() {
        let Ok(api_key) = std::env::var("OPENAI_API_KEY") else {
            eprintln!(
                "SKIP live_bisect_isolates_over_length_offender: set OPENAI_API_KEY for the declared embedding route"
            );
            return;
        };
        let url = std::env::var("HYLLA_EMBED_GUARD_LIVE_URL")
            .unwrap_or_else(|_| "https://api.openai.com/v1".to_string());
        let model = std::env::var("HYLLA_EMBED_GUARD_MODEL")
            .unwrap_or_else(|_| "text-embedding-3-small".to_string());
        let endpoint = url.clone();
        // A hosted round trip over a deliberately huge input: the bound only has
        // to end a hang, never race a healthy provider.
        let live_bound = std::time::Duration::from_secs(120);
        let adapter = OpenAiCompat::new(url, model, Some(api_key), live_bound, live_bound)
            .expect("timed client builds");
        // effective_cap is 0 here (margin 1 of limit 1), which under a real
        // counter rejects every non-empty input in pre-flight; the counter below
        // is what leaves the provider the sole arbiter of the long input.
        let cfg = GuardConfig {
            max_input_tokens: 1,
            margin: 1,
            batch: one_request_limits(),
        };
        let long = "word ".repeat(200_000);
        let inputs = ["hello", long.as_str(), "world"];
        // Pre-flight would reject all at cap 0; use a counter that returns 0 so
        // everything is "sendable" and the provider is the sole arbiter.
        let out = match guard_embed(&adapter, &inputs, &cfg, |_| 0).await {
            Ok(out) => out,
            // DECLARED endpoint unreachable ⇒ no evidence either way, SKIP-loud.
            // A key is not egress; a red here would be a lie.
            Err(e @ (LlmError::Transport(_) | LlmError::Timeout { .. })) => {
                eprintln!(
                    "SKIP live_bisect_isolates_over_length_offender: declared endpoint {endpoint} unreachable ({e}); set HYLLA_EMBED_GUARD_LIVE_URL to a reachable authed gateway (the declared OpenRouter route)"
                );
                return;
            }
            // Enumerated, NO `_` arm: auth reject / 4xx-5xx / malformed body /
            // registry misconfig are REAL failures, and a future variant must
            // break the build rather than be silently skipped into a false green.
            Err(
                e @ (LlmError::Status { .. }
                | LlmError::Decode(_)
                | LlmError::EmptyResult(_)
                | LlmError::WidthMismatch { .. }
                | LlmError::Prompt(_)
                | LlmError::UnknownTokenizer { .. }
                | LlmError::UnparseableResponseFormat { .. }
                | LlmError::NonObjectResponseFormat { .. }
                | LlmError::UnparseableRequestExtra { .. }
                | LlmError::NonObjectRequestExtra { .. }
                | LlmError::RequestExtraCollision { .. }
                | LlmError::RequestExtraHoldsApiKey
                | LlmError::ApiKeyUnavailable { .. }
                | LlmError::Recorder { .. }
                | LlmError::EmbeddingAdmission(_)
                | LlmError::EmbeddingObserver { .. }
                | LlmError::NoContent { .. }
                | LlmError::InvalidConversation { .. }
                | LlmError::DuplicateToolCallId { .. }
                | LlmError::DuplicateToolResult { .. }
                | LlmError::UnknownToolCall { .. }
                | LlmError::InvalidToolArguments { .. }),
            ) => panic!("live embed against {endpoint} failed with a NON-transport error: {e}"),
        };
        assert_eq!(out.len(), 3);
        assert!(matches!(out[0], EmbedOutcome::Embedded(_)));
        // Provider-isolated → no authoritative local count (finding Em2-5#5).
        assert!(matches!(out[1], EmbedOutcome::TooLong { tokens: None, .. }));
        assert!(matches!(out[2], EmbedOutcome::Embedded(_)));
    }

    #[tokio::test]
    async fn over_budget_input_set_becomes_several_in_budget_requests_reported_first() {
        // The aggregate budget is enforced PRE-FLIGHT, so an input set
        // over it must leave as several in-budget requests — not one unbounded
        // request the provider rejects — and the split must be reported before
        // the first of them leaves the machine.
        let timeline: Timeline = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Recorder {
            timeline: Arc::clone(&timeline),
        });
        let embedder = RecordingEmbedder::new(Arc::clone(&timeline), None);
        let cfg = GuardConfig {
            // Per-item cap far above every input: the AGGREGATE budget is the
            // only thing that can split this set.
            max_input_tokens: 1_000,
            margin: 0,
            batch: limits(6, None),
        };
        let inputs = ["aaa", "bbb", "cc", "d"];

        let out = guard_embed(&embedder, &inputs, &cfg, |s| s.chars().count())
            .await
            .expect("no over-cap item and no fault");

        let entries = timeline.lock().expect("timeline").clone();
        assert!(
            entries[0].starts_with("event ")
                && entries[0].contains("batches=2")
                && entries[0].contains("totals=[6, 3]")
                && entries[0].contains("preflight_partition"),
            "partition must be reported BEFORE the first request: {entries:?}"
        );
        assert_eq!(
            entries[1..],
            [
                r#"request[0] ["aaa", "bbb"]"#.to_string(),
                r#"request[1] ["cc", "d"]"#.to_string(),
            ],
            "expected two in-budget requests in input order: {entries:?}"
        );

        // Index-preserving: one outcome per input, in the original order, with
        // the double's length-valued vector proving no slot was swapped.
        assert_eq!(
            out,
            vec![
                EmbedOutcome::Embedded(vec![3.0]),
                EmbedOutcome::Embedded(vec![3.0]),
                EmbedOutcome::Embedded(vec![2.0]),
                EmbedOutcome::Embedded(vec![1.0]),
            ]
        );
    }

    #[tokio::test]
    async fn declared_item_cap_splits_independently_of_the_token_budget() {
        // The two aggregate bounds are INDEPENDENT and neither subsumes the
        // other: below the token budget the item cap is the only thing that can
        // split, and a token-only partition would emit an over-length array.
        let timeline: Timeline = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Recorder {
            timeline: Arc::clone(&timeline),
        });
        let embedder = RecordingEmbedder::new(Arc::clone(&timeline), None);
        let cfg = GuardConfig {
            max_input_tokens: 1_000,
            margin: 0,
            batch: limits(1_000, Some(2)),
        };
        let inputs = ["a", "b", "c"];

        let out = guard_embed(&embedder, &inputs, &cfg, |s| s.chars().count())
            .await
            .expect("nothing over the per-item cap");

        let entries = timeline.lock().expect("timeline").clone();
        assert!(
            entries[0].contains("batches=2") && entries[0].contains("totals=[2, 1]"),
            "item-cap split must be reported like any other: {entries:?}"
        );
        assert_eq!(
            entries[1..],
            [
                r#"request[0] ["a", "b"]"#.to_string(),
                r#"request[1] ["c"]"#.to_string(),
            ],
            "no request may exceed the declared item cap: {entries:?}"
        );
        assert_eq!(out.len(), 3);
    }

    #[tokio::test]
    async fn later_sub_batch_fault_still_errs_after_earlier_detections_are_reported() {
        // The failure-independent contract under a SPLIT: a transport fault on
        // sub-batch three must propagate as Err, yet the over-cap detection and
        // the partition report from before it must already be on the record.
        let timeline: Timeline = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Recorder {
            timeline: Arc::clone(&timeline),
        });
        let embedder = RecordingEmbedder::new(Arc::clone(&timeline), Some(2));
        let cfg = GuardConfig {
            max_input_tokens: 4,
            margin: 0,
            batch: limits(4, None),
        };
        let inputs = ["xxxxxxxxxx", "aaaa", "bbbb", "cccc"];

        let err = guard_embed(&embedder, &inputs, &cfg, |s| s.chars().count())
            .await
            .expect_err("a transport fault on a sub-batch is batch-fatal");
        assert!(matches!(err, LlmError::Transport(_)));

        let entries = timeline.lock().expect("timeline").clone();
        assert!(
            entries[0].contains("index=0") && entries[0].contains(r#"basis="preflight""#),
            "over-cap detection must precede every request: {entries:?}"
        );
        assert!(
            entries[1].contains("batches=3") && entries[1].contains("totals=[4, 4, 4]"),
            "partition must precede every request: {entries:?}"
        );
        assert_eq!(
            entries[2..],
            [
                r#"request[0] ["aaaa"]"#.to_string(),
                r#"request[1] ["bbbb"]"#.to_string(),
                r#"request[2] ["cccc"]"#.to_string(),
            ],
            "the fault must land on the THIRD sub-batch: {entries:?}"
        );
    }

    #[tokio::test]
    async fn provider_isolated_detection_in_an_earlier_sub_batch_survives_a_later_fault() {
        // The failure-independent contract for the one detection raised INSIDE a
        // sub-batch: the bisect's singleton arm. Pre-flight sees nothing over the
        // per-item cap, so the provider is the sole arbiter; the offender is
        // isolated in sub-batch one and a LATER sub-batch then fails fatally.
        // Emitting that warn at the moment of detection is what keeps it on the
        // record after the dropped slot vector takes the outcome with it.
        let timeline: Timeline = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Recorder {
            timeline: Arc::clone(&timeline),
        });
        let embedder =
            RecordingEmbedder::new(Arc::clone(&timeline), None).rejecting("bbbb", "zzzz");
        let cfg = GuardConfig {
            max_input_tokens: 1_000,
            margin: 0,
            batch: limits(8, None),
        };
        let inputs = ["aaaa", "bbbb", "zzzz"];

        let err = guard_embed(&embedder, &inputs, &cfg, |s| s.chars().count())
            .await
            .expect_err("a later sub-batch's transport fault is batch-fatal");
        assert!(matches!(err, LlmError::Transport(_)));

        let entries = timeline.lock().expect("timeline").clone();
        let isolated = entries
            .iter()
            .position(|e| {
                e.starts_with("event ")
                    && e.contains("level=WARN")
                    && e.contains(r#"basis="provider_isolated""#)
                    && e.contains("index=1")
            })
            .unwrap_or_else(|| {
                panic!("provider_isolated WARN for the earlier item is missing: {entries:?}")
            });
        let fatal = entries
            .iter()
            .position(|e| e == r#"request[3] ["zzzz"]"#)
            .unwrap_or_else(|| panic!("the fatal sub-batch never issued: {entries:?}"));
        assert!(
            isolated < fatal,
            "detection must be recorded before the later fault: {entries:?}"
        );
    }
}
