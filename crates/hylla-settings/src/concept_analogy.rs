//! The per-model concept-link thresholds and the pair budget, as one declared
//! `settings` row ([`CONCEPT_ANALOGY_POLICY_KEY`]).
//!
//! Hylla ships none: which scores count as "the same idea" depends on the
//! models the user picked, so only the user can declare them. Every surface
//! that writes the row goes through [`SettingsDb::concept_analogy_policy_set`]
//! or [`SettingsDb::concept_analogy_policy_clear`], so the command line, the
//! desktop app, the phone and the devserver refuse the same values.
//!
//! Each write names the row its writer read, and lands only while the row is
//! still that one. The row is one whole value edited from several places, so
//! a write built on an older read would otherwise put back what another
//! writer removed, or remove what it added.

use hylla_config::{CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy};
use serde_json::Value as Json;

use crate::db::{Query, Value};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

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

    /// Checks `row` and stores it whole in place of `read`, the row the writer
    /// read (`null` for none). Returns the policy as stored. A refused row
    /// writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidConceptAnalogyPolicy`] naming what is wrong with
    /// `row` or `read`; [`SettingsError::ConceptAnalogyPolicyChanged`] when
    /// the stored row is no longer `read`; serialization, timestamp, or driver
    /// failures otherwise.
    pub async fn concept_analogy_policy_set(
        &self,
        row: Json,
        read: Json,
    ) -> Result<ConceptAnalogyPolicy, SettingsError> {
        let policy = ConceptAnalogyPolicy::from_json(row).map_err(|e| {
            SettingsError::InvalidConceptAnalogyPolicy {
                reason: e.to_string(),
            }
        })?;
        let value = serde_json::to_string(&serde_json::to_value(&policy)?)?;
        let now = util::now_rfc3339()?;
        self.board_change(move |conn| {
            still_as_read(conn, &read)?;
            conn.run(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                                updated_at = excluded.updated_at",
                [
                    Value::Text(CONCEPT_ANALOGY_POLICY_KEY.to_owned()),
                    Value::Text(value),
                    Value::Text(now),
                ],
            )
            .seal()?;
            Ok(())
        })
        .await?;
        Ok(policy)
    }

    /// Removes the row in place of `read`, the row the writer read (`null`
    /// for none). Returns whether a row was removed; every reader that needs a
    /// threshold refuses until one is set again.
    ///
    /// # Errors
    /// As [`Self::concept_analogy_policy_set`], less a refused new row.
    pub async fn concept_analogy_policy_clear(&self, read: Json) -> Result<bool, SettingsError> {
        self.board_change(move |conn| {
            still_as_read(conn, &read)?;
            let removed = conn
                .run(
                    "DELETE FROM settings WHERE key = ?1",
                    [Value::Text(CONCEPT_ANALOGY_POLICY_KEY.to_owned())],
                )
                .seal()?;
            Ok(removed > 0)
        })
        .await
    }
}

/// Refuses unless the stored row is `read`. Two rows that parse to one policy
/// are the same row, however their JSON is spelled; a stored row that does not
/// parse matches only its exact JSON, so a writer that read it can still
/// replace it.
fn still_as_read(conn: &rusqlite::Connection, read: &Json) -> Result<(), SettingsError> {
    let mut rows = conn
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            [Value::Text(CONCEPT_ANALOGY_POLICY_KEY.to_owned())],
        )
        .seal()?;
    let stored: Option<Json> = match rows.next() {
        Some(row) => {
            let text: String = row.get(0).seal()?;
            Some(serde_json::from_str(&text)?)
        }
        None => None,
    };
    let none_stored = stored.is_none();
    let same = match (stored, read) {
        (None, Json::Null) => true,
        (None, _) | (Some(_), Json::Null) => false,
        (Some(stored), read) if stored == *read => true,
        (Some(stored), read) => {
            let read = ConceptAnalogyPolicy::from_json(read.clone()).map_err(|e| {
                SettingsError::InvalidConceptAnalogyPolicy {
                    reason: format!("the row read before this write is not a thresholds row: {e}"),
                }
            })?;
            ConceptAnalogyPolicy::from_json(stored).is_ok_and(|stored| stored == read)
        }
    };
    if same {
        Ok(())
    } else {
        Err(SettingsError::ConceptAnalogyPolicyChanged { none_stored })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use tokio::sync::Barrier;

    use super::*;

    fn row(embed: f64) -> Json {
        json!({"thresholds": {"m": {"embed": embed, "judge": 0.5}}, "budget": 3})
    }

    fn changed<T: std::fmt::Debug>(r: &Result<T, SettingsError>) -> bool {
        matches!(r, Err(SettingsError::ConceptAnalogyPolicyChanged { .. }))
    }

    /// A good row lands and reads back; a refused one writes nothing, so the
    /// earlier declaration is still what a reader sees.
    #[tokio::test]
    async fn a_refused_row_leaves_the_declared_one_in_place() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.concept_analogy_policy().await.expect("read"), None);
        let stored = db
            .concept_analogy_policy_set(row(0.25), Json::Null)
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
            json!({"thresholds": {"m\tx": {"embed": 0.1, "judge": 0.1}}, "budget": 1}),
        ] {
            let err = db
                .concept_analogy_policy_set(bad.clone(), row(0.25))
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

    /// The refusal reaches people whose change was a set, a clear, or a model
    /// deleted from the row, so its words fit every one of them: they say
    /// nothing was written and never ask for a save.
    #[test]
    fn the_changed_refusal_fits_every_kind_of_change() {
        for none_stored in [false, true] {
            let words = SettingsError::ConceptAnalogyPolicyChanged { none_stored }.to_string();
            assert!(words.contains("nothing was written"), "{words}");
            assert!(!words.to_lowercase().contains("sav"), "{words}");
        }
    }

    /// A write naming a row that is not the stored one is refused with nothing
    /// written: a first write that thought a row existed, a write over a row
    /// someone replaced, and a clear of a row someone replaced. The same row
    /// spelled differently still matches.
    #[tokio::test]
    async fn a_write_built_on_an_older_read_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let first = db.concept_analogy_policy_set(row(0.25), row(0.1)).await;
        assert!(
            matches!(
                first,
                Err(SettingsError::ConceptAnalogyPolicyChanged { none_stored: true })
            ),
            "a read naming a row when none is stored says none is: {first:?}"
        );
        assert_eq!(db.concept_analogy_policy().await.expect("read"), None);

        let whole = json!({"thresholds": {"m": {"embed": 0.25, "judge": 1.0}}, "budget": 3});
        db.concept_analogy_policy_set(whole, Json::Null)
            .await
            .expect("first");
        for refused in [
            db.concept_analogy_policy_set(row(0.75), Json::Null).await,
            db.concept_analogy_policy_set(row(0.75), row(0.25)).await,
        ] {
            assert!(
                matches!(
                    refused,
                    Err(SettingsError::ConceptAnalogyPolicyChanged { none_stored: false })
                ),
                "{refused:?}"
            );
        }
        let clear = db.concept_analogy_policy_clear(row(0.25)).await;
        assert!(changed(&clear), "{clear:?}");
        let clear = db.concept_analogy_policy_clear(Json::Null).await;
        assert!(changed(&clear), "{clear:?}");
        assert_eq!(
            db.concept_analogy_policy().await.expect("read").map(|p| p
                .thresholds
                .get("m")
                .expect("m")
                .judge),
            Some(1.0),
            "nothing refused was written"
        );

        // `1` and `1.0` are one score: the row read matches the row stored.
        let respelled = json!({"budget": 3, "thresholds": {"m": {"judge": 1, "embed": 0.25}}});
        db.concept_analogy_policy_set(row(0.75), respelled)
            .await
            .expect("the same row, spelled differently");
        assert!(
            db.concept_analogy_policy_clear(row(0.75))
                .await
                .expect("clear")
        );
        assert_eq!(db.concept_analogy_policy().await.expect("read"), None);
        assert!(
            !db.concept_analogy_policy_clear(Json::Null)
                .await
                .expect("nothing to clear")
        );
    }

    /// A row named as read that is no thresholds row is refused as the
    /// caller's to fix, not as a change by someone else.
    #[tokio::test]
    async fn a_read_row_that_is_no_policy_is_the_callers_to_fix() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.concept_analogy_policy_set(row(0.25), Json::Null)
            .await
            .expect("first");
        let err = db
            .concept_analogy_policy_set(row(0.5), json!({"budget": 3}))
            .await
            .expect_err("refused");
        assert!(
            matches!(err, SettingsError::InvalidConceptAnalogyPolicy { .. }),
            "{err:?}"
        );
    }

    /// A stored row that no longer parses can still be replaced by a writer
    /// that read it exactly, so a broken row is never a dead end.
    #[tokio::test]
    async fn a_corrupt_row_is_replaced_by_a_writer_that_read_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(CONCEPT_ANALOGY_POLICY_KEY, &row(-0.5))
            .await
            .expect("write");
        db.concept_analogy_policy_set(row(0.25), row(-0.5))
            .await
            .expect("replaced");
        assert!(db.concept_analogy_policy().await.expect("read").is_some());
    }

    /// How one racing writer ended.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Outcome {
        Won,
        /// Refused by the compare: the row was no longer the one it read.
        Lost,
        /// Refused by the lock budget: a rival held the write lock through
        /// every attempt. Loud, and nothing written, so no write is lost
        /// silently.
        Exhausted,
    }

    /// Writer `i`'s write: the row every writer read, plus its own model.
    fn mine(i: usize) -> Json {
        json!({
            "thresholds": {
                "m": {"embed": 0.25, "judge": 0.5},
                format!("w{i}"): {"embed": 0.1, "judge": 0.1},
            },
            "budget": 3,
        })
    }

    /// Writer `i` writes over `row(0.25)`, the row every writer read. Any end
    /// but the three [`Outcome`]s fails the test.
    async fn write(db: &SettingsDb, i: usize) -> Outcome {
        match db.concept_analogy_policy_set(mine(i), row(0.25)).await {
            Ok(_) => Outcome::Won,
            Err(SettingsError::ConceptAnalogyPolicyChanged { none_stored: false }) => Outcome::Lost,
            Err(SettingsError::LockRetryExhausted {
                attempts,
                primary_code: 5 | 6,
            }) if attempts == crate::retry::LOCK_RETRY_MAX_ATTEMPTS => Outcome::Exhausted,
            Err(other) => panic!("writer {i}: {other:?}"),
        }
    }

    /// Writers `ids` racing from one read, each through its own handle on the
    /// file at `path`.
    async fn race(
        path: &camino::Utf8Path,
        ids: std::ops::Range<usize>,
    ) -> Vec<(usize, SettingsDb, Outcome)> {
        let barrier = Arc::new(Barrier::new(ids.len()));
        let mut tasks = Vec::new();
        for i in ids {
            let db = SettingsDb::open(path).await.expect("open writer");
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                let outcome = write(&db, i).await;
                (i, db, outcome)
            }));
        }
        let mut ended = Vec::new();
        for task in tasks {
            ended.push(task.await.expect("join"));
        }
        ended
    }

    /// The race's verdict: exactly one writer landed, and the row kept is the
    /// winner's whole. A writer whose lock budget ran out is a loud
    /// non-winner, and its write, sent again from the same read once nothing
    /// contends, is refused by the compare, so it could never land over the
    /// winner.
    ///
    /// At least one writer must lose the compare in the race itself, unless
    /// every non-winner ran out of budget. That case is allowed because the
    /// writers are the only lock holders: a writer that exhausted its budget
    /// met a rival's lock on every attempt, which proves the writers
    /// overlapped. It happens when the winner is descheduled while holding the
    /// lock for longer than the budget's backoff, as on a loaded host under
    /// coverage. Refusing it would make the test fail on scheduling, not on
    /// the compare, and the resent writes still drive the compare for every
    /// one of them.
    async fn one_winner_whole(path: &camino::Utf8Path, ended: Vec<(usize, SettingsDb, Outcome)>) {
        let won: Vec<usize> = ended
            .iter()
            .filter(|(_, _, o)| *o == Outcome::Won)
            .map(|(i, _, _)| *i)
            .collect();
        let outcomes: Vec<(usize, Outcome)> = ended.iter().map(|(i, _, o)| (*i, *o)).collect();
        assert_eq!(won.len(), 1, "exactly one writer lands: {outcomes:?}");
        let lost = ended.iter().any(|(_, _, o)| *o == Outcome::Lost);
        let all_exhausted = ended
            .iter()
            .all(|(_, _, o)| matches!(o, Outcome::Won | Outcome::Exhausted));
        assert!(
            lost || all_exhausted,
            "a writer neither won, lost the compare, nor ran out of budget: {outcomes:?}"
        );
        for (i, db, outcome) in &ended {
            if *outcome == Outcome::Exhausted {
                assert_eq!(
                    write(db, *i).await,
                    Outcome::Lost,
                    "writer {i}'s write from the race's read, sent again"
                );
            }
        }
        let kept = SettingsDb::open(path)
            .await
            .expect("reopen")
            .concept_analogy_policy()
            .await
            .expect("read")
            .expect("row");
        assert_eq!(
            kept.thresholds.iter().map(|(m, _)| m).collect::<Vec<_>>(),
            ["m".to_owned(), format!("w{}", won[0])],
            "the row kept is the winner's, whole"
        );
    }

    async fn seeded() -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        SettingsDb::open(&path)
            .await
            .expect("open")
            .concept_analogy_policy_set(row(0.25), Json::Null)
            .await
            .expect("seed");
        (dir, path)
    }

    /// Writers racing from one read, through separate handles on one file:
    /// exactly one lands and every other is refused, as changed or as out of
    /// lock budget, so no write is lost without its writer being told.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn racing_writers_from_one_read_have_one_winner() {
        let (_dir, path) = seeded().await;
        let ended = race(&path, 0..8).await;
        one_winner_whole(&path, ended).await;
    }

    mod real_wait {
        use super::*;

        /// The race's verdict holds when writers run out of lock budget, made
        /// certain by a rival handle holding the write lock: some exhaust and the
        /// rest race once it is released, or the winner lands first and every
        /// other writer exhausts.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn a_writer_out_of_lock_budget_is_a_loud_non_winner() {
            use crate::retry::contention::{hold_write_lock_forever, release_write_lock};

            let (_dir, path) = seeded().await;
            let holder = SettingsDb::open(&path).await.expect("open holder");
            hold_write_lock_forever(&holder).await;
            let mut ended = race(&path, 0..2).await;
            release_write_lock(&holder).await;
            assert!(
                ended.iter().all(|(_, _, o)| *o == Outcome::Exhausted),
                "every writer under the held lock exhausts"
            );
            ended.extend(race(&path, 2..8).await);
            one_winner_whole(&path, ended).await;

            let (_dir, path) = seeded().await;
            let first = SettingsDb::open(&path).await.expect("open winner");
            let mut ended = vec![(0, first.clone(), write(&first, 0).await)];
            let holder = SettingsDb::open(&path).await.expect("open holder");
            hold_write_lock_forever(&holder).await;
            ended.extend(race(&path, 1..8).await);
            release_write_lock(&holder).await;
            assert!(
                ended[1..].iter().all(|(_, _, o)| *o == Outcome::Exhausted),
                "every writer under the held lock exhausts"
            );
            one_winner_whole(&path, ended).await;
        }
    }
}
