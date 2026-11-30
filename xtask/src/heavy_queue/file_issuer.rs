//! An issuer that hands each configured operator's session one secret through an owner-only file.
//! A lane needs none: it is known by its own checkout.
//!
//! [`FileIssuer::create`] draws 32 random bytes for each operator in the config, writes them as hex
//! to `<state_dir>/grants/<name>/credential`, and keeps only each secret's SHA-256 digest in
//! memory, bound to that name's session and its notice card. An operator is bound to no worktree;
//! its grant names the operator job kind, and only operator jobs take it. The client reads the file
//! a session names in `HEAVY_CREDENTIAL_FILE` ([`read_credential_file`]).
//! Dropping the issuer removes the grants folder on a clean exit. A service that is killed,
//! crashes or aborts on a panic leaves the files behind; the next service's
//! [`FileIssuer::create`] removes them first.
//!
//! What this guards, plainly: the folders are 0700 and each file 0600, so another user cannot read
//! a secret. Every process of the service's own user can: it can read any operator's file and
//! present it, and so start an operator job as that operator. This keeps honest agents
//! in order, each presenting its own secret; it is no defence against a hostile process of the
//! same user.

use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use super::config::{Assignment, Config};
use super::durable;
use super::identity::{Credential, GrantRef, Issuer, Principal, Refused};
use super::store::{private_dir, random_hex, sync_dir};

/// The folder under the state folder that holds one folder per operator.
pub const GRANTS_DIR: &str = "grants";
/// The file in an operator's folder that holds its session's secret.
pub const CREDENTIAL_FILE: &str = "credential";
/// The longest credential file the client reads.
pub const CREDENTIAL_MAX_BYTES: u64 = 256;
/// The random bytes in one secret; the file holds them as lowercase hex.
const SECRET_BYTES: usize = 32;
/// The job an operator's grant names: the operator jobs its config lists it for.
const OPERATOR_JOB: &str = "operator";
/// The one text a credential this issuer did not issue is refused with.
const NOT_ISSUED: &str = "the file issuer never issued it";

/// One operator's grant: the digest of its secret and the principal it names.
struct Grant {
    digest: [u8; 32],
    principal: Principal,
}

/// Verifies the secrets it wrote at its start. It holds no secret, only digests.
pub struct FileIssuer {
    grants_dir: PathBuf,
    /// The device and inode of the grants folder this issuer made. Drop removes the folder only
    /// while they still match, so it never removes a later issuer's folder at the same path.
    made: (u64, u64),
    grants: Vec<Grant>,
}

impl FileIssuer {
    /// Writes one new secret for each operator in `config.operators`, and returns the issuer that
    /// accepts them. A grants folder an earlier service left is removed first, but only when it is
    /// a real folder owned by this user; a link or anything else there is refused and left alone. A
    /// failure part way removes what this call made.
    ///
    /// Call it only while this service holds its state folder's exclusive open (`owned::open`):
    /// a second issuer on the same folder removes the first one's secrets.
    pub fn create(config: &Config) -> Result<FileIssuer> {
        // MARK(refactor-run-queue-session-secret-file-best-practice-his-yes-2026-11-21): a stored session secret; review its home with Valv or the core daemon.
        private_dir(&config.state_dir)?;
        let grants_dir = config.state_dir.join(GRANTS_DIR);
        if own_folder(&grants_dir)? {
            fs::remove_dir_all(&grants_dir)
                .with_context(|| format!("cannot remove the old {}", grants_dir.display()))?;
        }
        make_private_dir(&grants_dir)?;
        let made = identity_of(&grants_dir)?;
        // Made only now, so a failure below drops it and removes the folder just made, never one
        // this call refused to touch.
        let mut issuer = FileIssuer {
            grants_dir,
            made,
            grants: Vec::with_capacity(config.operators.len()),
        };
        for (operator, assignment) in &config.operators {
            issuer.issue(operator, assignment, OPERATOR_JOB)?;
        }
        sync_dir(&issuer.grants_dir)?;
        sync_dir(&config.state_dir)?;
        Ok(issuer)
    }

    /// Writes `name`'s secret in a folder of its own and keeps its digest, bound to `assignment`
    /// and a grant for `job`.
    fn issue(&mut self, name: &str, assignment: &Assignment, job: &str) -> Result<()> {
        let folder = self.grants_dir.join(name);
        make_private_dir(&folder)?;
        let digest = write_secret(&folder.join(CREDENTIAL_FILE))?;
        sync_dir(&folder)?;
        self.grants.push(Grant {
            digest,
            principal: Principal {
                session_id: assignment.session.clone(),
                holder: name.to_string(),
                grant: Some(GrantRef {
                    assignment_id: format!("{}.{name}", assignment.card),
                    assignee: assignment.session.clone(),
                    generation: 0,
                    job: job.into(),
                    card: assignment.card.clone(),
                }),
            },
        });
        Ok(())
    }

    /// The folder that holds every operator's folder.
    pub fn grants_dir(&self) -> &Path {
        &self.grants_dir
    }

    /// The credential file of the operator `holder`, the path its session's
    /// `HEAVY_CREDENTIAL_FILE` names; `None` for a name this issuer wrote no secret for.
    pub fn credential_path(&self, holder: &str) -> Option<PathBuf> {
        self.grants
            .iter()
            .any(|g| g.principal.holder == holder)
            .then(|| self.grants_dir.join(holder).join(CREDENTIAL_FILE))
    }
}

impl Issuer for FileIssuer {
    /// Compares the presented secret's digest with every grant's, each over all its bytes, so
    /// the time taken does not say how much of a digest matched.
    fn verify(&self, credential: &Credential) -> Result<Principal, Refused> {
        let presented = digest(credential.expose().as_bytes());
        let mut found = None;
        for grant in &self.grants {
            if same_digest(&grant.digest, &presented) {
                found = Some(&grant.principal);
            }
        }
        found.cloned().ok_or_else(|| Refused(NOT_ISSUED.into()))
    }
}

impl fmt::Debug for FileIssuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let holders: Vec<&str> = self
            .grants
            .iter()
            .map(|g| g.principal.holder.as_str())
            .collect();
        f.debug_struct("FileIssuer")
            .field("grants_dir", &self.grants_dir)
            .field("holders", &holders)
            .finish()
    }
}

impl Drop for FileIssuer {
    /// Removes the grants folder this issuer made, so its secrets go with a clean exit. A link, a
    /// folder of another user or a later issuer's folder in its place is left alone. A failed
    /// removal is not reported: the next [`FileIssuer::create`] removes what is left.
    fn drop(&mut self) {
        // MARK(refactor-run-queue-session-secret-file-best-practice-his-yes-2026-11-21): a stored session secret; review its home with Valv or the core daemon.
        let still_ours = matches!(own_folder(&self.grants_dir), Ok(true))
            && identity_of(&self.grants_dir).is_ok_and(|now| now == self.made);
        if still_ours {
            let _ = fs::remove_dir_all(&self.grants_dir);
        }
    }
}

/// Reads the requester's credential from the file at `path`. It refuses a path that is not
/// absolute, a link, anything but a regular file, a file another user owns, a file group or other
/// may read or write, a file over [`CREDENTIAL_MAX_BYTES`] and an empty one. One trailing newline
/// is trimmed. No error text holds any of the file's bytes.
pub fn read_credential_file(path: &Path) -> Result<Credential, String> {
    // MARK(refactor-run-queue-session-secret-file-best-practice-his-yes-2026-11-21): a stored session secret; review its home with Valv or the core daemon.
    let shown = path.display();
    if !path.is_absolute() {
        return Err(format!(
            "the credential file {shown} is not an absolute path"
        ));
    }
    let named = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot read the credential file {shown}: {e}"))?;
    if named.file_type().is_symlink() {
        return Err(format!("the credential file {shown} is a link"));
    }
    // A device or a socket is refused before it is opened, since opening a device can act.
    if !named.file_type().is_file() {
        return Err(format!("the credential file {shown} is not a regular file"));
    }
    // No link is followed, and a FIFO swapped in opens without waiting for a writer, so the
    // checks below read the very file opened and the open never hangs.
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => format!("the credential file {shown} is a link"),
            _ => format!("cannot open the credential file {shown}: {e}"),
        })?;
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot read the credential file {shown}: {e}"))?;
    if !meta.file_type().is_file() {
        return Err(format!("the credential file {shown} is not a regular file"));
    }
    if meta.uid() != effective_uid() {
        return Err(format!(
            "the credential file {shown} is not owned by this user"
        ));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(format!(
            "the credential file {shown} has mode {:o}; group and other must have no access",
            meta.mode() & 0o777
        ));
    }
    if meta.len() > CREDENTIAL_MAX_BYTES {
        return Err(format!(
            "the credential file {shown} is longer than {CREDENTIAL_MAX_BYTES} bytes"
        ));
    }
    // One byte more than the limit, so a file that grew after the size check is refused too.
    let mut bytes = Vec::new();
    (&mut file)
        .take(CREDENTIAL_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read the credential file {shown}: {e}"))?;
    if bytes.len() as u64 > CREDENTIAL_MAX_BYTES {
        return Err(format!(
            "the credential file {shown} is longer than {CREDENTIAL_MAX_BYTES} bytes"
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("the credential file {shown} is not UTF-8 text"))?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if text.is_empty() {
        return Err(format!("the credential file {shown} is empty"));
    }
    Ok(Credential::new(text))
}

/// Writes a new secret to `path`, made new with mode 0600 and never through a link, fsynced,
/// and returns its digest. The secret leaves this function only as that digest.
fn write_secret(path: &Path) -> Result<[u8; 32]> {
    // MARK(refactor-run-queue-session-secret-file-best-practice-his-yes-2026-11-21): a stored session secret; review its home with Valv or the core daemon.
    let secret = random_hex(SECRET_BYTES).context("cannot draw a secret")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .with_context(|| format!("cannot make {}", path.display()))?;
    file.write_all(secret.as_bytes())
        .and_then(|()| durable::sync_file(&file))
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(digest(secret.as_bytes()))
}

/// Makes `dir` with mode 0700. Its parent must exist, and nothing may be at `dir`: mkdir never
/// follows a link there.
fn make_private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("cannot make {}", dir.display()))
}

/// Whether `path` is a real folder owned by this user: `false` when nothing is there, an error
/// for a link or anything else.
fn own_folder(path: &Path) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    if meta.file_type().is_symlink() {
        bail!("{} is a link; nothing behind it is touched", path.display());
    }
    if !meta.is_dir() {
        bail!("{} is not a folder; it is left alone", path.display());
    }
    if meta.uid() != effective_uid() {
        bail!(
            "{} is not owned by this user; it is left alone",
            path.display()
        );
    }
    Ok(true)
}

/// The device and inode of `path` itself, never of what a link names.
fn identity_of(path: &Path) -> Result<(u64, u64)> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok((meta.dev(), meta.ino()))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(bytes));
    out
}

/// Compares all 32 bytes whatever the first difference.
fn same_digest(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn effective_uid() -> u32 {
    // SAFETY: geteuid(2) takes no argument and always succeeds.
    unsafe { libc::geteuid() }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::TempDir;

    use super::*;
    use crate::heavy_queue::config::tests::GOOD;

    const STATE_DIR: &str = r#"state_dir = "/Volumes/HyllaBuild/heavy-queue""#;

    /// The test config with the operators `ada` and `bo`, its state folder in `dir`; nothing
    /// here touches its other paths.
    fn config(dir: &TempDir) -> Config {
        let mut config = lanes_only(dir);
        config.run_env = crate::heavy_queue::config::RunEnv::Operator;
        for name in ["ada", "bo"] {
            config.operators.insert(
                name.into(),
                Assignment {
                    session: format!("{name}-session"),
                    card: format!("lane-{name}"),
                },
            );
        }
        config.checked().unwrap()
    }

    /// The test config with no operator, its state folder in `dir`.
    fn lanes_only(dir: &TempDir) -> Config {
        let state = dir.path().join("state");
        assert!(
            GOOD.contains(STATE_DIR),
            "the config fixture moved its state_dir"
        );
        let line = format!("state_dir = {:?}", state.to_str().unwrap());
        let text = GOOD.replacen(STATE_DIR, &line, 1);
        Config::parse(&text).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// The secret the issuer wrote for `holder`, read as the client reads it.
    fn secret(issuer: &FileIssuer, holder: &str) -> Credential {
        read_credential_file(&issuer.credential_path(holder).unwrap()).unwrap()
    }

    /// Writes `bytes` to a new file `name` in `dir` with `mode`.
    fn file_with(dir: &TempDir, name: &str, bytes: &[u8], mode: u32) -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn a_secret_with_real_syncs_flushes_the_file() {
        let dir = TempDir::new().unwrap();
        let _real = durable::real_syncs();
        let before = durable::counts();
        write_secret(&dir.path().join(CREDENTIAL_FILE)).unwrap();
        assert_eq!(
            durable::since(before),
            durable::Counts {
                real_files: 1,
                ..durable::Counts::default()
            }
        );
    }

    #[test]
    fn create_with_real_syncs_flushes_each_secret_its_folder_the_grants_and_the_state() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        let grants = config.operators.len() as u64;
        assert!(grants > 0, "the config fixture names no operator");
        let _real = durable::real_syncs();
        let before = durable::counts();
        FileIssuer::create(&config).unwrap();
        assert_eq!(
            durable::since(before),
            durable::Counts {
                real_files: grants,
                real_dirs: grants + 2,
                ..durable::Counts::default()
            }
        );
    }

    #[test]
    fn create_makes_owner_only_folders_and_files() {
        let dir = TempDir::new().unwrap();
        let issuer = FileIssuer::create(&config(&dir)).unwrap();
        assert_eq!(mode(issuer.grants_dir()), 0o700);
        for holder in ["ada", "bo"] {
            assert_eq!(mode(&issuer.grants_dir().join(holder)), 0o700, "{holder}");
            let file = issuer.credential_path(holder).unwrap();
            assert_eq!(mode(&file), 0o600, "{holder}");
            assert!(fs::symlink_metadata(&file).unwrap().file_type().is_file());
            let text = secret(&issuer, holder);
            assert_eq!(text.expose().len(), 2 * SECRET_BYTES, "{holder}");
        }
        assert_eq!(issuer.credential_path("cy"), None);
    }

    #[test]
    fn a_secret_verifies_to_its_operators_principal() {
        let dir = TempDir::new().unwrap();
        let issuer = FileIssuer::create(&config(&dir)).unwrap();
        assert_eq!(
            issuer.verify(&secret(&issuer, "ada")).unwrap(),
            Principal {
                session_id: "ada-session".into(),
                holder: "ada".into(),
                grant: Some(GrantRef {
                    assignment_id: "lane-ada.ada".into(),
                    assignee: "ada-session".into(),
                    generation: 0,
                    job: OPERATOR_JOB.into(),
                    card: "lane-ada".into(),
                }),
            }
        );
        let bo = issuer.verify(&secret(&issuer, "bo")).unwrap();
        assert_eq!(bo.session_id, "bo-session");
        assert_eq!(bo.holder, "bo");
    }

    #[test]
    fn only_operators_get_secret_files() {
        let dir = TempDir::new().unwrap();
        let issuer = FileIssuer::create(&lanes_only(&dir)).unwrap();
        let made: Vec<_> = fs::read_dir(issuer.grants_dir()).unwrap().collect();
        assert!(made.is_empty(), "a lane gets no secret: {made:?}");
        for name in ["ada", "wt-ada"] {
            assert_eq!(issuer.credential_path(name), None, "{name}");
        }
    }

    #[test]
    fn an_operator_gets_a_secret_bound_to_no_worktree() {
        let dir = TempDir::new().unwrap();
        let mut config = config(&dir);
        config.operators.insert(
            "orch".into(),
            Assignment {
                session: "orch-session".into(),
                card: "orch-card".into(),
            },
        );
        let issuer = FileIssuer::create(&config.checked().unwrap()).unwrap();
        assert_eq!(mode(&issuer.credential_path("orch").unwrap()), 0o600);
        let principal = issuer.verify(&secret(&issuer, "orch")).unwrap();
        assert_eq!(principal.session_id, "orch-session");
        assert_eq!(principal.holder, "orch");
        assert_eq!(principal.grant.unwrap().job, OPERATOR_JOB);
        assert_eq!(
            issuer.verify(&secret(&issuer, "ada")).unwrap().holder,
            "ada"
        );
    }

    #[test]
    fn a_wrong_secret_is_refused_with_the_fixed_text() {
        let dir = TempDir::new().unwrap();
        let issuer = FileIssuer::create(&config(&dir)).unwrap();
        let mut near = secret(&issuer, "ada").expose().to_string();
        let last = if near.ends_with('0') { "1" } else { "0" };
        near.replace_range(near.len() - 1.., last);
        for wrong in [near.as_str(), "", "made-up"] {
            let err = issuer.verify(&Credential::new(wrong)).unwrap_err();
            assert_eq!(err, Refused(NOT_ISSUED.into()));
        }
    }

    #[test]
    fn two_creates_give_different_secrets() {
        let (one, two) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let first = FileIssuer::create(&config(&one)).unwrap();
        let second = FileIssuer::create(&config(&two)).unwrap();
        let (a1, a2) = (secret(&first, "ada"), secret(&second, "ada"));
        assert_ne!(a1, a2);
        assert_ne!(secret(&first, "ada"), secret(&first, "bo"));
        assert!(second.verify(&a1).is_err());
    }

    #[test]
    fn an_old_grants_folder_is_replaced() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        let old = config.state_dir.join(GRANTS_DIR).join("ada");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(CREDENTIAL_FILE), "stale").unwrap();
        let issuer = FileIssuer::create(&config).unwrap();
        let fresh = secret(&issuer, "ada");
        assert_ne!(fresh.expose(), "stale");
        assert!(issuer.verify(&Credential::new("stale")).is_err());
    }

    #[test]
    fn a_link_where_the_grants_folder_would_be_is_refused_and_nothing_behind_it_changes() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        fs::create_dir_all(&config.state_dir).unwrap();
        let behind = dir.path().join("behind");
        fs::create_dir(&behind).unwrap();
        fs::write(behind.join("kept"), "kept").unwrap();
        let link = config.state_dir.join(GRANTS_DIR);
        symlink(&behind, &link).unwrap();
        let err = FileIssuer::create(&config).unwrap_err();
        assert!(format!("{err:#}").contains("is a link"), "{err:#}");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let names: Vec<_> = fs::read_dir(&behind)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["kept"]);
        assert_eq!(fs::read_to_string(behind.join("kept")).unwrap(), "kept");
    }

    #[test]
    fn a_file_where_the_grants_folder_would_be_is_refused_and_kept() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        fs::create_dir_all(&config.state_dir).unwrap();
        let path = config.state_dir.join(GRANTS_DIR);
        fs::write(&path, "kept").unwrap();
        let err = FileIssuer::create(&config).unwrap_err();
        assert!(format!("{err:#}").contains("not a folder"), "{err:#}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
    }

    #[test]
    fn drop_removes_the_grants_folder() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        let issuer = FileIssuer::create(&config).unwrap();
        let grants = issuer.grants_dir().to_path_buf();
        assert!(grants.is_dir());
        drop(issuer);
        assert!(fs::symlink_metadata(&grants).is_err());
        assert!(config.state_dir.is_dir());
    }

    #[test]
    fn dropping_an_issuer_leaves_a_later_issuers_folder_alone() {
        let dir = TempDir::new().unwrap();
        let config = config(&dir);
        let first = FileIssuer::create(&config).unwrap();
        let second = FileIssuer::create(&config).unwrap();
        assert_eq!(first.grants_dir(), second.grants_dir());
        drop(first);
        let ada = secret(&second, "ada");
        assert_eq!(second.verify(&ada).unwrap().holder, "ada");
        let grants = second.grants_dir().to_path_buf();
        drop(second);
        assert!(fs::symlink_metadata(&grants).is_err());
    }

    #[test]
    fn no_debug_line_shows_a_secret() {
        let dir = TempDir::new().unwrap();
        let issuer = FileIssuer::create(&config(&dir)).unwrap();
        let shown = format!("{issuer:?}");
        for holder in ["ada", "bo"] {
            let text = secret(&issuer, holder);
            assert!(!shown.contains(text.expose()), "{shown}");
            assert!(!format!("{text:?}").contains(text.expose()));
        }
        let err = issuer.verify(&Credential::new("made-up")).unwrap_err();
        assert!(!format!("{err:?}").contains("made-up"));
    }

    #[test]
    fn the_client_reads_an_owner_only_file_and_trims_one_newline() {
        let dir = TempDir::new().unwrap();
        let plain = file_with(&dir, "plain", b"abc", 0o600);
        assert_eq!(read_credential_file(&plain).unwrap().expose(), "abc");
        let one = file_with(&dir, "one", b"abc\n", 0o400);
        assert_eq!(read_credential_file(&one).unwrap().expose(), "abc");
        let two = file_with(&dir, "two", b"abc\n\n", 0o600);
        assert_eq!(read_credential_file(&two).unwrap().expose(), "abc\n");
        let full = "a".repeat(CREDENTIAL_MAX_BYTES as usize);
        let full_path = file_with(&dir, "full", full.as_bytes(), 0o600);
        assert_eq!(read_credential_file(&full_path).unwrap().expose(), full);
    }

    #[test]
    fn the_client_refuses_a_relative_path() {
        let relative = Path::new("grants/ada/credential");
        let err = read_credential_file(relative).unwrap_err();
        assert!(err.contains("not an absolute path"), "{err}");
    }

    #[test]
    fn the_client_refuses_a_link() {
        let dir = TempDir::new().unwrap();
        let target = file_with(&dir, "target", b"secret-text", 0o600);
        let link = dir.path().join("link");
        symlink(&target, &link).unwrap();
        let err = read_credential_file(&link).unwrap_err();
        assert!(err.contains("is a link"), "{err}");
        assert!(!err.contains("secret-text"), "{err}");
    }

    #[test]
    fn the_client_refuses_a_file_group_or_other_may_open() {
        let dir = TempDir::new().unwrap();
        for (name, mode) in [("g-read", 0o640), ("o-read", 0o604), ("g-write", 0o620)] {
            let path = file_with(&dir, name, b"secret-text", mode);
            let err = read_credential_file(&path).unwrap_err();
            assert!(err.contains("group and other"), "{name}: {err}");
            assert!(!err.contains("secret-text"), "{err}");
        }
    }

    #[test]
    fn the_client_refuses_an_oversized_file() {
        let dir = TempDir::new().unwrap();
        let long = "a".repeat(CREDENTIAL_MAX_BYTES as usize + 1);
        let path = file_with(&dir, "long", long.as_bytes(), 0o600);
        let err = read_credential_file(&path).unwrap_err();
        assert!(err.contains("longer than 256 bytes"), "{err}");
    }

    #[test]
    fn the_client_refuses_a_fifo_without_waiting_for_a_writer() {
        let dir = TempDir::new().unwrap();
        let fifo = dir.path().join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives across the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let err = read_credential_file(&fifo).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    #[test]
    fn the_client_refuses_a_folder_a_missing_file_and_an_empty_one() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let err = read_credential_file(&folder).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
        let err = read_credential_file(&dir.path().join("missing")).unwrap_err();
        assert!(err.contains("cannot read"), "{err}");
        for (name, bytes) in [("empty", &b""[..]), ("newline", &b"\n"[..])] {
            let path = file_with(&dir, name, bytes, 0o600);
            let err = read_credential_file(&path).unwrap_err();
            assert!(err.contains("is empty"), "{name}: {err}");
        }
    }
}
