//! Root admission has a bootstrap declaration separate from SQLite contention.

use crate::{Cascade, ConfigError, Resolved};

/// Root-operation wait in milliseconds, including a single attempt at zero.
pub const WAIT_MS_KEY: &str = "storage.admission.wait_ms";
/// Delay between admission attempts in milliseconds; zero yields instead.
pub const RETRY_MS_KEY: &str = "storage.admission.retry_ms";

/// Required bootstrap values with their source layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootAdmissionPolicy {
    pub wait_ms: Resolved<u64>,
    pub retry_ms: Resolved<u64>,
}

fn milliseconds(cascade: &Cascade, key: &str) -> Result<Resolved<u64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    let value = u64::try_from(raw.value).map_err(|_| ConfigError::InvalidCap {
        key: key.to_owned(),
        value: raw.value,
    })?;
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

/// Resolves required admission values without opening a database.
///
/// # Errors
/// Missing, malformed or negative declarations fail on their exact key.
/// SQLite lock budgets cannot substitute for admission declarations.
pub fn resolve_root_admission(cascade: &Cascade) -> Result<RootAdmissionPolicy, ConfigError> {
    Ok(RootAdmissionPolicy {
        wait_ms: milliseconds(cascade, WAIT_MS_KEY)?,
        retry_ms: milliseconds(cascade, RETRY_MS_KEY)?,
    })
}
