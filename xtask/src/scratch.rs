//! The declared build-scratch root, read and validated in-process.
//!
//! `CASCADE_SCRATCH_ROOT` must name an absolute, existing dir other than `/`, holding a regular
//! (non-symlink) `.hylla-scratch-root` marker that names the dir's real
//! path. A moved or copied marker marks nothing. `CASCADE_SCRATCH_REQUIRE_MOUNT=1` also requires a
//! mounted volume root, since an unmounted volume leaves a plain dir on the boot disk.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

pub const VAR: &str = "CASCADE_SCRATCH_ROOT";
pub const REQUIRE_MOUNT_VAR: &str = "CASCADE_SCRATCH_REQUIRE_MOUNT";
pub const MARKER: &str = ".hylla-scratch-root";

/// The scratch root this process's environment declares.
///
/// # Errors
/// Undeclared, or declared but not a scratch root; the error names the reason.
pub fn root() -> Result<PathBuf> {
    root_from(
        std::env::var_os(VAR).as_deref(),
        std::env::var(REQUIRE_MOUNT_VAR).ok().as_deref(),
    )
}

/// The declared scratch root, or `None` when the declaration refuses: for report-only callers
/// that skip what they cannot measure.
pub fn declared_root() -> Option<PathBuf> {
    root().ok()
}

/// The scratch root `raw` declares, under the mount setting `require_mount`.
///
/// # Errors
/// The reason `raw` is not a scratch root.
pub fn root_from(raw: Option<&OsStr>, require_mount: Option<&str>) -> Result<PathBuf> {
    let raw = match raw {
        Some(r) if !r.is_empty() => Path::new(r),
        _ => bail!("{VAR} is not declared: set the dir build scratch lives under; refusing"),
    };
    if !raw.is_absolute() {
        bail!("{VAR}={} is not an absolute path; refusing", raw.display());
    }
    let real = match std::fs::canonicalize(raw) {
        Ok(r) => r,
        Err(e) => bail!("{VAR}={} does not resolve ({e}); refusing", raw.display()),
    };
    if real == Path::new("/") {
        bail!("{VAR}={} resolves to /; refusing", raw.display());
    }
    if !real.is_dir() {
        bail!("{VAR}={} is not a directory; refusing", raw.display());
    }
    match require_mount.map(str::trim) {
        None | Some("" | "0") => {}
        Some("1") => {
            if !is_mount(&real) {
                bail!(
                    "{VAR}={} is not a mounted volume root and {REQUIRE_MOUNT_VAR}=1: is the \
                     volume mounted? refusing",
                    real.display()
                );
            }
        }
        Some(other) => bail!("{REQUIRE_MOUNT_VAR}={other:?} must be 1 or 0; refusing"),
    }
    let marker = real.join(MARKER);
    let is_file = std::fs::symlink_metadata(&marker).is_ok_and(|m| m.file_type().is_file());
    if !is_file {
        bail!(
            "{VAR}={}: no {MARKER} marker file there (a regular file, not a link, naming {}); \
             refusing",
            real.display(),
            real.display()
        );
    }
    let recorded = match std::fs::read_to_string(&marker) {
        Ok(s) => s,
        Err(e) => bail!(
            "{VAR}={}: {} is unreadable ({e}); refusing",
            real.display(),
            marker.display()
        ),
    };
    if Path::new(recorded.trim()) != real {
        bail!(
            "{VAR}={}: {} names {:?}, not this dir: a moved or copied marker marks nothing; \
             refusing",
            real.display(),
            marker.display(),
            recorded.trim()
        );
    }
    Ok(real)
}

/// Whether `dir` is a mount point: its device differs from its parent's.
fn is_mount(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(here), Some(parent)) = (std::fs::metadata(dir), dir.parent()) else {
        return false;
    };
    std::fs::metadata(parent).is_ok_and(|up| up.dev() != here.dev())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(dir: &Path) -> PathBuf {
        let real = std::fs::canonicalize(dir).unwrap();
        std::fs::write(real.join(MARKER), format!("{}\n", real.display())).unwrap();
        real
    }

    /// The gate's recipe in gate.md checks the same marker this tool reads.
    #[test]
    fn the_gate_recipe_names_this_marker() {
        let root = crate::workspace_root().expect("the test binary runs inside the workspace");
        let gate = std::fs::read_to_string(root.join("docs/constitution/gate.md")).unwrap();
        assert!(
            gate.contains(&format!("GATE_MARKER=\"$GATE_ROOT/{MARKER}\"")),
            "gate.md checks another marker than {MARKER}"
        );
    }

    #[test]
    fn a_marked_root_resolves() {
        let d = tempfile::tempdir().unwrap();
        let real = marked(d.path());
        assert_eq!(root_from(Some(d.path().as_os_str()), None).unwrap(), real);
        assert_eq!(
            root_from(Some(d.path().as_os_str()), Some("0")).unwrap(),
            real
        );
    }

    #[test]
    fn every_way_a_root_can_fail_refuses() {
        let d = tempfile::tempdir().unwrap();
        let real = marked(d.path());
        let moved = tempfile::tempdir().unwrap();
        std::fs::write(moved.path().join(MARKER), format!("{}\n", real.display())).unwrap();
        let linked = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(real.join(MARKER), linked.path().join(MARKER)).unwrap();
        let unmarked = tempfile::tempdir().unwrap();
        let dir_marker = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir_marker.path().join(MARKER)).unwrap();
        let absent = real.join("absent");
        let cases: [(Option<&OsStr>, Option<&str>, &str); 9] = [
            (None, None, "not declared"),
            (Some(OsStr::new("")), None, "not declared"),
            (Some(OsStr::new("relative/root")), None, "not an absolute"),
            (Some(OsStr::new("/")), None, "resolves to /"),
            (Some(absent.as_os_str()), None, "does not resolve"),
            (
                Some(unmarked.path().as_os_str()),
                None,
                "no .hylla-scratch-root",
            ),
            (Some(moved.path().as_os_str()), None, "not this dir"),
            (
                Some(linked.path().as_os_str()),
                None,
                "no .hylla-scratch-root",
            ),
            (
                Some(dir_marker.path().as_os_str()),
                None,
                "no .hylla-scratch-root",
            ),
        ];
        for (raw, mount, want) in cases {
            let err = format!("{:#}", root_from(raw, mount).unwrap_err());
            assert!(err.contains(want), "{raw:?}: {err}");
        }
        let bad = format!(
            "{:#}",
            root_from(Some(d.path().as_os_str()), Some("yes")).unwrap_err()
        );
        assert!(bad.contains("must be 1 or 0"), "{bad}");
        // A temp dir is no volume root, so a required mount refuses it.
        let unmounted = format!(
            "{:#}",
            root_from(Some(d.path().as_os_str()), Some("1")).unwrap_err()
        );
        assert!(
            unmounted.contains("not a mounted volume root"),
            "{unmounted}"
        );
    }
}
