//! Editable bounds for board embedding catch-up; no runtime policy is inferred.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// The row required by a board catch-up worker.
pub const BOARD_CATCHUP_KEY: &str = "board.catchup";
const SEED_BOARD_CATCHUP: &str = include_str!("../seed/board_catchup.json");

/// All bounds are required declarations, not Rust defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardCatchupSettings {
    /// Ownership expires without renewal after this many milliseconds.
    pub lease_ms: u64,
    /// Renewal interval in milliseconds; strictly less than the lease.
    pub renew_ms: u64,
    /// Recovery scan interval in milliseconds.
    pub rescan_ms: u64,
    /// Maximum recovery items per page.
    pub recovery_page_items: u64,
    /// Maximum recovery bytes per page.
    pub recovery_page_bytes: u64,
    /// Graceful shutdown budget in milliseconds.
    pub shutdown_ms: u64,
}

impl BoardCatchupSettings {
    /// Refuses unusable bounds before publication.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] names the invalid field.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let Self {
            lease_ms,
            renew_ms,
            rescan_ms,
            recovery_page_items,
            recovery_page_bytes,
            shutdown_ms,
        } = *self;
        let invalid = |field: &str, reason: &str| SettingsError::InvalidBoardDeclaration {
            what: "catch-up setting",
            name: field.to_owned(),
            reason: reason.to_owned(),
        };
        for (field, value) in [
            ("lease_ms", lease_ms),
            ("renew_ms", renew_ms),
            ("rescan_ms", rescan_ms),
            ("recovery_page_items", recovery_page_items),
            ("recovery_page_bytes", recovery_page_bytes),
            ("shutdown_ms", shutdown_ms),
        ] {
            if value == 0 {
                return Err(invalid(field, "must be positive"));
            }
        }
        if renew_ms >= lease_ms {
            return Err(invalid("renew_ms", "must be less than lease_ms"));
        }
        Ok(())
    }
}

/// The editable shipped policy; it is not a measured optimum.
///
/// # Errors
/// A malformed or invalid shipped declaration.
pub fn shipped_board_catchup() -> Result<BoardCatchupSettings, SettingsError> {
    let declared: BoardCatchupSettings = serde_json::from_str(SEED_BOARD_CATCHUP)?;
    declared.validate()?;
    Ok(declared)
}

impl SettingsDb {
    /// Seeds once; later opens preserve both edits and deliberate deletion.
    ///
    /// # Errors
    /// Invalid seed, serialization, timestamp or storage failures.
    pub async fn seed_default_board_catchup(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_catchup()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_CATCHUP_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_CATCHUP_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// Inspects the declaration without supplying absent values.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for malformed or invalid stored bounds;
    /// storage failures otherwise.
    pub async fn board_catchup(&self) -> Result<Option<BoardCatchupSettings>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_CATCHUP_KEY).await? else {
            return Ok(None);
        };
        let unreadable =
            |reason| SettingsError::CorruptRow(format!("settings `{BOARD_CATCHUP_KEY}`: {reason}"));
        let declared: BoardCatchupSettings =
            serde_json::from_value(entry.value).map_err(|e| unreadable(e.to_string()))?;
        declared.validate().map_err(|e| unreadable(e.to_string()))?;
        Ok(Some(declared))
    }

    /// Requires an explicit policy before a worker can run.
    ///
    /// # Errors
    /// [`SettingsError::Undeclared`] if absent; read failures otherwise.
    pub async fn require_board_catchup(&self) -> Result<BoardCatchupSettings, SettingsError> {
        self.board_catchup()
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_CATCHUP_KEY,
                what: "board embedding catch-up bounds",
            })
    }

    /// Validates before replacing any prior declaration.
    ///
    /// # Errors
    /// Invalid bounds, serialization, timestamp or storage failures.
    pub async fn board_catchup_set(
        &self,
        declared: &BoardCatchupSettings,
    ) -> Result<(), SettingsError> {
        declared.validate()?;
        self.setting_set(BOARD_CATCHUP_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_policy_has_the_ruled_starting_values() {
        assert_eq!(
            shipped_board_catchup().expect("valid seed"),
            BoardCatchupSettings {
                lease_ms: 60_000,
                renew_ms: 20_000,
                rescan_ms: 30_000,
                recovery_page_items: 256,
                recovery_page_bytes: 4_194_304,
                shutdown_ms: 10_000,
            }
        );
    }

    #[tokio::test]
    async fn absence_refuses_when_required_and_seed_is_explicit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_catchup().await.expect("inspect"), None);
        assert!(matches!(
            db.require_board_catchup().await,
            Err(SettingsError::Undeclared {
                key: BOARD_CATCHUP_KEY,
                ..
            })
        ));
        assert_eq!(db.seed_default_board_catchup().await.expect("seed"), 1);
        assert_eq!(
            db.require_board_catchup().await.expect("required"),
            shipped_board_catchup().expect("shipped")
        );
    }

    #[tokio::test]
    async fn persistence_and_reseed_preserve_edits_and_deletion() {
        let dir = tempfile::tempdir().expect("dir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_board_catchup().await.expect("seed");
        let mut edited = shipped_board_catchup().expect("seed parses");
        edited.rescan_ms = 17;
        db.board_catchup_set(&edited).await.expect("edit");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.seed_default_board_catchup().await.expect("reseed"), 0);
        assert_eq!(db.require_board_catchup().await.expect("read"), edited);
        assert!(db.setting_delete(BOARD_CATCHUP_KEY).await.expect("delete"));
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen deletion");
        assert_eq!(db.seed_default_board_catchup().await.expect("reseed"), 0);
        assert!(matches!(
            db.require_board_catchup().await,
            Err(SettingsError::Undeclared { .. })
        ));
    }

    #[tokio::test]
    async fn each_zero_and_nonrenewable_lease_is_refused_without_writing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = shipped_board_catchup().expect("seed");
        db.board_catchup_set(&good).await.expect("control");
        for field in [
            "lease_ms",
            "renew_ms",
            "rescan_ms",
            "recovery_page_items",
            "recovery_page_bytes",
            "shutdown_ms",
        ] {
            let mut bad = serde_json::to_value(good).expect("json");
            bad[field] = serde_json::json!(0);
            let bad = serde_json::from_value(bad).expect("decode zero for validation");
            let err = db.board_catchup_set(&bad).await.expect_err("zero refused");
            assert!(err.is_declaration_refusal());
            assert!(
                matches!(err, SettingsError::InvalidBoardDeclaration { name, .. } if name == field)
            );
            assert_eq!(db.require_board_catchup().await.expect("unchanged"), good);
        }
        for renew_ms in [good.lease_ms, good.lease_ms + 1] {
            let bad = BoardCatchupSettings { renew_ms, ..good };
            assert!(db.board_catchup_set(&bad).await.is_err());
            assert_eq!(db.require_board_catchup().await.expect("unchanged"), good);
        }
    }

    #[tokio::test]
    async fn stored_malformed_or_invalid_rows_fail_loud_without_repair() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = serde_json::to_value(shipped_board_catchup().expect("seed")).expect("json");
        let mut bad_values = vec![serde_json::json!(null), serde_json::json!({})];
        for field in [
            "lease_ms",
            "renew_ms",
            "rescan_ms",
            "recovery_page_items",
            "recovery_page_bytes",
            "shutdown_ms",
        ] {
            for value in [
                serde_json::json!(0),
                serde_json::json!("1"),
                serde_json::json!(-1),
            ] {
                let mut bad = good.clone();
                bad[field] = value;
                bad_values.push(bad);
            }
            let mut missing = good.clone();
            missing.as_object_mut().expect("object").remove(field);
            bad_values.push(missing);
        }
        let mut unknown = good.clone();
        unknown["typo"] = serde_json::json!(1);
        bad_values.push(unknown);
        for renew in [60000, 60001] {
            let mut bad = good.clone();
            bad["renew_ms"] = serde_json::json!(renew);
            bad_values.push(bad);
        }
        for bad in bad_values {
            db.setting_set(BOARD_CATCHUP_KEY, &bad)
                .await
                .expect("raw row");
            let before = db.setting_get(BOARD_CATCHUP_KEY).await.expect("before");
            assert!(
                matches!(
                    db.require_board_catchup().await,
                    Err(SettingsError::CorruptRow(_))
                ),
                "{bad}"
            );
            assert_eq!(
                db.setting_get(BOARD_CATCHUP_KEY).await.expect("after"),
                before
            );
        }
    }
}
