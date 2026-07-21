//! Git commit identity for the GDD-commit leg (`hylla_gdd_commit`).
//!
//! The author/committer signature `commit_as` stamps every promoted commit
//! with, resolved through the ONE cascade like every other key — but with NO
//! silent default. An UNSET identity resolves to `None`, and the GDD-commit
//! leg then fail-loud rejects (`CommitIdentityUnset`) at CALL time rather than
//! reading the ambient user gitconfig: an isolated agent must never inherit a
//! developer's git identity (HYLLA.md §14.1 agent-isolation invariant), so the
//! signature is ALWAYS explicit or absent, never guessed.
//!
//! Both keys are required TOGETHER: exactly one set is a loud
//! [`ConfigError::PartialGitIdentity`], never a half-identity that would leave
//! `commit_as` to guess the missing half. A present-but-empty value is a loud
//! [`ConfigError::EmptyIdentityValue`] (an empty name/email produces a garbage
//! commit) — unset BOTH keys to serve without a commit identity.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Cascade key for the git author/committer display name (git `user.name`).
/// Lives under `[gdd]` alongside `gdd.wal_dir` — the GDD-commit leg owns it.
pub const COMMIT_NAME_KEY: &str = "gdd.commit_name";

/// Cascade key for the git author/committer email (git `user.email`).
pub const COMMIT_EMAIL_KEY: &str = "gdd.commit_email";

/// A resolved git commit identity, each half carrying its own [`Resolved`]
/// provenance (which layer supplied it) like every other cascade value.
///
/// Constructed only by [`resolve_git_identity`], which guarantees both halves
/// are present AND non-empty — a `GitIdentity` value is therefore always a
/// complete, stampable signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitIdentity {
    /// Author/committer display name (git `user.name`).
    pub name: Resolved<String>,
    /// Author/committer email (git `user.email`).
    pub email: Resolved<String>,
}

/// Resolves the OPTIONAL git commit identity from the cascade.
///
/// `Ok(None)` = neither key set (serve boots; the GDD-commit leg fail-loud
/// rejects at call time). `Ok(Some(_))` = both set and non-empty.
/// `Err(PartialGitIdentity)` = exactly one set. `Err(EmptyIdentityValue)` =
/// a key present but empty/whitespace-only. Malformed (non-string) values
/// still propagate as [`ConfigError::Deserialize`] via `resolve_optional`.
pub fn resolve_git_identity(cascade: &Cascade) -> Result<Option<GitIdentity>, ConfigError> {
    let name = cascade.resolve_optional::<String>(COMMIT_NAME_KEY)?;
    let email = cascade.resolve_optional::<String>(COMMIT_EMAIL_KEY)?;
    match (name, email) {
        (None, None) => Ok(None),
        (Some(name), Some(email)) => {
            reject_empty(COMMIT_NAME_KEY, &name.value)?;
            reject_empty(COMMIT_EMAIL_KEY, &email.value)?;
            Ok(Some(GitIdentity { name, email }))
        }
        (Some(_), None) => Err(ConfigError::PartialGitIdentity {
            present: COMMIT_NAME_KEY.to_owned(),
            missing: COMMIT_EMAIL_KEY.to_owned(),
        }),
        (None, Some(_)) => Err(ConfigError::PartialGitIdentity {
            present: COMMIT_EMAIL_KEY.to_owned(),
            missing: COMMIT_NAME_KEY.to_owned(),
        }),
    }
}

/// Loud-rejects an empty/whitespace-only identity value — a present key with a
/// blank value is a misconfiguration, never the same as "not configured".
fn reject_empty(key: &str, value: &str) -> Result<(), ConfigError> {
    if value.trim().is_empty() {
        return Err(ConfigError::EmptyIdentityValue {
            key: key.to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn cascade_from(pairs: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        cascade
    }

    /// Neither key set resolves to `None` — serve boots, the commit leg rejects
    /// later at call time (never a gitconfig read).
    #[test]
    fn absent_identity_resolves_to_none() {
        let cascade = Cascade::new();
        assert_eq!(resolve_git_identity(&cascade).unwrap(), None);
    }

    /// Both keys set + non-empty resolve to a complete identity, each half
    /// carrying its supplying-layer provenance.
    #[test]
    fn both_keys_present_resolve_to_a_complete_identity() {
        let cascade = cascade_from(&[
            ("HYLLA_GDD__COMMIT_NAME", "Hylla Bot"),
            ("HYLLA_GDD__COMMIT_EMAIL", "bot@hylla.io"),
        ]);
        let id = resolve_git_identity(&cascade)
            .expect("resolves")
            .expect("some");
        assert_eq!(id.name.value, "Hylla Bot");
        assert_eq!(id.email.value, "bot@hylla.io");
        assert_eq!(
            id.name.provenance,
            Provenance::Env("HYLLA_GDD__COMMIT_NAME".to_owned())
        );
        assert_eq!(
            id.email.provenance,
            Provenance::Env("HYLLA_GDD__COMMIT_EMAIL".to_owned())
        );
    }

    /// A file layer sets both keys via the `[gdd]` section — the idiomatic
    /// home alongside `gdd.wal_dir`.
    #[test]
    fn toml_gdd_section_supplies_both_keys() {
        let cascade = {
            let mut c = Cascade::new();
            c.push(
                Layer::defaults(
                    "[gdd]\ncommit_name = \"Dev\"\ncommit_email = \"dev@example.com\"\n",
                )
                .unwrap(),
            );
            c
        };
        let id = resolve_git_identity(&cascade)
            .expect("resolves")
            .expect("some");
        assert_eq!(id.name.value, "Dev");
        assert_eq!(id.email.value, "dev@example.com");
        assert_eq!(id.name.provenance, Provenance::Default);
    }

    /// Exactly one key set is a loud `PartialGitIdentity`, never a half-identity.
    #[test]
    fn name_without_email_is_partial_identity() {
        let cascade = cascade_from(&[("HYLLA_GDD__COMMIT_NAME", "Only Name")]);
        let err = resolve_git_identity(&cascade).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::PartialGitIdentity { present, missing }
                if present == COMMIT_NAME_KEY && missing == COMMIT_EMAIL_KEY
        ));
    }

    /// The mirror case: email without name.
    #[test]
    fn email_without_name_is_partial_identity() {
        let cascade = cascade_from(&[("HYLLA_GDD__COMMIT_EMAIL", "x@y.z")]);
        let err = resolve_git_identity(&cascade).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::PartialGitIdentity { present, missing }
                if present == COMMIT_EMAIL_KEY && missing == COMMIT_NAME_KEY
        ));
    }

    /// A present-but-empty value is a loud `EmptyIdentityValue`, not `None`.
    #[test]
    fn empty_name_value_is_a_loud_typed_error() {
        let cascade = cascade_from(&[
            ("HYLLA_GDD__COMMIT_NAME", "   "),
            ("HYLLA_GDD__COMMIT_EMAIL", "bot@hylla.io"),
        ]);
        let err = resolve_git_identity(&cascade).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyIdentityValue { key } if key == COMMIT_NAME_KEY));
    }
}
