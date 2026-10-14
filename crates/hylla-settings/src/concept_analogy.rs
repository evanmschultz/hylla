//! The per-model concept-link thresholds and the prefilter budget, as one
//! declared `settings` row ([`CONCEPT_ANALOGY_POLICY_KEY`]).
//!
//! Hylla ships none: which scores count as "the same idea" depends on the
//! models the user picked, so only the user can declare them. Every surface
//! that writes the row goes through [`SettingsDb::concept_analogy_policy_set`],
//! so the command line, the desktop app and the devserver refuse the same
//! values.

use hylla_config::{CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy};
use serde_json::Value as Json;

use crate::{SettingsDb, SettingsError};

impl SettingsDb {
    /// The declared policy; `None` when the row is absent, which a reader that
    /// needs a threshold refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored row that is not a complete,
    /// in-range policy; driver failures otherwise.
    pub async fn concept_analogy_policy(
        &self,
    ) -> Result<Option<ConceptAnalogyPolicy>, SettingsError> {
        self.setting_get(CONCEPT_ANALOGY_POLICY_KEY)
            .await?
            .map(|entry| {
                ConceptAnalogyPolicy::from_json(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "settings `{CONCEPT_ANALOGY_POLICY_KEY}`: {e}"
                    ))
                })
            })
            .transpose()
    }

    /// Checks `row` and stores it whole, replacing any earlier declaration.
    /// Returns the policy as stored. A refused row writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidConceptAnalogyPolicy`] naming what is wrong;
    /// serialization, timestamp, or driver failures otherwise.
    pub async fn concept_analogy_policy_set(
        &self,
        row: Json,
    ) -> Result<ConceptAnalogyPolicy, SettingsError> {
        let policy = ConceptAnalogyPolicy::from_json(row).map_err(|e| {
            SettingsError::InvalidConceptAnalogyPolicy {
                reason: e.to_string(),
            }
        })?;
        self.setting_set(CONCEPT_ANALOGY_POLICY_KEY, &serde_json::to_value(&policy)?)
            .await?;
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(embed: f64) -> Json {
        json!({"thresholds": {"m": {"embed": embed, "judge": 0.5}}, "budget": 3})
    }

    /// A good row lands and reads back; a refused one writes nothing, so the
    /// earlier declaration is still what a reader sees.
    #[tokio::test]
    async fn a_refused_row_leaves_the_declared_one_in_place() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.concept_analogy_policy().await.expect("read"), None);
        let stored = db
            .concept_analogy_policy_set(row(0.25))
            .await
            .expect("store");
        assert_eq!(
            db.concept_analogy_policy().await.expect("read"),
            Some(stored.clone())
        );
        for bad in [
            row(1.5),
            json!({"thresholds": {}, "budget": 0}),
            json!({"thresholds": {}}),
            json!({"thresholds": {"": {"embed": 0.1, "judge": 0.1}}, "budget": 1}),
        ] {
            let err = db
                .concept_analogy_policy_set(bad.clone())
                .await
                .expect_err("refused");
            assert!(
                matches!(err, SettingsError::InvalidConceptAnalogyPolicy { .. }),
                "{bad}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "the caller's to fix");
        }
        assert_eq!(
            db.concept_analogy_policy().await.expect("read"),
            Some(stored)
        );
    }

    #[tokio::test]
    async fn a_stored_row_out_of_range_is_corrupt_never_clamped() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(CONCEPT_ANALOGY_POLICY_KEY, &row(-0.5))
            .await
            .expect("write");
        let err = db.concept_analogy_policy().await.expect_err("corrupt");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
    }
}
