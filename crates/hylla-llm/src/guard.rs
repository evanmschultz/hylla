//! Embedding input-cap guard (Em1) — enforces the NO SILENT CAPS invariant
//! (SPEC §1.1.22, §6.3.2; DL-41) for the embeddings seam.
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
//!      before the first request (DL-227).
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
use std::task::Poll;

use crate::batch::{BatchLimits, BatchPlan, ItemCost, plan_batches};
use crate::flow::{BackoffRecord, CancelSignal, FlowPolicy, FlowReport, PressureCause};
use crate::traits::{Embedded, Embedder, LlmError, RetryAfter};

/// Per-model cap the guard enforces before embedding (SPEC §1.1.25 — thresholds
/// are per-model, never a universal constant). Constructed by the caller from
/// config (Em3); this struct carries no `hylla-config` dependency.
///
/// No `Default`: an undeclared aggregate budget must never resolve to an
/// unlimited batch (DL-227), so there is no construction path that yields a
/// bound the operator did not declare.
///
/// ```compile_fail
/// let _ = hylla_llm::GuardConfig::default();
/// ```
#[derive(Debug, Clone, PartialEq)]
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
    /// How many requests go at once and how the call backs off under
    /// pressure. Declared per provider, like the bounds above.
    pub flow: FlowPolicy,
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
    ///     counter must NOT feed a fabricated number into the §6.3.2 run-report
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
/// FAILURE-INDEPENDENT DETECTION REPORTING (findings S2/S3, §6.3.2.4, §1.1.22):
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
/// bisect then mis-attributes to a per-item `TooLong`.
///
/// IN FLIGHT, AS DECLARED (DL-669 item 1): up to the current limit of
/// sub-batches are in flight at once, never more than
/// [`FlowPolicy::max_in_flight`]. Each answer lands in its own slots, so the
/// order answers arrive in decides nothing. A declared pressure cause lowers
/// the limit and retries the same sub-batch after the provider's
/// `Retry-After` or the declared wait; a success raises it. Nothing is a task
/// of its own: every request is a future this call polls, so a fault or a
/// cancel that ends the call drops them all and no request outlives it.
///
/// A batch-fatal fault drops every sibling in flight and starts no new
/// request; the first such fault is returned. The declared total wait spent
/// is [`LlmError::BackoffExhausted`], naming the last cause. A cancel stops
/// new requests, drops the ones in flight and returns
/// [`LlmError::Cancelled`].
pub async fn guard_embed<F>(
    embedder: &dyn Embedder,
    inputs: &[&str],
    config: &GuardConfig,
    count_tokens: F,
    cancel: &dyn CancelSignal,
) -> Result<GuardRun, LlmError>
where
    F: Fn(&str) -> usize,
{
    let cap = config.effective_cap();
    let mut out: Vec<Option<EmbedOutcome>> = vec![None; inputs.len()];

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
                "embedding input over cap: reported at detection (§6.3.2.4, §1.1.22 NO SILENT CAPS)"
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

    let queue = plan
        .into_iter()
        .map(|range| Work {
            items: sendable[range].to_vec(),
            attempt: 0,
            not_before: None,
        })
        .collect();
    let flow = run_flow(
        embedder,
        queue,
        Bounds {
            cap,
            budget,
            flow: &config.flow,
        },
        &mut out,
        cancel,
    )
    .await?;

    // Every index is filled: pre-flight set the over-cap slots, the flow set
    // the rest (embedded or provider-isolated `TooLong`).
    Ok(GuardRun {
        outcomes: out
            .into_iter()
            .map(|slot| slot.expect("every index filled by pre-flight or a response"))
            .collect(),
        flow,
    })
}

/// One guarded call's outcomes and what its flow declaration did.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardRun {
    /// `outcomes[i]` is input `i`'s.
    pub outcomes: Vec<EmbedOutcome>,
    /// In flight, back-offs and waits, for the run report.
    pub flow: FlowReport,
}

/// One sub-batch waiting to be sent: its original-index-tagged inputs, how
/// many pressure answers it has had, and the earliest moment it may go.
struct Work<'a> {
    items: Vec<(usize, &'a str)>,
    attempt: u32,
    not_before: Option<tokio::time::Instant>,
}

/// The fixed inputs of one flow: the per-item cap and aggregate budget the
/// outcomes name, and the declared flow.
#[derive(Clone, Copy)]
struct Bounds<'p> {
    cap: usize,
    budget: usize,
    flow: &'p FlowPolicy,
}

type Answer<'a> = Pin<Box<dyn Future<Output = Result<Embedded, LlmError>> + Send + 'a>>;

/// What woke the flow.
enum Wake {
    /// Request `index` of the in-flight set answered.
    Answered(usize, Result<Embedded, LlmError>),
    /// A waiting sub-batch may now go.
    WaitOver,
    /// The caller cancelled.
    Cancelled,
}

/// Sends `queue` under `bounds.flow`, filling `out`. Batch-fatal faults,
/// a spent total wait and a cancel end it, dropping every request in flight.
async fn run_flow<'a>(
    embedder: &'a dyn Embedder,
    mut queue: std::collections::VecDeque<Work<'a>>,
    bounds: Bounds<'_>,
    out: &mut [Option<EmbedOutcome>],
    cancel: &dyn CancelSignal,
) -> Result<FlowReport, LlmError> {
    let ceiling = bounds.flow.max_in_flight;
    let backoff = &bounds.flow.backoff;
    let mut limit = ceiling.get();
    let mut report = FlowReport::default();
    let mut in_flight: Vec<(Work<'a>, Answer<'a>)> = Vec::new();
    let mut cancelled = cancel.cancelled();
    if cancel.is_cancelled() && !queue.is_empty() {
        return Err(LlmError::Cancelled);
    }

    loop {
        let now = tokio::time::Instant::now();
        while in_flight.len() < limit {
            let Some(at) = queue
                .iter()
                .position(|work| work.not_before.is_none_or(|t| t <= now))
            else {
                break;
            };
            let work = queue.remove(at).expect("position is in range");
            let texts: Vec<&'a str> = work.items.iter().map(|(_, text)| *text).collect();
            let answer: Answer<'a> =
                Box::pin(async move { embedder.embed_signalled(&texts).await });
            in_flight.push((work, answer));
            report.requests += 1;
        }
        report.peak_in_flight = report.peak_in_flight.max(in_flight.len());
        if in_flight.is_empty() && queue.is_empty() {
            return Ok(report);
        }
        // Wait for the next waiting sub-batch only while there is room to send
        // it; a full in-flight set is woken by its own answers.
        let mut timer: Option<Pin<Box<tokio::time::Sleep>>> = if in_flight.len() < limit {
            queue
                .iter()
                .filter_map(|work| work.not_before)
                .min()
                .map(|at| Box::pin(tokio::time::sleep_until(at)))
        } else {
            None
        };

        let wake = std::future::poll_fn(|cx| {
            if cancelled.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Wake::Cancelled);
            }
            for (index, (_, answer)) in in_flight.iter_mut().enumerate() {
                if let Poll::Ready(result) = answer.as_mut().poll(cx) {
                    return Poll::Ready(Wake::Answered(index, result));
                }
            }
            if let Some(sleep) = timer.as_mut()
                && sleep.as_mut().poll(cx).is_ready()
            {
                return Poll::Ready(Wake::WaitOver);
            }
            Poll::Pending
        })
        .await;

        let (index, result) = match wake {
            Wake::Cancelled => return Err(LlmError::Cancelled),
            Wake::WaitOver => continue,
            Wake::Answered(index, result) => (index, result),
        };
        let (work, _) = in_flight.swap_remove(index);
        match result {
            Ok(embedded) => {
                let vecs = embedded.vectors;
                if vecs.len() != work.items.len() {
                    // Count mismatch = provider bug; surface loud, never zip/truncate.
                    return Err(LlmError::EmptyResult(format!(
                        "expected {} embedding vectors, got {}",
                        work.items.len(),
                        vecs.len()
                    )));
                }
                for ((orig, _), v) in work.items.iter().zip(vecs) {
                    out[*orig] = Some(EmbedOutcome::Embedded(v));
                }
                limit = backoff.on_success.apply(limit, ceiling);
            }
            Err(e) if classify_length_fault(&e) == Some(LengthFault::Aggregate) => {
                // Batch-fatal on purpose: the request as a whole was refused, so
                // no input here is over-cap and marking one `TooLong` would flag
                // an innocent node. The declaration is what is wrong, so name the
                // budget loudly and let the provider's own body propagate.
                tracing::error!(
                    budget = bounds.budget,
                    items = work.items.len(),
                    model = embedder.model_id(),
                    basis = "aggregate_request_cap",
                    "provider refused the whole request against its per-request token cap: declared batch budget is wrong or stale (§6.3.2, §1.1.22 NO SILENT CAPS)"
                );
                return Err(e);
            }
            Err(e) if is_length_error(&e) => {
                let mut items = work.items;
                if items.len() == 1 {
                    let (orig, _text) = items[0];
                    // REPORT at detection (S2/S3): the provider is the arbiter, so
                    // no local count — but the over-cap FACT is logged here, loud
                    // and failure-independent, regardless of any later fault in a
                    // sibling still in flight.
                    tracing::warn!(
                        index = orig,
                        cap = bounds.cap,
                        model = embedder.model_id(),
                        basis = "provider_isolated",
                        "embedding input over cap: reported at detection (§6.3.2.4, §1.1.22 NO SILENT CAPS)"
                    );
                    out[orig] = Some(EmbedOutcome::TooLong {
                        tokens: None,
                        cap: bounds.cap,
                    });
                    continue;
                }
                // Bisect: both halves go next, left first, as a length fault is
                // no pressure and needs no wait.
                let right = items.split_off(items.len() / 2);
                queue.push_front(Work {
                    items: right,
                    attempt: 0,
                    not_before: None,
                });
                queue.push_front(Work {
                    items,
                    attempt: 0,
                    not_before: None,
                });
            }
            Err(e) => {
                let Some(cause) = pressure_cause(&e).filter(|c| backoff.treats_as_pressure(*c))
                else {
                    // Non-length fault (transport, other status, decode) is
                    // batch-fatal: returning drops every sibling in flight.
                    return Err(e);
                };
                let attempt = work.attempt + 1;
                let (wait, from_retry_after) = match retry_after(&e) {
                    Some(RetryAfter::Delay(delay)) => (*delay, true),
                    _ => (backoff.wait.wait(attempt), false),
                };
                if report.waited + wait > backoff.total_wait {
                    tracing::error!(
                        cause = cause.name(),
                        waited_ms = report.waited.as_millis(),
                        budget_ms = backoff.total_wait.as_millis(),
                        model = embedder.model_id(),
                        "embedding back-off gave up: the declared total wait is spent"
                    );
                    return Err(LlmError::BackoffExhausted {
                        waited: report.waited,
                        budget: backoff.total_wait,
                        last: Box::new(e),
                    });
                }
                report.waited += wait;
                limit = backoff.on_pressure.apply(limit, ceiling);
                tracing::warn!(
                    cause = cause.name(),
                    wait_ms = wait.as_millis(),
                    from_retry_after,
                    limit,
                    attempt,
                    model = embedder.model_id(),
                    "embedding provider under pressure: backing off as declared"
                );
                report.backoffs.push(BackoffRecord {
                    cause,
                    wait,
                    from_retry_after,
                    limit_after: limit,
                });
                queue.push_back(Work {
                    items: work.items,
                    attempt,
                    not_before: Some(tokio::time::Instant::now() + wait),
                });
            }
        }
    }
}

/// Codes a 429 carries when the account, not the provider's load, is the
/// cause. Retrying cannot help, so they are faults. Read from the typed
/// envelope fields only; extend from captured bodies, never guess.
const QUOTA_CODES: [&str; 1] = ["insufficient_quota"];

/// The pressure cause `err` is, before the declaration is consulted. Faults
/// that are never pressure answer `None` whatever is declared: 401, 403, a
/// 402 without `Retry-After`, a quota refusal, and every other 4xx.
fn pressure_cause(err: &LlmError) -> Option<PressureCause> {
    match err {
        LlmError::Status {
            status: 429, body, ..
        } => (!is_quota_refusal(body)).then_some(PressureCause::TooManyRequests),
        LlmError::Status { status: 503, .. } => Some(PressureCause::ServiceUnavailable),
        LlmError::Status {
            status: 402,
            signals,
            ..
        } if signals.retry_after.is_some() => Some(PressureCause::PaymentRequiredWithRetryAfter),
        LlmError::DescriptorsExhausted { .. } => Some(PressureCause::DescriptorsExhausted),
        LlmError::Timeout { .. } => Some(PressureCause::Timeout),
        _ => None,
    }
}

fn is_quota_refusal(body: &str) -> bool {
    serde_json::from_str::<ProviderError>(body).is_ok_and(|pe| {
        [pe.error.code.as_deref(), pe.error.kind.as_deref()]
            .into_iter()
            .flatten()
            .any(|field| {
                QUOTA_CODES
                    .iter()
                    .any(|q| field.trim().eq_ignore_ascii_case(q))
            })
    })
}

fn retry_after(err: &LlmError) -> Option<&RetryAfter> {
    match err {
        LlmError::Status { signals, .. } => signals.retry_after.as_ref(),
        _ => None,
    }
}

/// Emits the pre-flight partition BEFORE the first sub-batch request leaves the
/// machine (DL-227): a split the operator cannot see is the same NO SILENT CAPS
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
        "embedding batch split into sub-requests: reported before the first request (DL-227, §1.1.22 NO SILENT CAPS)"
    );
}

/// OpenAI-compatible error envelope (`{"error":{"code":..,"type":..,"message":..}}`),
/// parsed so classification keys off the STRUCTURED discriminant first (HYLLA §8:
/// prefer a typed discriminant over loose string-matching) and falls back to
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
    let LlmError::Status { status, body, .. } = err else {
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

    use std::time::Duration;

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

    /// One request at a time, nothing counted as pressure: the shape the
    /// tests written before the flow declaration assume, so each still pins
    /// the property it was written for.
    fn serial_flow() -> FlowPolicy {
        flow(1, &[], Duration::ZERO)
    }

    fn flow(max_in_flight: usize, pressure: &[PressureCause], total_wait: Duration) -> FlowPolicy {
        FlowPolicy {
            max_in_flight: NonZeroUsize::new(max_in_flight).expect("non-zero"),
            backoff: crate::flow::BackoffPolicy {
                pressure: pressure.to_vec(),
                on_pressure: crate::flow::LimitChange {
                    multiply: 0.5,
                    add: 0,
                },
                on_success: crate::flow::LimitChange {
                    multiply: 1.0,
                    add: 1,
                },
                wait: crate::flow::WaitRule {
                    initial: Duration::from_millis(20),
                    multiplier: 2.0,
                    max: Duration::from_millis(200),
                },
                total_wait,
            },
        }
    }

    /// `guard_embed` with no cancel, its outcomes only.
    async fn guarded<F: Fn(&str) -> usize>(
        embedder: &dyn Embedder,
        inputs: &[&str],
        config: &GuardConfig,
        count: F,
    ) -> Result<Vec<EmbedOutcome>, LlmError> {
        guard_embed(embedder, inputs, config, count, &crate::NeverCancelled)
            .await
            .map(|run| run.outcomes)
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
                    signals: Box::default(),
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
            flow: serial_flow(),
        };
        let err = guarded(&provider, &prose_batch(n), &cfg, |t| counter.count(t))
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
            flow: serial_flow(),
        };
        let out = guarded(&provider, &prose_batch(n), &cfg, |t| counter.count(t))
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
            flow: serial_flow(),
        };
        for (inputs, expected) in [
            (vec![a.as_str(), b.as_str()], vec![2usize]),
            (vec![a.as_str(), c.as_str()], vec![1, 1]),
        ] {
            let provider = ByteEstimatingProvider {
                requests: Mutex::new(Vec::new()),
            };
            guarded(&provider, &inputs, &cfg, |t| counter.count(t))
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
                    signals: Box::default(),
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
            flow: serial_flow(),
        };
        let inputs = ["alpha", "beta", "gamma"];
        let out = guarded(&adapter, &inputs, &cfg, |_| 0)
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
                batch: one_request_limits(),
                flow: serial_flow(),
            }
            .effective_cap(),
            90
        );
        assert_eq!(
            GuardConfig {
                max_input_tokens: 8,
                margin: 20,
                batch: one_request_limits(),
                flow: serial_flow(),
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
            signals: Box::default(),
            status: 400,
            body: String::from_utf8(body).unwrap(),
        };
        assert!(
            is_length_error(&length_err),
            "real length body must classify"
        );

        // A 400 that is NOT a length problem must not misclassify.
        let other_400 = LlmError::Status {
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
            status: 400,
            body: "maximum request size is 300000 tokens per request".to_string(),
        };
        assert_eq!(
            classify_length_fault(&raw_prose),
            None,
            "unenveloped per-request prose with no typed code must not classify"
        );

        let prose_with_item_code = LlmError::Status {
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\",\"type\":\"max_tokens_per_request\"}}","code":"upstream_error"}}"#
                .to_string(),
        };

        // (ii) Control: the same outer prose with no typed code anywhere.
        let prose_without_typed_code = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 8192 tokens\"}}","code":"upstream_error"}}"#
                .to_string(),
        };

        // (iii) Control: a typed per-item code with aggregate PROSE beside it.
        let typed_item_with_aggregate_prose = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"maximum request size is 300000 tokens per request","code":"context_length_exceeded"}}"#
                .to_string(),
        };

        // (iv) Control: no envelope at all, both codes present as raw bytes —
        // the raw arm obeys the same ordering the parsed arm does.
        let raw_body_carrying_both_codes = LlmError::Status {
            signals: Box::default(),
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
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"Requested 8359489 tokens; this is not context_length_exceeded, reduce the number of inputs","type":"max_tokens_per_request","code":"max_tokens_per_request"}}"#
                .to_string(),
        };

        // (2) A DIFFERENT code that merely contains the known one as a
        // substring, with no length prose anywhere: unknown, so no fault.
        let superstring_code_without_prose = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"request rejected by the gateway","type":"invalid_request_error","code":"batch_context_length_exceeded"}}"#
                .to_string(),
        };

        // (3) The typed field IS the per-item code; aggregate-sounding prose
        // beside it cannot lower it into the batch-fatal arm.
        let item_code_with_aggregate_prose = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"Requested 8359489 tokens, max 300000 tokens per request","code":"context_length_exceeded"}}"#
                .to_string(),
        };

        // (4) No envelope at all: both tokens are raw bytes, neither is a typed
        // field, so the fail-loud reading wins.
        let raw_body_naming_both_codes = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: "upstream refused: context_length_exceeded and max_tokens_per_request"
                .to_string(),
        };

        // (5) A relay whose outer prose is per-item while it nests the typed
        // aggregate code: the nested code is evidence, the outer wording is not.
        let per_item_prose_relaying_typed_aggregate = LlmError::Status {
            signals: Box::default(),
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
            signals: Box::default(),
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
            signals: Box::default(),
            status: 400,
            body: EB_P1_AGGREGATE_400_BODY.replace("max_tokens_per_request", "upstream_rejected"),
        };

        // (3) A relay that DOES name the aggregate token outside the inner
        // envelope: the inner typed field agrees, so the verdict stands
        // whichever of the two the ladder read.
        let outer_mention = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: gateway saw max_tokens_per_request: {\"error\":{\"type\":\"max_tokens_per_request\",\"message\":\"Requested 8359489 tokens\"}}","code":400}}"#
                .to_string(),
        };

        // (4) THE DISCRIMINATOR: the inner typed code is per-item while the
        // outer bytes name the aggregate code. Only the inner typed field can
        // produce `Item` here — the raw-body scan reads `Aggregate`.
        let inner_per_item_under_aggregate_bytes = LlmError::Status {
            signals: Box::default(),
            status: 400,
            body: r#"{"error":{"message":"HTTP 400: rejected under max_tokens_per_request accounting: {\"error\":{\"type\":\"context_length_exceeded\",\"code\":\"context_length_exceeded\",\"message\":\"This model's maximum context length is 8192 tokens\"}}","code":400}}"#
                .to_string(),
        };

        // (5) The typed field is the aggregate code and the per-item code is the
        // whole MESSAGE. Message equality must not open the silent arm.
        let aggregate_code_with_item_code_as_message = LlmError::Status {
            signals: Box::default(),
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
            signals: Box::default(),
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
            flow: serial_flow(),
        };
        let inputs = ["alpha", "beta", "gamma"];
        let err = guarded(&adapter, &inputs, &cfg, |_| 0)
            .await
            .expect_err("an aggregate refusal is batch-fatal, never a per-item outcome");
        match err {
            LlmError::Status { status, body, .. } => {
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
            flow: serial_flow(),
        };
        // Counter: char count. input[1] (len 40) > cap 10 → TooLong pre-flight.
        let long = "x".repeat(40);
        let refs: Vec<&str> = vec!["short", long.as_str(), "tiny"];

        let out = guarded(&adapter, &refs, &cfg, |s| s.chars().count())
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
            flow: serial_flow(),
        };
        let refs = ["a", "bb", "ccc"];
        let out = guarded(&adapter, &refs, &cfg, |s| s.chars().count())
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
            br#"{"object":"list","data":[{"index":0,"embedding":[1.0,0.0]}]}"#.to_vec(),
        );
        let adapter = timed(base_url, "text-embedding-3-small");
        let long = "tokenization ".repeat(20); // many BPE tokens, > cap 5
        let refs: Vec<&str> = vec!["hi", long.as_str()];
        let cfg = GuardConfig {
            max_input_tokens: 5,
            margin: 0,
            batch: one_request_limits(),
            flow: serial_flow(),
        };
        let expected_tokens = counter.count(long.as_str());
        assert!(
            expected_tokens > 5,
            "fixture assumes long input exceeds cap"
        );

        let out = guarded(&adapter, &refs, &cfg, |s| counter.count(s))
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
            flow: serial_flow(),
        };
        let out = guarded(&adapter, &[], &cfg, |s| s.len())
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
            flow: serial_flow(),
        };
        let err = guarded(&adapter, &["ok"], &cfg, |s| s.len())
            .await
            .expect_err("500 must propagate");
        assert!(matches!(err, LlmError::Status { status: 500, .. }));
    }

    /// Env-gated live bisect against the REAL OpenAI embeddings API (DL-41: OUR
    /// embeddings tests hit the OpenAI API, NEVER Ollama). Bearer auth is wired
    /// ([`OpenAiCompat::new`]'s `api_key`), so this exercises the authed hosted
    /// path end-to-end: a genuinely over-length input isolated to a
    /// provider-decided `TooLong { tokens: None, .. }` slot while short siblings
    /// embed. `HYLLA_EMBED_GUARD_LIVE_URL`/`_MODEL` override the endpoint/model
    /// for a compatible authed gateway; defaults = OpenAI.
    ///
    /// GATE (DL-166): SKIP-loud when `OPENAI_API_KEY` is unset **OR** the
    /// DECLARED endpoint is unreachable (`Transport`/`Timeout`); FAIL on any
    /// other error and on a semantic violation of the three outcomes. WHY:
    /// presence of a credential is NOT evidence of reachability, and
    /// reachability of one provider says nothing about the declared one — a key
    /// without OpenAI-direct egress previously turned a HEALTHY tree red, which
    /// teaches the process to discount red gates and disarms every true red.
    /// Transport-vs-semantic is a TYPED distinction ([`LlmError`]), never a
    /// string match (HYLLA.md §8); variants are enumerated with NO catch-all so
    /// an auth reject / 4xx-5xx / malformed body stays a REAL failure.
    #[tokio::test]
    async fn live_bisect_isolates_over_length_offender() {
        let Ok(api_key) = std::env::var("OPENAI_API_KEY") else {
            eprintln!(
                "SKIP live_bisect_isolates_over_length_offender: set OPENAI_API_KEY (DL-41: OUR embeddings tests hit the OpenAI API, never Ollama)"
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
            flow: serial_flow(),
        };
        let long = "word ".repeat(200_000);
        let inputs = ["hello", long.as_str(), "world"];
        // Pre-flight would reject all at cap 0; use a counter that returns 0 so
        // everything is "sendable" and the provider is the sole arbiter.
        let out = match guarded(&adapter, &inputs, &cfg, |_| 0).await {
            Ok(out) => out,
            // DECLARED endpoint unreachable ⇒ no evidence either way, SKIP-loud
            // (DL-166). A key is not egress; a red here would be a lie.
            Err(e @ (LlmError::Transport(_) | LlmError::Timeout { .. })) => {
                eprintln!(
                    "SKIP live_bisect_isolates_over_length_offender: declared endpoint {endpoint} unreachable ({e}); set HYLLA_EMBED_GUARD_LIVE_URL to a reachable authed gateway (DL-41 canonical route = OpenRouter)"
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
                | LlmError::EmbeddingAdmission(_)
                | LlmError::EmbeddingObserver { .. }
                | LlmError::NoContent { .. }
                | LlmError::DescriptorsExhausted { .. }
                | LlmError::Cancelled
                | LlmError::BackoffExhausted { .. }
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
        // DL-227: the aggregate budget is enforced PRE-FLIGHT, so an input set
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
            flow: serial_flow(),
        };
        let inputs = ["aaa", "bbb", "cc", "d"];

        let out = guarded(&embedder, &inputs, &cfg, |s| s.chars().count())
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
            flow: serial_flow(),
        };
        let inputs = ["a", "b", "c"];

        let out = guarded(&embedder, &inputs, &cfg, |s| s.chars().count())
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
            flow: serial_flow(),
        };
        let inputs = ["xxxxxxxxxx", "aaaa", "bbbb", "cccc"];

        let err = guarded(&embedder, &inputs, &cfg, |s| s.chars().count())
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
            flow: serial_flow(),
        };
        let inputs = ["aaaa", "bbbb", "zzzz"];

        let err = guarded(&embedder, &inputs, &cfg, |s| s.chars().count())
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

    // ---- In flight and back-off, as declared (DL-669 item 1) ----

    use hylla_test_support::fixture_server::{
        ConcurrentEmbeddings, WireReply, spawn_concurrent_embeddings_server,
    };

    use crate::flow::PressureCause as Cause;

    /// One input per request, so a test counts requests by inputs.
    fn one_per_request(flow: FlowPolicy) -> GuardConfig {
        GuardConfig {
            max_input_tokens: 1_000,
            margin: 0,
            batch: limits(1_000, Some(1)),
            flow,
        }
    }

    fn texts(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("input-{i}")).collect()
    }

    fn refs(owned: &[String]) -> Vec<&str> {
        owned.iter().map(String::as_str).collect()
    }

    fn vectors_for(call: &hylla_test_support::fixture_server::EmbeddingsCall) -> WireReply {
        WireReply::vectors(call.inputs.iter().map(|_| vec![1.0]).collect())
    }

    /// Blocks the answering thread until `server` has held `want` requests at
    /// once, or a bound passes. Read off the peak, not the live gauge: the
    /// held requests are released together, and a poll that slept through
    /// the instant the gauge read `want` must still see it was reached. A
    /// client that never reaches `want` in flight costs the bound, then gets
    /// its answer anyway.
    fn wait_for_in_flight(server: &std::sync::OnceLock<ConcurrentEmbeddings>, want: usize) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < until {
            if server
                .get()
                .is_some_and(|s| s.peak_in_flight.load(Ordering::SeqCst) >= want)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A cancel a test fires by hand.
    #[derive(Default)]
    struct ManualCancel {
        fired: std::sync::atomic::AtomicBool,
        notify: tokio::sync::Notify,
    }

    impl ManualCancel {
        fn fire(&self) {
            self.fired.store(true, Ordering::SeqCst);
            self.notify.notify_waiters();
        }
    }

    impl CancelSignal for ManualCancel {
        fn is_cancelled(&self) -> bool {
            self.fired.load(Ordering::SeqCst)
        }

        fn cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
            Box::pin(async move {
                loop {
                    let notified = self.notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if self.is_cancelled() {
                        return;
                    }
                    notified.await;
                }
            })
        }
    }

    /// Up to the declared ceiling of requests are open at the provider at
    /// once BEFORE any is answered: the provider holds every answer until it
    /// sees four, and a serial guard never shows it more than one.
    #[tokio::test]
    async fn batches_up_to_max_in_flight_are_in_flight_before_the_first_response() {
        let cell = Arc::new(std::sync::OnceLock::new());
        let seen = Arc::clone(&cell);
        // Only the first four are held: once they are released, a later
        // request is answered at once, so no straggler waits for company.
        let server = spawn_concurrent_embeddings_server(move |call| {
            if call.call <= 4 {
                wait_for_in_flight(&seen, 4);
            }
            vectors_for(call)
        });
        cell.set(server.clone()).expect("set once");
        let owned = texts(8);
        let started = std::time::Instant::now();
        let run = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(4, &[], Duration::ZERO)),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect("every batch embeds");
        assert_eq!(run.outcomes.len(), 8);
        assert_eq!(server.peak_in_flight.load(Ordering::SeqCst), 4);
        assert_eq!(run.flow.peak_in_flight, 4);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "the provider waited out its bound: fewer than four were in flight"
        );
    }

    /// Far more batches than the ceiling, each answer slow: the provider
    /// never sees more than the ceiling open, and does see the ceiling.
    #[tokio::test]
    async fn in_flight_never_exceeds_the_declared_ceiling() {
        let server = spawn_concurrent_embeddings_server(|call| {
            std::thread::sleep(Duration::from_millis(15));
            vectors_for(call)
        });
        let owned = texts(30);
        let run = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(3, &[], Duration::ZERO)),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect("every batch embeds");
        assert!(
            run.outcomes
                .iter()
                .all(|o| matches!(o, EmbedOutcome::Embedded(_)))
        );
        assert_eq!(server.peak_in_flight.load(Ordering::SeqCst), 3);
        assert_eq!(run.flow.requests, 30);
    }

    /// The provider's `Retry-After` is the wait, and the limit falls as the
    /// declaration says (halve) then rises on success (add one).
    #[tokio::test]
    async fn retry_after_is_honoured_and_the_limit_follows_the_declared_policy() {
        let first_at = Arc::new(Mutex::new(None::<std::time::Instant>));
        let retried_at = Arc::new(Mutex::new(None::<std::time::Instant>));
        let (first, retried) = (Arc::clone(&first_at), Arc::clone(&retried_at));
        let server = spawn_concurrent_embeddings_server(move |call| {
            if call.inputs == ["input-0"] {
                let mut first = first.lock().expect("first");
                if first.is_none() {
                    *first = Some(std::time::Instant::now());
                    return WireReply::status(429, r#"{"error":{"type":"rate_limit"}}"#)
                        .with_header("Retry-After", "1");
                }
                *retried.lock().expect("retried") = Some(std::time::Instant::now());
            }
            vectors_for(call)
        });
        let owned = texts(1);
        let run = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(4, &[Cause::TooManyRequests], Duration::from_secs(5))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect("the retry succeeds");
        assert!(matches!(run.outcomes[0], EmbedOutcome::Embedded(_)));
        let gap = retried_at.lock().expect("retried").expect("retried")
            - first_at.lock().expect("first").expect("first");
        assert!(gap >= Duration::from_secs(1), "retried after {gap:?}");
        assert_eq!(
            run.flow.backoffs,
            vec![BackoffRecord {
                cause: Cause::TooManyRequests,
                wait: Duration::from_secs(1),
                from_retry_after: true,
                limit_after: 2,
            }]
        );
        assert_eq!(run.flow.waited, Duration::from_secs(1));
    }

    /// Only a declared cause is pressure: a 429 under a policy naming only
    /// 503 is a fault, sent once.
    #[tokio::test]
    async fn a_cause_not_declared_as_pressure_is_not_retried() {
        let server = spawn_concurrent_embeddings_server(|_| {
            WireReply::status(429, r#"{"error":{"type":"rate_limit"}}"#)
                .with_header("Retry-After", "0")
        });
        let owned = texts(1);
        let err = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(
                2,
                &[Cause::ServiceUnavailable],
                Duration::from_secs(5),
            )),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("an undeclared cause is a fault");
        assert!(
            matches!(err, LlmError::Status { status: 429, .. }),
            "{err:?}"
        );
        assert_eq!(server.calls.lock().expect("calls").len(), 1);
    }

    /// OpenRouter answers 402 when credits run out. Without `Retry-After` it
    /// is billing, never load: one request, then a loud fault, even with the
    /// 402 cause declared. The control: with `Retry-After` it is retried.
    #[tokio::test]
    async fn openrouter_402_without_retry_after_fails_loud_with_no_retry() {
        let server = spawn_concurrent_embeddings_server(|_| {
            WireReply::status(
                402,
                r#"{"error":{"code":402,"message":"Insufficient credits"}}"#,
            )
        });
        let owned = texts(1);
        let every = Cause::ALL;
        let err = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(2, &every, Duration::from_secs(5))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("402 without Retry-After is billing");
        assert!(
            matches!(err, LlmError::Status { status: 402, .. }),
            "{err:?}"
        );
        assert_eq!(server.calls.lock().expect("calls").len(), 1);

        let paid = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&paid);
        let control = spawn_concurrent_embeddings_server(move |call| {
            if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                WireReply::status(402, r#"{"error":{"code":402}}"#).with_header("Retry-After", "0")
            } else {
                vectors_for(call)
            }
        });
        guard_embed(
            &timed(control.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(2, &every, Duration::from_secs(5))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect("402 with Retry-After is retried");
        assert_eq!(control.calls.lock().expect("calls").len(), 2);
    }

    /// Authentication is never load. The vocabulary cannot even name 401, so
    /// declaring every cause there is still sends it once.
    #[tokio::test]
    async fn status_401_fails_loud_with_no_retry_even_if_declared_as_pressure() {
        for status in [401_u16, 403, 400, 404] {
            let server = spawn_concurrent_embeddings_server(move |_| {
                WireReply::status(status, r#"{"error":{"message":"no"}}"#)
                    .with_header("Retry-After", "0")
            });
            let owned = texts(1);
            let err = guard_embed(
                &timed(server.base_url.clone(), "m"),
                &refs(&owned),
                &one_per_request(flow(2, &Cause::ALL, Duration::from_secs(5))),
                |_| 1,
                &crate::NeverCancelled,
            )
            .await
            .expect_err("never pressure");
            assert!(
                matches!(err, LlmError::Status { status: s, .. } if s == status),
                "{err:?}"
            );
            assert_eq!(
                server.calls.lock().expect("calls").len(),
                1,
                "status {status}"
            );
        }
        // A quota 429 is the account, not the load.
        let quota = spawn_concurrent_embeddings_server(|_| {
            WireReply::status(
                429,
                r#"{"error":{"type":"insufficient_quota","code":"insufficient_quota"}}"#,
            )
        });
        let owned = texts(1);
        let err = guard_embed(
            &timed(quota.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(2, &Cause::ALL, Duration::from_secs(5))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("quota is never pressure");
        assert!(
            matches!(err, LlmError::Status { status: 429, .. }),
            "{err:?}"
        );
        assert_eq!(quota.calls.lock().expect("calls").len(), 1);
    }

    /// The declared total wait spent ends the call loudly, naming the last
    /// status, instead of waiting forever.
    #[tokio::test]
    async fn declared_total_wait_exhausted_fails_loud_naming_the_status() {
        let server = spawn_concurrent_embeddings_server(|_| {
            WireReply::status(503, r#"{"error":{"message":"overloaded"}}"#)
        });
        let owned = texts(1);
        let started = std::time::Instant::now();
        let err = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(
                2,
                &[Cause::ServiceUnavailable],
                Duration::from_millis(100),
            )),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("pressure that never lifts");
        let LlmError::BackoffExhausted {
            waited,
            budget,
            last,
        } = &err
        else {
            panic!("expected BackoffExhausted, got {err:?}");
        };
        assert_eq!(*budget, Duration::from_millis(100));
        assert!(*waited <= *budget);
        assert!(
            matches!(**last, LlmError::Status { status: 503, .. }),
            "{last:?}"
        );
        assert!(err.to_string().contains("503"), "{err}");
        // 20 ms, then 40 ms: the next 80 ms wait would pass the budget.
        assert_eq!(server.calls.lock().expect("calls").len(), 3);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// A provider that never answers: each request ends at its own timeout,
    /// the timeout is declared pressure, and the declared wait ends the call
    /// loudly naming the timeout. Nothing hangs.
    #[tokio::test]
    async fn timeout_backs_off_within_declared_wait_then_fails_loud() {
        let silent = hylla_test_support::fixture_server::spawn_silent_server();
        let client = OpenAiCompat::new(
            silent,
            "m",
            None,
            Duration::from_millis(100),
            Duration::from_millis(100),
        )
        .expect("client");
        let owned = texts(1);
        let started = std::time::Instant::now();
        let err = guard_embed(
            &client,
            &refs(&owned),
            &one_per_request(flow(2, &[Cause::Timeout], Duration::from_millis(50))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("a provider that never answers");
        let LlmError::BackoffExhausted { last, .. } = &err else {
            panic!("expected BackoffExhausted, got {err:?}");
        };
        assert!(matches!(**last, LlmError::Timeout { .. }), "{last:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// The child half of the descriptor-limit test, under a lowered
    /// `RLIMIT_NOFILE`. Not a test of its own: an ignored test here would fail
    /// any `--run-ignored` run that did not set its parent's variable.
    #[cfg(unix)]
    fn fd_limit_child_half(base_url: String) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("child runtime")
            .block_on(fd_limit_child_embed(base_url));
    }

    #[cfg(unix)]
    async fn fd_limit_child_embed(base_url: String) {
        let client = timed(base_url, "m");
        let owned = texts(400);
        let run = guard_embed(
            &client,
            &refs(&owned),
            &one_per_request(flow(
                200,
                &[Cause::DescriptorsExhausted],
                Duration::from_secs(30),
            )),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect("completes by backing off");
        assert!(
            run.outcomes
                .iter()
                .all(|o| matches!(o, EmbedOutcome::Embedded(_)))
        );
        let emfile = run
            .flow
            .backoffs
            .iter()
            .filter(|b| b.cause == Cause::DescriptorsExhausted)
            .count();
        println!(
            "HYLLA_FD_CHILD_OK backoffs={emfile} peak={}",
            run.flow.peak_in_flight
        );
    }

    /// Far more batches in flight than the process has descriptors: the
    /// descriptor fault is declared pressure, so the guard lowers its limit
    /// and completes rather than failing. Real: a child process with a
    /// lowered `RLIMIT_NOFILE` against a live server in this process. The
    /// child is this same test, re-run with the server's address set.
    #[cfg(unix)]
    #[test]
    fn fd_limit_lowered_in_a_child_process_completes_by_backing_off_not_failing() {
        if let Ok(base_url) = std::env::var("HYLLA_FD_CHILD_URL") {
            fd_limit_child_half(base_url);
            return;
        }
        let server = spawn_concurrent_embeddings_server(|call| {
            std::thread::sleep(Duration::from_millis(20));
            vectors_for(call)
        });
        let exe = std::env::current_exe().expect("test binary");
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(
                "ulimit -n 64 && exec \"$0\" --exact \
                 guard::tests::fd_limit_lowered_in_a_child_process_completes_by_backing_off_not_failing \
                 --nocapture",
            )
            .arg(&exe)
            .env("HYLLA_FD_CHILD_URL", &server.base_url)
            .output()
            .expect("run the child half");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "child: {out:?}");
        let line = stdout
            .lines()
            .find(|l| l.starts_with("HYLLA_FD_CHILD_OK"))
            .unwrap_or_else(|| panic!("child printed no result: {out:?}"));
        let backoffs: usize = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("backoffs="))
            .and_then(|n| n.parse().ok())
            .expect("backoff count");
        assert!(backoffs > 0, "no descriptor back-off recorded: {line}");
        assert_eq!(server.calls.lock().expect("calls").len(), 400);
    }

    /// A batch-fatal fault ends the call at once: the siblings in flight are
    /// dropped, not awaited, and no new request starts.
    #[tokio::test]
    async fn batch_fatal_fault_cancels_in_flight_siblings_and_starts_no_new_request() {
        let server = spawn_concurrent_embeddings_server(|call| {
            if call.inputs == ["input-1"] {
                std::thread::sleep(Duration::from_millis(100));
                return WireReply::status(400, r#"{"error":{"message":"invalid model"}}"#);
            }
            std::thread::sleep(Duration::from_secs(3));
            vectors_for(call)
        });
        let owned = texts(8);
        let started = std::time::Instant::now();
        let err = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(3, &Cause::ALL, Duration::from_secs(5))),
            |_| 1,
            &crate::NeverCancelled,
        )
        .await
        .expect_err("a 400 is batch-fatal");
        assert!(
            matches!(err, LlmError::Status { status: 400, .. }),
            "{err:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "waited for the siblings: {:?}",
            started.elapsed()
        );
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            server.calls.lock().expect("calls").len(),
            3,
            "a new request started"
        );
    }

    /// A user cancel mid-call: no new request, the open ones dropped, a typed
    /// cancel returned at once.
    #[tokio::test]
    async fn user_cancel_mid_embed_stops_requests_and_returns_typed_cancel() {
        let server = spawn_concurrent_embeddings_server(|call| {
            std::thread::sleep(Duration::from_secs(3));
            vectors_for(call)
        });
        let cancel = Arc::new(ManualCancel::default());
        let firer = Arc::clone(&cancel);
        let watch = server.clone();
        tokio::spawn(async move {
            while watch.in_flight.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            firer.fire();
        });
        let owned = texts(10);
        let started = std::time::Instant::now();
        let err = guard_embed(
            &timed(server.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(2, &Cause::ALL, Duration::from_secs(5))),
            |_| 1,
            cancel.as_ref(),
        )
        .await
        .expect_err("cancelled");
        assert!(matches!(err, LlmError::Cancelled), "{err:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(server.calls.lock().expect("calls").len(), 2);

        // Already cancelled: nothing is sent at all.
        let none = spawn_concurrent_embeddings_server(vectors_for);
        let err = guard_embed(
            &timed(none.base_url.clone(), "m"),
            &refs(&owned),
            &one_per_request(flow(2, &[], Duration::ZERO)),
            |_| 1,
            cancel.as_ref(),
        )
        .await
        .expect_err("cancelled before");
        assert!(matches!(err, LlmError::Cancelled));
        assert_eq!(none.calls.lock().expect("calls").len(), 0);
    }

    /// The DL-227 order under concurrency, read by event: over-cap and
    /// partition reports come before the first request, and a
    /// provider-isolated WARN is on the record before a sibling's later
    /// fatal answer. The fatal sibling waits for the WARN, so a guard that
    /// reported isolation only after its in-flight set drained would never
    /// write it.
    #[tokio::test]
    async fn report_before_fault_order_holds_under_concurrency() {
        let timeline: Timeline = Arc::new(Mutex::new(Vec::new()));
        let _guard = tracing::subscriber::set_default(Recorder {
            timeline: Arc::clone(&timeline),
        });
        let embedder = ConcurrentRecordingEmbedder {
            timeline: Arc::clone(&timeline),
        };
        let cfg = GuardConfig {
            max_input_tokens: 4,
            margin: 0,
            batch: limits(4, None),
            flow: flow(4, &[], Duration::ZERO),
        };
        let inputs = ["xxxxxxxxxx", "aaaa", "bbbb", "zzzz"];
        let err = guard_embed(
            &embedder,
            &inputs,
            &cfg,
            |s| s.chars().count(),
            &crate::NeverCancelled,
        )
        .await
        .expect_err("the fatal sibling ends the call");
        assert!(matches!(err, LlmError::Transport(_)));

        let entries = timeline.lock().expect("timeline").clone();
        let first_request = entries
            .iter()
            .position(|e| e.starts_with("request"))
            .expect("a request");
        let preflight = entries
            .iter()
            .position(|e| e.contains(r#"basis="preflight""#))
            .expect("pre-flight report");
        let partition = entries
            .iter()
            .position(|e| e.contains("preflight_partition"))
            .expect("partition report");
        assert!(
            preflight < first_request && partition < first_request,
            "{entries:?}"
        );
        let isolated = entries
            .iter()
            .position(|e| e.contains(r#"basis="provider_isolated""#) && e.contains("index=2"))
            .unwrap_or_else(|| panic!("isolation WARN missing: {entries:?}"));
        let fatal = entries
            .iter()
            .position(|e| e == "answer fatal zzzz")
            .unwrap_or_else(|| panic!("fatal answer missing: {entries:?}"));
        assert!(isolated < fatal, "{entries:?}");
    }

    /// In-process provider double for the order test: `bbbb` is refused for
    /// length at once, `zzzz` fails fatally once the isolation WARN for
    /// `bbbb` is on the timeline (or a bound passes), the rest embed.
    struct ConcurrentRecordingEmbedder {
        timeline: Timeline,
    }

    #[async_trait]
    impl Embedder for ConcurrentRecordingEmbedder {
        async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
            self.timeline
                .lock()
                .expect("timeline")
                .push(format!("request {inputs:?}"));
            if inputs.contains(&"bbbb") {
                return Err(LlmError::Status {
                    signals: Box::default(),
                    status: 400,
                    body: include_str!("../tests/fixtures/openai_input_too_long_400.json")
                        .to_string(),
                });
            }
            if inputs.contains(&"zzzz") {
                let until = tokio::time::Instant::now() + Duration::from_secs(3);
                while tokio::time::Instant::now() < until {
                    let seen = self
                        .timeline
                        .lock()
                        .expect("timeline")
                        .iter()
                        .any(|e| e.contains(r#"basis="provider_isolated""#));
                    if seen {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                self.timeline
                    .lock()
                    .expect("timeline")
                    .push("answer fatal zzzz".to_owned());
                return Err(LlmError::Transport("fatal sibling".into()));
            }
            Ok(inputs.iter().map(|t| vec![t.len() as f32]).collect())
        }

        fn model_id(&self) -> &str {
            "concurrent-recording-double"
        }
    }
}
