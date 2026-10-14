//! The lock policy a test opens a database file under: the SHIPPED
//! `storage.write.*` definition, resolved exactly as a host resolves it, so a
//! test's handle waits on a rival the way every real host's handle does and no
//! test carries its own copy of the numbers.

use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_storage_write_contention};
use hylla_sqlite::LockPolicy;

/// The shipped `storage.write.*` definition as the shared [`LockPolicy`].
///
/// # Panics
/// If the shipped definition does not resolve, which every host would also
/// refuse at launch.
#[must_use]
pub fn shipped_lock_policy() -> LockPolicy {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("the shipped definition"));
    let declared = resolve_storage_write_contention(&cascade).expect("the shipped declaration");
    LockPolicy::from_millis(
        declared.busy_timeout_ms.value,
        declared.max_attempts.value,
        declared.base_backoff_ms.value,
        declared.max_backoff_ms.value,
    )
    .expect("the resolver refuses every value the policy would")
}
