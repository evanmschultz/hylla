//! Tauri trust commands: the authority surface over `settings.db`'s
//! `trusted_paths` gate (WAVE2 T4a).
//!
//! Thin `#[tauri::command]` wrappers that (de)serialize wire strings for the
//! serde-less [`TrustKind`] / [`TrustDecision`] library enums and delegate ALL
//! coverage semantics to [`SettingsDb::trust_check`] / [`SettingsDb::trust_set`]
//! / [`SettingsDb::trust_list`]. This shim re-implements NONE of the
//! longest-ancestor / case-asymmetry matching (DL-12) — a deeper `denied`
//! beating a shallower `trusted`, NFC/fold rules, root/relative rejection all
//! live in `hylla-settings` and pass straight through.
//!
//! WHY strings on the wire: `TrustKind`/`TrustDecision` are plain enums with no
//! serde, and the React trust popup speaks JSON. A lexical wire mapping keeps
//! the enums serde-free AND fails loud on any unknown token — an unrecognized
//! kind/decision is a typed IPC `Err`, NEVER a silent default-coerce (HYLLA.md
//! §3 fail-loud). `decision = "unknown"` on a `set` is rejected too: `Unknown`
//! is a lookup-only sentinel the crate refuses to store
//! ([`hylla_settings::SettingsError::UnknownTrustDecision`]).
//!
//! Each command borrows the app's open `settings.db` via
//! [`crate::hylla::HyllaState::settings`]; the plain `*_impl` bodies take
//! `&SettingsDb` directly so they stay unit-testable against a real in-memory
//! db without booting Tauri.

use camino::Utf8PathBuf;
use hylla_settings::{SettingsDb, TrustDecision, TrustKind, TrustedPath};
use tauri::State;

use crate::hylla::HyllaState;

/// One `trusted_paths` row projected for the wire: all-string fields the React
/// trust list renders directly.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrustEntryWire {
    /// Canonical-absolute stored path.
    pub path: String,
    /// Coverage kind wire token (`dir` / `repo`).
    pub kind: String,
    /// Stored decision wire token (`trusted` / `denied`; never `unknown`).
    pub decision: String,
    /// When the decision was recorded — RFC 3339 UTC (`YYYY-MM-DDThh:mm:ssZ`),
    /// the ONE machine-parseable timestamp form (`new Date(s)` on the React
    /// side). See [`decided_at_rfc3339`] for WHY the shim re-emits it rather
    /// than `time`'s `Display`.
    pub decided_at: String,
}

/// The wire form of a `trust_list`: the projected rows PLUS the crate's
/// truncation flag.
///
/// WHY carry `truncated` to the wire (SPEC §1.1.22, NO SILENT CAPS): the
/// underlying [`hylla_settings::Listing`] reports whether an explicit `limit`
/// cut off rows that otherwise exist. Returning a bare `Vec` would drop that —
/// when the stored count equals `limit` exactly, `items.len() == limit` is
/// indistinguishable from "more rows exist", so the FE could never render a
/// "more entries" affordance. The flag passes straight through instead.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TrustListWire {
    /// The projected rows, in `ORDER BY path` order, honoring any `limit`.
    pub items: Vec<TrustEntryWire>,
    /// `true` iff an explicit `limit` truncated rows that otherwise exist;
    /// always `false` for a limit-less (fully drained) list.
    pub truncated: bool,
}

/// Wire token for a [`TrustKind`]. Mirrors the crate's on-disk tokens so the FE
/// and DB speak one vocabulary.
fn kind_to_wire(kind: TrustKind) -> &'static str {
    match kind {
        TrustKind::Dir => "dir",
        TrustKind::Repo => "repo",
    }
}

/// Parses a [`TrustKind`] wire token; an unknown token is a typed IPC error
/// (fail-loud — never coerced to a default kind).
fn kind_from_wire(s: &str) -> Result<TrustKind, String> {
    match s {
        "dir" => Ok(TrustKind::Dir),
        "repo" => Ok(TrustKind::Repo),
        other => Err(format!(
            "unknown trust kind {other:?} (expected \"dir\" or \"repo\")"
        )),
    }
}

/// Wire token for a [`TrustDecision`], including the lookup-only `unknown`
/// sentinel `trust_check` can return.
fn decision_to_wire(decision: TrustDecision) -> &'static str {
    match decision {
        TrustDecision::Trusted => "trusted",
        TrustDecision::Denied => "denied",
        TrustDecision::Unknown => "unknown",
    }
}

/// Parses a [`TrustDecision`] wire token. All three tokens parse; passing the
/// resulting `Unknown` to [`SettingsDb::trust_set`] is rejected BY THE CRATE
/// (`UnknownTrustDecision`) — kept as the single source of that rule rather
/// than duplicating it here. An unrecognized token is a typed IPC error
/// (fail-loud — never default-coerced).
fn decision_from_wire(s: &str) -> Result<TrustDecision, String> {
    match s {
        "trusted" => Ok(TrustDecision::Trusted),
        "denied" => Ok(TrustDecision::Denied),
        "unknown" => Ok(TrustDecision::Unknown),
        other => Err(format!(
            "unknown trust decision {other:?} (expected \"trusted\", \"denied\", or \"unknown\")"
        )),
    }
}

/// Formats the stored decision timestamp as RFC 3339 UTC
/// (`YYYY-MM-DDThh:mm:ssZ`).
///
/// WHY hand-format: `TrustedPath::decided_at` is a `time::OffsetDateTime`, but
/// `time` is only a TRANSITIVE dep here (no direct dep = can't name its
/// `Rfc3339` well-known formatter, and adding one is orch-only). `Display`
/// emits `2026-07-13 18:04:00.0 +00:00:00` — a form `new Date(..)`/`Date.parse`
/// reject as `Invalid Date`. The crate stores RFC 3339 (always UTC `Z`, via
/// `now_rfc3339`), so re-composing it from the inherent accessors is exact.
/// Sub-second precision is dropped (RFC 3339 permits it) — this is a display
/// timestamp, not an ordering key.
fn decided_at_rfc3339(tp: &TrustedPath) -> String {
    let dt = tp.decided_at;
    // `u8::from(Month)` maps January..=December to 1..=12 (time's documented
    // repr); every other accessor is an inherent method needing no import.
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
    )
}

/// Projects a [`TrustedPath`] row to its wire form.
fn to_wire_entry(tp: TrustedPath) -> TrustEntryWire {
    let decided_at = decided_at_rfc3339(&tp);
    TrustEntryWire {
        path: tp.path.into_string(),
        kind: kind_to_wire(tp.kind).to_string(),
        decision: decision_to_wire(tp.decision).to_string(),
        decided_at,
    }
}

/// Tauri-free core of [`hylla_trust_check`]: takes `&SettingsDb` directly so it
/// is unit-testable against a real in-memory db without booting Tauri.
async fn trust_check_impl(settings: &SettingsDb, path: String) -> Result<String, String> {
    let decision = settings
        .trust_check(Utf8PathBuf::from(path))
        .await
        .map_err(|e| e.to_string())?;
    Ok(decision_to_wire(decision).to_string())
}

/// Resolves the effective trust decision for `path` (deepest stored
/// ancestor-or-equal wins; DL-12 semantics), returning a wire token
/// (`trusted` / `denied` / `unknown`). A miss = `unknown`, never coerced.
#[tauri::command]
pub async fn hylla_trust_check(
    state: State<'_, HyllaState>,
    path: String,
) -> Result<String, String> {
    trust_check_impl(state.settings(), path).await
}

/// Tauri-free core of [`hylla_trust_set`]: parses both wire tokens (fail-loud
/// on any unknown) before delegating the store. Unit-testable off-Tauri.
async fn trust_set_impl(
    settings: &SettingsDb,
    path: String,
    kind: String,
    decision: String,
) -> Result<(), String> {
    let kind = kind_from_wire(&kind)?;
    let decision = decision_from_wire(&decision)?;
    settings
        .trust_set(Utf8PathBuf::from(path), kind, decision)
        .await
        .map_err(|e| e.to_string())
}

/// Records `decision` for `path` with coverage `kind` (upsert on the canonical
/// path). `decision = "unknown"` is a typed error (the sentinel is not
/// storable); a relative/root path or unknown wire token also fails loud.
#[tauri::command]
pub async fn hylla_trust_set(
    state: State<'_, HyllaState>,
    path: String,
    kind: String,
    decision: String,
) -> Result<(), String> {
    trust_set_impl(state.settings(), path, kind, decision).await
}

/// Tauri-free core of [`hylla_trust_list`]: projects rows to the wire AND
/// forwards the crate's `truncated` flag verbatim (no silent cap). Off-Tauri
/// testable.
async fn trust_list_impl(
    settings: &SettingsDb,
    limit: Option<usize>,
) -> Result<TrustListWire, String> {
    let listing = settings
        .trust_list(limit)
        .await
        .map_err(|e| e.to_string())?;
    Ok(TrustListWire {
        items: listing.items.into_iter().map(to_wire_entry).collect(),
        truncated: listing.truncated,
    })
}

/// Lists trust decisions ordered by path (drain by default; an explicit `limit`
/// truncates — reported via [`TrustListWire::truncated`], NOT inferred from
/// length, per SPEC §1.1.22). Each entry carries its wire kind/decision +
/// RFC 3339 `decided_at` for the trust-management UI.
#[tauri::command]
pub async fn hylla_trust_list(
    state: State<'_, HyllaState>,
    limit: Option<usize>,
) -> Result<TrustListWire, String> {
    trust_list_impl(state.settings(), limit).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    /// Acceptance (1): a trusted `dir` covers a descendant (`trusted`), and a
    /// deeper `denied` beats the shallower `trusted` — the DL-12 longest-prefix
    /// rule passing THROUGH the shim untouched.
    #[tokio::test]
    async fn trusted_descendant_and_deeper_denied_wins() {
        let db = db().await;
        trust_set_impl(&db, "/w".into(), "dir".into(), "trusted".into())
            .await
            .expect("set trusted");
        trust_set_impl(&db, "/w/secret".into(), "repo".into(), "denied".into())
            .await
            .expect("set denied");

        assert_eq!(
            trust_check_impl(&db, "/w/a/b".into()).await.expect("chk"),
            "trusted"
        );
        // Deeper denied overrides the shallower trusted (DL-12).
        assert_eq!(
            trust_check_impl(&db, "/w/secret/x".into())
                .await
                .expect("chk"),
            "denied"
        );
    }

    /// Acceptance (2): no stored ancestor → `unknown`, never coerced to trusted.
    #[tokio::test]
    async fn miss_resolves_unknown() {
        let db = db().await;
        assert_eq!(
            trust_check_impl(&db, "/nothing/here".into())
                .await
                .expect("chk"),
            "unknown"
        );
    }

    /// Acceptance (3): list returns kind/decision/decided_at per row.
    #[tokio::test]
    async fn list_reports_kind_decision_decided_at() {
        let db = db().await;
        trust_set_impl(&db, "/r/repo".into(), "repo".into(), "trusted".into())
            .await
            .expect("set");

        let listing = trust_list_impl(&db, None).await.expect("list");
        assert!(!listing.truncated, "full drain never truncates");
        let rows = listing.items;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "/r/repo");
        assert_eq!(rows[0].kind, "repo");
        assert_eq!(rows[0].decision, "trusted");
        // RFC 3339 UTC, machine-parseable (JS `new Date(..)`): `...THH:MM:SSZ`.
        let ts = &rows[0].decided_at;
        assert!(!ts.is_empty(), "decided_at populated");
        assert!(ts.ends_with('Z'), "decided_at is UTC RFC 3339: {ts}");
        assert!(ts.contains('T'), "decided_at date/time separator: {ts}");
        assert!(
            !ts.contains(' '),
            "decided_at is not `time` Display form (no space): {ts}"
        );
    }

    /// Acceptance (3b): an explicit `limit` truncates AND reports it via the
    /// `truncated` flag (NOT inferred from length — SPEC §1.1.22); default
    /// drains fully with `truncated == false` (no silent cap).
    #[tokio::test]
    async fn list_limit_truncates_default_drains() {
        let db = db().await;
        for i in 0..4 {
            trust_set_impl(&db, format!("/p{i}"), "dir".into(), "trusted".into())
                .await
                .expect("set");
        }
        let all = trust_list_impl(&db, None).await.expect("all");
        assert_eq!(all.items.len(), 4);
        assert!(!all.truncated, "full drain reports no truncation");

        let capped = trust_list_impl(&db, Some(2)).await.expect("capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated, "limit that cut rows reports truncated");

        // Exact-fit limit: len == stored count, yet truncated MUST be false —
        // the flag disambiguates what a bare length cannot.
        let exact = trust_list_impl(&db, Some(4)).await.expect("exact");
        assert_eq!(exact.items.len(), 4);
        assert!(!exact.truncated, "limit == count is not a truncation");
    }

    /// Acceptance (4): `decision = "unknown"` on a set is a typed error (the
    /// sentinel is not storable) — delegated to the crate, not re-implemented.
    #[tokio::test]
    async fn set_unknown_decision_errors() {
        let db = db().await;
        let err = trust_set_impl(&db, "/x".into(), "dir".into(), "unknown".into())
            .await
            .expect_err("must reject unknown decision");
        assert!(!err.is_empty());
        // Nothing was stored.
        assert_eq!(
            trust_list_impl(&db, None).await.expect("list").items.len(),
            0
        );
    }

    /// Acceptance (4b): unknown wire tokens for kind OR decision fail loud —
    /// never default-coerced, and never reach the db.
    #[tokio::test]
    async fn invalid_wire_tokens_error_never_coerced() {
        let db = db().await;
        assert!(
            trust_set_impl(&db, "/x".into(), "bogus".into(), "trusted".into())
                .await
                .is_err(),
            "unknown kind token rejected"
        );
        assert!(
            trust_set_impl(&db, "/x".into(), "dir".into(), "maybe".into())
                .await
                .is_err(),
            "unknown decision token rejected"
        );
        assert_eq!(
            trust_list_impl(&db, None).await.expect("list").items.len(),
            0,
            "no bad-token row leaked into the db"
        );
    }

    /// A relative path is a typed error at every entry point (fail-loud — no
    /// `cwd` coercion), surfaced as a non-empty IPC string.
    #[tokio::test]
    async fn relative_path_errors_at_boundary() {
        let db = db().await;
        assert!(trust_check_impl(&db, "rel/path".into()).await.is_err());
        assert!(
            trust_set_impl(&db, "rel/path".into(), "dir".into(), "trusted".into())
                .await
                .is_err()
        );
    }
}
