//! Write-lock contention policy: a shipped, operator-editable definition plus
//! the fail-loud resolver that turns it into numbers.
//!
//! Governs every SQLite file two Hylla processes share: the corpus, `work.db`,
//! and the `settings.db` OPEN, whose whole pragma-and-migration sequence is
//! re-run `max_attempts` times with this backoff while a rival holds the lock.
//!
//! Two processes may write one corpus file — the CLI beside the devserver or
//! the desktop app — and SQLite arbitrates between them with a lock. How long a
//! statement waits for that lock, how many fresh transactions a guarded write
//! makes, and how it backs off between them are this install's DECLARATION,
//! never a compiled bound. The storage adapter receives them as plain values;
//! it does not read configuration.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY contention numbers in the crate.
///
/// Starting points, NOT measured optima: long enough for a rival process's
/// ordinary write to finish, short enough that a wedged rival surfaces as a
/// typed contention error rather than a hang.
pub const STORAGE_WRITE_DEFAULTS_TOML: &str = "\
[storage.write]
busy_timeout_ms = 5000
max_attempts = 8
base_backoff_ms = 10
max_backoff_ms = 500

[storage.admission]
wait_ms = 5000
retry_ms = 50
";

/// Cascade key for SQLite's in-statement lock wait.
pub const BUSY_TIMEOUT_MS_KEY: &str = "storage.write.busy_timeout_ms";
/// Cascade key for fresh-transaction attempts, the first included.
pub const MAX_ATTEMPTS_KEY: &str = "storage.write.max_attempts";
/// Cascade key for the sleep before the second attempt.
pub const BASE_BACKOFF_MS_KEY: &str = "storage.write.base_backoff_ms";
/// Cascade key for the ceiling on any single sleep.
pub const MAX_BACKOFF_MS_KEY: &str = "storage.write.max_backoff_ms";

/// The resolved contention policy, each value paired with its layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageWriteContention {
    /// SQLite in-statement lock wait in ms; `0` = do not wait.
    pub busy_timeout_ms: Resolved<u32>,
    /// Fresh-transaction attempts, at least one.
    pub max_attempts: Resolved<u32>,
    /// Sleep before the second attempt, in ms.
    pub base_backoff_ms: Resolved<u64>,
    /// Ceiling on any single sleep, in ms; never below `base_backoff_ms`.
    pub max_backoff_ms: Resolved<u64>,
}

/// Resolves `key` as an integer in `min..=max`, refusing anything outside as a
/// keyed [`ConfigError::InvalidCap`] rather than clamping it.
fn resolve_in_range(
    cascade: &Cascade,
    key: &str,
    min: i64,
    max: i64,
) -> Result<Resolved<i64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    if raw.value < min || raw.value > max {
        return Err(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        });
    }
    Ok(raw)
}

/// Narrows an already range-checked value.
fn narrowed<T: TryFrom<i64>>(raw: Resolved<i64>) -> Resolved<T> {
    Resolved {
        value: T::try_from(raw.value)
            .ok()
            .expect("resolve_in_range bounds the value to the target width"),
        provenance: raw.provenance,
    }
}

/// Resolve the corpus write-contention policy from `cascade`, fail-loud and
/// provenance-tracked.
///
/// # Errors
/// [`ConfigError::MissingKey`] for an undeclared value, [`ConfigError::Deserialize`]
/// for a non-integer, and [`ConfigError::InvalidCap`] for a negative value, a
/// `max_attempts` below one, a `busy_timeout_ms` beyond SQLite's `int`
/// millisecond parameter, or a `max_backoff_ms` below `base_backoff_ms` (keyed
/// on `max_backoff_ms`, since no sleep can honour both).
pub fn resolve_storage_write_contention(
    cascade: &Cascade,
) -> Result<StorageWriteContention, ConfigError> {
    let busy_timeout_ms = resolve_in_range(cascade, BUSY_TIMEOUT_MS_KEY, 0, i64::from(i32::MAX))?;
    let max_attempts = resolve_in_range(cascade, MAX_ATTEMPTS_KEY, 1, i64::from(u32::MAX))?;
    let base_backoff_ms = resolve_in_range(cascade, BASE_BACKOFF_MS_KEY, 0, i64::MAX)?;
    let max_backoff_ms = resolve_in_range(cascade, MAX_BACKOFF_MS_KEY, 0, i64::MAX)?;
    if max_backoff_ms.value < base_backoff_ms.value {
        return Err(ConfigError::InvalidCap {
            key: MAX_BACKOFF_MS_KEY.to_owned(),
            value: max_backoff_ms.value,
        });
    }
    Ok(StorageWriteContention {
        busy_timeout_ms: narrowed(busy_timeout_ms),
        max_attempts: narrowed(max_attempts),
        base_backoff_ms: narrowed(base_backoff_ms),
        max_backoff_ms: narrowed(max_backoff_ms),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn cascade_over(defs: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(defs).expect("valid definition toml"));
        c
    }

    fn definition_cascade() -> Cascade {
        cascade_over(STORAGE_WRITE_DEFAULTS_TOML)
    }

    fn invalid_key(c: &Cascade) -> (String, i64) {
        match resolve_storage_write_contention(c).unwrap_err() {
            ConfigError::InvalidCap { key, value } => (key, value),
            other => panic!("expected InvalidCap, got {other:?}"),
        }
    }

    #[test]
    fn definition_alone_resolves_every_value_with_default_provenance() {
        let p = resolve_storage_write_contention(&definition_cascade()).expect("definition");
        assert_eq!(p.busy_timeout_ms.value, 5000);
        assert_eq!(p.max_attempts.value, 8);
        assert_eq!(p.base_backoff_ms.value, 10);
        assert_eq!(p.max_backoff_ms.value, 500);
        assert_eq!(p.max_attempts.provenance, Provenance::Default);
    }

    #[test]
    fn an_env_declaration_overrides_the_definition_and_is_attributed() {
        let mut c = definition_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_STORAGE__WRITE__MAX_ATTEMPTS".to_owned(),
                "3".to_owned(),
            )]
            .into_iter(),
        ));
        let p = resolve_storage_write_contention(&c).expect("override");
        assert_eq!(p.max_attempts.value, 3);
        assert_eq!(
            p.max_attempts.provenance,
            Provenance::Env("HYLLA_STORAGE__WRITE__MAX_ATTEMPTS".to_owned())
        );
    }

    #[test]
    fn zero_wait_and_zero_backoff_are_real_declarations() {
        let c = cascade_over(
            "[storage.write]\nbusy_timeout_ms = 0\nmax_attempts = 1\nbase_backoff_ms = 0\nmax_backoff_ms = 0\n",
        );
        let p = resolve_storage_write_contention(&c).expect("a no-wait policy is declarable");
        assert_eq!(p.busy_timeout_ms.value, 0);
        assert_eq!(p.max_attempts.value, 1);
    }

    #[test]
    fn zero_attempts_is_refused_naming_the_key() {
        let c = cascade_over(
            &STORAGE_WRITE_DEFAULTS_TOML.replace("max_attempts = 8", "max_attempts = 0"),
        );
        assert_eq!(invalid_key(&c), (MAX_ATTEMPTS_KEY.to_owned(), 0));
    }

    #[test]
    fn a_negative_wait_is_refused_naming_the_key() {
        let c = cascade_over(
            &STORAGE_WRITE_DEFAULTS_TOML.replace("busy_timeout_ms = 5000", "busy_timeout_ms = -1"),
        );
        assert_eq!(invalid_key(&c), (BUSY_TIMEOUT_MS_KEY.to_owned(), -1));
    }

    #[test]
    fn a_wait_beyond_sqlite_int_is_refused_never_truncated() {
        let c = cascade_over(
            &STORAGE_WRITE_DEFAULTS_TOML
                .replace("busy_timeout_ms = 5000", "busy_timeout_ms = 2147483648"),
        );
        assert_eq!(
            invalid_key(&c),
            (BUSY_TIMEOUT_MS_KEY.to_owned(), 2_147_483_648)
        );
    }

    #[test]
    fn a_backoff_ceiling_below_its_base_is_refused_on_the_ceiling() {
        let c = cascade_over(
            &STORAGE_WRITE_DEFAULTS_TOML.replace("max_backoff_ms = 500", "max_backoff_ms = 5"),
        );
        assert_eq!(invalid_key(&c), (MAX_BACKOFF_MS_KEY.to_owned(), 5));
    }

    #[test]
    fn an_absent_value_is_a_loud_missing_key() {
        let c = cascade_over("[storage.write]\nbusy_timeout_ms = 5000\n");
        assert!(matches!(
            resolve_storage_write_contention(&c).unwrap_err(),
            ConfigError::MissingKey(key) if key == MAX_ATTEMPTS_KEY
        ));
    }

    #[test]
    fn a_non_integer_value_is_a_loud_deserialize_error() {
        let c = cascade_over(
            &STORAGE_WRITE_DEFAULTS_TOML.replace("max_attempts = 8", "max_attempts = 1.5"),
        );
        assert!(matches!(
            resolve_storage_write_contention(&c).unwrap_err(),
            ConfigError::Deserialize { key, .. } if key == MAX_ATTEMPTS_KEY
        ));
    }

    #[test]
    fn the_definition_asset_holds_the_only_numbers() {
        let src = include_str!("storage_write.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        let rust_only = prod.replace(STORAGE_WRITE_DEFAULTS_TOML, "");
        assert!(!rust_only.contains("5000"));
        assert!(!rust_only.contains("= 500"));
    }
}
