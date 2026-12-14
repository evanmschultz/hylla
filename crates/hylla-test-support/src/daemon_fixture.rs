//! Private executable copies for daemon tests. The owner keeps the directory
//! until the daemon and its successors have stopped.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The program used by one fixture, kept until its last daemon exits.
pub struct Program {
    path: PathBuf,
    #[cfg(target_os = "macos")]
    _owner: tempfile::TempDir,
}

impl Program {
    pub fn new(source: &Path) -> Self {
        #[cfg(target_os = "macos")]
        {
            let dir = directory();
            let path = stage(
                source,
                dir.path(),
                source.file_name().expect("daemon program name"),
            );
            Self { path, _owner: dir }
        }
        #[cfg(not(target_os = "macos"))]
        Self {
            path: source.into(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// A private directory on verified internal storage on macOS.
pub fn directory() -> tempfile::TempDir {
    #[cfg(target_os = "macos")]
    {
        let dir = tempfile::Builder::new()
            .prefix("hd")
            .tempdir_in("/private/tmp")
            .expect("create local daemon fixture");
        require_internal(dir.path());
        dir
    }
    #[cfg(not(target_os = "macos"))]
    tempfile::tempdir().expect("create daemon fixture")
}

#[cfg(target_os = "macos")]
fn require_internal(path: &Path) {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    use std::sync::OnceLock;
    // The device identity is stable during a test process. Do not invoke
    // diskutil for every copy in a handover or fault-injection loop.
    static VERIFIED: OnceLock<u64> = OnceLock::new();
    let dev = std::fs::metadata(path)
        .expect("stat daemon staging location")
        .dev();
    let verified = VERIFIED.get_or_init(|| {
        let stat = Command::new("/usr/bin/stat")
            .args(["-f", "%Sd"])
            .arg("/private/tmp")
            .output()
            .expect("identify staging volume");
        assert!(
            stat.status.success(),
            "cannot identify daemon staging volume"
        );
        let device = std::str::from_utf8(&stat.stdout)
            .expect("device name")
            .trim();
        let info = Command::new("/usr/sbin/diskutil")
            .args(["info", "-plist", device])
            .output()
            .expect("inspect daemon staging volume");
        assert!(
            info.status.success(),
            "cannot inspect daemon staging volume {device}"
        );
        let xml = std::str::from_utf8(&info.stdout).expect("volume property list");
        let internal = xml.split_once("<key>Internal</key>").map(|(_, rest)| rest.trim_start());
        assert!(
            internal.is_some_and(|value| value.starts_with("<true/>")),
            "daemon staging volume {device} behind /private/tmp is not known to be internal: diskutil Internal={}",
            match internal {
                None => "missing",
                Some(value) if value.starts_with("<false/>") => "false",
                Some(value) => value.lines().next().unwrap_or("<empty>"),
            }
        );
        std::fs::metadata("/private/tmp")
            .expect("stat verified staging root")
            .dev()
    });
    assert_eq!(
        dev,
        *verified,
        "daemon staging location is not on the verified internal volume: {}",
        path.display()
    );
}

/// Copy to a fixture-owned directory. Warm each new file on macOS before
/// the caller starts a daemon under its own startup deadline.
pub fn stage(source: &Path, dir: &Path, name: &OsStr) -> PathBuf {
    assert_eq!(
        Path::new(name).file_name(),
        Some(name),
        "expected a fixture basename"
    );
    #[cfg(target_os = "macos")]
    require_internal(dir);
    let temp = tempfile::NamedTempFile::new_in(dir).expect("create daemon copy");
    std::fs::copy(source, temp.path()).expect("copy daemon executable with its permissions");
    let path = dir.join(name);
    drop(temp.persist(&path).expect("publish daemon executable"));
    #[cfg(target_os = "macos")]
    {
        require_internal(&path);
        crate::warm_up::admit(&path, &["--help"]);
    }
    path
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "not on the verified internal volume")]
    fn rejects_a_staging_location_on_another_device() {
        require_internal(Path::new("/dev"));
    }
}
