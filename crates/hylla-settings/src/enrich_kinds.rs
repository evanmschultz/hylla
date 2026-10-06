//! Whether a node kind no parser language declares is summarized: the kinds
//! ingest's surface builders mint (lockfiles, packages, CI workflows,
//! Dockerfiles, drift findings) and the retraction notices a retraction sync
//! binds to a paper. One declared `settings` row
//! ([`ENRICHMENT_KIND_RULES_KEY`]); the shipped default is data the user edits
//! or removes. A kind the row does not name stays undeclared, and the
//! enrichment frontier refuses it by name rather than guessing a class.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::db::Value;
use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`EnrichmentKindRules`].
pub const ENRICHMENT_KIND_RULES_KEY: &str = "enrichment.kind_rules";

const SEED_ENRICHMENT_KIND_RULES: &str = include_str!("../seed/enrichment_kind_rules.json");

/// Exact node kinds declared summarized or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrichmentKindRules {
    /// Kinds offered to a summary agent.
    #[serde(default)]
    pub summarized: BTreeSet<String>,
    /// Kinds never summarized; they satisfy a dependant as a summary would.
    #[serde(default)]
    pub not_summarized: BTreeSet<String>,
    /// One reason per class, contestable where the class is declared.
    #[serde(default)]
    pub why: BTreeMap<String, String>,
}

impl EnrichmentKindRules {
    /// Every declared kind with whether it is summarized.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for an empty kind or one declared under
    /// both classes: which class governs would be an accident of order.
    pub fn declared(&self) -> Result<BTreeMap<String, bool>, SettingsError> {
        let corrupt = |msg: String| {
            SettingsError::CorruptRow(format!("settings `{ENRICHMENT_KIND_RULES_KEY}`: {msg}"))
        };
        let mut out = BTreeMap::new();
        for (kinds, summarized) in [(&self.summarized, true), (&self.not_summarized, false)] {
            for kind in kinds {
                if kind.trim().is_empty() {
                    return Err(corrupt("an empty kind".into()));
                }
                if out.insert(kind.clone(), summarized).is_some() {
                    return Err(corrupt(format!(
                        "kind `{kind}` is declared under both classes"
                    )));
                }
            }
        }
        Ok(out)
    }
}

/// The shipped rules, parsed and checked.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_enrichment_kind_rules() -> Result<EnrichmentKindRules, SettingsError> {
    let rules: EnrichmentKindRules = serde_json::from_str(SEED_ENRICHMENT_KIND_RULES)?;
    rules.declared()?;
    Ok(rules)
}

impl SettingsDb {
    /// Writes the shipped rules unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_enrichment_kind_rules(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_enrichment_kind_rules()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: ENRICHMENT_KIND_RULES_KEY.to_owned(),
                params: vec![
                    Value::Text(ENRICHMENT_KIND_RULES_KEY.to_owned()),
                    Value::Text(value),
                    Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared rules; `None` when the row is absent, which leaves every
    /// kind it would name undeclared.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a valid rule set;
    /// driver failures otherwise.
    pub async fn enrichment_kind_rules(
        &self,
    ) -> Result<Option<EnrichmentKindRules>, SettingsError> {
        let Some(entry) = self.setting_get(ENRICHMENT_KIND_RULES_KEY).await? else {
            return Ok(None);
        };
        let rules: EnrichmentKindRules = serde_json::from_value(entry.value).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{ENRICHMENT_KIND_RULES_KEY}`: {e}"))
        })?;
        rules.declared()?;
        Ok(Some(rules))
    }

    /// Declares the rules, replacing any earlier declaration.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for an invalid rule set; serialization,
    /// timestamp, or driver failures.
    pub async fn enrichment_kind_rules_set(
        &self,
        rules: &EnrichmentKindRules,
    ) -> Result<(), SettingsError> {
        rules.declared()?;
        self.setting_set(ENRICHMENT_KIND_RULES_KEY, &serde_json::to_value(rules)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shipped_rules_seed_once_and_keep_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_enrichment_kind_rules().await.expect("seed"),
            1
        );
        let shipped = db
            .enrichment_kind_rules()
            .await
            .expect("read")
            .expect("row");
        let declared = shipped.declared().expect("valid");
        assert_eq!(declared.get("build.Lockfile.Cargo"), Some(&false));
        assert_eq!(declared.get("ci.Workflow"), Some(&false));
        assert_eq!(declared.get("build.Dockerfile"), Some(&false));
        // A retraction sync writes it into a paper's own scope, so enriching that paper meets it.
        assert_eq!(declared.get("external.RetractionNotice"), Some(&false));

        let mut edited = shipped.clone();
        edited.not_summarized.remove("ci.Workflow");
        edited.summarized.insert("ci.Workflow".into());
        db.enrichment_kind_rules_set(&edited).await.expect("edit");
        assert_eq!(
            db.seed_default_enrichment_kind_rules()
                .await
                .expect("re-seed"),
            0
        );
        assert_eq!(
            db.enrichment_kind_rules().await.expect("read"),
            Some(edited),
            "a re-seed never reverts the user's declaration"
        );
    }

    #[test]
    fn a_kind_under_both_classes_is_refused() {
        let rules = EnrichmentKindRules {
            summarized: ["ci.Workflow".to_string()].into(),
            not_summarized: ["ci.Workflow".to_string()].into(),
            why: BTreeMap::new(),
        };
        assert!(matches!(
            rules.declared(),
            Err(SettingsError::CorruptRow(m)) if m.contains("ci.Workflow")
        ));
    }

    #[tokio::test]
    async fn a_malformed_row_is_corrupt_not_absent() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            ENRICHMENT_KIND_RULES_KEY,
            &serde_json::json!({"skip": ["x"]}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.enrichment_kind_rules().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }
}
