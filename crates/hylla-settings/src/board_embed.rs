//! Editable limits and waits for the board embedding worker; no runtime
//! policy is inferred.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// The row required by a board embedding worker.
pub const BOARD_EMBED_KEY: &str = "board.embed";
const SEED_BOARD_EMBED: &str = include_str!("../seed/board_embed.json");

/// All limits are required declarations, not Rust defaults. The lease they
/// fit inside lives in `board.catchup`; the lease margin is checked against
/// it where both rows are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardEmbedSettings {
    /// Lease time in milliseconds kept back from a model call for the publication after it.
    pub lease_margin_ms: u64,
    /// The longest one model call may take, in milliseconds.
    pub request_timeout_ms: u64,
    /// Pieces read and sent in one batch.
    pub batch_pieces: u64,
    /// The first wait in milliseconds after a failed model call.
    pub first_delay_ms: u64,
    /// The longest wait in milliseconds between failed model calls.
    pub max_delay_ms: u64,
    /// At this many failed tries a piece is marked failed.
    pub max_tries: u64,
    /// The wait in milliseconds before a claim after the provider's key was missing.
    pub no_key_wait_ms: u64,
    /// The wait in milliseconds after a turn that found nothing to do.
    pub idle_wait_ms: u64,
    /// The wait in milliseconds before a piece policy held back is read again.
    pub held_wait_ms: u64,
    /// The wait in milliseconds before a failed piece gets one more try by itself.
    pub failed_retry_wait_ms: u64,
}

impl BoardEmbedSettings {
    /// Refuses unusable limits before publication. It covers what this one
    /// row can show: each value is positive and fits the worker's types
    /// (`i64` milliseconds, `u32` counts), and the first delay is not past
    /// the longest. The lease margin against the lease is checked where both
    /// rows are read.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] names the invalid field.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let Self {
            lease_margin_ms,
            request_timeout_ms,
            batch_pieces,
            first_delay_ms,
            max_delay_ms,
            max_tries,
            no_key_wait_ms,
            idle_wait_ms,
            held_wait_ms,
            failed_retry_wait_ms,
        } = *self;
        let invalid = |field: &str, reason: &str| SettingsError::InvalidBoardDeclaration {
            what: "embedding setting",
            name: field.to_owned(),
            reason: reason.to_owned(),
        };
        let millis = i64::MAX.unsigned_abs();
        let count = u64::from(u32::MAX);
        for (field, value, largest) in [
            ("lease_margin_ms", lease_margin_ms, millis),
            ("request_timeout_ms", request_timeout_ms, millis),
            ("batch_pieces", batch_pieces, count),
            ("first_delay_ms", first_delay_ms, millis),
            ("max_delay_ms", max_delay_ms, millis),
            ("max_tries", max_tries, count),
            ("no_key_wait_ms", no_key_wait_ms, millis),
            ("idle_wait_ms", idle_wait_ms, millis),
            ("held_wait_ms", held_wait_ms, millis),
            ("failed_retry_wait_ms", failed_retry_wait_ms, millis),
        ] {
            if value == 0 {
                return Err(invalid(field, "must be positive"));
            }
            if value > largest {
                return Err(invalid(field, "is too large"));
            }
        }
        if first_delay_ms > max_delay_ms {
            return Err(invalid(
                "first_delay_ms",
                "must not be longer than max_delay_ms",
            ));
        }
        Ok(())
    }
}

/// The editable shipped policy; it is not a measured optimum.
/// The shipped values, `request_timeout_ms` and `max_tries` among them, are
/// starting values, not measured.
///
/// # Errors
/// A malformed or invalid shipped declaration.
pub fn shipped_board_embed() -> Result<BoardEmbedSettings, SettingsError> {
    let declared: BoardEmbedSettings = serde_json::from_str(SEED_BOARD_EMBED)?;
    declared.validate()?;
    Ok(declared)
}

impl SettingsDb {
    /// Seeds once; later opens preserve both edits and deliberate deletion.
    ///
    /// # Errors
    /// Invalid seed, serialization, timestamp or storage failures.
    pub async fn seed_default_board_embed(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_embed()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_EMBED_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_EMBED_KEY.to_owned()),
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
    /// [`SettingsError::CorruptRow`] for malformed or invalid stored limits;
    /// storage failures otherwise.
    pub async fn board_embed(&self) -> Result<Option<BoardEmbedSettings>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_EMBED_KEY).await? else {
            return Ok(None);
        };
        let unreadable =
            |reason| SettingsError::CorruptRow(format!("settings `{BOARD_EMBED_KEY}`: {reason}"));
        let declared: BoardEmbedSettings =
            serde_json::from_value(entry.value).map_err(|e| unreadable(e.to_string()))?;
        declared.validate().map_err(|e| unreadable(e.to_string()))?;
        Ok(Some(declared))
    }

    /// Requires an explicit policy before a worker can run.
    ///
    /// # Errors
    /// [`SettingsError::Undeclared`] if absent; read failures otherwise.
    pub async fn require_board_embed(&self) -> Result<BoardEmbedSettings, SettingsError> {
        self.board_embed().await?.ok_or(SettingsError::Undeclared {
            key: BOARD_EMBED_KEY,
            what: "board embedding worker limits",
        })
    }

    /// Validates before replacing any prior declaration.
    ///
    /// # Errors
    /// Invalid limits, serialization, timestamp or storage failures.
    pub async fn board_embed_set(
        &self,
        declared: &BoardEmbedSettings,
    ) -> Result<(), SettingsError> {
        declared.validate()?;
        self.setting_set(BOARD_EMBED_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BOARD_CATCHUP_KEY, shipped_board_catchup};

    const FIELDS: [&str; 10] = [
        "lease_margin_ms",
        "request_timeout_ms",
        "batch_pieces",
        "first_delay_ms",
        "max_delay_ms",
        "max_tries",
        "no_key_wait_ms",
        "idle_wait_ms",
        "held_wait_ms",
        "failed_retry_wait_ms",
    ];

    #[test]
    fn shipped_policy_has_the_ruled_starting_values() {
        assert_eq!(
            shipped_board_embed().expect("valid seed"),
            BoardEmbedSettings {
                lease_margin_ms: 5_000,
                request_timeout_ms: 30_000,
                batch_pieces: 32,
                first_delay_ms: 2_000,
                max_delay_ms: 600_000,
                max_tries: 5,
                no_key_wait_ms: 600_000,
                idle_wait_ms: 2_000,
                held_wait_ms: 600_000,
                failed_retry_wait_ms: 86_400_000,
            }
        );
    }

    /// The one value the daily retry reads: a whole number of milliseconds,
    /// above zero, that the worker's `i64` holds.
    #[test]
    fn failed_retry_wait_ms_must_be_a_positive_millis() {
        let good = shipped_board_embed().expect("seed");
        let with = |value: serde_json::Value| {
            let mut row = serde_json::to_value(good).expect("json");
            row["failed_retry_wait_ms"] = value;
            serde_json::from_value::<BoardEmbedSettings>(row)
        };
        let refused = |declared: BoardEmbedSettings| match declared.validate() {
            Err(SettingsError::InvalidBoardDeclaration { name, reason, .. }) => {
                assert_eq!(name, "failed_retry_wait_ms");
                reason
            }
            other => panic!("expected a refusal naming the field, got {other:?}"),
        };
        let zero = with(serde_json::json!(0)).expect("decode");
        assert_eq!(refused(zero), "must be positive");
        let past = with(serde_json::json!(i64::MAX.unsigned_abs() + 1)).expect("decode");
        assert_eq!(refused(past), "is too large");
        for bad in [
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!("86400000"),
        ] {
            assert!(with(bad.clone()).is_err(), "{bad}");
        }
        let mut missing = serde_json::to_value(good).expect("json");
        missing
            .as_object_mut()
            .expect("object")
            .remove("failed_retry_wait_ms");
        assert!(serde_json::from_value::<BoardEmbedSettings>(missing).is_err());
        with(serde_json::json!(1))
            .expect("decode")
            .validate()
            .expect("one millisecond is a wait");
    }

    #[tokio::test]
    async fn absence_refuses_when_required_and_seed_is_explicit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_embed().await.expect("inspect"), None);
        assert!(matches!(
            db.require_board_embed().await,
            Err(SettingsError::Undeclared {
                key: BOARD_EMBED_KEY,
                ..
            })
        ));
        assert_eq!(db.seed_default_board_embed().await.expect("seed"), 1);
        assert_eq!(
            db.require_board_embed().await.expect("required"),
            shipped_board_embed().expect("shipped")
        );
    }

    #[tokio::test]
    async fn persistence_and_reseed_preserve_edits_and_deletion() {
        let dir = tempfile::tempdir().expect("dir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_board_embed().await.expect("seed");
        let mut edited = shipped_board_embed().expect("seed parses");
        edited.idle_wait_ms = 17;
        db.board_embed_set(&edited).await.expect("edit");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.seed_default_board_embed().await.expect("reseed"), 0);
        assert_eq!(db.require_board_embed().await.expect("read"), edited);
        assert!(db.setting_delete(BOARD_EMBED_KEY).await.expect("delete"));
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen deletion");
        assert_eq!(db.seed_default_board_embed().await.expect("reseed"), 0);
        assert!(matches!(
            db.require_board_embed().await,
            Err(SettingsError::Undeclared { .. })
        ));
    }

    #[tokio::test]
    async fn the_first_seed_keeps_a_row_declared_before_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut edited = shipped_board_embed().expect("seed parses");
        edited.idle_wait_ms = 17;
        db.board_embed_set(&edited).await.expect("declare");
        assert_eq!(db.seed_default_board_embed().await.expect("seed"), 0);
        assert_eq!(db.require_board_embed().await.expect("read"), edited);
    }

    #[tokio::test]
    async fn seeding_leaves_a_stored_catchup_row_unchanged() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_catchup()
            .await
            .expect("seed catch-up");
        let mut edited = shipped_board_catchup().expect("catch-up seed");
        edited.rescan_ms = 17;
        db.board_catchup_set(&edited).await.expect("edit catch-up");
        let before = db.setting_get(BOARD_CATCHUP_KEY).await.expect("before");
        assert_eq!(db.seed_default_board_embed().await.expect("seed"), 1);
        assert_eq!(
            db.setting_get(BOARD_CATCHUP_KEY).await.expect("after"),
            before
        );
        assert_eq!(db.require_board_catchup().await.expect("read"), edited);
    }

    #[tokio::test]
    async fn each_zero_and_a_first_delay_past_the_longest_is_refused_without_writing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = shipped_board_embed().expect("seed");
        db.board_embed_set(&good).await.expect("control");
        for field in FIELDS {
            let mut bad = serde_json::to_value(good).expect("json");
            bad[field] = serde_json::json!(0);
            let bad = serde_json::from_value(bad).expect("decode zero for validation");
            let err = db.board_embed_set(&bad).await.expect_err("zero refused");
            assert!(err.is_declaration_refusal());
            assert!(
                matches!(err, SettingsError::InvalidBoardDeclaration { name, .. } if name == field)
            );
            assert_eq!(db.require_board_embed().await.expect("unchanged"), good);
        }
        let equal = BoardEmbedSettings {
            first_delay_ms: good.max_delay_ms,
            ..good
        };
        equal.validate().expect("first may equal the longest");
        let bad = BoardEmbedSettings {
            first_delay_ms: good.max_delay_ms + 1,
            ..good
        };
        assert!(matches!(
            db.board_embed_set(&bad).await,
            Err(SettingsError::InvalidBoardDeclaration { name, .. }) if name == "first_delay_ms"
        ));
        assert_eq!(db.require_board_embed().await.expect("unchanged"), good);
    }

    /// The largest value the worker can represent for each field.
    fn largest(field: &str) -> u64 {
        if field.ends_with("_ms") {
            i64::MAX.unsigned_abs()
        } else {
            u64::from(u32::MAX)
        }
    }

    #[test]
    fn the_largest_value_the_worker_can_hold_is_accepted() {
        let good = shipped_board_embed().expect("seed");
        for field in FIELDS {
            let mut value = serde_json::to_value(good).expect("json");
            value[field] = serde_json::json!(largest(field));
            if field == "first_delay_ms" {
                value["max_delay_ms"] = serde_json::json!(largest("max_delay_ms"));
            }
            let declared: BoardEmbedSettings = serde_json::from_value(value).expect("decode");
            declared.validate().expect(field);
        }
    }

    #[tokio::test]
    async fn each_value_the_worker_cannot_hold_is_refused_without_writing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = shipped_board_embed().expect("seed");
        db.board_embed_set(&good).await.expect("control");
        let good_value = serde_json::to_value(good).expect("json");
        for field in FIELDS {
            let mut value = good_value.clone();
            value[field] = serde_json::json!(largest(field) + 1);
            let bad: BoardEmbedSettings = serde_json::from_value(value.clone()).expect("decode");
            let err = db.board_embed_set(&bad).await.expect_err(field);
            assert!(
                matches!(
                    &err,
                    SettingsError::InvalidBoardDeclaration { name, reason, .. }
                        if name == field && reason == "is too large"
                ),
                "{field}: {err}"
            );
            assert_eq!(db.require_board_embed().await.expect("unchanged"), good);
            db.setting_set(BOARD_EMBED_KEY, &value)
                .await
                .expect("raw row");
            assert!(
                matches!(
                    db.require_board_embed().await,
                    Err(SettingsError::CorruptRow(_))
                ),
                "{field}"
            );
            db.board_embed_set(&good).await.expect("restore");
        }
    }

    #[tokio::test]
    async fn stored_malformed_or_invalid_rows_fail_loud_without_repair() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = serde_json::to_value(shipped_board_embed().expect("seed")).expect("json");
        let mut bad_values = vec![serde_json::json!(null), serde_json::json!({})];
        for field in FIELDS {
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
        let mut late = good.clone();
        late["first_delay_ms"] = serde_json::json!(600_001);
        bad_values.push(late);
        for bad in bad_values {
            db.setting_set(BOARD_EMBED_KEY, &bad)
                .await
                .expect("raw row");
            let before = db.setting_get(BOARD_EMBED_KEY).await.expect("before");
            assert!(
                matches!(
                    db.require_board_embed().await,
                    Err(SettingsError::CorruptRow(_))
                ),
                "{bad}"
            );
            assert_eq!(
                db.setting_get(BOARD_EMBED_KEY).await.expect("after"),
                before
            );
        }
    }
}
