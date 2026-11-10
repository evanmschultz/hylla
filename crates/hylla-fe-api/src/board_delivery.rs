//! Person-facing delivery declarations share validation across native and HTTP.

use hylla_settings::{BoardDeliverySettings, SettingsDb, SettingsError};

use crate::dto::KanbanColumn;
use crate::work_board::KanbanBoardError;

/// The declared columns in declared order, read from settings.db alone. A
/// surface that needs only the column names, such as the delivery policy's
/// column choices, reads this so it never costs a whole-board read; `order`
/// is always empty here.
///
/// # Errors
/// A settings read failure.
pub async fn board_columns(settings: &SettingsDb) -> Result<Vec<KanbanColumn>, KanbanBoardError> {
    crate::work_board::declared_columns(settings).await
}

pub async fn board_delivery_settings(
    db: &SettingsDb,
) -> Result<Option<BoardDeliverySettings>, SettingsError> {
    db.board_delivery().await
}

pub async fn board_delivery_settings_set(
    db: &SettingsDb,
    settings: &BoardDeliverySettings,
) -> Result<BoardDeliverySettings, SettingsError> {
    db.board_delivery_set(settings).await?;
    db.require_board_delivery().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn delivery_policy_person_setting_validates_and_reads_back() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(board_delivery_settings(&db).await.expect("absent"), None);
        let value = BoardDeliverySettings {
            skip_states: vec![],
            skip_columns: vec![],
        };
        assert_eq!(
            board_delivery_settings_set(&db, &value)
                .await
                .expect("save"),
            value
        );
        let invalid = BoardDeliverySettings {
            skip_columns: vec!["unknown-column".into()],
            ..value.clone()
        };
        assert!(board_delivery_settings_set(&db, &invalid).await.is_err());
        assert_eq!(
            board_delivery_settings(&db).await.expect("retained"),
            Some(value)
        );
    }
}
