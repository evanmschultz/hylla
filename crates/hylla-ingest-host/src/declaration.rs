//! The type and prompt set an ingest declares, resolved against the taxonomy
//! settings.db holds, through the one rule `hylla-prompt` owns.

use hylla_prompt::{IngestDeclaration, ProfileResolveError};

/// Why the declared type and prompt set did not resolve.
#[derive(Debug, thiserror::Error)]
pub enum DeclarationError {
    /// The node-type taxonomy could not be read.
    #[error("the prompt node-type taxonomy could not be read")]
    Taxonomy(#[source] ProfileResolveError),
    /// The type and prompt set did not resolve against the taxonomy.
    #[error("the declared type and prompt set did not resolve")]
    Resolve(#[source] ProfileResolveError),
}

/// The type and prompt set an ingest declared, resolved for the summarize
/// action against the taxonomy `settings` holds.
///
/// Every refusal comes before any corpus write.
///
/// # Errors
/// The taxonomy read failed, or the declaration was refused.
pub async fn resolve_ingest_declaration(
    settings: &hylla_settings::SettingsDb,
    artifact_type: &str,
    prompt_set: &str,
) -> Result<IngestDeclaration, DeclarationError> {
    let taxonomy = hylla_prompt::Taxonomy::resolve(Some(settings))
        .await
        .map_err(DeclarationError::Taxonomy)?;
    hylla_prompt::resolve_ingest_declaration(
        &taxonomy,
        settings,
        artifact_type,
        prompt_set,
        hylla_prompt::SUMMARIZE_ACTION,
    )
    .await
    .map_err(DeclarationError::Resolve)
}

#[cfg(test)]
mod tests {
    use hylla_settings::{ProfileName, SettingsDb};

    use super::*;

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    /// The shipped types, and a `docs` set that serves `code` only.
    async fn settings() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_artifact_types().await.expect("seed types");
        db.group_create(&name("docs")).await.expect("create set");
        db.prompt_group_types_set(&name("docs"), &[name("code")])
            .await
            .expect("docs serves code");
        db
    }

    /// A set declared for its type resolves, under the set's normalized name.
    #[tokio::test]
    async fn a_set_that_serves_the_type_resolves() {
        let db = settings().await;
        let declaration = resolve_ingest_declaration(&db, "code", "docs")
            .await
            .expect("docs serves code");
        assert_eq!(declaration.group(), &name("docs"));
    }

    /// A set declared for another type is a resolve refusal carrying the
    /// shared rule's own error.
    #[tokio::test]
    async fn a_set_for_another_type_is_a_resolve_refusal() {
        let db = settings().await;
        let err = resolve_ingest_declaration(&db, "paper", "docs")
            .await
            .expect_err("docs serves code only");
        assert!(matches!(err, DeclarationError::Resolve(_)), "{err:?}");
    }
}
