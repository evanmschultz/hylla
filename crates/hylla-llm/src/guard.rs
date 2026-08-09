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
//!      tokenizer dependency and no `hylla-config` dependency.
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

use crate::traits::{Embedder, LlmError};

/// Per-model cap the guard enforces before embedding (SPEC §1.1.25 — thresholds
/// are per-model, never a universal constant). Constructed by the caller from
/// config (Em3); this struct carries no `hylla-config` dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardConfig {
    /// The model's hard input-token limit.
    pub max_input_tokens: usize,
    /// Safety margin subtracted from the hard limit — absorbs counter drift so
    /// pre-flight rejects a hair early rather than round-tripping a doomed call.
    pub margin: usize,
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
pub async fn guard_embed<F>(
    embedder: &dyn Embedder,
    inputs: &[&str],
    config: &GuardConfig,
    count_tokens: F,
) -> Result<Vec<EmbedOutcome>, LlmError>
where
    F: Fn(&str) -> usize,
{
    let cap = config.effective_cap();
    let mut out: Vec<Option<EmbedOutcome>> = vec![None; inputs.len()];

    // Pre-flight partition: over-cap inputs never leave the machine.
    let mut sendable: Vec<(usize, &str)> = Vec::with_capacity(inputs.len());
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
        }
    }

    embed_bisect(embedder, sendable, cap, &mut out).await?;

    // Every index is filled: pre-flight set the over-cap slots, `embed_bisect`
    // set the rest (embedded or provider-isolated `TooLong`).
    Ok(out
        .into_iter()
        .map(|slot| slot.expect("every index filled by pre-flight or bisect"))
        .collect())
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
fn embed_bisect<'a>(
    embedder: &'a dyn Embedder,
    mut batch: Vec<(usize, &'a str)>,
    cap: usize,
    out: &'a mut Vec<Option<EmbedOutcome>>,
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
                        "embedding input over cap: reported at detection (§6.3.2.4, §1.1.22 NO SILENT CAPS)"
                    );
                    out[orig] = Some(EmbedOutcome::TooLong { tokens: None, cap });
                    return Ok(());
                }
                let mid = batch.len() / 2;
                let right = batch.split_off(mid);
                let left = batch;
                embed_bisect(embedder, left, cap, out).await?;
                embed_bisect(embedder, right, cap, out).await
            }
            // Non-length fault (transport, other status, decode) is batch-fatal.
            Err(e) => Err(e),
        }
    })
}

/// OpenAI-compatible error envelope (`{"error":{"code":..,"message":..}}`),
/// parsed so classification keys off the STRUCTURED `code` first (HYLLA §8:
/// prefer a typed discriminant over loose string-matching) and only falls back
/// to message markers for providers that omit a code.
#[derive(serde::Deserialize)]
struct ProviderError {
    error: ProviderErrorBody,
}

/// Inner error object; both fields optional — providers vary.
#[derive(serde::Deserialize)]
struct ProviderErrorBody {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// Structured `error.code` values that authoritatively mean INPUT length
/// (not output/`max_tokens`). Extend as providers are verified against real
/// captured bodies — never guess.
const LENGTH_CODES: [&str; 1] = ["context_length_exceeded"];

/// True iff `text` carries an INPUT-length marker. Deliberately input-specific:
/// bare `"too long"` / `"reduce the length"` are EXCLUDED because they also
/// match output/`max_tokens` rejections (e.g. `"output too long; reduce the
/// length of max_tokens"`), which would misclassify a config fault as a
/// per-item `TooLong` and swallow the real error (finding Em2-5#2).
fn marks_input_length(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    const MARKERS: [&str; 5] = [
        "maximum context length",
        "context_length_exceeded",
        "maximum input length",
        "input is too large",
        "reduce the length of your input",
    ];
    MARKERS.iter().any(|m| t.contains(m))
}

/// True iff `err` is a provider rejection attributable to INPUT length — a
/// 400/413 whose structured `error.code` is a known length code OR (absent a
/// code) whose message carries an input-length marker. Matched against real
/// OpenAI `invalid_request_error` bodies (see `tests/fixtures`); the env-gated
/// live test asserts the real provider path end-to-end.
fn is_length_error(err: &LlmError) -> bool {
    let LlmError::Status { status, body } = err else {
        return false;
    };
    if *status != 400 && *status != 413 {
        return false;
    }
    // Structured envelope: trust the typed code; else classify on its message.
    if let Ok(pe) = serde_json::from_str::<ProviderError>(body) {
        if let Some(code) = pe.error.code.as_deref()
            && LENGTH_CODES.contains(&code)
        {
            return true;
        }
        if let Some(msg) = pe.error.message.as_deref() {
            return marks_input_length(msg);
        }
    }
    // Non-JSON / non-enveloped body (some gateways): last-resort marker scan.
    marks_input_length(body)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::*;
    use crate::openai_compat::OpenAiCompat;

    /// One-shot loopback server replaying `status`/`body` verbatim (real
    /// captured bytes, no request-content branching) — mirrors the adapter's
    /// own fixture harness so the guard runs against real provider bytes.
    fn spawn_fixture_server(status: u16, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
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
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                len = body.len(),
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        });
        format!("http://{addr}")
    }

    /// Multi-request sibling of [`spawn_fixture_server`]: loops `accept`, replaying
    /// the SAME `status`/`body` bytes to EVERY connection with NO request-content
    /// branching. Byte-replay only (a faithful real-data provider, not a
    /// behavioral fake of provider length semantics — HYLLA no-behavioral-mocks
    /// rule), so it can back the bisect recursion, which issues one request per
    /// sub-batch (batch → halves → singletons).
    fn spawn_repeating_fixture_server(status: u16, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            // Serve until the client hangs up / test ends; each connection gets
            // the identical bytes regardless of what was posted.
            while let Ok((stream, _)) = listener.accept() {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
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
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                    len = body.len(),
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{addr}")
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
        let adapter = OpenAiCompat::new(base_url, "text-embedding-3-small");
        // Cap huge + counter 0 → nothing rejected pre-flight; the provider is the
        // sole arbiter and rejects the whole batch on length.
        let cfg = GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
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
                margin: 10
            }
            .effective_cap(),
            90
        );
        assert_eq!(
            GuardConfig {
                max_input_tokens: 8,
                margin: 20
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

    #[tokio::test]
    async fn preflight_rejects_over_cap_and_preserves_index_of_siblings() {
        // Fixture returns exactly 2 vectors; craft 3 inputs where input[1] is
        // over-cap so exactly 2 (indices 0,2) are sent → count matches fixture.
        let fixture = include_str!("../tests/fixtures/embeddings_response.json");
        let base_url = spawn_fixture_server(200, fixture.as_bytes().to_vec());
        let adapter = OpenAiCompat::new(base_url, "qwen3-embedding:8b");
        let cfg = GuardConfig {
            max_input_tokens: 10,
            margin: 0,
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
        let adapter = OpenAiCompat::new("http://127.0.0.1:0", "qwen3-embedding:8b");
        let cfg = GuardConfig {
            max_input_tokens: 5,
            margin: 5,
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
        let adapter = OpenAiCompat::new(base_url, "text-embedding-3-small");
        let long = "tokenization ".repeat(20); // many BPE tokens, > cap 5
        let refs: Vec<&str> = vec!["hi", long.as_str()];
        let cfg = GuardConfig {
            max_input_tokens: 5,
            margin: 0,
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
        let adapter = OpenAiCompat::new("http://127.0.0.1:0", "m");
        let cfg = GuardConfig {
            max_input_tokens: 100,
            margin: 0,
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
        let adapter = OpenAiCompat::new(base_url, "m");
        let cfg = GuardConfig {
            max_input_tokens: 100,
            margin: 0,
        };
        let err = guard_embed(&adapter, &["ok"], &cfg, |s| s.len())
            .await
            .expect_err("500 must propagate");
        assert!(matches!(err, LlmError::Status { status: 500, .. }));
    }

    /// Env-gated live bisect against the REAL OpenAI embeddings API (DL-41: OUR
    /// embeddings tests hit the OpenAI API, NEVER Ollama). Bearer auth is wired
    /// ([`OpenAiCompat::with_api_key`]), so this exercises the authed hosted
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
        let adapter = OpenAiCompat::with_api_key(url, model, api_key);
        // Cap 0 disables pre-flight rejection (nothing is ≤0 unless empty), so
        // the provider itself must reject the long input via the bisect path.
        let cfg = GuardConfig {
            max_input_tokens: 1,
            margin: 1,
        };
        let long = "word ".repeat(200_000);
        let inputs = ["hello", long.as_str(), "world"];
        // Pre-flight would reject all at cap 0; use a counter that returns 0 so
        // everything is "sendable" and the provider is the sole arbiter.
        let out = match guard_embed(&adapter, &inputs, &cfg, |_| 0).await {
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
                | LlmError::Prompt(_)
                | LlmError::UnknownTokenizer { .. }),
            ) => panic!("live embed against {endpoint} failed with a NON-transport error: {e}"),
        };
        assert_eq!(out.len(), 3);
        assert!(matches!(out[0], EmbedOutcome::Embedded(_)));
        // Provider-isolated → no authoritative local count (finding Em2-5#5).
        assert!(matches!(out[1], EmbedOutcome::TooLong { tokens: None, .. }));
        assert!(matches!(out[2], EmbedOutcome::Embedded(_)));
    }
}
