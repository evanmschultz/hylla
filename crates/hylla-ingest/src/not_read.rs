//! Files the main walk leaves out, counted and named so none is dropped
//! silently. Some are read another way (a build surface,
//! dependency data) and are reported apart from those not read at all.
//! Grouped by reason, then by top-level entry, so a vendored tree of
//! thousands of files reads as one line.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::skiplist::SkipList;

/// Why the main walk left a file out. Order is report order: the reasons
/// that read nothing first, then the ones read another way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotReadReason {
    /// `.env`, any `*.env` or any `.env.*` file but `.env.example`: may hold
    /// secrets, so it is never ingested.
    NeverIngested,
    /// A private key, a certificate or a credential store, known by its name
    /// ([`is_key_or_certificate`]) or, for a file bound for the plain-text
    /// route, by its content ([`holds_private_key`]): may hold secrets,
    /// so it is never read in.
    KeyOrCertificate,
    /// On the declared skip list (`ingest.skip`, over the shipped definition).
    SkipList,
    /// A dot-named file or directory.
    Hidden,
    /// A file with no parser whose bytes are not UTF-8 or hold a NUL byte
    /// (as git and ripgrep judge a binary): not text, so it is never split as
    /// text.
    NotText,
    /// A file with no parser larger than the declared plain-text size limit
    /// (`ingest.skip.plain_text_max_bytes`), known from its size before any
    /// read: never read in, so a multi-gigabyte log is neither read whole nor
    /// embedded.
    OverSizeLimit,
    /// Read by its build-surface reader (Dockerfile, CI workflow), not the
    /// main walk, so the two never mint one node twice.
    BuildSurface,
    /// A lockfile, read by the lockfile surface as dependency data.
    DependencyData,
}

impl NotReadReason {
    /// The file name barred from every ingest.
    pub const NEVER_INGESTED_NAME: &'static str = hylla_model::NEVER_INGESTED_NAME;

    /// The dot-named file ingest reads: an env template carries the
    /// variable names a project reads and none of their values.
    pub const ENV_TEMPLATE_NAME: &'static str = hylla_model::ENV_TEMPLATE_NAME;

    /// Why `path` is left out of the main walk under the declared `skip`
    /// list, or `None` when the main walk reads it. Most specific reason
    /// first: `.env` and `.github/workflows` are dot paths too. Each reason
    /// mirrors what its surface reader does: the Dockerfile and workflow
    /// readers ignore the skip list, the Dockerfile reader skips dot paths
    /// and the workflow reader reads `.github/workflows` by name; the lockfile
    /// reader honours the skip list and skips dot paths, so a lockfile either
    /// falls to the reason that reads nothing, or is dependency data.
    ///
    /// `.env.example` is a dot file the walk reads, unless a directory above
    /// it is a dot path too: only the file's own name is exempt.
    #[must_use]
    pub fn of(path: &Utf8Path, skip: &SkipList) -> Option<Self> {
        let name = path.file_name();
        let hidden = if name == Some(Self::ENV_TEMPLATE_NAME) {
            path.parent().is_some_and(crate::walker::is_hidden)
        } else {
            crate::walker::is_hidden(path)
        };
        let lockfile = name.is_some_and(crate::surfaces::lockfile::is_lockfile_name);
        if hylla_model::is_never_ingested(path) {
            Some(Self::NeverIngested)
        } else if is_key_or_certificate(path) {
            Some(Self::KeyOrCertificate)
        } else if !lockfile
            && crate::surfaces::classify::is_surface_owned(path)
            && !(hidden && name.is_some_and(crate::surfaces::dockerfile::is_dockerfile_name))
        {
            Some(Self::BuildSurface)
        } else if skip.matching_rule(path).is_some() {
            Some(Self::SkipList)
        } else if hidden {
            Some(Self::Hidden)
        } else if lockfile {
            Some(Self::DependencyData)
        } else {
            None
        }
    }

    /// `true` when another reader ingests the file.
    #[must_use]
    pub fn is_read_another_way(self) -> bool {
        matches!(self, Self::BuildSurface | Self::DependencyData)
    }

    /// The reason as the report names it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NeverIngested => "Never ingested (may hold secrets)",
            Self::KeyOrCertificate => "Private key or certificate (may hold secrets)",
            Self::SkipList => "On the skip list",
            Self::Hidden => "Dot paths",
            Self::NotText => "Not text (not UTF-8, or a NUL byte)",
            Self::OverSizeLimit => {
                "Over the plain-text size limit (`ingest.skip.plain_text_max_bytes`)"
            }
            Self::BuildSurface => "As a build surface",
            Self::DependencyData => "As dependency data",
        }
    }
}

/// Extensions of private keys, certificates and credential stores, compared
/// ignoring ASCII case. Never read under any declaration: unlike the skip
/// list, no setting can bring them back.
const KEY_OR_CERTIFICATE_EXTENSIONS: &[&str] = &[
    "pem", "key", "crt", "p12", "pfx", "ppk", "asc", "gpg", "ovpn", "keystore", "jks", "tfstate",
];

/// Name endings of credential files whose last extension alone says nothing
/// (`.backup`), compared ignoring ASCII case.
const KEY_OR_CERTIFICATE_SUFFIXES: &[&str] = &[".tfstate.backup"];

/// Whole file names of credential files, compared ignoring ASCII case.
const KEY_OR_CERTIFICATE_NAMES: &[&str] = &[".netrc", ".npmrc", ".pypirc", ".htpasswd"];

/// SSH private key names: the name alone, or with any extension but `.pub`
/// (`id_rsa.old`), compared ignoring ASCII case. `id_rsa.pub` is the public
/// half and is read.
const SSH_KEY_NAMES: &[&str] = &[
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_ecdsa_sk",
    "id_ed25519_sk",
];

/// Whether `path` names a private key, a certificate or a credential store
/// by its name.
#[must_use]
pub fn is_key_or_certificate(path: &Utf8Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    let by_extension = path.extension().is_some_and(|ext| {
        KEY_OR_CERTIFICATE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
    });
    let ssh_key = SSH_KEY_NAMES.iter().any(|key| {
        lower == *key
            || lower
                .strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|_| !lower.ends_with(".pub"))
    });
    by_extension
        || ssh_key
        || KEY_OR_CERTIFICATE_NAMES.contains(&lower.as_str())
        || KEY_OR_CERTIFICATE_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
}

/// What follows `-----BEGIN` on the line that opens a private key: a PEM
/// private key of any kind, a PGP private key block, an OpenVPN static key.
const PRIVATE_KEY_MARKERS: &[&[u8]] = &[
    b"PRIVATE KEY-----",
    b"PRIVATE KEY BLOCK-----",
    b"OpenVPN Static key",
];

/// What a line that opens a private key starts with, after any byte-order
/// mark and leading whitespace: a PuTTY key file, an SSH2 encrypted key, an
/// age secret key. Built in pieces so no scanner takes this source for a key.
const PRIVATE_KEY_LINE_STARTS: &[&[u8]] = &[
    b"PuTTY-User-Key-File",
    concat!("---- BEGIN SSH2 ENCRYPTED ", "PRIVATE KEY ----").as_bytes(),
    concat!("AGE-SECRET-", "KEY-1").as_bytes(),
];

/// Whether any line of `bytes` opens a private key: it holds `-----BEGIN`
/// and, after it, one of [`PRIVATE_KEY_MARKERS`], or it starts with one of
/// [`PRIVATE_KEY_LINE_STARTS`]. The caller passes every byte of the file it
/// holds, so a key anywhere in them is found, and a file whose name hides
/// what it is never reaches a node, the keyword index or an embedding.
///
/// One pass, with no allocation: each line is searched once for
/// `-----BEGIN`, and only a line that holds it is searched for the markers.
/// The cost is linear in `bytes`, at most a few compares per byte.
#[must_use]
pub fn holds_private_key(bytes: &[u8]) -> bool {
    const BEGIN: &[u8] = b"-----BEGIN";
    const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";
    bytes.split(|b| *b == b'\n').any(|line| {
        let start = line.strip_prefix(BYTE_ORDER_MARK).unwrap_or(line);
        let indent = start
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .unwrap_or(start.len());
        let start = &start[indent..];
        PRIVATE_KEY_LINE_STARTS
            .iter()
            .any(|opening| start.starts_with(opening))
            || find(line, BEGIN).is_some_and(|at| {
                let rest = &line[at + BEGIN.len()..];
                PRIVATE_KEY_MARKERS
                    .iter()
                    .any(|marker| find(rest, marker).is_some())
            })
    })
}

/// Where `needle` first starts in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Files under one top-level entry left out for one reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotReadGroup {
    /// Why they were left out.
    pub reason: NotReadReason,
    /// The top-level entry: `vendor/` for a directory, the name for a file.
    pub group: String,
    /// Every such file, root-relative, in path order.
    pub files: Vec<Utf8PathBuf>,
}

/// Every file one walk left out of the main walk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotRead {
    /// By reason, then group.
    pub groups: Vec<NotReadGroup>,
}

/// Groups per reason named in the one-line summary before the rest fold.
const GROUPS_NAMED: usize = 4;

impl NotRead {
    /// Records `path` as left out for `reason`.
    pub fn push(&mut self, reason: NotReadReason, path: Utf8PathBuf) {
        let group = group_of(&path);
        match self
            .groups
            .binary_search_by(|g| (g.reason, g.group.as_str()).cmp(&(reason, group.as_str())))
        {
            Ok(at) => {
                let files = &mut self.groups[at].files;
                let slot = files.binary_search(&path).unwrap_or_else(|at| at);
                files.insert(slot, path);
            }
            Err(at) => self.groups.insert(
                at,
                NotReadGroup {
                    reason,
                    group,
                    files: vec![path],
                },
            ),
        }
    }

    /// Files left out of the main walk, all reasons.
    #[must_use]
    pub fn total(&self) -> usize {
        self.groups.iter().map(|g| g.files.len()).sum()
    }

    /// `true` when the walk left nothing out.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// `vendor/` for `vendor/a/b.jl`; `logo.png` for `logo.png`.
fn group_of(path: &Utf8Path) -> String {
    let mut parts = path.components();
    let first = parts.next().map_or("", |c| c.as_str());
    if parts.next().is_some() {
        format!("{first}/")
    } else {
        first.to_owned()
    }
}

/// `1 file` / `3 files`.
fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

/// One headed section: the count, then one line per reason naming each
/// group, folded after [`GROUPS_NAMED`].
fn section(f: &mut fmt::Formatter<'_>, heading: &str, groups: &[&NotReadGroup]) -> fmt::Result {
    let total: usize = groups.iter().map(|g| g.files.len()).sum();
    write!(f, "{heading}: {}.", files(total))?;
    let mut rest = groups;
    while let Some(first) = rest.first() {
        let end = rest
            .iter()
            .position(|g| g.reason != first.reason)
            .unwrap_or(rest.len());
        let (same, tail) = rest.split_at(end);
        rest = tail;
        let count: usize = same.iter().map(|g| g.files.len()).sum();
        let named: Vec<String> = same
            .iter()
            .take(GROUPS_NAMED)
            .map(|g| {
                if g.files.len() == 1 {
                    format!("`{}`", g.files[0])
                } else {
                    format!("`{}` ({})", g.group, g.files.len())
                }
            })
            .collect();
        write!(
            f,
            "\n- {}: {}: {}",
            first.reason.label(),
            files(count),
            named.join(", ")
        )?;
        if same.len() > GROUPS_NAMED {
            write!(f, ", and {} more", same.len() - GROUPS_NAMED)?;
        }
        f.write_str(".")?;
    }
    Ok(())
}

/// "Not read", then "Read another way", each only when it has files. Empty
/// when nothing was left out.
impl fmt::Display for NotRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (read, unread): (Vec<&NotReadGroup>, Vec<&NotReadGroup>) = self
            .groups
            .iter()
            .partition(|g| g.reason.is_read_another_way());
        if !unread.is_empty() {
            section(f, "Not read", &unread)?;
        }
        if !read.is_empty() {
            if !unread.is_empty() {
                f.write_str("\n")?;
            }
            section(f, "Read another way", &read)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_most_specific_first() {
        let of = |p: &str| NotReadReason::of(Utf8Path::new(p), &SkipList::shipped());
        assert_eq!(of(".env"), Some(NotReadReason::NeverIngested));
        assert_eq!(of("app/.env"), Some(NotReadReason::NeverIngested));
        assert_eq!(of(".ENV"), Some(NotReadReason::NeverIngested));
        for env in [
            "prod.env",
            "config/app.ENV",
            "vendor/x.env",
            ".config/y.env",
            ".env.local",
            "svc/.ENV.production",
            ".env.Example",
            "Dockerfile.env",
            ".github/workflows/.env.yml",
        ] {
            assert_eq!(
                of(env),
                Some(NotReadReason::NeverIngested),
                "{env} is never ingested, ahead of any skip or dot-path reason"
            );
        }
        assert_eq!(of(".env.example"), None, "an env template is read");
        assert_eq!(of("svc/.env.example"), None, "an env template is read");
        assert_eq!(
            of(".config/.env.example"),
            Some(NotReadReason::Hidden),
            "only the template's own name is exempt from the dot-path rule"
        );
        assert_eq!(of("Dockerfile"), Some(NotReadReason::BuildSurface));
        assert_eq!(
            of(".github/workflows/ci.yml"),
            Some(NotReadReason::BuildSurface)
        );
        assert_eq!(of("vendor/solver.jl"), Some(NotReadReason::SkipList));
        assert_eq!(of("logo.png"), Some(NotReadReason::SkipList));
        assert_eq!(of(".config/tool.jl"), Some(NotReadReason::Hidden));
        assert_eq!(of("src/lib.rs"), None);
        for key in [
            "server.pem",
            "tls/site.KEY",
            "ca.crt",
            "id.p12",
            "vendor/cert.pfx",
        ] {
            assert_eq!(
                of(key),
                Some(NotReadReason::KeyOrCertificate),
                "{key} is never read, ahead of any skip reason"
            );
        }
        assert_eq!(of(".env.pem"), Some(NotReadReason::NeverIngested));
    }

    /// Every lockfile the lockfile surface reads is reported as read; one it
    /// does not read — under a skip-listed folder, or hidden — says why.
    #[test]
    fn surfaced_lockfiles_are_read_as_dependency_data() {
        let of = |p: &str| NotReadReason::of(Utf8Path::new(p), &SkipList::shipped());
        for path in [
            "Cargo.lock",
            "app/package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "svc/go.sum",
            "py/poetry.lock",
        ] {
            assert_eq!(of(path), Some(NotReadReason::DependencyData), "{path}");
            assert!(NotReadReason::DependencyData.is_read_another_way());
        }
        assert_eq!(
            of("node_modules/pkg/package-lock.json"),
            Some(NotReadReason::SkipList)
        );
        assert_eq!(of(".config/Cargo.lock"), Some(NotReadReason::Hidden));
        // A declared filename on the skip list drops the lockfile unread.
        assert_eq!(
            NotReadReason::of(
                Utf8Path::new("yarn.lock"),
                &SkipList::from_literals(&["yarn.lock"], &[], &[])
            ),
            Some(NotReadReason::SkipList)
        );
        for reason in [
            NotReadReason::NeverIngested,
            NotReadReason::SkipList,
            NotReadReason::Hidden,
        ] {
            assert!(!reason.is_read_another_way(), "{reason:?}");
        }
    }

    /// The Dockerfile surface skips dot paths, so a hidden Dockerfile is not
    /// read; the workflow surface reads `.github/workflows` by name.
    #[test]
    fn a_hidden_dockerfile_is_not_read_but_a_workflow_is() {
        let of = |p: &str| NotReadReason::of(Utf8Path::new(p), &SkipList::shipped());
        for path in [
            ".devcontainer/Dockerfile",
            ".docker/api.Dockerfile",
            ".github/workflows/Dockerfile",
        ] {
            assert_eq!(of(path), Some(NotReadReason::Hidden), "{path}");
        }
        assert_eq!(of("vendor/Dockerfile"), Some(NotReadReason::BuildSurface));
        assert_eq!(
            of(".github/workflows/ci.yml"),
            Some(NotReadReason::BuildSurface)
        );
    }

    #[test]
    fn groups_fold_by_reason_and_top_level_entry() {
        let mut not_read = NotRead::default();
        for p in [
            "vendor/b.jl",
            "vendor/a.jl",
            "logo.png",
            ".env",
            "dist/app.js",
            "build/x",
            "archive.zip",
            "target/debug/y",
        ] {
            let path = Utf8PathBuf::from(p);
            not_read.push(
                NotReadReason::of(&path, &SkipList::shipped()).expect("left out"),
                path,
            );
        }
        assert_eq!(not_read.total(), 8);
        let vendor = not_read
            .groups
            .iter()
            .find(|g| g.group == "vendor/")
            .expect("vendor group");
        assert_eq!(vendor.files, ["vendor/a.jl", "vendor/b.jl"]);
        assert_eq!(
            not_read.to_string(),
            "Not read: 8 files.\n\
             - Never ingested (may hold secrets): 1 file: `.env`.\n\
             - On the skip list: 7 files: `archive.zip`, `build/x`, `dist/app.js`, \
             `logo.png`, and 2 more."
        );
    }

    /// Files read another way never sit under the "Not read" heading.
    #[test]
    fn files_read_another_way_are_headed_apart() {
        let mut not_read = NotRead::default();
        for p in ["Cargo.lock", "Dockerfile", ".env", "logo.png"] {
            let path = Utf8PathBuf::from(p);
            not_read.push(
                NotReadReason::of(&path, &SkipList::shipped()).expect("left out"),
                path,
            );
        }
        assert_eq!(
            not_read.to_string(),
            "Not read: 2 files.\n\
             - Never ingested (may hold secrets): 1 file: `.env`.\n\
             - On the skip list: 1 file: `logo.png`.\n\
             Read another way: 2 files.\n\
             - As a build surface: 1 file: `Dockerfile`.\n\
             - As dependency data: 1 file: `Cargo.lock`."
        );

        let mut read_only = NotRead::default();
        read_only.push(NotReadReason::DependencyData, "Cargo.lock".into());
        assert_eq!(
            read_only.to_string(),
            "Read another way: 1 file.\n- As dependency data: 1 file: `Cargo.lock`."
        );
    }

    /// A key, a file that is not text and one over the plain-text size
    /// limit are named under "Not read", each with its own reason, in report
    /// order; the size line names the setting that holds the limit.
    #[test]
    fn keys_non_text_and_oversized_files_are_named_with_their_reason() {
        let mut not_read = NotRead::default();
        not_read.push(NotReadReason::OverSizeLimit, "huge.log".into());
        not_read.push(NotReadReason::NotText, "blob.bin".into());
        not_read.push(NotReadReason::KeyOrCertificate, "server.pem".into());
        for reason in [
            NotReadReason::NotText,
            NotReadReason::KeyOrCertificate,
            NotReadReason::OverSizeLimit,
        ] {
            assert!(!reason.is_read_another_way(), "{reason:?}");
        }
        assert_eq!(
            not_read.to_string(),
            "Not read: 3 files.\n\
             - Private key or certificate (may hold secrets): 1 file: `server.pem`.\n\
             - Not text (not UTF-8, or a NUL byte): 1 file: `blob.bin`.\n\
             - Over the plain-text size limit (`ingest.skip.plain_text_max_bytes`): 1 file: `huge.log`."
        );
        assert_eq!(
            serde_json::to_value(NotReadReason::OverSizeLimit).expect("serializes"),
            "over_size_limit"
        );
    }

    /// Every name that marks a private key, a certificate or a credential
    /// store is never read, ahead of the dot-path reason; a public key and a
    /// look-alike name are read.
    #[test]
    fn keys_and_credential_files_are_known_by_name() {
        let cases: &[(&str, bool)] = &[
            ("server.pem", true),
            ("tls/site.KEY", true),
            ("id_rsa", true),
            ("home/.ssh/id_ed25519", true),
            ("ID_DSA", true),
            ("id_ecdsa.old", true),
            ("id_rsa.bak", true),
            ("id_ed25519_sk", true),
            ("home/.ssh/ID_ECDSA_SK", true),
            ("id_ecdsa_sk.old", true),
            ("putty/me.ppk", true),
            ("release.asc", true),
            ("secrets.GPG", true),
            ("vpn/office.ovpn", true),
            ("android/app.keystore", true),
            ("trust.jks", true),
            ("infra/terraform.tfstate", true),
            ("infra/terraform.tfstate.backup", true),
            (".netrc", true),
            ("web/.npmrc", true),
            (".pypirc", true),
            ("site/.htpasswd", true),
            ("id_rsa.pub", false),
            ("home/.ssh/id_ed25519.PUB", false),
            ("id_ed25519_sk.pub", false),
            ("id_ecdsa_sk_notes.md", false),
            ("id_rsa_notes.md", false),
            ("my_id_rsa.md", false),
            ("notes.backup", false),
            ("npmrc", false),
            ("src/key.rs", false),
            ("keys.md", false),
        ];
        for (path, key) in cases {
            assert_eq!(is_key_or_certificate(Utf8Path::new(path)), *key, "{path}");
            if *key {
                assert_eq!(
                    NotReadReason::of(Utf8Path::new(path), &SkipList::shipped()),
                    Some(NotReadReason::KeyOrCertificate),
                    "{path} is never read, under its reason"
                );
            }
        }
    }

    /// A private key is known by any line of the file, whatever its name and
    /// wherever the line sits: a BEGIN line naming a private key, a PGP
    /// private key block or an OpenVPN static key, or a line that opens a
    /// PuTTY key file, an SSH2 encrypted key or an age secret key, after any
    /// byte-order mark or indent. Public keys, certificates and those words
    /// in the middle of a line are not keys.
    #[test]
    fn private_keys_are_known_by_any_line() {
        // Built in pieces so no scanner takes this source for a key.
        let line = |kind: &str| format!("-----BEGIN {kind}{}", "PRIVATE KEY-----");
        let body = "\nFAKEKEYFILLER\n-----END-----\n";
        // The BEGIN line after a filler line of `before` bytes and its newline.
        let after = |before: usize| {
            format!("{}\n{}{body}", "x".repeat(before), line("OPENSSH ")).into_bytes()
        };
        let ssh2 = format!("---- BEGIN SSH2 ENCRYPTED {}", "PRIVATE KEY ----");
        let age = concat!("AGE-SECRET-", "KEY-1");
        let mut not_utf8 = vec![0xff, 0xfe, b'\n'];
        not_utf8.extend_from_slice(line("RSA ").as_bytes());
        let cases: Vec<(String, Vec<u8>, bool)> = vec![
            (
                "openssh".into(),
                format!("{}{body}", line("OPENSSH ")).into_bytes(),
                true,
            ),
            (
                "rsa".into(),
                format!("{}{body}", line("RSA ")).into_bytes(),
                true,
            ),
            (
                "pkcs8".into(),
                format!("{}{body}", line("")).into_bytes(),
                true,
            ),
            (
                "encrypted".into(),
                format!("{}{body}", line("ENCRYPTED ")).into_bytes(),
                true,
            ),
            (
                "after a comment".into(),
                format!("# deploy\n\n{}{body}", line("EC ")).into_bytes(),
                true,
            ),
            ("not utf-8 before it".into(), not_utf8, true),
            (
                "pgp".into(),
                format!("-----BEGIN PGP {}{body}", "PRIVATE KEY BLOCK-----").into_bytes(),
                true,
            ),
            (
                "openvpn static key".into(),
                format!(
                    "# 2048 bit\n-----BEGIN {} V1-----{body}",
                    "OpenVPN Static key"
                )
                .into_bytes(),
                true,
            ),
            (
                "pgp public key".into(),
                b"-----BEGIN PGP PUBLIC KEY BLOCK-----\nFAKE\n".to_vec(),
                false,
            ),
            (
                "putty".into(),
                b"PuTTY-User-Key-File-3: ssh-ed25519\nFAKEKEYFILLER\n".to_vec(),
                true,
            ),
            (
                "putty word later".into(),
                b"notes on PuTTY-User-Key-File-3\n".to_vec(),
                false,
            ),
            (
                "public key".into(),
                b"-----BEGIN PUBLIC KEY-----\nFAKE\n".to_vec(),
                false,
            ),
            (
                "certificate".into(),
                b"-----BEGIN CERTIFICATE-----\nFAKE\n".to_vec(),
                false,
            ),
            (
                "words split over two lines".into(),
                format!("-----BEGIN OPENSSH\n{}", "PRIVATE KEY-----").into_bytes(),
                false,
            ),
            (
                "words in the wrong order".into(),
                format!("{} -----BEGIN\n", "PRIVATE KEY-----").into_bytes(),
                false,
            ),
            ("starting at byte 4096".into(), after(4095), true),
            ("cut by byte 4096".into(), after(4090), true),
            ("cut by byte 8192".into(), after(8185), true),
            (
                "in the last line with no newline".into(),
                format!("notes\n{}", line("OPENSSH ")).into_bytes(),
                true,
            ),
            (
                "crlf".into(),
                format!("# deploy\r\n{}\r\nFAKE\r\n-----END-----\r\n", line("RSA ")).into_bytes(),
                true,
            ),
            (
                "putty after a byte-order mark".into(),
                b"\xef\xbb\xbfPuTTY-User-Key-File-3: ssh-ed25519\nFAKEKEYFILLER\n".to_vec(),
                true,
            ),
            (
                "putty after whitespace".into(),
                b"\n  PuTTY-User-Key-File-2: ssh-rsa\nFAKEKEYFILLER\n".to_vec(),
                true,
            ),
            (
                "ssh2 encrypted".into(),
                format!("{ssh2}\nComment: \"fake\"\nFAKEKEYFILLER\n").into_bytes(),
                true,
            ),
            (
                "ssh2 after a byte-order mark".into(),
                format!("\u{feff}{ssh2}\r\nFAKEKEYFILLER\r\n").into_bytes(),
                true,
            ),
            (
                "ssh2 public key".into(),
                b"---- BEGIN SSH2 PUBLIC KEY ----\nFAKE\n".to_vec(),
                false,
            ),
            (
                "age".into(),
                format!("# created: now\n# public key: age1fake\n{age}FAKEKEYFILLER\n")
                    .into_bytes(),
                true,
            ),
            (
                "age word later".into(),
                format!("lines start with {age} in a key file\n").into_bytes(),
                false,
            ),
            ("empty".into(), Vec::new(), false),
            (
                "prose".into(),
                b"Keep your private key safe.\n".to_vec(),
                false,
            ),
        ];
        for (name, bytes, key) in cases {
            assert_eq!(holds_private_key(&bytes), key, "{name}");
        }
    }

    #[test]
    fn nothing_left_out_prints_nothing() {
        assert_eq!(NotRead::default().to_string(), "");
    }
}
