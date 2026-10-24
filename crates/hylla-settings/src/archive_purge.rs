//! The user's preservation declaration for archived-card cleanup.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// The settings row a purge must resolve before planning.
pub const ARCHIVE_PURGE_KEY: &str = "board.archive_purge";

/// Graph predicates the preservation engine can enforce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveKeepRule {
    Live,
    Linked,
    Mentioned,
    Child,
    HistoricalAuthor,
    Commenter,
    PreservedKeys,
}

/// Preservation choices are data; graph integrity and caller authority are not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivePurgeDeclaration {
    /// Predicates enabled for this cleanup.
    pub keep_rules: BTreeSet<ArchiveKeepRule>,
    /// Declared columns whose archived cards remain protected.
    pub private_columns: BTreeSet<String>,
}

/// The shipped data is editable and is never used as a missing-row fallback.
///
/// # Errors
/// A malformed shipped declaration.
pub fn shipped_archive_purge() -> Result<ArchivePurgeDeclaration, SettingsError> {
    Ok(serde_json::from_str(include_str!(
        "../seed/archive_purge.json"
    ))?)
}

impl SettingsDb {
    /// A removed or edited declaration must survive a later host open.
    ///
    /// # Errors
    /// Invalid shipped data or database failure.
    pub async fn seed_default_archive_purge(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_archive_purge()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: ARCHIVE_PURGE_KEY.into(),
                params: vec![
                    crate::db::Value::Text(ARCHIVE_PURGE_KEY.into()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        ).await
    }

    /// Absence is explicit so the consumer can refuse, not guess safe defaults.
    ///
    /// # Errors
    /// An unknown rule, malformed declaration or database failure.
    pub async fn archive_purge_declaration(
        &self,
    ) -> Result<Option<ArchivePurgeDeclaration>, SettingsError> {
        let Some(entry) = self.setting_get(ARCHIVE_PURGE_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value)
            .map(Some)
            .map_err(|error| {
                SettingsError::CorruptRow(format!("settings `{ARCHIVE_PURGE_KEY}`: {error}"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn seed_keeps_edits_and_removals_and_unknown_rules_refuse() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        assert_eq!(db.archive_purge_declaration().await.expect("absent"), None);
        assert_eq!(db.seed_default_archive_purge().await.expect("seed"), 1);
        let mut edited = shipped_archive_purge().expect("shipped");
        edited.keep_rules.clear();
        db.setting_set(
            ARCHIVE_PURGE_KEY,
            &serde_json::to_value(&edited).expect("json"),
        )
        .await
        .expect("edit");
        assert_eq!(db.seed_default_archive_purge().await.expect("reseed"), 0);
        assert_eq!(
            db.archive_purge_declaration().await.expect("edited"),
            Some(edited)
        );
        db.setting_delete(ARCHIVE_PURGE_KEY).await.expect("remove");
        assert_eq!(
            db.seed_default_archive_purge()
                .await
                .expect("removed stays absent"),
            0
        );
        assert_eq!(db.archive_purge_declaration().await.expect("absent"), None);
        db.setting_set(
            ARCHIVE_PURGE_KEY,
            &serde_json::json!({"keep_rules":["unknown-rule"],"private_columns":[]}),
        )
        .await
        .expect("invalid data");
        assert!(
            matches!(db.archive_purge_declaration().await, Err(SettingsError::CorruptRow(reason)) if reason.contains("unknown-rule"))
        );
    }
}
