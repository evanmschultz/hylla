use serde::Deserialize;

use crate::board_control::{checked_label, checked_name, offered_colour};
use crate::db::Value;
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::seed::{SeedRow, insert_record, seed_record, seed_rows};
use crate::{SealDriverError, SettingsDb, SettingsError, util};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedKind {
    name: String,
    label: String,
    colour: String,
}

/// Inserted kinds and declarations skipped because their colours are no longer offered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BoardKindSeedReport {
    pub inserted: usize,
    pub skipped: Vec<(String, String)>,
}

impl SettingsDb {
    /// Reports each unavailable declaration without consuming its seed key.
    ///
    /// # Errors
    /// Invalid shipped declarations or database failures.
    pub async fn seed_board_card_kinds_report(&self) -> Result<BoardKindSeedReport, SettingsError> {
        self.seed_board_card_kinds(include_str!("../seed/board_card_kinds.json"))
            .await
    }

    async fn seed_board_card_kinds(
        &self,
        source: &str,
    ) -> Result<BoardKindSeedReport, SettingsError> {
        let kinds: Vec<ShippedKind> = serde_json::from_str(source)?;
        let now = util::now_rfc3339()?;
        for kind in &kinds {
            checked_name("card kind", &kind.name)?;
            checked_label("card kind", &kind.name, Some(&kind.label))?;
        }
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                let mut rows = Vec::new();
                let mut skipped = Vec::new();
                for kind in kinds {
                    if seed_record(&tx, "board_card_kinds", &kind.name)?.is_some() {
                        continue;
                    }
                    let exists: bool = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM board_card_kinds WHERE name = ?1)",
                            [&kind.name],
                            |row| row.get(0),
                        )
                        .seal()?;
                    if exists {
                        insert_record(&tx, "board_card_kinds", &kind.name, None, &now)?;
                        continue;
                    }
                    match offered_colour(&tx, Some(&kind.colour)) {
                        Ok(()) => {}
                        Err(error @ SettingsError::UnknownBoardDeclaration { .. }) => {
                            skipped.push((kind.name, error.to_string()));
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                    rows.push(SeedRow {
                        key: kind.name.clone(),
                        params: vec![
                            Value::Text(kind.name),
                            Value::Text(kind.label),
                            Value::Text(kind.colour),
                        ],
                    });
                }
                let inserted = seed_rows(
                    &tx,
                    "board_card_kinds",
                    "INSERT INTO board_card_kinds (name, label, colour, position)
                 VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(position), -1) + 1 FROM board_card_kinds))
                 ON CONFLICT(name) DO NOTHING",
                    rows,
                    &now,
                )?;
                commit_migration_tx(tx)?;
                Ok(BoardKindSeedReport { inserted, skipped })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BoardTags;

    #[test]
    fn shipped_kind_names_and_labels_pass_the_shared_validators() {
        let kinds: Vec<ShippedKind> =
            serde_json::from_str(include_str!("../seed/board_card_kinds.json")).expect("seed");
        for kind in kinds {
            checked_name("card kind", &kind.name).expect("name");
            checked_label("card kind", &kind.name, Some(&kind.label)).expect("label");
        }
    }

    #[tokio::test]
    async fn malformed_runtime_declarations_refuse_before_any_seed_write() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (name, label) in [
            (" skill", "Skill"),
            ("", "Skill"),
            ("skill", " "),
            ("skill", "bad\nlabel"),
        ] {
            let source = serde_json::json!([
                {"name": "constitution", "label": "Constitution", "colour": "purple"},
                {"name": name, "label": label, "colour": "teal"}
            ])
            .to_string();
            assert!(matches!(
                db.seed_board_card_kinds(&source).await,
                Err(SettingsError::InvalidBoardDeclaration { .. })
            ));
            assert!(
                !db.board_tags(BoardTags::CardKinds)
                    .await
                    .expect("kinds")
                    .iter()
                    .any(|kind| kind.name == "constitution" || kind.name == "skill")
            );
        }
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("valid control")
                .inserted,
            2
        );
    }

    #[tokio::test]
    async fn kinds_seed_once_and_preserve_edits_and_removals() {
        let dir = tempfile::tempdir().expect("dir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("seed")
                .inserted,
            2
        );
        let kinds = db.board_tags(BoardTags::CardKinds).await.expect("kinds");
        for name in ["constitution", "skill"] {
            assert!(
                kinds
                    .iter()
                    .any(|kind| kind.name == name && kind.colour.is_some())
            );
        }
        db.board_tag_declare(
            BoardTags::CardKinds,
            "skill",
            Some("Task rules"),
            Some("blue"),
        )
        .await
        .expect("edit");
        db.board_tag_remove(BoardTags::CardKinds, "constitution")
            .await
            .expect("remove");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("reseed")
                .inserted,
            0
        );
        let kinds = db.board_tags(BoardTags::CardKinds).await.expect("kinds");
        assert!(!kinds.iter().any(|kind| kind.name == "constitution"));
        let skill = kinds
            .iter()
            .find(|kind| kind.name == "skill")
            .expect("skill");
        assert_eq!(skill.label.as_deref(), Some("Task rules"));
        assert_eq!(skill.colour.as_deref(), Some("blue"));
    }

    #[tokio::test]
    async fn a_removed_colour_does_not_break_seeding_or_consume_its_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_colour_remove("teal")
            .await
            .expect("remove unused colour");
        let report = db
            .seed_board_card_kinds_report()
            .await
            .expect("seed without removed colour");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "skill");
        assert!(report.skipped[0].1.contains("teal"));
        assert!(
            !db.board_tags(BoardTags::CardKinds)
                .await
                .expect("kinds")
                .iter()
                .any(|kind| kind.name == "skill")
        );
        db.board_colour_add("teal")
            .await
            .expect("offer colour again");
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("seed previously skipped kind")
                .inserted,
            1
        );
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("reseed")
                .inserted,
            0
        );
    }

    #[tokio::test]
    async fn an_existing_declaration_is_kept_and_recorded() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_tag_declare(
            BoardTags::CardKinds,
            "skill",
            Some("My skill"),
            Some("green"),
        )
        .await
        .expect("declare");
        db.board_colour_remove("teal")
            .await
            .expect("remove unused colour");
        let report = db.seed_board_card_kinds_report().await.expect("seed");
        assert_eq!(report.inserted, 1);
        assert!(report.skipped.is_empty(), "{report:?}");
        let kinds = db.board_tags(BoardTags::CardKinds).await.expect("kinds");
        assert_eq!(
            kinds
                .iter()
                .find(|kind| kind.name == "skill")
                .expect("skill")
                .label
                .as_deref(),
            Some("My skill")
        );
        db.board_tag_remove(BoardTags::CardKinds, "skill")
            .await
            .expect("remove");
        assert_eq!(
            db.seed_board_card_kinds_report()
                .await
                .expect("reseed")
                .inserted,
            0
        );
        assert!(
            !db.board_tags(BoardTags::CardKinds)
                .await
                .expect("kinds")
                .iter()
                .any(|kind| kind.name == "skill")
        );
    }
}
