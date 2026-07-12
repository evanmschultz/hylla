//! Typed errors for `settings.db` operations.
//!
//! `thiserror`-derived, library-grade (no `anyhow`): callers branch on the
//! variant, never string-match. Driver/JSON/time failures wrap their source;
//! domain failures (`PromptNotFound`, `UnsupportedSchemaVersion`,
//! `InvalidTimeout`, `CorruptRow`) carry the context needed to act.

use thiserror::Error;

/// Everything a `settings.db` repo call can fail with.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// `prompt_get(node_type, action)` found no row. There is deliberately NO
    /// generic fallback template (HYLLA.md §1: "missing type = fail-loud"), so
    /// a miss is a hard, typed error carrying the exact lookup key — never a
    /// silently-substituted default the caller could mistake for a real hit.
    #[error("no prompt template registered for node_type={node_type:?} action={action:?}")]
    PromptNotFound {
        /// The node type half of the missing `(node_type, action)` key.
        node_type: String,
        /// The action half of the missing `(node_type, action)` key.
        action: String,
    },

    /// The opened database's `PRAGMA user_version` is newer than this build
    /// knows how to read. Refusing loudly (rather than reading a v(N+1) file
    /// through v(N) code) prevents silent misinterpretation of columns a
    /// future migration added or reshaped.
    #[error("settings.db schema version {found} is newer than supported version {supported}")]
    UnsupportedSchemaVersion {
        /// The `user_version` actually found in the file.
        found: i64,
        /// The highest version this build's migrations produce.
        supported: i64,
    },

    /// A harness profile carried `timeout_ms == 0`. Rejected before any write
    /// (fail-loud, ahead of the DB `CHECK(timeout_ms > 0)`) so the typed API
    /// never lets a zero-timeout — which would mean "run forever / never time
    /// out" — reach storage.
    #[error("harness profile {prefix:?} has timeout_ms=0 (must be > 0)")]
    InvalidTimeout {
        /// The offending profile's prefix.
        prefix: String,
    },

    /// A row read back from storage could not be reconstructed into a valid
    /// domain value (unparseable timestamp, unknown enum discriminant, JSON
    /// column that failed to reconstruct). This crate is the sole writer of
    /// every such column, so this signals real corruption — surfaced loudly,
    /// never coerced to a default.
    #[error("stored row failed to reconstruct a valid value: {0}")]
    CorruptRow(String),

    /// An underlying libsql driver failure (SQL, IO, or a `CHECK`/constraint
    /// violation — e.g. `json_valid` rejecting a malformed `definition`).
    #[error("settings.db backend error: {0}")]
    Backend(#[from] libsql::Error),

    /// A JSON column (`value`, `args`, `env`, `mcp_seed`, `definition`) failed
    /// to (de)serialize.
    #[error("failed to (de)serialize a settings.db JSON column: {0}")]
    Json(#[from] serde_json::Error),
}

impl SettingsError {
    /// Wraps a timestamp-format failure as [`SettingsError::CorruptRow`] on the
    /// write path (formatting `now()` to RFC 3339 cannot realistically fail,
    /// but the fallible API is surfaced rather than `unwrap`-panicked).
    pub(crate) fn time_format(e: time::error::Format) -> Self {
        Self::CorruptRow(format!("failed to format timestamp: {e}"))
    }

    /// Wraps a stored-timestamp parse failure as [`SettingsError::CorruptRow`]
    /// on the read path.
    pub(crate) fn time_parse(e: time::error::Parse) -> Self {
        Self::CorruptRow(format!("failed to parse stored timestamp: {e}"))
    }
}
