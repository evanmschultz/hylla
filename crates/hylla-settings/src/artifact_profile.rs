//! Which prompt profile an artifact@branch is summarized under.
//!
//! Ingest is where a user says what a corpus IS (`math-books`, `rust-project`),
//! and enrichment runs later, in another process, spawned by something that
//! never saw that choice. Without a durable row the choice dies with the ingest
//! call and every summary is asked with no profile at all.
//!
//! One `settings` row per pair rather than a new table: the value is one name,
//! and the pair is encoded as a JSON array in the key so no artifact id or
//! branch spelling can collide with another pair's key.

use serde::{Deserialize, Serialize};

use crate::{ProfileName, SettingsDb, SettingsError};

/// Key prefix for an artifact's prompt-profile row.
pub const ARTIFACT_PROMPT_PROFILE_KEY_PREFIX: &str = "prompts.artifact_profile.";

/// The stored value. Carries the pair as well as the key does, so a row copied
/// under another key reads as corrupt instead of as another artifact's choice.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredArtifactProfile {
    artifact_id: String,
    branch: String,
    profile: String,
}

/// The `settings` key for `(artifact_id, branch)`.
///
/// # Errors
/// [`SettingsError::Json`] only if the pair cannot be encoded.
pub fn artifact_prompt_profile_key(
    artifact_id: &str,
    branch: &str,
) -> Result<String, SettingsError> {
    Ok(format!(
        "{ARTIFACT_PROMPT_PROFILE_KEY_PREFIX}{}",
        serde_json::to_string(&[artifact_id, branch])?
    ))
}

impl SettingsDb {
    /// Records `profile` as the one `(artifact_id, branch)` is summarized
    /// under, replacing any earlier choice for that pair.
    ///
    /// # Errors
    /// Serialization, timestamp or driver failures.
    pub async fn artifact_prompt_profile_set(
        &self,
        artifact_id: &str,
        branch: &str,
        profile: &ProfileName,
    ) -> Result<(), SettingsError> {
        let value = serde_json::to_value(StoredArtifactProfile {
            artifact_id: artifact_id.to_owned(),
            branch: branch.to_owned(),
            profile: profile.as_str().to_owned(),
        })?;
        self.setting_set(&artifact_prompt_profile_key(artifact_id, branch)?, &value)
            .await
    }

    /// The profile `(artifact_id, branch)` was ingested under, or `None` when
    /// none was ever declared for the pair.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row naming another pair or an
    /// unusable profile; driver failures otherwise.
    pub async fn artifact_prompt_profile_get(
        &self,
        artifact_id: &str,
        branch: &str,
    ) -> Result<Option<ProfileName>, SettingsError> {
        let key = artifact_prompt_profile_key(artifact_id, branch)?;
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(None);
        };
        let corrupt = |why: String| SettingsError::CorruptRow(format!("settings `{key}`: {why}"));
        let stored: StoredArtifactProfile =
            serde_json::from_value(entry.value).map_err(|e| corrupt(e.to_string()))?;
        if stored.artifact_id != artifact_id || stored.branch != branch {
            return Err(corrupt(format!(
                "row names ({}, {})",
                stored.artifact_id, stored.branch
            )));
        }
        ProfileName::parse(&stored.profile)
            .map(Some)
            .map_err(|e| corrupt(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory()
            .await
            .expect("open settings.db")
    }

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("usable profile name")
    }

    #[tokio::test]
    async fn an_undeclared_pair_reads_none() {
        let db = db().await;
        assert_eq!(
            db.artifact_prompt_profile_get("a", "main")
                .await
                .expect("get"),
            None
        );
    }

    /// Siblings on both key halves are present, so a lookup dropping either
    /// half returns the wrong profile rather than the right one.
    #[tokio::test]
    async fn each_pair_reads_back_its_own_profile() {
        let db = db().await;
        db.artifact_prompt_profile_set("a", "main", &name("math-books"))
            .await
            .expect("set a@main");
        db.artifact_prompt_profile_set("a", "draft", &name("chem-epub"))
            .await
            .expect("set a@draft");
        db.artifact_prompt_profile_set("b", "main", &name("rust-project"))
            .await
            .expect("set b@main");

        for (artifact, branch, want) in [
            ("a", "main", "math-books"),
            ("a", "draft", "chem-epub"),
            ("b", "main", "rust-project"),
        ] {
            assert_eq!(
                db.artifact_prompt_profile_get(artifact, branch)
                    .await
                    .expect("get"),
                Some(name(want)),
                "{artifact}@{branch}"
            );
        }
    }

    #[tokio::test]
    async fn a_redeclaration_replaces_the_pair_row() {
        let db = db().await;
        db.artifact_prompt_profile_set("a", "main", &name("one"))
            .await
            .expect("set");
        db.artifact_prompt_profile_set("a", "main", &name("two"))
            .await
            .expect("re-set");
        assert_eq!(
            db.artifact_prompt_profile_get("a", "main")
                .await
                .expect("get"),
            Some(name("two"))
        );
    }

    /// A dot or a bracket in an id cannot make two pairs share a key.
    #[tokio::test]
    async fn separator_spellings_never_collide() {
        assert_ne!(
            artifact_prompt_profile_key("a.b", "c").expect("key"),
            artifact_prompt_profile_key("a", "b.c").expect("key")
        );
        assert_ne!(
            artifact_prompt_profile_key("a\",\"b", "c").expect("key"),
            artifact_prompt_profile_key("a", "b\",\"c").expect("key")
        );
    }

    #[tokio::test]
    async fn a_row_naming_another_pair_is_corrupt() {
        let db = db().await;
        db.setting_set(
            &artifact_prompt_profile_key("a", "main").expect("key"),
            &serde_json::json!({"artifact_id": "b", "branch": "main", "profile": "x"}),
        )
        .await
        .expect("plant");
        let err = db
            .artifact_prompt_profile_get("a", "main")
            .await
            .expect_err("a copied row is not this pair's choice");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "got {err:?}");
    }
}
