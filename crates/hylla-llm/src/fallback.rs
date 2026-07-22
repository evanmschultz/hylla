//! §6.3.2 over-cap embedding FALLBACK: the typed, REPORTED record
//! ([`FallbackEvent`]) + the §6.3.2.3 phase matrix ([`resolve_fallback`]).
//!
//! Why: [`crate::guard::guard_embed`] proves an input is over-cap and yields a
//! typed `TooLong` slot — but WHAT happens to that input (resummarize, split,
//! terminal reject) is a per-PHASE decision, and every fired fallback must be
//! SURFACED, never silently swallowed (§1.1.22 NO SILENT CAPS). This module
//! supplies both halves the consumer wiring needs:
//!   1. [`resolve_fallback`] — the phase matrix: given the embedding phase
//!      (content vs summary) + the configured policy token + the attempt count,
//!      it returns the legal [`FallbackAction`] or a TYPED invalidity error
//!      (`resummarize` is meaningless for a raw-content embedding).
//!   2. [`FallbackEvent`] — the durable, reportable record a consumer emits for
//!      each over-cap item so a run report / MCP output carries it verbatim.
//!
//! Config boundary: this crate takes NO `hylla-config` dependency (same
//! rationale as `token_counter.rs`), so the policy DOMAIN is re-declared here as
//! [`FallbackPolicy`] and bridged to `hylla_config::FallbackPolicy` by the
//! wiring caller via the shared canonical tokens (`as_str`/`from_token`). The
//! [`FallbackEvent::policy`] field is therefore a plain `String` token the
//! caller stamps at construction (`FallbackPolicy::as_str()`), never a config
//! type leaking across the seam.

use thiserror::Error;

/// Which embedding phase an over-cap item fell in (§6.3.2.3).
///
/// Load-bearing because it gates policy validity: `resummarize` regenerates a
/// shorter SUMMARY and is nonsensical for a raw-CONTENT embedding, so the phase
/// is what makes `content + resummarize` a typed error rather than a coercion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackField {
    /// Raw content embedding — may only `split` or `reject` on over-cap.
    Content,
    /// Grounded-summary embedding — may `resummarize` (bounded), `split`, or
    /// `reject`.
    Summary,
}

/// The §6.3.2.3-resolved action for one over-cap item — the [`FallbackEvent`]
/// `outcome`. Terminal states (`Reject`) are still REPORTED, never a silent drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackAction {
    /// Regenerate a shorter summary targeting the effective cap; `attempt` is
    /// the 1-based try this resolution authorizes (bounded by
    /// [`MAX_RESUMMARIZE_ATTEMPTS`] before it becomes [`Self::Reject`]).
    Resummarize {
        /// 1-based resummarize attempt this action authorizes.
        attempt: u8,
    },
    /// Split the node into sub-cap semantic fragments (§6.10).
    Split,
    /// Terminal: persist an `embedding_rejected` flag, reported — the over-cap
    /// item is neither embedded nor silently discarded.
    Reject,
}

/// Config-free mirror of `hylla_config::FallbackPolicy`'s domain (§6.3.2).
///
/// Re-declared here because `hylla-llm` deliberately does NOT depend on
/// `hylla-config` (token_counter.rs rationale); the wiring caller bridges the
/// two via the shared canonical tokens, so the vocabulary stays single — only
/// its Rust type differs per crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackPolicy {
    /// Regenerate a shorter summary (summary phase only).
    Resummarize,
    /// Split into fragments.
    Split,
    /// Terminal reject.
    Reject,
}

impl FallbackPolicy {
    /// Parse a canonical policy token (case-SENSITIVE — the token is the
    /// normalized form `hylla_config::FallbackPolicy::as_str()` already
    /// produced, never raw user text), `None` for anything outside the domain
    /// so the caller fails loud rather than defaulting.
    #[must_use]
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "resummarize" => Some(Self::Resummarize),
            "split" => Some(Self::Split),
            "reject" => Some(Self::Reject),
            _ => None,
        }
    }

    /// The canonical lowercase token — byte-identical to
    /// `hylla_config::FallbackPolicy::as_str()`, so an event's `policy` string
    /// round-trips across the config/llm seam.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resummarize => "resummarize",
            Self::Split => "split",
            Self::Reject => "reject",
        }
    }
}

/// Max resummarize retries before the summary phase falls to terminal
/// [`FallbackAction::Reject`] (§6.3.2.3): a summary STILL over-cap after two
/// shorter regenerations is rejected, never retried unbounded — an unbounded
/// resummarize loop is the silent-cost class the bound forbids.
pub const MAX_RESUMMARIZE_ATTEMPTS: u8 = 2;

/// §6.3.2.3 phase-matrix resolution errors — typed so a caller branches on the
/// invalidity kind, never string-matches a message.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FallbackMatrixError {
    /// `resummarize` was configured for a CONTENT embedding. Content has no
    /// summary to regenerate, so this is a config/phase mismatch surfaced loud,
    /// never silently downgraded to split/reject.
    #[error(
        "fallback policy `resummarize` is invalid for the content-embedding phase (§6.3.2.3): \
         content over-cap must `split` or `reject` (no summary to regenerate)"
    )]
    ResummarizeInvalidForContent,
    /// The policy token was outside the canonical domain. Fail-loud rather than
    /// guessing — an unknown token means a config-vocabulary drift the operator
    /// must fix.
    #[error("unknown fallback policy token `{0}` (expected resummarize|split|reject)")]
    UnknownPolicy(String),
    /// `attempt` was `0`. The attempt counter is 1-BASED (the first try is
    /// attempt 1 — see [`FallbackAction::Resummarize::attempt`]), so `0` is
    /// outside the domain. Surfaced loud rather than silently treated as "try 1"
    /// or "already past the bound": a caller that threads a mis-initialized
    /// 0-based counter would otherwise mis-resolve the terminal-reject boundary
    /// (finding S5 — the bound is only meaningful against a 1-based attempt).
    #[error("resummarize attempt must be ≥ 1 (the counter is 1-based); got 0")]
    AttemptBelowOne,
}

/// Resolve the §6.3.2.3 fallback action for one over-cap item.
///
/// `policy_token` is a canonical token (`FallbackPolicy::as_str()`); it is
/// PARSED to the typed [`FallbackPolicy`] first, then the decision branches on
/// the typed `(field, policy)` tuple — this is parse-then-branch-typed, NOT the
/// forbidden freeform string-match on messages.
///
/// Matrix (§6.3.2.3):
/// - `content + resummarize` → [`FallbackMatrixError::ResummarizeInvalidForContent`].
/// - `_ + split` → [`FallbackAction::Split`]; `_ + reject` → [`FallbackAction::Reject`].
/// - `summary + resummarize` → [`FallbackAction::Resummarize`] while
///   `attempt ≤ MAX_RESUMMARIZE_ATTEMPTS`, else terminal [`FallbackAction::Reject`].
///
/// `attempt` is 1-based; `0` is a typed [`FallbackMatrixError::AttemptBelowOne`]
/// (fail-loud, never coerced to a try number) so the terminal-reject boundary is
/// always measured against a well-formed 1-based counter.
///
/// # Errors
/// See [`FallbackMatrixError`].
pub fn resolve_fallback(
    field: FallbackField,
    policy_token: &str,
    attempt: u8,
) -> Result<FallbackAction, FallbackMatrixError> {
    if attempt == 0 {
        // 1-based domain (finding S5): reject `0` for EVERY policy — the counter
        // is out of domain regardless of which arm consumes it, so fail loud here
        // rather than let split/reject silently accept a malformed attempt.
        return Err(FallbackMatrixError::AttemptBelowOne);
    }
    let policy = FallbackPolicy::from_token(policy_token)
        .ok_or_else(|| FallbackMatrixError::UnknownPolicy(policy_token.to_owned()))?;
    match (field, policy) {
        (FallbackField::Content, FallbackPolicy::Resummarize) => {
            Err(FallbackMatrixError::ResummarizeInvalidForContent)
        }
        (_, FallbackPolicy::Split) => Ok(FallbackAction::Split),
        (_, FallbackPolicy::Reject) => Ok(FallbackAction::Reject),
        (FallbackField::Summary, FallbackPolicy::Resummarize) => {
            if attempt > MAX_RESUMMARIZE_ATTEMPTS {
                // Bound reached: terminal reject, still reported.
                Ok(FallbackAction::Reject)
            } else {
                Ok(FallbackAction::Resummarize { attempt })
            }
        }
    }
}

/// A REPORTED over-cap embedding fallback (§6.3.2, §1.1.22 NO SILENT CAPS).
///
/// One is emitted per over-cap item so a run report / MCP output carries the
/// full provenance verbatim — WHICH node, WHICH phase/model, the diagnostic
/// token count (or `None` when the provider isolated it — no fabricated count,
/// mirroring [`crate::guard::EmbedOutcome::TooLong`]), the effective cap, the
/// configured policy token, the resolved action, and the caller's run id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackEvent {
    /// Identity of the over-cap node (e.g. a concept slug).
    pub node: String,
    /// The embedding phase this item fell in.
    pub field: FallbackField,
    /// The embedding model id the cap was enforced for.
    pub model: String,
    /// Diagnostic token count: `Some` iff pre-flight rejected (local counter
    /// estimate), `None` when the provider isolated the offender (no
    /// authoritative local count — never a fabricated number). Diagnostic only;
    /// the authoritative over-cap signal is the slot + [`Self::cap`].
    ///
    /// `u64` (finding S6): the guard's count is a `usize`, so a lossless
    /// `usize → u64` widening carries the REAL number verbatim on Hylla's 64-bit
    /// targets. A narrowing `u32` clamp would fabricate `u32::MAX` for a
    /// pathologically large count — a silent data cap the §1.1.22 posture
    /// forbids on the very field that exists to report the over-cap honestly.
    pub tokens: Option<u64>,
    /// The effective cap in force (`max_input_tokens − margin`).
    pub cap: usize,
    /// Canonical fallback-policy token (`FallbackPolicy::as_str()`), stamped by
    /// the caller so no config type crosses this crate's boundary.
    pub policy: String,
    /// The §6.3.2.3-resolved action for this item.
    pub outcome: FallbackAction,
    /// Caller-supplied run/pass correlation id (a `String`; this crate takes no
    /// `uuid` dependency — id minting is the caller's job).
    pub run_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_resummarize_is_bounded_then_falls_to_terminal_reject() {
        // §6.3.2.3: attempts 1..=MAX resummarize; the first attempt PAST the
        // bound is terminal reject (never an unbounded retry loop).
        assert_eq!(
            resolve_fallback(FallbackField::Summary, "resummarize", 1),
            Ok(FallbackAction::Resummarize { attempt: 1 })
        );
        assert_eq!(
            resolve_fallback(
                FallbackField::Summary,
                "resummarize",
                MAX_RESUMMARIZE_ATTEMPTS
            ),
            Ok(FallbackAction::Resummarize {
                attempt: MAX_RESUMMARIZE_ATTEMPTS
            })
        );
        assert_eq!(
            resolve_fallback(
                FallbackField::Summary,
                "resummarize",
                MAX_RESUMMARIZE_ATTEMPTS + 1
            ),
            Ok(FallbackAction::Reject)
        );
    }

    #[test]
    fn attempt_zero_is_a_loud_typed_error_for_every_policy() {
        // Finding S5: the attempt counter is 1-based, so `0` is out of domain
        // and must fail loud — for the summary/resummarize arm that consumes it
        // AND for split/reject where it is ignored (a malformed counter is a
        // caller bug regardless of which arm runs). Never coerced to "try 1".
        for (field, policy) in [
            (FallbackField::Summary, "resummarize"),
            (FallbackField::Content, "split"),
            (FallbackField::Summary, "reject"),
        ] {
            assert_eq!(
                resolve_fallback(field, policy, 0),
                Err(FallbackMatrixError::AttemptBelowOne),
                "attempt 0 must be rejected for {field:?}+{policy}"
            );
        }
    }

    #[test]
    fn content_resummarize_is_a_typed_invalidity_never_a_coercion() {
        assert_eq!(
            resolve_fallback(FallbackField::Content, "resummarize", 1),
            Err(FallbackMatrixError::ResummarizeInvalidForContent)
        );
    }

    #[test]
    fn split_and_reject_are_legal_in_both_phases() {
        for field in [FallbackField::Content, FallbackField::Summary] {
            assert_eq!(
                resolve_fallback(field, "split", 1),
                Ok(FallbackAction::Split)
            );
            assert_eq!(
                resolve_fallback(field, "reject", 9),
                Ok(FallbackAction::Reject)
            );
        }
    }

    #[test]
    fn unknown_policy_token_is_a_loud_typed_error() {
        let err = resolve_fallback(FallbackField::Summary, "truncate", 1).unwrap_err();
        assert_eq!(
            err,
            FallbackMatrixError::UnknownPolicy("truncate".to_owned())
        );
    }

    #[test]
    fn policy_token_round_trips_and_matches_the_canonical_vocabulary() {
        for p in [
            FallbackPolicy::Resummarize,
            FallbackPolicy::Split,
            FallbackPolicy::Reject,
        ] {
            assert_eq!(FallbackPolicy::from_token(p.as_str()), Some(p));
        }
        assert_eq!(FallbackPolicy::from_token("nope"), None);
    }
}
