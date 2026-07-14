//! Spawn-time credential materialization (unit W9-B) — the ONE place a
//! subscription auth token transits Hylla, and it does so FS→FS only.
//!
//! ## Why this is separate from [`crate::adapters::SeedFile`]
//!
//! A [`SeedFile`](crate::adapters::SeedFile) is credential-FREE by contract: its
//! `contents` are an inline `String` the caller writes verbatim (generated
//! `config.toml` / `settings.json` / `.mcp.json`). A subscription credential must
//! NEVER take that path — a token in a `String` risks landing in a snapshot,
//! Debug, log, or serialized profile. So credentials ride a DISTINCT channel:
//! [`SpawnCredentials`] (a NON-serialized spawn-time input to adapter
//! preparation) yields [`SensitiveCopy`] instructions the caller executes with a
//! filesystem copy — the token bytes stream source→dest through a transient OS
//! buffer and never enter a Rust `String`, serialized form, argv, or Debug.
//!
//! ## Copy, never symlink (dev ruling 2026-07-14)
//!
//! [`SensitiveCopy::materialize`] COPIES (0600) into the run's isolated
//! `CODEX_HOME/auth.json`. A symlink back to the parent `~/.codex/auth.json`
//! would let the harness's token-refresh writes mutate the caller's real
//! credential file; an owner-only copy keeps refresh churn confined to the
//! short-lived run tree (universal-isolation invariant, SPEC §14.1).

use std::fmt;
use std::fs::{File, OpenOptions};

use camino::Utf8PathBuf;
use thiserror::Error;

/// Spawn-time authentication material for an isolated harness run — the
/// bring-your-own-auth-OR-key input (dev ruling 2026-07-14: subscription auth OR
/// api key, never BYOK-only).
///
/// NEVER `Serialize`/`Deserialize`: a credential must not reach `settings.db` or
/// any wire form (SPEC §12 — key NAMES persist, resolved values are spawn-time
/// only). Manual [`fmt::Debug`] redacts the auth source path so nothing sensitive
/// leaks into logs/panics. The [`ApiKey`](Self::ApiKey) value itself rides
/// [`crate::profile::HarnessProfile::env`] (also `#[serde(skip)]`), verified
/// present by the adapter — it is not carried here.
#[derive(Clone, PartialEq, Eq)]
pub enum SpawnCredentials {
    /// Subscription (e.g. codex ChatGPT auth): an explicit caller-supplied
    /// `auth.json` SOURCE path to copy into the run's isolated config home. No
    /// ambient `$HOME` lookup — the caller resolves the path (as everywhere,
    /// `hylla-config` is the sole env authority).
    Subscription {
        /// Absolute path to the caller-provided `auth.json` to copy in.
        auth_source: Utf8PathBuf,
    },
    /// API-key auth: the resolved key VALUE lives in `profile.env` under
    /// `api.key_env_var`; the adapter verifies its presence (no copy needed).
    ApiKey,
    /// No spawn credentials supplied — valid only when the profile's auth mode
    /// needs none (`AuthMode::None`, or an api-key spawn whose key is already in
    /// `profile.env`). A subscription-mode harness that needs an `auth.json`
    /// source rejects this fail-loud.
    None,
}

impl fmt::Debug for SpawnCredentials {
    /// Redacted: never print the auth source path (defensive — keep credential
    /// provenance out of logs/panics/Debug output).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Subscription { .. } => {
                f.write_str("SpawnCredentials::Subscription { auth_source: <redacted> }")
            }
            Self::ApiKey => f.write_str("SpawnCredentials::ApiKey"),
            Self::None => f.write_str("SpawnCredentials::None"),
        }
    }
}

/// A credential-bearing file the caller must copy into the seeded run tree with
/// owner-only permissions BEFORE spawn — the sensitive counterpart to
/// [`SeedFile`](crate::adapters::SeedFile).
///
/// Distinct by construction: contents are NEVER read into Hylla memory; the
/// caller runs [`materialize`](Self::materialize) (FS→FS copy) so a subscription
/// token never transits a Rust `String` or serialized form. `source`/`dest` are
/// paths only (non-secret) — the token bytes are never a field here. Manual
/// [`fmt::Debug`] redacts `source` (names the user's real credential location);
/// `dest` stays visible — it is run-tree-local, non-secret.
#[derive(Clone, PartialEq, Eq)]
pub struct SensitiveCopy {
    /// Absolute source path of the caller-supplied credential file.
    pub source: Utf8PathBuf,
    /// Absolute destination inside the isolated run tree (e.g.
    /// `CODEX_HOME/auth.json`).
    pub dest: Utf8PathBuf,
}

impl fmt::Debug for SensitiveCopy {
    /// Redacted: `source` never prints (defensive — keep the caller's credential
    /// location out of logs/panics/Debug, incl. transitively through
    /// [`crate::adapters::PreparedSpawn`]'s derived Debug).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SensitiveCopy")
            .field("source", &"<redacted>")
            .field("dest", &self.dest)
            .finish()
    }
}

/// [`SensitiveCopy::materialize`] failures — typed (never string-matched) so a
/// caller distinguishes a missing source from a write/permission failure.
/// Carries paths + the underlying [`std::io::Error`], NEVER file contents.
#[derive(Debug, Error)]
pub enum SensitiveCopyError {
    /// The caller-supplied credential source could not be opened.
    #[error("failed to open credential source {path}")]
    OpenSource {
        /// The source path.
        path: Utf8PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The isolated destination could not be created/opened for writing.
    #[error("failed to open credential destination {path}")]
    OpenDest {
        /// The destination path.
        path: Utf8PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// `dest` already exists (regular file OR symlink). Run trees are freshly
    /// seeded — a pre-existing `auth.json` is always a bug, never a legitimate
    /// state. Fail loud rather than open it: a pre-existing symlink at `dest`
    /// must NEVER be followed (would mutate whatever it points at instead of
    /// producing an isolated copy — the exact escape copy-not-link forbids).
    #[error("credential destination {path} already exists; refusing to open a pre-existing dest")]
    DestAlreadyExists {
        /// The destination path.
        path: Utf8PathBuf,
    },
    /// The FS→FS byte copy failed mid-stream.
    #[error("failed to copy credential into {path}")]
    Copy {
        /// The destination path.
        path: Utf8PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The owner-only (0600) permission could not be enforced on the copy.
    #[error("failed to set owner-only permission on {path}")]
    SetPermissions {
        /// The destination path.
        path: Utf8PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
}

impl SensitiveCopy {
    /// Construct a copy instruction from resolved absolute `source`/`dest`.
    pub fn new(source: Utf8PathBuf, dest: Utf8PathBuf) -> Self {
        Self { source, dest }
    }

    /// Copy `source` → `dest` as a REGULAR file with owner-only (0600) perms.
    ///
    /// Copy — never symlink — so the harness's token-refresh writes mutate the
    /// isolated run copy, never the caller's parent `auth.json` (SPEC §14.1).
    /// `dest` is opened with `create_new` (O_CREAT|O_EXCL): it MUST NOT
    /// pre-exist — a freshly-seeded run tree never has one, so a pre-existing
    /// `dest` (regular file OR planted symlink) is always a bug, and O_EXCL
    /// guarantees the open fails (typed [`SensitiveCopyError::DestAlreadyExists`])
    /// WITHOUT following a symlink there — no perms-TOCTOU window, no
    /// symlink-follow. Destination perms are 0600 from creation (never widened
    /// then narrowed). Bytes stream FS→FS through a transient buffer and never
    /// enter a Rust `String` / serialized form (credential hygiene). Fail-loud
    /// typed on any I/O error.
    pub fn materialize(&self) -> Result<(), SensitiveCopyError> {
        let mut src = File::open(self.source.as_std_path()).map_err(|source| {
            SensitiveCopyError::OpenSource {
                path: self.source.clone(),
                source,
            }
        })?;

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Owner read/write only from creation — a subscription token is never
            // group/other-readable inside the run tree.
            opts.mode(0o600);
        }
        let mut dst = opts.open(self.dest.as_std_path()).map_err(|source| {
            if source.kind() == std::io::ErrorKind::AlreadyExists {
                SensitiveCopyError::DestAlreadyExists {
                    path: self.dest.clone(),
                }
            } else {
                SensitiveCopyError::OpenDest {
                    path: self.dest.clone(),
                    source,
                }
            }
        })?;

        std::io::copy(&mut src, &mut dst).map_err(|source| SensitiveCopyError::Copy {
            path: self.dest.clone(),
            source,
        })?;
        // Durable before spawn: the harness may read auth.json immediately.
        dst.sync_all().map_err(|source| SensitiveCopyError::Copy {
            path: self.dest.clone(),
            source,
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "chatgpt-subscription-token-4d1f9a-DO-NOT-LEAK";

    fn write(path: &camino::Utf8Path, body: &str) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p.as_std_path()).unwrap();
        }
        std::fs::write(path.as_std_path(), body).unwrap();
    }

    #[test]
    fn debug_redacts_auth_source_path() {
        let secret_path = "/home/dev/.codex/SECRET-AUTH-LOCATION/auth.json";
        let creds = SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from(secret_path),
        };
        let dbg = format!("{creds:?}");
        assert!(
            !dbg.contains(secret_path),
            "auth source path leaked in Debug: {dbg}"
        );
        assert!(dbg.contains("<redacted>"));
        assert_eq!(
            format!("{:?}", SpawnCredentials::ApiKey),
            "SpawnCredentials::ApiKey"
        );
        assert_eq!(
            format!("{:?}", SpawnCredentials::None),
            "SpawnCredentials::None"
        );
    }

    #[test]
    fn sensitive_copy_debug_redacts_source_keeps_dest() {
        let secret_path = "/home/dev/.codex/SECRET-AUTH-LOCATION/auth.json";
        let copy = SensitiveCopy::new(
            Utf8PathBuf::from(secret_path),
            Utf8PathBuf::from("/run/codex-home/auth.json"),
        );
        let dbg = format!("{copy:?}");
        assert!(
            !dbg.contains(secret_path),
            "auth source path leaked in Debug: {dbg}"
        );
        assert!(dbg.contains("<redacted>"));
        assert!(dbg.contains("/run/codex-home/auth.json"));
    }

    #[cfg(unix)]
    #[test]
    fn materialize_copies_with_owner_only_perms_and_no_symlink() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        let source = base.join("parent/auth.json");
        let dest = base.join("run/codex-home/auth.json");
        write(&source, TOKEN);
        std::fs::create_dir_all(dest.parent().unwrap().as_std_path()).unwrap();

        SensitiveCopy::new(source.clone(), dest.clone())
            .materialize()
            .expect("materialize");

        // Regular file (a real copy), NOT a symlink back to the parent.
        let meta = std::fs::symlink_metadata(dest.as_std_path()).unwrap();
        assert!(
            !meta.file_type().is_symlink(),
            "dest must be a copy, not a symlink"
        );
        assert_eq!(
            meta.permissions().mode() & 0o777,
            0o600,
            "dest must be owner-only"
        );
        assert_eq!(std::fs::read_to_string(dest.as_std_path()).unwrap(), TOKEN);

        // Copy-not-link: a write to dest never mutates the parent source.
        std::fs::write(dest.as_std_path(), "refreshed-token").unwrap();
        assert_eq!(
            std::fs::read_to_string(source.as_std_path()).unwrap(),
            TOKEN,
            "token-refresh write leaked back into the parent auth.json"
        );
    }

    #[cfg(unix)]
    #[test]
    fn materialize_reasserts_0600_on_preexisting_dest() {
        // A pre-existing dest (regular file, e.g. stale 0644) is a fail-loud bug
        // in a freshly-seeded run tree — materialize refuses rather than reuse it.
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        let source = base.join("auth.json");
        let dest = base.join("dest.json");
        write(&source, TOKEN);
        // Pre-existing dest with group/other-readable perms.
        write(&dest, "stale");
        std::fs::set_permissions(dest.as_std_path(), std::fs::Permissions::from_mode(0o644))
            .unwrap();

        let err = SensitiveCopy::new(source, dest.clone())
            .materialize()
            .unwrap_err();

        assert!(matches!(err, SensitiveCopyError::DestAlreadyExists { .. }));
        // Untouched: the stale pre-existing dest is left exactly as planted.
        assert_eq!(
            std::fs::read_to_string(dest.as_std_path()).unwrap(),
            "stale"
        );
    }

    #[cfg(unix)]
    #[test]
    fn materialize_refuses_preexisting_symlink_dest_without_following_it() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        let source = base.join("auth.json");
        let dest = base.join("dest.json");
        let symlink_target = base.join("victim.json");
        write(&source, TOKEN);
        write(&symlink_target, "victim-untouched");
        symlink(symlink_target.as_std_path(), dest.as_std_path()).unwrap();

        let err = SensitiveCopy::new(source, dest.clone())
            .materialize()
            .unwrap_err();

        assert!(matches!(err, SensitiveCopyError::DestAlreadyExists { .. }));
        // O_EXCL never follows the symlink to open/truncate the victim target.
        let meta = std::fs::symlink_metadata(dest.as_std_path()).unwrap();
        assert!(meta.file_type().is_symlink(), "dest symlink was replaced");
        assert_eq!(
            std::fs::read_to_string(symlink_target.as_std_path()).unwrap(),
            "victim-untouched",
            "symlink target was mutated — symlink was followed"
        );
    }

    #[test]
    fn materialize_missing_source_fails_typed_without_leaking_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        let dest = base.join("dest.json");
        let err = SensitiveCopy::new(base.join("absent.json"), dest)
            .materialize()
            .unwrap_err();
        assert!(matches!(err, SensitiveCopyError::OpenSource { .. }));
        assert!(!err.to_string().contains(TOKEN));
    }
}
