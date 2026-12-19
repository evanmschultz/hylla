//! The `settings` key/value repo: arbitrary JSON values keyed by string.
//!
//! Unlike prompts (fail-loud on miss), a settings lookup miss is a legitimate
//! `Ok(None)` — a key not yet set has no wrong-default hazard; callers layer
//! their own defaults via `hylla-config`'s cascade, not a fabricated row here.

use std::future::Future;

use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::db::{Row, TransactionBehavior, Value};
#[cfg(test)]
use crate::retry::{
    LOCK_RETRY_MAX_ATTEMPTS as SETTING_CREATE_LOCK_MAX_ATTEMPTS,
    is_retryable_lock as is_retryable_setting_create_lock,
};
use crate::retry::{
    begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry,
    execute_with_lock_retry, query_first_row_with_lock_retry,
};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

const SETTING_CREATE_SQL: &str = "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
     ON CONFLICT(key) DO NOTHING
     RETURNING key";

/// One row of the `settings` table.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingEntry {
    /// Primary key.
    pub key: String,
    /// Arbitrary JSON value (DB-gated `CHECK(json_valid)`).
    pub value: Json,
    /// Last-write time (UTC), set by the repo on every `set`.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Creates `key = value` only when the key is absent.
    ///
    /// The insert and collision decision are one atomic SQL statement, so
    /// concurrent creators cannot overwrite each other. Returns `true` for
    /// the creator that inserted the row and `false` for an existing key.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn setting_create(&self, key: &str, value: &Json) -> Result<bool, SettingsError> {
        self.setting_create_with_retry_observer(key, value, |_| std::future::ready(()))
            .await
    }

    async fn setting_create_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        key: &str,
        value: &Json,
        on_retry: OnRetry,
    ) -> Result<bool, SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let value_text = serde_json::to_string(value)?;
        let now = util::now_rfc3339()?;
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    SETTING_CREATE_SQL,
                    [
                        Value::Text(key.to_string()),
                        Value::Text(value_text.clone()),
                        Value::Text(now.clone()),
                    ],
                )
            },
            on_retry,
        )
        .await?;
        Ok(affected > 0)
    }

    /// Upserts `key = value`, stamping `updated_at = now()`.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn setting_set(&self, key: &str, value: &Json) -> Result<(), SettingsError> {
        let value_text = serde_json::to_string(value)?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(key.to_string()),
            Value::Text(value_text),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Upserts every `(key, value)` in `rows` in ONE `IMMEDIATE` transaction,
    /// each stamped `updated_at = now()`: every row lands, or none does.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, contention past the budget,
    /// or driver failures; on any of them nothing is stored.
    pub async fn setting_set_all(&self, rows: &[(String, Json)]) -> Result<(), SettingsError> {
        let now = util::now_rfc3339()?;
        let rows = rows
            .iter()
            .map(|(key, value)| Ok((key.clone(), serde_json::to_string(value)?)))
            .collect::<Result<Vec<_>, SettingsError>>()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                for (key, value) in rows {
                    // A refusal drops the transaction open, which rolls it back.
                    tx.execute(
                        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        [Value::Text(key), Value::Text(value), Value::Text(now.clone())],
                    )
                    .seal()?;
                }
                commit_with_lock_retry(tx)
            })
            .await
    }

    /// Fetches one setting; a miss is `Ok(None)` (not an error — settings are
    /// optional, callers layer defaults elsewhere).
    ///
    /// A read can contend too: the locks that still refuse a reader in WAL
    /// (see `retry::query_rows_with_lock_retry`) are met inside the
    /// per-statement lock budget before a brief lock can read as a fault.
    ///
    /// # Errors
    /// JSON/timestamp reconstruction, driver failures, or
    /// [`SettingsError::LockRetryExhausted`].
    pub async fn setting_get(&self, key: &str) -> Result<Option<SettingEntry>, SettingsError> {
        let params = vec![Value::Text(key.to_string())];
        let row = query_first_row_with_lock_retry(
            || {
                self.conn().read(
                    "SELECT key, value, updated_at FROM settings WHERE key = ?1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        row.map(|row| row_to_setting(&row)).transpose()
    }

    /// Deletes a setting; returns `true` if a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn setting_delete(&self, key: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(key.to_string())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM settings WHERE key = ?1 RETURNING key",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists all settings ordered by key.
    ///
    /// `limit = None` drains every row (`truncated = false`); an explicit
    /// `limit` truncates and reports it (no silent caps).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn setting_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<SettingEntry>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT key, value, updated_at FROM settings ORDER BY key",
            limit,
            row_to_setting,
        )
        .await
    }

    /// Every declaring row — `models.*`, `providers.*` and each registered
    /// component — projected into the one cascade layer every host stacks over
    /// the shipped definitions.
    ///
    /// Drained, so no declaration is left out of the stack.
    ///
    /// # Errors
    /// The listing's failures, or [`SettingsError::UnreadableDeclaration`]
    /// naming the first row that does not read as its declaration.
    pub async fn declared_layer(&self) -> Result<hylla_config::Layer, SettingsError> {
        let rows = self.declaration_rows().await?;
        hylla_config::settings_row_layer(rows.items.into_iter().map(|e| (e.key, e.value))).map_err(
            |source| SettingsError::UnreadableDeclaration {
                source: Box::new(source),
            },
        )
    }

    /// Reads the layer within an accepted logical operation, including SQL retries.
    /// The token must belong to this handle's explicit root. The ordinary handle
    /// retains no token after this call.
    ///
    /// # Errors
    /// Wrong-root admission, or the failures of [`Self::declared_layer`].
    pub async fn declared_layer_admitted(
        &self,
        permit: &hylla_sqlite::admission::OperationPermit,
    ) -> Result<hylla_config::Layer, SettingsError> {
        self.scoped_admission(permit)?.declared_layer().await
    }

    /// Reads the tolerant layer within an accepted logical operation.
    ///
    /// # Errors
    /// Wrong-root admission, or the failures of
    /// [`Self::declared_layer_leaving_out_unreadable`].
    pub async fn declared_layer_leaving_out_unreadable_admitted(
        &self,
        permit: &hylla_sqlite::admission::OperationPermit,
    ) -> Result<
        (
            hylla_config::Layer,
            Vec<hylla_config::UnreadableDeclaration>,
        ),
        SettingsError,
    > {
        self.scoped_admission(permit)?
            .declared_layer_leaving_out_unreadable()
            .await
    }

    /// Current stored declarations with the host's defaults and environment
    /// precedence, so changes take effect without a restart.
    ///
    /// # Errors
    /// As [`Self::declared_layer`].
    pub async fn current_cascade(
        &self,
        host: &hylla_config::Cascade,
    ) -> Result<hylla_config::Cascade, SettingsError> {
        Ok(host.with_settings_layer(self.declared_layer().await?))
    }

    /// [`Self::declared_layer`] with every `models.*` and `providers.*` row
    /// that does not read left out and handed back by name, for a host that
    /// starts whatever its embedding declarations' state.
    ///
    /// # Errors
    /// As [`Self::declared_layer`], less an unreadable model or provider row.
    pub async fn declared_layer_leaving_out_unreadable(
        &self,
    ) -> Result<
        (
            hylla_config::Layer,
            Vec<hylla_config::UnreadableDeclaration>,
        ),
        SettingsError,
    > {
        let rows = self.declaration_rows().await?;
        hylla_config::settings_row_layer_leaving_out_unreadable(
            rows.items.into_iter().map(|e| (e.key, e.value)),
        )
        .map_err(|source| SettingsError::UnreadableDeclaration {
            source: Box::new(source),
        })
    }

    // The projection's own registry defines this read's domain. Operational
    // rows must not incur hydration or JSON decoding on declaration reads.
    async fn declaration_rows(&self) -> Result<Listing<SettingEntry>, SettingsError> {
        let (sql, params) = declaration_query();
        util::list_drained_params(self.conn(), &sql, params, None, row_to_setting).await
    }

    /// Every setting whose key starts with `prefix`, ordered by key and drained.
    ///
    /// Narrowed in SQL rather than after the read: a whole-table drain
    /// reconstructs and JSON-parses every unrelated row, and a caller resolving
    /// one family per node pays that for each. `LIKE` is deliberately avoided —
    /// `prompts.node_types.` carries a `_`, which `LIKE` reads as a wildcard, so
    /// the bound is the half-open key RANGE the primary index already orders by.
    ///
    /// The range is an upper bound on WORK, never on CORRECTNESS: a prefix with
    /// no computable successor widens to the whole table rather than cutting
    /// rows, and every caller still matches the prefix on what comes back.
    ///
    /// # Errors
    /// As [`Self::setting_list`].
    pub(crate) async fn setting_list_prefix(
        &self,
        prefix: &str,
    ) -> Result<Listing<SettingEntry>, SettingsError> {
        let Some(upper) = key_prefix_successor(prefix) else {
            return self.setting_list(None).await;
        };
        util::list_drained_params(
            self.conn(),
            "SELECT key, value, updated_at FROM settings WHERE key >= ?1 AND key < ?2 \
             ORDER BY key",
            vec![Value::Text(prefix.to_string()), Value::Text(upper)],
            None,
            row_to_setting,
        )
        .await
    }
}

fn declaration_query() -> (String, Vec<Value>) {
    let mut selects = Vec::new();
    let mut params = Vec::new();
    for prefix in [
        hylla_config::MODEL_ROW_PREFIX,
        hylla_config::PROVIDER_ROW_PREFIX,
    ] {
        let upper = key_prefix_successor(prefix).expect("nonempty declaration prefix");
        selects.push(
            "SELECT key, value, updated_at FROM settings WHERE key >= ? AND key < ?".to_owned(),
        );
        params.extend([Value::Text(prefix.to_owned()), Value::Text(upper)]);
    }
    for component in hylla_config::COMPONENTS {
        selects.push("SELECT key, value, updated_at FROM settings WHERE key = ?".to_owned());
        params.push(Value::Text(component.key.to_owned()));
    }
    (format!("{} ORDER BY key", selects.join(" UNION ")), params)
}

/// A key strictly greater than every key starting with `prefix`, or `None` for
/// the empty prefix, which bounds nothing.
///
/// Stepped by CODE POINT even though SQLite's default collation compares TEXT
/// by bytes: UTF-8 byte order and code-point order agree, so the next code point
/// is also the next key, and a byte-wise step would have to invent the encoding
/// back (`U+007F`'s successor is two bytes, not one). A trailing `char::MAX`
/// drops and the step moves left — a shorter bound is LOOSER, never tighter, and
/// loose costs rows while tight would lose them.
fn key_prefix_successor(prefix: &str) -> Option<String> {
    let mut head = prefix;
    while let Some(last) = head.chars().next_back() {
        head = &head[..head.len() - last.len_utf8()];
        // Surrogates are not `char`s, so `from_u32` steps over the whole block.
        if let Some(next) = (u32::from(last) + 1..=u32::from(char::MAX)).find_map(char::from_u32) {
            return Some(format!("{head}{next}"));
        }
    }
    None
}

/// Reconstructs a [`SettingEntry`] from a `(key, value, updated_at)` row.
fn row_to_setting(row: &Row) -> Result<SettingEntry, SettingsError> {
    let key: String = row.get(0).seal()?;
    let value_text: String = row.get(1).seal()?;
    let updated_at: String = row.get(2).seal()?;
    Ok(SettingEntry {
        key,
        value: serde_json::from_str(&value_text)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::sync::Barrier;

    fn settings_path(dir: &tempfile::TempDir) -> camino::Utf8PathBuf {
        camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path")
    }

    /// The bound is strictly greater than the prefix and than the greatest key
    /// extending it — the property the `WHERE` clause rests on. The subjects are
    /// the boundaries a step can get wrong: the last one-byte code point, the
    /// last before the surrogate block, and a trailing `char::MAX` that must
    /// drop. The empty prefix bounds nothing and says so.
    #[test]
    fn a_key_prefix_successor_bounds_every_key_it_covers() {
        for prefix in [
            "a",
            "prompts.node_types.",
            "\u{7f}",
            "é",
            "\u{7ff}",
            "\u{d7ff}",
            "a\u{10ffff}",
        ] {
            let upper = key_prefix_successor(prefix).expect("a non-empty prefix has a bound");
            assert!(upper.as_str() > prefix, "{prefix:?} -> {upper:?}");
            assert!(
                upper.as_str() > format!("{prefix}\u{10ffff}").as_str(),
                "{prefix:?} -> {upper:?} admits no extension"
            );
        }
        assert_eq!(key_prefix_successor(""), None);
    }

    /// Creator `who`'s create of the shared row: `Some(inserted)`, or `None`
    /// when a rival held the write lock through its whole budget — a loud
    /// refusal with nothing written. Any other end fails the test.
    async fn create_shared(db: &SettingsDb, who: &str) -> Option<bool> {
        match db
            .setting_create("shared", &json!({ "creator": who }))
            .await
        {
            Ok(inserted) => Some(inserted),
            Err(SettingsError::LockRetryExhausted {
                attempts,
                primary_code: 5 | 6,
            }) if attempts == SETTING_CREATE_LOCK_MAX_ATTEMPTS => None,
            Err(other) => panic!("{who} create: {other:?}"),
        }
    }

    /// Two creators racing one key, each through its own handle: exactly one
    /// inserts and the row kept is its own. The other meets the row as a
    /// collision, or runs out of lock budget while the winner holds the lock
    /// (a descheduled winner on a loaded host).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn simultaneous_creates_have_one_exact_durable_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let barrier = Arc::new(Barrier::new(2));
        let mut tasks = Vec::new();
        for who in ["first", "second"] {
            let db = SettingsDb::open(&path).await.expect("open creator");
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                let ended = create_shared(&db, who).await;
                (who, db, ended)
            }));
        }
        let mut ended = Vec::new();
        for task in tasks {
            ended.push(task.await.expect("join creator"));
        }
        one_creator_wins(&path, ended).await;
    }

    /// Exactly one creator inserted and the row kept is its own. A creator
    /// that ran out of lock budget sends its create again once nothing
    /// contends, and must meet the winner's row as a collision.
    async fn one_creator_wins(
        path: &camino::Utf8Path,
        ended: Vec<(&'static str, SettingsDb, Option<bool>)>,
    ) {
        let outcomes: Vec<_> = ended.iter().map(|(who, _, e)| (*who, *e)).collect();
        let winners: Vec<&str> = ended
            .iter()
            .filter(|(_, _, e)| *e == Some(true))
            .map(|(who, _, _)| *who)
            .collect();
        assert_eq!(
            winners.len(),
            1,
            "exactly one creator inserts: {outcomes:?}"
        );
        for (who, db, ended) in &ended {
            if ended.is_none() {
                assert_eq!(
                    create_shared(db, who).await,
                    Some(false),
                    "{who}'s create, sent again, meets the winner's row"
                );
            }
        }
        let winner_value = json!({ "creator": winners[0] });

        let reopened = SettingsDb::open(path).await.expect("reopen");
        let stored = reopened
            .setting_get("shared")
            .await
            .expect("get winner")
            .expect("winner row");
        assert_eq!(stored.value, winner_value);
        assert_eq!(
            reopened.setting_list(None).await.expect("list").items.len(),
            1
        );
    }

    mod real_wait {
        use super::*;

        /// A reader meets a rival's EXCLUSIVE lock that clears inside the
        /// per-statement budget: the read succeeds rather than surfacing the lock.
        #[tokio::test]
        async fn a_read_waits_out_a_brief_exclusive_lock() {
            use crate::retry::contention::{
                hold_exclusive_lock_forever, open_rollback_journal_pair, release_write_lock,
            };
            let (_dir, holder, reader) = open_rollback_journal_pair().await;
            holder.setting_set("k", &json!(1)).await.expect("seed");
            hold_exclusive_lock_forever(&holder).await;

            let (read, ()) = tokio::join!(reader.setting_get("k"), async {
                tokio::time::sleep(std::time::Duration::from_millis(3)).await;
                release_write_lock(&holder).await;
            });

            assert_eq!(read.expect("read").map(|e| e.value), Some(json!(1)));
        }

        /// A lock held past the budget is the typed exhaustion, never a backend
        /// fault a caller would read as a broken file.
        #[tokio::test]
        async fn a_read_under_a_held_exclusive_lock_exhausts_the_budget() {
            use crate::retry::contention::{
                hold_exclusive_lock_forever, open_rollback_journal_pair,
            };
            let (_dir, holder, reader) = open_rollback_journal_pair().await;
            hold_exclusive_lock_forever(&holder).await;

            let read = reader.setting_get("k").await;

            assert!(
                matches!(read, Err(SettingsError::LockRetryExhausted { .. })),
                "{read:?}"
            );
        }

        /// The race's verdict holds when the losing creator runs out of lock
        /// budget, made certain by a rival handle holding the write lock after
        /// the winner landed.
        #[tokio::test]
        async fn a_creator_out_of_lock_budget_is_a_loud_non_winner() {
            use crate::retry::contention::{hold_write_lock_forever, release_write_lock};

            let dir = tempfile::tempdir().expect("tempdir");
            let path = settings_path(&dir);
            let first = SettingsDb::open(&path).await.expect("open first");
            let second = SettingsDb::open(&path).await.expect("open second");
            let holder = SettingsDb::open(&path).await.expect("open holder");
            let won = create_shared(&first, "first").await;
            hold_write_lock_forever(&holder).await;
            let exhausted = create_shared(&second, "second").await;
            release_write_lock(&holder).await;
            assert_eq!(exhausted, None, "the create under the held lock exhausts");
            one_creator_wins(
                &path,
                vec![("first", first, won), ("second", second, exhausted)],
            )
            .await;
        }

        /// The retry is proven causally, not by hoping two autocommits overlap:
        /// an independent file-backed handle holds SQLite's write lock until the
        /// contender reports that its first real execute returned `SQLITE_BUSY`.
        /// Only then do we commit the holder's row; the contender's fresh execute
        /// must observe that winner and return the `ON CONFLICT` no-op.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn setting_create_retries_a_real_locked_winner_as_a_collision() {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = settings_path(&dir);
            let holder = SettingsDb::open(&path).await.expect("open lock holder");
            let contender = SettingsDb::open(&path).await.expect("open contender");
            holder
                .conn()
                .raw_execute_batch("BEGIN IMMEDIATE")
                .await
                .expect("hold independent file write lock");
            let inserted = holder
                .conn()
                .raw_query(
                    SETTING_CREATE_SQL,
                    [
                        Value::Text("locked".to_owned()),
                        Value::Text(r#"{"owner":"holder"}"#.to_owned()),
                        Value::Text(util::now_rfc3339().expect("holder timestamp")),
                    ],
                )
                .await
                .expect("insert uncommitted winner");
            assert_eq!(inserted.len(), 1, "the winner's row is written");

            let retry_observed = Arc::new(Barrier::new(2));
            let retry_released = Arc::new(Barrier::new(2));
            let retry_count = Arc::new(AtomicUsize::new(0));
            let task_observed = Arc::clone(&retry_observed);
            let task_released = Arc::clone(&retry_released);
            let task_retry_count = Arc::clone(&retry_count);

            let contender_task = tokio::spawn(async move {
                contender
                    .setting_create_with_retry_observer(
                        "locked",
                        &json!({"owner": "contender"}),
                        move |_| {
                            let observed = Arc::clone(&task_observed);
                            let released = Arc::clone(&task_released);
                            let retry_count = Arc::clone(&task_retry_count);
                            async move {
                                assert_eq!(
                                    retry_count.fetch_add(1, Ordering::SeqCst),
                                    0,
                                    "the released lock must let the first fresh execute finish"
                                );
                                observed.wait().await;
                                released.wait().await;
                            }
                        },
                    )
                    .await
            });

            retry_observed.wait().await;
            holder
                .conn()
                .raw_execute_batch("COMMIT")
                .await
                .expect("commit independent file winner");
            retry_released.wait().await;

            assert!(
                !contender_task
                    .await
                    .expect("join contender")
                    .expect("retry collision")
            );
            assert_eq!(retry_count.load(Ordering::SeqCst), 1);

            let stored = holder
                .setting_get("locked")
                .await
                .expect("read winner")
                .expect("winner row");
            assert_eq!(stored.value, json!({"owner": "holder"}));
        }

        #[tokio::test]
        async fn setting_create_base_and_extended_locks_retry_once_then_succeed() {
            for code in [5, 6, 261, 262] {
                let mut execute_count = 0;
                let mut retry_count = 0;
                let affected = execute_with_lock_retry(
                    || {
                        execute_count += 1;
                        std::future::ready(if execute_count == 1 {
                            Err(failure(code))
                        } else {
                            Ok(0)
                        })
                    },
                    |_| {
                        retry_count += 1;
                        std::future::ready(())
                    },
                )
                .await
                .unwrap_or_else(|error| panic!("code {code} did not retry: {error:?}"));

                assert_eq!(affected, 0);
                assert_eq!(execute_count, 2, "code {code}");
                assert_eq!(retry_count, 1, "code {code}");
            }
        }

        #[tokio::test]
        async fn setting_create_persistent_lock_exhausts_the_exact_bound() {
            let mut execute_count = 0;
            let mut retry_count = 0;
            let error = execute_with_lock_retry(
                || {
                    execute_count += 1;
                    std::future::ready(Err(failure(5)))
                },
                |_| {
                    retry_count += 1;
                    std::future::ready(())
                },
            )
            .await
            .expect_err("a persistent lock must fail loud at the retry bound");

            assert!(
                matches!(
                    error,
                    SettingsError::LockRetryExhausted {
                        attempts,
                        primary_code: 5,
                    } if attempts == SETTING_CREATE_LOCK_MAX_ATTEMPTS
                ),
                "got {error:?}"
            );
            assert_eq!(execute_count, SETTING_CREATE_LOCK_MAX_ATTEMPTS);
            assert_eq!(retry_count, SETTING_CREATE_LOCK_MAX_ATTEMPTS - 1);
        }
    }

    /// A driver failure carrying `code`, as SQLite's own refusal arrives.
    fn failure(code: i32) -> crate::db::Error {
        crate::db::Error::Driver(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        ))
    }

    #[test]
    fn setting_create_lock_classification_uses_the_non_negative_primary_code() {
        for code in [5, 6, 261, 262, 517, 518] {
            assert!(
                is_retryable_setting_create_lock(&failure(code)),
                "SQLite lock-family code {code} must retry"
            );
        }

        for code in [0, 4, 7, 19, -1, -250, -251] {
            assert!(
                !is_retryable_setting_create_lock(&failure(code)),
                "unrelated or negative code {code} must not retry"
            );
        }
        assert!(!is_retryable_setting_create_lock(
            &crate::db::Error::Driver(rusqlite::Error::InvalidQuery)
        ));
    }

    #[tokio::test]
    async fn setting_create_does_not_retry_a_non_lock_failure() {
        let mut execute_count = 0;
        let mut retry_count = 0;
        let error = execute_with_lock_retry(
            || {
                execute_count += 1;
                std::future::ready(Err(failure(19)))
            },
            |_| {
                retry_count += 1;
                std::future::ready(())
            },
        )
        .await
        .expect_err("a non-lock failure must return immediately");

        assert!(
            matches!(
                error,
                SettingsError::Backend(ref backend)
                    if backend.code().map(|code| code.primary) == Some(19)
            ),
            "got {error:?}"
        );
        assert_eq!(execute_count, 1);
        assert_eq!(retry_count, 0);
    }

    #[tokio::test]
    async fn create_collision_preserves_preexisting_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let db = SettingsDb::open(&path).await.expect("open");
        assert!(
            db.setting_create("existing", &json!({"owner": "original"}))
                .await
                .expect("seed")
        );
        let before = db
            .setting_get("existing")
            .await
            .expect("get before")
            .expect("existing row");

        assert!(
            !db.setting_create("existing", &json!({"owner": "challenger"}))
                .await
                .expect("colliding create")
        );
        assert_eq!(
            db.setting_get("existing").await.expect("get after"),
            Some(before)
        );
    }

    #[tokio::test]
    async fn set_get_roundtrip_and_upsert() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let db = SettingsDb::open(&path).await.expect("open");
        let v = json!({ "theme": "dark", "n": 3 });
        db.setting_set("ui", &v).await.expect("set");
        let got = db.setting_get("ui").await.expect("get").expect("some");
        assert_eq!(got.value, v);

        // Upsert overwrites value, no dup row.
        let v2 = json!({ "theme": "light" });
        db.setting_set("ui", &v2).await.expect("re-set");
        let got2 = db.setting_get("ui").await.expect("get").expect("some");
        assert_eq!(got2.value, v2);
        assert_eq!(db.setting_list(None).await.expect("list").items.len(), 1);
    }

    /// Stored rows reach a cascade naming their row, and a row that does not
    /// read as its declaration refuses the whole layer by name.
    #[tokio::test]
    async fn declared_layer_projects_stored_rows_and_refuses_a_broken_one() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("weights", &json!({"ucb_c": 2.0}))
            .await
            .expect("set");
        db.setting_set("board.recipients", &json!({"default": ["x"]}))
            .await
            .expect("set");
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(db.declared_layer().await.expect("layer"));
        let got = cascade.resolve::<f64>("weights.ucb_c").expect("declared");
        assert_eq!(
            (got.value, got.provenance),
            (2.0, hylla_config::Provenance::Settings("weights".into()))
        );

        db.setting_set("storage", &json!({"db_pth": "/x"}))
            .await
            .expect("set");
        let err = db.declared_layer().await.unwrap_err();
        assert!(
            matches!(&err, SettingsError::UnreadableDeclaration { source }
                if matches!(source.as_ref(), hylla_config::ConfigError::InvalidSettingsRow { key, .. } if key == "storage")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn declaration_read_uses_index_and_excludes_operational_history_before_decode() {
        let dir = tempfile::tempdir().expect("owned file fixture");
        let db = SettingsDb::open(&settings_path(&dir))
            .await
            .expect("real adapter");
        let mut declarations = Vec::new();
        for component in hylla_config::COMPONENTS {
            let value = match component.shipped {
                Some(shipped) => serde_json::from_str(shipped).expect("shipped component fixture"),
                None => match component.key {
                    "board.channel" => json!({"poll_interval_ms": 2000}),
                    "search.vector" => json!({"mode": "exact"}),
                    "gdd" => json!({
                        "wal_dir": "/fixture/wal", "commit_name": "Fixture",
                        "commit_email": "fixture@example.invalid",
                    }),
                    "doc" => json!({"pdfium_lib_path": "/fixture/pdfium"}),
                    "storage" => json!({"db_path": "/fixture/corpus.db"}),
                    key => panic!("provide a nonempty declaration fixture for {key}"),
                },
            };
            declarations.push((component.key.to_owned(), value));
        }
        declarations.extend([
            (
                "models.user_chosen_algorithm".into(),
                json!({"model": "custom/model"}),
            ),
            (
                "providers.user_chosen_provider".into(),
                json!({
                    "base_url": "http://localhost:1", "auth_mode": "none",
                    "timeout_ms": 5000, "connect_timeout_ms": 2000,
                }),
            ),
        ]);
        db.setting_set_all(&declarations)
            .await
            .expect("all declaration families");
        db.setting_set("weights", &json!({"ucb_c": 2.0}))
            .await
            .expect("current database override");
        let history = (0..15_000)
            .map(|i| {
                (
                    format!("board.write_embedding.historical-{i:05}"),
                    json!({"status": "history"}),
                )
            })
            .collect::<Vec<_>>();
        db.setting_set_all(&history)
            .await
            .expect("synthetic history");

        // The oracle drains all rows without using the declaration SQL or its registry.
        let all_rows = db
            .setting_list(None)
            .await
            .expect("valid full-scan fixture");
        assert!(!all_rows.truncated);
        assert_eq!(all_rows.items.len(), declarations.len() + 15_000);
        let full_scan_layer = hylla_config::settings_row_layer(
            all_rows.items.into_iter().map(|row| (row.key, row.value)),
        )
        .expect("full-scan projection");
        let environment = hylla_config::Layer::from_pairs(
            [("HYLLA_WEIGHTS__DECAY_FLOOR".into(), "0.25".into())].into_iter(),
        );
        let mut baseline = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut baseline).expect("shipped defaults");
        baseline.push(full_scan_layer);
        baseline.push(environment.clone());

        let mut host = hylla_config::Cascade::new();
        hylla_config::push_shipped_defaults(&mut host).expect("same shipped defaults");
        host.push(
            hylla_config::settings_row_layer([
                ("weights".into(), json!({"ucb_c": 9.0})),
                (
                    "models.deleted_algorithm".into(),
                    json!({"model": "stale/model"}),
                ),
            ])
            .expect("stale host declarations"),
        );
        host.push(environment);
        let current = db
            .current_cascade(&host)
            .await
            .expect("indexed composition");
        let effective_map = |cascade: &hylla_config::Cascade| {
            cascade
                .keys_with_prefix("")
                .into_iter()
                .map(|key| {
                    let resolved = cascade.resolve_raw(&key).expect("enumerated key resolves");
                    (key, resolved)
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let expected_effective = effective_map(&baseline);
        assert_eq!(
            effective_map(&current),
            expected_effective,
            "all effective keys, values and provenance must match full-scan composition"
        );
        assert_eq!(current.resolve::<f64>("weights.ucb_c").unwrap().value, 2.0);
        assert_eq!(
            current.resolve::<f64>("weights.decay_floor").unwrap().value,
            0.25
        );
        assert!(
            current
                .keys_with_prefix("models.deleted_algorithm.")
                .is_empty()
        );

        // An ignored row's timestamp must not be decoded either.
        db.conn()
            .execute(
                "UPDATE settings SET updated_at = 'not-a-timestamp' WHERE key >= ?1 AND key < ?2",
                [
                    Value::Text("board.write_embedding.".into()),
                    Value::Text("board.write_embedding/".into()),
                ],
            )
            .await
            .expect("operational decode canary");
        assert!(
            db.setting_list(None).await.is_err(),
            "full-drain control reaches canary"
        );
        let selected = db.declaration_rows().await.expect("declarations only");
        let mut actual = selected
            .items
            .iter()
            .map(|row| row.key.clone())
            .collect::<Vec<_>>();
        let mut expected = declarations
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        assert!(!selected.truncated);
        let current = db
            .current_cascade(&host)
            .await
            .expect("history cannot change composition");
        assert_eq!(
            effective_map(&current),
            expected_effective,
            "operational decode canaries cannot alter any composed key or value"
        );
        let (sql, params) = declaration_query();
        let plan = db
            .conn()
            .query(&format!("EXPLAIN QUERY PLAN {sql}"), params)
            .await
            .expect("indexed plan");
        let details = plan
            .map(|row| row.get::<String>(3).seal().unwrap())
            .collect::<Vec<_>>();
        assert!(
            !details
                .iter()
                .any(|detail| detail.contains("SCAN settings")),
            "{details:?}"
        );
        assert!(
            details
                .iter()
                .filter(|detail| detail.contains("SEARCH settings") && detail.contains("INDEX"))
                .count()
                >= hylla_config::COMPONENTS.len() + 2,
            "{details:?}"
        );
        for key in [
            "models.user_chosen_algorithm",
            "providers.user_chosen_provider",
            "weights",
        ] {
            let saved = db.setting_get(key).await.unwrap().unwrap().value;
            db.setting_set(key, &json!({"not_a_declared_field": true}))
                .await
                .unwrap();
            assert!(
                matches!(
                    db.declared_layer().await,
                    Err(SettingsError::UnreadableDeclaration { .. })
                ),
                "{key} must refuse"
            );
            db.setting_set(key, &saved).await.unwrap();
        }
    }

    #[tokio::test]
    async fn current_cascade_refreshes_rows_preserving_environment_and_refusing_malformed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = SettingsDb::open(&settings_path(&dir)).await.expect("open");
        let mut host = hylla_config::Cascade::new();
        host.push(hylla_config::Layer::defaults("[weights]\nucb_c = 1.0").unwrap());
        db.setting_set("weights", &json!({"ucb_c": 2.0}))
            .await
            .unwrap();
        host.push(db.declared_layer().await.unwrap());
        let stale = host.clone();
        db.setting_set("weights", &json!({"ucb_c": 3.0}))
            .await
            .unwrap();
        let current = db.current_cascade(&host).await.unwrap();
        assert_eq!(current.resolve::<f64>("weights.ucb_c").unwrap().value, 3.0);
        host.push(hylla_config::Layer::from_pairs(
            [("HYLLA_WEIGHTS__UCB_C".into(), "4.0".into())].into_iter(),
        ));
        let current = db.current_cascade(&host).await.unwrap();
        assert_eq!(current.resolve::<f64>("weights.ucb_c").unwrap().value, 4.0);
        db.setting_delete("weights").await.unwrap();
        let current = db.current_cascade(&current).await.unwrap();
        assert_eq!(current.resolve::<f64>("weights.ucb_c").unwrap().value, 4.0);
        let current = db.current_cascade(&stale).await.unwrap();
        assert_eq!(current.resolve::<f64>("weights.ucb_c").unwrap().value, 1.0);
        db.setting_set("storage", &json!({"db_pth": "/x"}))
            .await
            .unwrap();
        assert!(matches!(
            db.current_cascade(&host).await,
            Err(SettingsError::UnreadableDeclaration { .. })
        ));
    }

    /// Every row lands, a stored one replaced, and each reads back as written.
    #[tokio::test]
    async fn set_all_writes_every_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("weights", &json!({"ucb_c": 1.0}))
            .await
            .expect("set");
        let rows = vec![
            ("weights".to_owned(), json!({"ucb_c": 2.0})),
            ("ingest.split".to_owned(), json!({"max_chars": 7})),
        ];
        db.setting_set_all(&rows).await.expect("set all");
        for (key, value) in rows {
            assert_eq!(
                db.setting_get(&key).await.expect("get").map(|e| e.value),
                Some(value),
                "{key}"
            );
        }
    }

    #[tokio::test]
    async fn get_miss_is_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.setting_get("absent").await.expect("get").is_none());
    }

    #[tokio::test]
    async fn delete_reports_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("k", &json!(1)).await.expect("set");
        assert!(db.setting_delete("k").await.expect("del"));
        assert!(!db.setting_delete("k").await.expect("del2"));
    }

    /// Acceptance (g): limit-less list drains fully; explicit limit truncates
    /// and flags it.
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..5 {
            db.setting_set(&format!("k{i}"), &json!(i))
                .await
                .expect("set");
        }
        let all = db.setting_list(None).await.expect("list all");
        assert_eq!(all.items.len(), 5);
        assert!(!all.truncated);

        let capped = db.setting_list(Some(2)).await.expect("list capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);

        // Limit exactly == row count: no truncation.
        let exact = db.setting_list(Some(5)).await.expect("list exact");
        assert_eq!(exact.items.len(), 5);
        assert!(!exact.truncated);
    }

    /// The DB `CHECK(json_valid(value))` rejects a raw non-JSON value.
    #[tokio::test]
    async fn invalid_json_value_rejected_by_check() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('bad', 'not json', 'now')",
                (),
            )
            .await;
        assert!(err.is_err(), "CHECK(json_valid) must reject non-JSON");
    }
}
