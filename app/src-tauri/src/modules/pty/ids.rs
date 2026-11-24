//! The terminal id store lives as long as the app that holds its data directory.

use std::path::Path;
use std::sync::OnceLock;

use hylla_sessions::ids::IdFile;
pub(crate) use hylla_sessions::ids::allocate;

static IDS: OnceLock<IdFile> = OnceLock::new();

/// Called once at startup, with the data directory this app holds.
pub(crate) fn install(data_root: &Path) {
    if IDS.set(IdFile::at(data_root)).is_err() {
        log::error!("terminal ids: installed twice; the first is kept");
    }
}

#[cfg(not(test))]
pub(crate) fn store() -> Result<&'static IdFile, String> {
    IDS.get()
        .ok_or_else(|| "terminal ids: the id file was never installed".to_owned())
}

#[cfg(test)]
static TEST_ROOT: std::sync::LazyLock<std::path::PathBuf> =
    std::sync::LazyLock::new(|| crate::test_dirs::for_process("hylla-test-ids-"));

/// Tests share one file of their own, as the app's terminals share the app's.
#[cfg(test)]
pub(crate) fn store() -> Result<&'static IdFile, String> {
    static TEST: std::sync::LazyLock<IdFile> = std::sync::LazyLock::new(|| IdFile::at(&TEST_ROOT));
    Ok(IDS.get().unwrap_or(&TEST))
}

/// The name of terminal `id` in the data directory this app holds.
pub(crate) fn identity(id: u32) -> Result<String, String> {
    store()?.identity(id)
}

/// This computer's own id, as every list of its terminals carries it: the
/// data directory's uuid, which no other computer's ids share. A device
/// paired with two computers meets the same terminal numbers on both, so a
/// terminal is its computer and its number.
pub(crate) fn computer() -> Result<String, String> {
    store()?.namespace().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    /// Run alone by the test below, in a child process: uses the shared test
    /// store, so its directory exists while the child runs.
    #[test]
    #[ignore = "run by the_test_store_is_gone_once_its_process_exits"]
    fn uses_the_test_store() {
        let ids = store().expect("the test store");
        let next = AtomicU32::new(1);
        allocate(&next, ids).expect("an id");
        let path = TEST_ROOT.join("terminal-ids");
        assert!(path.is_file(), "{}", path.display());
    }

    #[test]
    fn the_test_store_is_gone_once_its_process_exits() {
        let left = hylla_test_support::tmp_leak::left_in_tmp(
            "modules::pty::ids::tests::uses_the_test_store",
            true,
        );
        assert_eq!(
            left,
            Vec::<String>::new(),
            "the test store outlived its process"
        );
    }
}
