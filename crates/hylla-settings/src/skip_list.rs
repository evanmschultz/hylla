//! The one reader of the ingest skip list every host shares, so the CLI, the
//! MCP server, the desktop and the devserver cannot ingest one corpus under
//! different lists.

use hylla_config::{ConfigError, SKIP_LIST_ROW, SkipListDeclaration, resolve_skip_list};

use crate::{SettingsDb, SettingsError};

/// Why the declared skip list could not be read.
#[derive(Debug, thiserror::Error)]
pub enum SkipListReadError {
    /// The row read failed.
    #[error("read the `{SKIP_LIST_ROW}` settings row: {0}")]
    Settings(#[from] SettingsError),
    /// The row is not a valid skip list.
    #[error(transparent)]
    Declaration(#[from] ConfigError),
}

impl SettingsDb {
    /// The skip list an ingest applies: the `ingest.skip` row over the shipped
    /// definition. An absent row is the shipped definition; nothing is written.
    ///
    /// # Errors
    /// [`SkipListReadError`]: the read failed, or the row is malformed.
    pub async fn ingest_skip_list(&self) -> Result<SkipListDeclaration, SkipListReadError> {
        let row = self.setting_get(SKIP_LIST_ROW).await?;
        Ok(resolve_skip_list(row.as_ref().map(|entry| &entry.value))?)
    }
}

#[cfg(test)]
mod tests {
    use hylla_config::Provenance;
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn an_absent_row_is_the_shipped_list_and_reading_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let list = db.ingest_skip_list().await.unwrap();
        assert_eq!(list, resolve_skip_list(None).unwrap());
        assert!(db.setting_get(SKIP_LIST_ROW).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_stored_row_overrides_its_list_and_a_bad_one_refuses() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.setting_set(SKIP_LIST_ROW, &json!({"dirs": ["out"]}))
            .await
            .unwrap();
        let list = db.ingest_skip_list().await.unwrap();
        assert_eq!(list.dirs.value, vec!["out"]);
        assert_eq!(
            list.dirs.provenance,
            Provenance::Settings(SKIP_LIST_ROW.to_owned())
        );

        db.setting_set(SKIP_LIST_ROW, &json!({"extensions": [".png"]}))
            .await
            .unwrap();
        let err = db.ingest_skip_list().await.unwrap_err();
        assert!(
            matches!(
                err,
                SkipListReadError::Declaration(ConfigError::UnmatchableListEntry { .. })
            ),
            "{err:?}"
        );
    }
}
