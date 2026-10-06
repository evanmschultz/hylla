//! Settings boundary (unit H8) — the typed wiring seam between `hylla-harness` and
//! `hylla-settings`, with NO crate dependency in either direction.
//!
//! ## Ownership split
//!
//! - **`hylla-harness` (here) owns [`HarnessProfile`](crate::profile::HarnessProfile)**: the
//!   Rust type, its `#[serde(deny_unknown_fields)]` shape, and structural validation
//!   ([`HarnessProfile::validate`](crate::profile::HarnessProfile::validate)).
//! - **`hylla-settings` owns the table**: the `settings.db` relational schema — relational
//!   SQLite, NOT a KV blob — that persists one row per harness tuple, plus
//!   CRUD/query access to it. `hylla-settings` never imports this crate's types; `hylla-harness`
//!   never imports `hylla-settings`' schema/row types.
//! - **Neither crate reads `std::env`.** `hylla-config` is the sole env authority (workspace
//!   invariant); a caller sitting above both (the wiring layer — a binary, service, or a thin
//!   glue module in a higher crate) resolves env once and injects the result into
//!   [`HarnessProfile::env`](crate::profile::HarnessProfile::env) before persisting or spawning.
//!
//! ## Why serde, not a shared struct
//!
//! `hylla-settings`' table stores composite fields (`env{}`, `config_dir+mcp_seed`, `api{}`) as
//! nested columns; the wiring layer never hand-maps field-by-field. Instead it round-trips a
//! whole [`HarnessProfile`] through `serde_json::Value` — the SAME `Serialize`/`Deserialize`
//! impl the profile already carries for its own byte-stable round-trip test
//! (`profile::tests::serde_round_trip_is_byte_stable`). [`to_settings_json`] and
//! [`from_settings_json`] are that seam's canonical entry points: any wiring code (in a bin,
//! service, or higher crate) converts through these two functions rather than re-deriving
//! `serde_json::to_value`/`from_value` ad hoc at each call site.
//!
//! No dependency crosses the boundary: this module depends only on `serde_json` (already a
//! direct dep) and [`crate::profile`]. `hylla-settings` depends on `serde`/`serde_json` too, but
//! never on `hylla-harness` — a `cargo tree -p hylla-harness` audit asserts zero `hylla-settings`
//! or `hylla-config` edges (H8 acceptance).
//!
//! # Example
//!
//! ```
//! use hylla_harness::profile::{ApiConfig, AuthMode, ConfigSeed, HarnessProfile, OutputMode};
//! use hylla_harness::settings_boundary::{from_settings_json, to_settings_json};
//!
//! // Wiring layer: build a profile and serialize it to the JSON shape a hylla-settings row
//! // would carry in its harness-tuple column(s).
//! let profile = HarnessProfile {
//!     prefix: Vec::new(),
//!     cmd: "claude".to_string(),
//!     headless_cmd: Vec::new(),
//!     args: vec!["-p".to_string()],
//!     env: Default::default(),
//!     cwd: None,
//!     config_seed: ConfigSeed {
//!         config_dir: "claude".into(),
//!         mcp_seed: serde_json::json!({ "mcpServers": {} }),
//!     },
//!     output_mode: OutputMode::ClaudeJson,
//!     timeout_ms: 300_000,
//!     api: ApiConfig {
//!         auth_mode: AuthMode::Subscription,
//!         key_env_var: String::new(),
//!         base_url: None,
//!     },
//! };
//! let row_json = to_settings_json(&profile);
//!
//! // ... hylla-settings persists `row_json` into settings.db; later a read comes back ...
//! let restored = from_settings_json(row_json).expect("stored profile JSON must deserialize");
//!
//! assert_eq!(profile, restored);
//! restored.validate().expect("round-tripped profile stays structurally valid");
//! ```

use serde_json::Value;

use crate::profile::HarnessProfile;

/// Serializes a [`HarnessProfile`] to the `serde_json::Value` shape `hylla-settings` persists
/// into its harness-tuple table row(s) (INV-204's declared tuple).
///
/// Pure typed serde — no I/O, no env read, no validation side effect. Callers that need a
/// structurally-valid row should call
/// [`HarnessProfile::validate`](crate::profile::HarnessProfile::validate) before persisting;
/// this fn does not call it implicitly (serialization and validation are separate concerns).
#[must_use]
pub fn to_settings_json(profile: &HarnessProfile) -> Value {
    // `serde_json::to_value` on an owned-field struct with only String/Vec/Map/Option/enum
    // leaves cannot fail (no non-string map keys, no NaN floats) — infallible in practice, but
    // the underlying API is fallible, so unwrap here is deliberate, not swallowed.
    serde_json::to_value(profile).expect("HarnessProfile always serializes to JSON")
}

/// Deserializes a [`HarnessProfile`] back out of the `serde_json::Value` shape read from a
/// `hylla-settings` row. Fails loud (typed [`serde_json::Error`]) on any structural mismatch —
/// unknown field, missing field, or wrong-shaped enum tag — never silently coerces or defaults
/// a partial row.
///
/// # Errors
///
/// Returns [`serde_json::Error`] when `row_json` does not match [`HarnessProfile`]'s
/// `#[serde(deny_unknown_fields)]` shape.
pub fn from_settings_json(row_json: Value) -> Result<HarnessProfile, serde_json::Error> {
    serde_json::from_value(row_json)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::profile::{ApiConfig, AuthMode, ConfigSeed, OutputMode};

    /// One profile per auth mode and output mode, so every enum tag round-trips.
    fn profiles() -> Vec<HarnessProfile> {
        let base = HarnessProfile {
            prefix: Vec::new(),
            cmd: "claude".to_string(),
            headless_cmd: vec!["-p".to_string()],
            args: vec!["--model=m".to_string()],
            env: BTreeMap::new(),
            cwd: None,
            config_seed: ConfigSeed {
                config_dir: Utf8PathBuf::new(),
                mcp_seed: serde_json::json!({ "mcpServers": {} }),
            },
            output_mode: OutputMode::ClaudeJson,
            timeout_ms: 300_000,
            api: ApiConfig {
                auth_mode: AuthMode::Subscription,
                key_env_var: String::new(),
                base_url: None,
            },
        };
        vec![
            base.clone(),
            HarnessProfile {
                output_mode: OutputMode::CodexJsonl,
                ..base.clone()
            },
            HarnessProfile {
                output_mode: OutputMode::Text,
                api: ApiConfig {
                    auth_mode: AuthMode::ApiKey,
                    key_env_var: "OPENROUTER_API_KEY".to_string(),
                    base_url: Some("https://openrouter.ai/api/v1".parse().expect("url")),
                },
                ..base.clone()
            },
            HarnessProfile {
                api: ApiConfig {
                    auth_mode: AuthMode::None,
                    key_env_var: String::new(),
                    base_url: None,
                },
                ..base
            },
        ]
    }

    fn sample() -> HarnessProfile {
        profiles().remove(0)
    }

    #[test]
    fn round_trips_every_auth_and_output_mode() {
        for profile in profiles() {
            let row = to_settings_json(&profile);
            let restored = from_settings_json(row).expect("profile round-trips");
            assert_eq!(restored, profile);
        }
    }

    #[test]
    fn rejects_unknown_field_fail_loud() {
        let mut row = to_settings_json(&sample());
        row.as_object_mut()
            .unwrap()
            .insert("not_a_real_field".to_string(), serde_json::json!(true));
        let err = from_settings_json(row).unwrap_err();
        assert!(
            err.to_string().contains("unknown field"),
            "expected unknown-field serde error, got: {err}"
        );
    }

    #[test]
    fn rejects_missing_field_fail_loud() {
        let mut row = to_settings_json(&sample());
        row.as_object_mut().unwrap().remove("timeout_ms");
        let err = from_settings_json(row);
        assert!(err.is_err(), "missing required field must fail to parse");
    }

    /// F1 guard: a resolved API-key VALUE placed in the spawn-time `env` map must
    /// never reach the persisted `settings.db` row. `to_settings_json` is THE
    /// persist path (`hylla-settings` writes exactly this `Value`); `env` is
    /// `#[serde(skip)]`, so the secret cannot be serialized. Also asserts no
    /// `env` object is present at all (INV-205: names persist, values never do).
    #[test]
    fn to_settings_json_never_carries_a_resolved_secret_env_value() {
        const SECRET: &str = "sk-ant-persist-path-secret";
        let mut profile = sample();
        // Exactly what an adapter/caller injects before spawn.
        profile
            .env
            .insert("ANTHROPIC_API_KEY".to_string(), SECRET.to_string());

        let row = to_settings_json(&profile);
        let serialized = row.to_string();
        assert!(
            !serialized.contains(SECRET),
            "secret value leaked into the persisted settings.db row: {serialized}"
        );
        assert!(
            row.get("env").is_none(),
            "persisted row must carry no env map (name-only persistence): {serialized}"
        );
    }
}
