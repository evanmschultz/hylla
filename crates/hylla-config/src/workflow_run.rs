//! Per-install workflow-run resource bounds: a shipped, operator-editable
//! definition plus the fail-loud resolver that turns it into concrete numbers.
//!
//! `SpawnerComposition` and `RunComposition` take every bound as a
//! caller-resolved declaration, and a caller had no channel to source one from.
//! This is that channel. Hylla compiles NO bound: the numbers live in
//! [`WORKFLOW_RUN_DEFAULTS_TOML`], a definition an operator may edit or replace,
//! and the resolver only reads the cascade. A compiled fallback would be
//! unoverridable by declaration and is forbidden even at the value we would pick.
//!
//! The hook replay seed is deliberately ABSENT. It is per-RUN: a per-install
//! value would pin every run to one seed and destroy byte-replay identity
//! between two runs that must differ.
//!
//! TWO GUARD RULES, and conflating them would refuse a real policy. A
//! concurrency or buffer bound is a RESOURCE CEILING — below one it schedules
//! nothing and `broadcast::channel` panics, so `< 1` is a refusal in every
//! layer. A retry number is a POLICY: `RetryPolicy::none()` is all zeros and the
//! engine supports it, so only a NEGATIVE retry number is refused.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY workflow-run numbers in the crate.
///
/// The three retry values mirror `hylla_workflow::RetryPolicy::default()` so a
/// fresh install behaves as the engine's own declared policy rather than as a
/// second, divergent opinion — including `max_retries = 0`, which is the "try
/// once" policy and not an unset value.
///
/// The ceilings are starting points, NOT measured optima: they bound one
/// install's concurrent harness spawns, concurrent scheduled steps, buffered live
/// events, and the wait on each route's upstream `tools/list` probe. Nothing here
/// was tuned against a workload, which is exactly why they are a definition an
/// operator edits rather than a constant we picked.
pub const WORKFLOW_RUN_DEFAULTS_TOML: &str = "\
[workflow.run]
spawn_concurrency = 4
step_concurrency = 8
emitter_capacity = 1024
max_retries = 0
base_backoff_ms = 50
max_backoff_ms = 5000
upstream_probe_ms = 10000
";

/// Cascade key for concurrent harness spawns.
pub const SPAWN_CONCURRENCY_KEY: &str = "workflow.run.spawn_concurrency";
/// Cascade key for concurrent scheduled steps.
pub const STEP_CONCURRENCY_KEY: &str = "workflow.run.step_concurrency";
/// Cascade key for the live-event broadcast buffer.
pub const EMITTER_CAPACITY_KEY: &str = "workflow.run.emitter_capacity";
/// Cascade key for extra attempts after the first.
pub const MAX_RETRIES_KEY: &str = "workflow.run.max_retries";
/// Cascade key for the first-retry backoff.
pub const BASE_BACKOFF_MS_KEY: &str = "workflow.run.base_backoff_ms";
/// Cascade key for the backoff ceiling.
pub const MAX_BACKOFF_MS_KEY: &str = "workflow.run.max_backoff_ms";
/// Cascade key for the per-route upstream `tools/list` probe ceiling.
pub const UPSTREAM_PROBE_MS_KEY: &str = "workflow.run.upstream_probe_ms";

/// The resolved run bounds, each paired with the layer that supplied it.
///
/// Widths mirror the consumers — `u32` for `RetryPolicy::max_retries`, `u64`
/// elsewhere — so mapping is mechanical and no `usize` platform width leaks
/// into the config layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRunBounds {
    /// Concurrent harness SPAWNS (`SpawnerComposition::spawn_concurrency`).
    pub spawn_concurrency: Resolved<u64>,
    /// Concurrent scheduled STEPS (`RunComposition::step_concurrency`).
    pub step_concurrency: Resolved<u64>,
    /// Buffered live events in the emitter's broadcast channel.
    pub emitter_capacity: Resolved<u64>,
    /// Extra attempts after the first; `0` = try once.
    pub max_retries: Resolved<u32>,
    /// First-retry backoff in ms.
    pub base_backoff_ms: Resolved<u64>,
    /// Ceiling on any single backoff sleep.
    pub max_backoff_ms: Resolved<u64>,
    /// Ceiling in ms on each wait of one route's upstream `tools/list` probe. A
    /// RESOURCE CEILING: zero would refuse every upstream, not wait forever.
    pub upstream_probe_ms: Resolved<u64>,
}

/// Resolve a RESOURCE CEILING: present, integral, and at least one.
///
/// Resolved as `i64` first so a zero or negative value is a keyed
/// [`ConfigError::InvalidCap`] naming which rule broke, rather than a generic
/// deserialize failure that hides it. Zero is never "unlimited" and never
/// coerced up to a working value (NO SILENT CAPS).
fn resolve_ceiling(cascade: &Cascade, key: &str) -> Result<Resolved<u64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    if raw.value < 1 {
        return Err(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        });
    }
    Ok(Resolved {
        // Positive i64 -> u64 is total and lossless.
        value: raw.value as u64,
        provenance: raw.provenance,
    })
}

/// Resolve a RETRY NUMBER: present, integral, and non-negative.
///
/// Zero passes: a no-retry policy is a real declaration the engine implements,
/// so refusing it would refuse a supported configuration. Only a negative value
/// is nonsense, and that is a keyed [`ConfigError::InvalidCap`].
fn resolve_retry_number(cascade: &Cascade, key: &str) -> Result<Resolved<u64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    if raw.value < 0 {
        return Err(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        });
    }
    Ok(Resolved {
        // Non-negative i64 -> u64 is total and lossless.
        value: raw.value as u64,
        provenance: raw.provenance,
    })
}

/// Resolve every workflow-run bound from `cascade`, fail-loud and
/// provenance-tracked.
///
/// # Errors
/// [`ConfigError::MissingKey`] for an undeclared bound (a binary that never
/// folded the definition into its cascade lands here), [`ConfigError::InvalidCap`]
/// for a ceiling below one or a negative retry number — including one that
/// overflows the engine's `u32` attempt counter, which would otherwise have to be
/// silently truncated — and [`ConfigError::Deserialize`] for a non-integer.
pub fn resolve_workflow_run_bounds(cascade: &Cascade) -> Result<WorkflowRunBounds, ConfigError> {
    let max_retries = resolve_retry_number(cascade, MAX_RETRIES_KEY)?;
    let attempts = u32::try_from(max_retries.value).map_err(|_| ConfigError::InvalidCap {
        key: MAX_RETRIES_KEY.to_owned(),
        // Round-trips: the value came from an i64 the resolver already read.
        value: max_retries.value as i64,
    })?;
    Ok(WorkflowRunBounds {
        spawn_concurrency: resolve_ceiling(cascade, SPAWN_CONCURRENCY_KEY)?,
        step_concurrency: resolve_ceiling(cascade, STEP_CONCURRENCY_KEY)?,
        emitter_capacity: resolve_ceiling(cascade, EMITTER_CAPACITY_KEY)?,
        max_retries: Resolved {
            value: attempts,
            provenance: max_retries.provenance,
        },
        base_backoff_ms: resolve_retry_number(cascade, BASE_BACKOFF_MS_KEY)?,
        max_backoff_ms: resolve_retry_number(cascade, MAX_BACKOFF_MS_KEY)?,
        upstream_probe_ms: resolve_ceiling(cascade, UPSTREAM_PROBE_MS_KEY)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn definition_cascade() -> Cascade {
        cascade_over(WORKFLOW_RUN_DEFAULTS_TOML)
    }

    fn cascade_over(defs: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(defs).expect("valid definition toml"));
        c
    }

    #[test]
    fn definition_alone_resolves_every_bound_with_default_provenance() {
        let b = resolve_workflow_run_bounds(&definition_cascade()).expect("definition answers");

        assert_eq!(b.spawn_concurrency.value, 4);
        assert_eq!(b.step_concurrency.value, 8);
        assert_eq!(b.emitter_capacity.value, 1024);
        assert_eq!(b.max_retries.value, 0);
        assert_eq!(b.base_backoff_ms.value, 50);
        assert_eq!(b.max_backoff_ms.value, 5000);
        assert_eq!(b.upstream_probe_ms.value, 10000);

        assert_eq!(b.spawn_concurrency.provenance, Provenance::Default);
        assert_eq!(b.max_backoff_ms.provenance, Provenance::Default);
    }

    #[test]
    fn zero_retries_in_the_definition_is_a_legitimate_no_retry_policy() {
        // The shipped definition itself declares it, so a guard rejecting zero
        // would refuse the engine's own `RetryPolicy::none()`.
        let b = resolve_workflow_run_bounds(&definition_cascade()).unwrap();
        assert_eq!(b.max_retries.value, 0);
    }

    #[test]
    fn zero_retries_declared_over_a_nonzero_definition_is_accepted() {
        let mut c = definition_cascade();
        c.push(Layer::from_pairs(
            vec![
                (
                    "HYLLA_WORKFLOW__RUN__MAX_RETRIES".to_owned(),
                    "0".to_owned(),
                ),
                (
                    "HYLLA_WORKFLOW__RUN__BASE_BACKOFF_MS".to_owned(),
                    "0".to_owned(),
                ),
                (
                    "HYLLA_WORKFLOW__RUN__MAX_BACKOFF_MS".to_owned(),
                    "0".to_owned(),
                ),
            ]
            .into_iter(),
        ));

        let b = resolve_workflow_run_bounds(&c).expect("a none policy is a real declaration");
        assert_eq!(b.max_retries.value, 0);
        assert_eq!(b.base_backoff_ms.value, 0);
        assert_eq!(b.max_backoff_ms.value, 0);
        assert_eq!(
            b.max_retries.provenance,
            Provenance::Env("HYLLA_WORKFLOW__RUN__MAX_RETRIES".to_owned())
        );
    }

    #[test]
    fn zero_step_concurrency_in_the_definition_is_a_loud_invalid_cap() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML.replace("step_concurrency = 8", "step_concurrency = 0"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == STEP_CONCURRENCY_KEY && value == 0)
        );
    }

    #[test]
    fn zero_emitter_capacity_in_the_definition_is_a_loud_invalid_cap() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML.replace("emitter_capacity = 1024", "emitter_capacity = 0"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == EMITTER_CAPACITY_KEY && value == 0)
        );
    }

    #[test]
    fn negative_spawn_concurrency_declared_over_the_definition_is_a_loud_invalid_cap() {
        let mut c = definition_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_WORKFLOW__RUN__SPAWN_CONCURRENCY".to_owned(),
                "-3".to_owned(),
            )]
            .into_iter(),
        ));

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == SPAWN_CONCURRENCY_KEY && value == -3)
        );
    }

    #[test]
    fn zero_upstream_probe_ceiling_is_a_loud_invalid_cap() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML
                .replace("upstream_probe_ms = 10000", "upstream_probe_ms = 0"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == UPSTREAM_PROBE_MS_KEY && value == 0)
        );
    }

    #[test]
    fn negative_max_retries_is_a_loud_invalid_cap_naming_the_key() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML.replace("max_retries = 0", "max_retries = -1"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == MAX_RETRIES_KEY && value == -1)
        );
    }

    #[test]
    fn negative_base_backoff_is_a_loud_invalid_cap_naming_the_key() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML.replace("base_backoff_ms = 50", "base_backoff_ms = -50"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == BASE_BACKOFF_MS_KEY && value == -50)
        );
    }

    #[test]
    fn a_retry_count_beyond_the_engine_counter_is_refused_never_truncated() {
        let mut c = definition_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_WORKFLOW__RUN__MAX_RETRIES".to_owned(),
                "4294967296".to_owned(),
            )]
            .into_iter(),
        ));

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidCap { key, .. } if key == MAX_RETRIES_KEY));
    }

    #[test]
    fn an_absent_bound_is_a_loud_missing_key() {
        let c = cascade_over("[workflow.run]\nspawn_concurrency = 4\n");

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(key) if key == MAX_RETRIES_KEY));
    }

    #[test]
    fn a_non_integer_bound_is_a_loud_deserialize_error() {
        let c = cascade_over(
            &WORKFLOW_RUN_DEFAULTS_TOML.replace("step_concurrency = 8", "step_concurrency = 1.5"),
        );

        let err = resolve_workflow_run_bounds(&c).unwrap_err();
        assert!(matches!(err, ConfigError::Deserialize { key, .. } if key == STEP_CONCURRENCY_KEY));
    }

    #[test]
    fn the_definition_asset_holds_the_only_numbers() {
        // Guards HARDCODES-NOTHING mechanically: the module's Rust must stay
        // free of a run bound an operator cannot override.
        let src = include_str!("workflow_run.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        let rust_only = prod.replace(WORKFLOW_RUN_DEFAULTS_TOML, "");
        assert!(!rust_only.contains("1024"));
        assert!(!rust_only.contains("5000"));
        assert!(!rust_only.contains("10000"));
    }
}
