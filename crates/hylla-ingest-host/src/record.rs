//! What an ingest leaves in settings.db once its graph is published: the
//! checkout its path ids are relative to, and the prompt set it is
//! summarized under.

use camino::Utf8Path;
use hylla_model::ArtifactRef;
use hylla_settings::{ProfileName, SettingsDb, SettingsError};

/// Which settings.db write after an ingest failed.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// The checkout root could not be recorded.
    #[error("the checkout root could not be recorded")]
    Root(#[source] SettingsError),
    /// The prompt set could not be recorded.
    #[error("the prompt set could not be recorded")]
    PromptSet(#[source] SettingsError),
}

/// Records, after a published ingest of `artifact`, the canonical checkout
/// `root` its path ids are relative to, then the `prompt_set` it is
/// summarized under.
///
/// Both writes land after publication and cannot join the corpus
/// transaction: the corpus and settings are separate databases. A failure is
/// loud, and a re-ingest records both again. The root is written first, so a
/// refused root leaves the prompt set unwritten.
///
/// # Errors
/// The root write or the prompt-set write failed.
pub async fn record_ingested_artifact(
    settings: &SettingsDb,
    artifact: &ArtifactRef,
    root: &Utf8Path,
    prompt_set: &ProfileName,
) -> Result<(), RecordError> {
    settings
        .artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            root,
        )
        .await
        .map_err(RecordError::Root)?;
    settings
        .artifact_prompt_profile_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            prompt_set,
        )
        .await
        .map_err(RecordError::PromptSet)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/record", "main").expect("artifact")
    }

    fn set() -> ProfileName {
        ProfileName::parse("docs").expect("name")
    }

    /// Both rows read back as written.
    #[tokio::test]
    async fn the_root_and_the_prompt_set_are_recorded() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        let root = Utf8Path::new("/tmp/hylla-ingest-host-record");
        record_ingested_artifact(&db, &artifact(), root, &set())
            .await
            .expect("record");
        assert_eq!(
            db.artifact_root_get("github.com/hylla-io/record", "main")
                .await
                .expect("read root"),
            Some(root.to_owned())
        );
        assert_eq!(
            db.artifact_prompt_profile_get("github.com/hylla-io/record", "main")
                .await
                .expect("read set"),
            Some(set())
        );
    }

    /// A refused root is a root error, and the prompt set is not written.
    #[tokio::test]
    async fn a_refused_root_writes_no_prompt_set() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        let err = record_ingested_artifact(&db, &artifact(), Utf8Path::new("relative"), &set())
            .await
            .expect_err("a relative root is refused");
        assert!(matches!(err, RecordError::Root(_)), "{err:?}");
        assert_eq!(
            db.artifact_prompt_profile_get("github.com/hylla-io/record", "main")
                .await
                .expect("read set"),
            None
        );
    }
}
