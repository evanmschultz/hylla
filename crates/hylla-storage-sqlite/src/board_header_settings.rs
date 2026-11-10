//! Settings exclusion for alias-correct board header publication.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension};

use crate::{SqliteError, SqliteStorage};

/// The settings owner retains its actual connection, including memory stores.
#[derive(Clone)]
pub struct BoardHeaderSettings {
    connection: hylla_sqlite::Conn,
    policy: Option<hylla_sqlite::LockPolicy>,
    detail_epoch: std::sync::Arc<std::sync::OnceLock<String>>,
    observed: std::sync::Arc<std::sync::Mutex<Option<(hylla_sqlite::ChangeToken, Aliases)>>>,
    #[cfg(test)]
    digest_counter: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

#[derive(Clone, Default)]
pub(crate) struct Aliases {
    aliases: BTreeMap<String, String>,
    digest: std::sync::OnceLock<String>,
    #[cfg(test)]
    digest_counter: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}

impl Aliases {
    pub(crate) fn read(conn: &Connection) -> Result<Self, SqliteError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key='board.aliases'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let value: Self = match raw {
            None => Self::default(),
            Some(raw) => {
                let value: serde_json::Value = serde_json::from_str(&raw)
                    .map_err(|e| SqliteError::BoardHeaderAliases(e.to_string()))?;
                let object = value
                    .as_object()
                    .filter(|object| object.len() == 1)
                    .ok_or_else(|| {
                        SqliteError::BoardHeaderAliases("expected only aliases".into())
                    })?;
                let aliases = object
                    .get("aliases")
                    .and_then(serde_json::Value::as_object)
                    .ok_or_else(|| {
                        SqliteError::BoardHeaderAliases("aliases must be an object".into())
                    })?;
                let aliases = aliases
                    .iter()
                    .map(|(name, target)| {
                        target
                            .as_str()
                            .map(|target| (name.clone(), target.to_owned()))
                            .ok_or_else(|| {
                                SqliteError::BoardHeaderAliases("alias target must be text".into())
                            })
                    })
                    .collect::<Result<BTreeMap<_, _>, _>>()?;
                Self {
                    aliases,
                    ..Self::default()
                }
            }
        };
        for (alias, name) in &value.aliases {
            if !hylla_config::is_board_name(alias)
                || !hylla_config::is_board_name(name)
                || alias == name
                || value.aliases.contains_key(name)
            {
                return Err(SqliteError::BoardHeaderAliases(format!(
                    "invalid alias {alias:?} -> {name:?}"
                )));
            }
        }
        Ok(value)
    }

    pub(crate) fn digest(&self) -> String {
        self.digest
            .get_or_init(|| {
                #[cfg(test)]
                if let Some(counter) = &self.digest_counter {
                    counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let canonical =
                    serde_json::to_string(&self.aliases).expect("string maps serialize");
                hylla_model::BoardEmbeddingIdentity::from_public_fields(BTreeMap::from([
                    (
                        "domain".to_owned(),
                        "hylla.work.board.aliases.v1".to_owned(),
                    ),
                    ("aliases".to_owned(), canonical),
                ]))
                .declaration_digest()
            })
            .clone()
    }

    fn canonical<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases.get(name).map_or(name, String::as_str)
    }

    pub(crate) fn outstanding(
        &self,
        to: &[String],
        received: &[String],
    ) -> Result<i64, SqliteError> {
        let recipients: BTreeSet<_> = to
            .iter()
            .filter(|name| !name.is_empty())
            .map(|name| self.canonical(name))
            .collect();
        let received: BTreeSet<_> = received.iter().map(|name| self.canonical(name)).collect();
        i64::try_from(recipients.difference(&received).count())
            .map_err(|e| SqliteError::BoardHeaderAliases(e.to_string()))
    }
}

impl BoardHeaderSettings {
    pub fn new(connection: hylla_sqlite::Conn, policy: Option<hylla_sqlite::LockPolicy>) -> Self {
        Self {
            connection,
            policy,
            observed: Default::default(),
            detail_epoch: Default::default(),
            #[cfg(test)]
            digest_counter: None,
        }
    }

    // The settings gate serializes observation publication with all captures.
    // The IMMEDIATE fence keeps the sampled token and alias rows one state.
    fn capture(
        &self,
        settings: &Connection,
    ) -> Result<(hylla_sqlite::ChangeToken, Aliases), SqliteError> {
        let token = hylla_sqlite::change_token(settings)?;
        if let Some((previous, aliases)) = self
            .observed
            .lock()
            .expect("alias observation lock")
            .as_ref()
            && *previous == token
        {
            return Ok((token, aliases.clone()));
        }
        let aliases = Aliases::read(settings)?;
        #[cfg(test)]
        let aliases = Aliases {
            digest_counter: self.digest_counter.clone(),
            ..aliases
        };
        aliases.digest();
        Ok((token, aliases))
    }

    fn publish(&self, token: hylla_sqlite::ChangeToken, aliases: Aliases) {
        *self.observed.lock().expect("alias observation lock") = Some((token, aliases));
    }

    /// Repair after the settings commit; the retained fence binds the recount
    /// and its stamp to the same settings state until work commits.
    pub async fn repair_work_headers(
        &self,
        work: &hylla_sqlite::Conn,
    ) -> Result<bool, SqliteError> {
        let participant = self.clone();
        let outcome = self
            .connection
            .with_pair(work, move |settings, work| {
                crate::contention::begin_immediate(
                    settings,
                    participant.policy,
                    "settings.db",
                    None,
                )?;
                let (token, aliases) = participant.capture(settings)?;
                let changed = if aliases_applied(work, &aliases.digest())? {
                    false
                } else {
                    let tx =
                        work.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    let changed = repair_aliases_in_transaction(&tx, Some(&aliases))?;
                    tx.commit()?;
                    changed
                };
                match settings.execute_batch("ROLLBACK") {
                    Ok(()) => participant.publish(token, aliases),
                    Err(error) => eprintln!(
                        "board header settings fence release failed after work completed: {error}"
                    ),
                }
                Ok::<_, SqliteError>(changed)
            })
            .await
            .map_err(|error| match error {
                hylla_sqlite::PairError::Operation(error) => error,
                other => SqliteError::BoardHeaderPair(other.to_string()),
            })?;
        for failure in outcome.cleanup.into_iter().filter_map(Result::err) {
            eprintln!("board header pair cleanup failed after successful repair: {failure}");
        }
        Ok(outcome.value)
    }

    pub(crate) async fn header_feed(
        &self,
        work: &hylla_sqlite::Conn,
        scope: hylla_model::Scope,
        after: Option<i64>,
    ) -> Result<hylla_storage::WorkBoardHeaderFeed, SqliteError> {
        self.read_headers(work, move |work, _settings, _token, _aliases| {
            crate::work_board_headers::feed(work, &scope, after)
        })
        .await
    }

    pub(crate) async fn header_feed_with_runs(
        &self,
        work: &hylla_sqlite::Conn,
        scope: hylla_model::Scope,
        after: Option<i64>,
        runs_revision: Option<i64>,
    ) -> Result<hylla_storage::WorkBoardHeaderFeed, SqliteError> {
        self.read_headers(work, move |work, _settings, _token, _aliases| {
            crate::work_board_headers::feed_with_runs(work, &scope, after, runs_revision)
        })
        .await
    }

    pub(crate) async fn header_capture(
        &self,
        work: &hylla_sqlite::Conn,
        scope: hylla_model::Scope,
        card: hylla_model::NodeId,
    ) -> Result<hylla_storage::WorkBoardHeaderCapture, SqliteError> {
        let epoch = self.detail_epoch.clone();
        self.read_headers(work, move |work, settings, token, aliases| {
            if epoch.get().is_none() {
                let nonce: String = settings.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
                // A competing initialization can only choose another safe epoch.
                let _winner = epoch.set(nonce);
            }
            let (kind, artifact, branch) = crate::scope_columns(&scope);
            let revision = crate::work_board_headers::revision(work, &scope)?;
            let graph_pin = crate::reads::scope_high_water(work, kind, artifact, branch, None)?;
            let header = crate::work_board_headers::get(work, &scope, &card)?;
            // Only decisions on this card participate; another thread is never hydrated.
            let mut questions = work.prepare_cached("SELECT from_id FROM edges WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND to_id=?4 AND relation_kind='on' AND version_end IS NULL ORDER BY from_id")?;
            let ids = questions.query_map((kind, artifact, branch, card.as_str()), |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut decisions = BTreeMap::new();
            for id in ids {
                let decision: Option<String> = settings.query_row(
                    "SELECT json_array(decision,comment,changed,decided_at,recipients) FROM settings_decisions WHERE request=?1",
                    [&id], |row| row.get(0),
                ).optional()?;
                decisions.insert(id, decision);
            }
            let settings_digest = hylla_model::BoardEmbeddingIdentity::from_public_fields(BTreeMap::from([
                ("domain".into(), "hylla.work.card.detail.settings.v1".into()),
                ("aliases".into(), aliases.digest()),
                ("decisions".into(), serde_json::to_string(&decisions).map_err(|e| SqliteError::CorruptRow(e.to_string()))?),
                // Open requests can display any setting. Broader invalidation is safe.
                ("settings_change".into(), format!("{}:{token:?}", epoch.get().expect("detail epoch initialized"))),
            ])).declaration_digest();
            let store_id = work.query_row("SELECT uuid FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1", (kind, artifact, branch), |row| row.get(0))?;
            Ok(hylla_storage::WorkBoardHeaderCapture { store_id, graph_pin, revision, header, settings_digest })
        }).await
    }

    async fn read_headers<T, F>(&self, work: &hylla_sqlite::Conn, read: F) -> Result<T, SqliteError>
    where
        T: Send + 'static,
        F: Fn(
                &Connection,
                &Connection,
                hylla_sqlite::ChangeToken,
                &Aliases,
            ) -> Result<T, SqliteError>
            + Send
            + Sync
            + 'static,
    {
        let participant = self.clone();
        let outcome = self
            .connection
            .with_pair(work, move |settings, work| {
                crate::contention::begin_immediate(
                    settings,
                    participant.policy,
                    "settings.db",
                    None,
                )?;
                let (token, aliases) = participant.capture(settings)?;
                let digest = aliases.digest();
                // The stamp and feed must share a work snapshot, even when another
                // work handle repairs or publishes between calls.
                let tx = work.transaction()?;
                let result = if aliases_applied(&tx, &digest)? {
                    let feed = read(&tx, settings, token, &aliases)?;
                    tx.commit()?;
                    feed
                } else {
                    tx.rollback()?;
                    let tx =
                        work.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    repair_aliases_in_transaction(&tx, Some(&aliases))?;
                    let feed = read(&tx, settings, token, &aliases)?;
                    tx.commit()?;
                    feed
                };
                match settings.execute_batch("ROLLBACK") {
                    Ok(()) => participant.publish(token, aliases),
                    Err(error) => eprintln!(
                        "board header settings fence release failed after work completed: {error}"
                    ),
                }
                Ok::<_, SqliteError>(result)
            })
            .await
            .map_err(|error| match error {
                hylla_sqlite::PairError::Operation(error) => error,
                other => SqliteError::BoardHeaderPair(other.to_string()),
            })?;
        for failure in outcome.cleanup.into_iter().filter_map(Result::err) {
            eprintln!("board header pair cleanup failed after successful feed: {failure}");
        }
        Ok(outcome.value)
    }

    /// Both transactions must already be fenced. Settings must expose the
    /// committed alias map; work counts and the stamp must commit together.
    /// This helper neither acquires a gate nor owns a transaction.
    pub fn recount_in_pair(settings: &Connection, work: &Connection) -> Result<(), SqliteError> {
        if settings.is_autocommit() || work.is_autocommit() {
            return Err(SqliteError::BoardHeaderFenceRequired);
        }
        let aliases = Aliases::read(settings)?;
        repair_aliases_in_transaction(work, Some(&aliases))?;
        Ok(())
    }
}

fn aliases_applied(work: &Connection, digest: &str) -> Result<bool, SqliteError> {
    let applied: Option<String> = work.query_row(
        "SELECT applied_aliases_digest FROM work_current_metadata WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND format=1",
        [], |row| row.get(0),
    )?;
    Ok(applied.as_deref() == Some(digest))
}

/// The caller retains settings IMMEDIATE until its work transaction commits.
/// A matching stamp avoids graph reads on ordinary writes.
pub(crate) fn repair_aliases_in_transaction(
    work: &Connection,
    aliases: Option<&Aliases>,
) -> Result<bool, SqliteError> {
    if work.is_autocommit() {
        return Err(SqliteError::BoardHeaderFenceRequired);
    }
    let scope = hylla_model::Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main")?);
    let Some(aliases) = aliases else {
        let addressed: bool = work.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND version_end IS NULL AND kind IN ('work.card','work.comment','work.question','work.answer') AND json_array_length(content,'$.to')>0)", [], |row| row.get(0))?;
        return if addressed {
            Err(SqliteError::BoardHeaderFenceRequired)
        } else {
            Ok(false)
        };
    };
    let digest = aliases.digest();
    if aliases_applied(work, &digest)? {
        return Ok(false);
    }
    if !crate::work_board_header_graph::installed(work, &scope)? {
        return Err(SqliteError::BoardHeaderFenceRequired);
    }
    let changed =
        crate::work_board_header_graph::backfill_with_aliases(work, &scope, Some(aliases))?;
    if !changed.is_empty() {
        let revision = crate::work_board_headers::bump_revision(work, &scope)?;
        crate::work_board_headers::upsert_changed(work, &scope, &changed, revision)?;
    }
    work.execute(
        "UPDATE work_current_metadata SET applied_aliases_digest=? WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND format=1",
        [&digest],
    )?;
    Ok(!changed.is_empty())
}

impl SqliteStorage {
    /// The coordinated settings owner pairs its retained settings connection
    /// first, this Work connection second, then calls `recount_in_pair` before
    /// committing Work and releasing settings. No transaction may escape the turn.
    pub fn board_header_recount_connection(&self) -> hylla_sqlite::Conn {
        self.conn.publication_seam().clone()
    }

    /// Share this association between separately opened WorkGraph handles before
    /// schema initialization. Clones of a storage handle already share it.
    pub fn with_board_header_settings(
        self,
        participant: BoardHeaderSettings,
    ) -> Result<Self, SqliteError> {
        if let Some(owner) = self.board_header_settings.get() {
            return if owner.connection.same_source(&participant.connection) {
                Ok(self)
            } else {
                Err(SqliteError::BoardHeaderSettingsAlreadyAssociated)
            };
        }
        if let Err(participant) = self.board_header_settings.set(participant) {
            // Another handle can win association while this one checks the source.
            let owner = self
                .board_header_settings
                .get()
                .expect("OnceLock association winner is initialized");
            if !owner.connection.same_source(&participant.connection) {
                return Err(SqliteError::BoardHeaderSettingsAlreadyAssociated);
            }
        }
        Ok(self)
    }

    /// Explicit association sharing avoids a process-global database registry.
    pub fn share_board_header_settings_from(mut self, owner: &Self) -> Self {
        self.board_header_settings = owner.board_header_settings.clone();
        self
    }

    /// Initialize metadata before the legacy schema entry exposes addressed
    /// headers. The base graph schema must already exist.
    pub async fn ensure_board_header_metadata(&self) -> Result<(), SqliteError> {
        self.with_header_settings(|conn, aliases| {
            crate::work_metadata::ensure_schema_with_aliases(conn, aliases.as_ref())
        })
        .await
    }

    /// Lock order is settings gate, work gate, settings IMMEDIATE, work transaction.
    /// The operation owns and commits its work transaction before this returns.
    ///
    /// The work transaction never waits for work.db's lock inside the pair:
    /// every settings read and write queues behind the settings fence, so a
    /// rival's work.db lock must cost settings nothing. A refused attempt
    /// releases both connections, waits for work.db alone under the declared
    /// busy timeout, and replays the turn under the declared retry policy.
    pub(crate) async fn with_header_settings<T, F>(&self, operation: F) -> Result<T, SqliteError>
    where
        T: Send + 'static,
        F: Fn(&mut Connection, Option<Aliases>) -> Result<T, SqliteError> + Send + Sync + 'static,
    {
        let Some(participant) = self.board_header_settings.get().cloned() else {
            return self.conn.with_conn(move |conn| operation(conn, None)).await;
        };
        let operation = std::sync::Arc::new(operation);
        let seam = self.conn.publication_seam().clone();
        let mut first = true;
        // The operation is safe to run again whole, as `with_conn` requires, so a
        // work.db lock refusal replays the paired turn under the declared policy,
        // exactly as the same operation without a settings fence would.
        let outcome = self
            .conn
            .with_declared_retry(|| {
                let retry = !std::mem::replace(&mut first, false);
                let participant = participant.clone();
                let operation = std::sync::Arc::clone(&operation);
                let connection = participant.connection.clone();
                let seam = seam.clone();
                let store = self.conn.clone();
                async move {
                    if retry {
                        // Wait out a rival's work.db lock holding no turn and
                        // no lock, so settings stays free. A lock still held
                        // is a lock refusal the policy retries.
                        store.wait_for_write_lock().await?;
                    }
                    connection
                        .with_pair(&seam, move |settings, work| {
                            crate::contention::begin_immediate(
                                settings,
                                participant.policy,
                                "settings.db",
                                None,
                            )?;
                            let (token, aliases) = participant.capture(settings)?;
                            // The seam's own wait, the declared one, comes back
                            // for every other caller of this connection.
                            let seam_wait: i64 =
                                work.pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
                            work.busy_timeout(std::time::Duration::ZERO)?;
                            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                || operation(work, Some(aliases.clone())),
                            ));
                            let seam_wait =
                                std::time::Duration::from_millis(seam_wait.unsigned_abs());
                            // A failed restore must not turn a committed write
                            // into an apparent refusal; it stays visible.
                            if let Err(error) = work.busy_timeout(seam_wait) {
                                eprintln!(
                                    "work.db busy timeout restore failed after a paired turn: {error}"
                                );
                            }
                            let result = match result {
                                Ok(result) => result?,
                                Err(panic) => std::panic::resume_unwind(panic),
                            };
                            // Pair cleanup releases settings after the work transaction committed.
                            match settings.execute_batch("ROLLBACK") {
                                Ok(()) => participant.publish(token, aliases),
                                Err(error) => eprintln!(
                                    "board header settings fence release failed after work completed: {error}"
                                ),
                            }
                            Ok::<_, SqliteError>(result)
                        })
                        .await
                        .map_err(|error| match error {
                            hylla_sqlite::PairError::Operation(error) => error,
                            other => SqliteError::BoardHeaderPair(other.to_string()),
                        })
                }
            })
            .await?;
        // Never turn a committed write into an apparent refusal. Cleanup faults
        // must remain visible without inviting the caller to replay the write.
        for failure in outcome.cleanup.into_iter().filter_map(Result::err) {
            eprintln!("board header pair cleanup failed after successful operation: {failure}");
        }
        Ok(outcome.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn association_accepts_same_file_connections_and_refuses_other_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");
        let first_path = path.clone();
        let first = hylla_sqlite::Conn::open(move || Connection::open(first_path))
            .await
            .unwrap();
        let second = hylla_sqlite::Conn::open(move || Connection::open(path))
            .await
            .unwrap();
        let other_path = dir.path().join("other.db");
        let other = hylla_sqlite::Conn::open(move || Connection::open(other_path))
            .await
            .unwrap();
        let store = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(BoardHeaderSettings::new(first, None))
            .unwrap();
        let owner = store
            .board_header_settings
            .get()
            .unwrap()
            .connection
            .clone();
        let store = store
            .with_board_header_settings(BoardHeaderSettings::new(second, None))
            .unwrap();
        assert!(owner.same_source(&store.board_header_settings.get().unwrap().connection));
        assert!(matches!(
            store.with_board_header_settings(BoardHeaderSettings::new(other, None)),
            Err(SqliteError::BoardHeaderSettingsAlreadyAssociated)
        ));
    }

    #[tokio::test]
    async fn association_accepts_memory_clone_and_refuses_distinct_memory() {
        let connection = hylla_sqlite::Conn::open(Connection::open_in_memory)
            .await
            .unwrap();
        let store = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(BoardHeaderSettings::new(connection.clone(), None))
            .unwrap()
            .with_board_header_settings(BoardHeaderSettings::new(connection, None))
            .unwrap();
        let distinct = hylla_sqlite::Conn::open(Connection::open_in_memory)
            .await
            .unwrap();
        assert!(matches!(
            store.with_board_header_settings(BoardHeaderSettings::new(distinct, None)),
            Err(SqliteError::BoardHeaderSettingsAlreadyAssociated)
        ));
    }

    async fn live_fixture(
        settings: hylla_sqlite::Conn,
    ) -> (
        SqliteStorage,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut participant = BoardHeaderSettings::new(settings, None);
        participant.digest_counter = Some(counter.clone());
        let storage = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(participant)
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let scope = live_scope();
        let artifact = hylla_model::ArtifactRef::new("hylla.work", "main").unwrap();
        let card = hylla_model::Node {
            core: hylla_model::NodeCore {
                id: hylla_model::NodeIdBuilder::new(&artifact)
                    .segment("card")
                    .segment("alias-live")
                    .build(),
                scope: scope.clone(),
                kind: "work.card".into(),
                name: "alias-live".into(),
                locator: None,
                content: Some(
                    serde_json::json!({
                        "uuid": "00000000-0000-4000-8000-000000000001",
                        "author": "builder", "body": "body", "title": "Alias live",
                        "column": "Running", "to": ["old", "new"]
                    })
                    .to_string(),
                ),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: hylla_model::SnapshotWindow::open(
                hylla_model::Snapshot::committed(1).unwrap(),
            ),
            enrichment: None,
        };
        storage
            .apply(hylla_model::ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![card],
                edges: Vec::new(),
            })
            .await
            .unwrap();
        (storage, counter)
    }

    fn live_scope() -> hylla_model::Scope {
        hylla_model::Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap())
    }

    async fn memory_settings() -> hylla_sqlite::Conn {
        hylla_sqlite::Conn::open(|| {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap()
    }

    async fn edit_aliases(settings: &hylla_sqlite::Conn) {
        settings
            .with_conn(|conn| {
                conn.execute(
                    "INSERT OR REPLACE INTO settings VALUES('board.aliases',?)",
                    [r#"{"aliases":{"old":"new"}}"#],
                )?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn external_settings_commit_repairs_live_feed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");
        let first_path = path.clone();
        let settings = hylla_sqlite::Conn::open(move || {
            let conn = Connection::open(first_path)?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let rival = hylla_sqlite::Conn::open(move || Connection::open(path))
            .await
            .unwrap();
        let (storage, _) = live_fixture(settings).await;
        let before = storage
            .work_board_header_feed(&live_scope(), None)
            .await
            .unwrap();
        assert_eq!(before.headers[0].unreceived_count, 2);
        edit_aliases(&rival).await;
        let after = storage
            .work_board_header_feed(&live_scope(), Some(before.revision))
            .await
            .unwrap();
        assert_eq!(after.headers[0].unreceived_count, 1);
        assert_eq!(after.revision, before.revision + 1);
        assert_eq!(after.graph_pin, before.graph_pin);
    }

    #[tokio::test]
    async fn same_connection_clone_commit_repairs_live_feed() {
        let settings = memory_settings().await;
        let clone = settings.clone();
        let (storage, _) = live_fixture(settings).await;
        let before = storage
            .work_board_header_feed(&live_scope(), None)
            .await
            .unwrap();
        edit_aliases(&clone).await;
        let after = storage
            .work_board_header_feed(&live_scope(), Some(before.revision))
            .await
            .unwrap();
        assert_eq!(after.headers[0].unreceived_count, 1);
        assert_eq!(after.revision, before.revision + 1);
    }

    #[tokio::test]
    async fn unchanged_feed_neither_recomputes_digest_nor_writes_work() {
        let settings = memory_settings().await;
        let (storage, counter) = live_fixture(settings).await;
        let before = storage
            .work_board_header_feed(&live_scope(), None)
            .await
            .unwrap();
        let computations = counter.load(std::sync::atomic::Ordering::Relaxed);
        let work = storage.board_header_recount_connection();
        let writes = work
            .with_conn(|conn| Ok::<_, SqliteError>(conn.total_changes()))
            .await
            .unwrap();
        let after = storage
            .work_board_header_feed(&live_scope(), Some(before.revision))
            .await
            .unwrap();
        assert!(after.headers.is_empty());
        assert_eq!(after.revision, before.revision);
        assert_eq!(
            counter.load(std::sync::atomic::Ordering::Relaxed),
            computations
        );
        assert_eq!(
            work.with_conn(|conn| Ok::<_, SqliteError>(conn.total_changes()))
                .await
                .unwrap(),
            writes
        );
    }

    #[tokio::test]
    async fn unrelated_setting_invalidates_capture_but_does_not_recount() {
        let settings = memory_settings().await;
        let (storage, counter) = live_fixture(settings.clone()).await;
        let before = storage
            .work_board_header_feed(&live_scope(), None)
            .await
            .unwrap();
        let computations = counter.load(std::sync::atomic::Ordering::Relaxed);
        let work = storage.board_header_recount_connection();
        let writes = work
            .with_conn(|conn| Ok::<_, SqliteError>(conn.total_changes()))
            .await
            .unwrap();
        settings
            .with_conn(|conn| {
                conn.execute("INSERT INTO settings VALUES('unrelated','true')", [])?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        let after = storage
            .work_board_header_feed(&live_scope(), Some(before.revision))
            .await
            .unwrap();
        assert!(after.headers.is_empty());
        assert_eq!(after.revision, before.revision);
        assert_eq!(
            counter.load(std::sync::atomic::Ordering::Relaxed),
            computations + 1
        );
        assert_eq!(
            work.with_conn(|conn| Ok::<_, SqliteError>(conn.total_changes()))
                .await
                .unwrap(),
            writes
        );
    }

    fn fixture() -> (Connection, Aliases) {
        let settings = Connection::open_in_memory().unwrap();
        settings
            .execute_batch(
                "CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            INSERT INTO settings VALUES('board.aliases','{\"aliases\":{\"old\":\"new\"}}');",
            )
            .unwrap();
        let aliases = Aliases::read(&settings).unwrap();
        (settings, aliases)
    }

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn digest_tracks_canonical_map_not_settings_encoding() {
        let (settings, _) = fixture();
        settings.execute("DELETE FROM settings", []).unwrap();
        let missing = Aliases::read(&settings).unwrap().digest();
        settings
            .execute(
                "INSERT INTO settings VALUES('board.aliases',?)",
                [r#"{"aliases":{}}"#],
            )
            .unwrap();
        assert_eq!(missing, Aliases::read(&settings).unwrap().digest());
        settings
            .execute(
                "UPDATE settings SET value=?",
                [r#"{"aliases":{"old":"new","past":"present"}}"#],
            )
            .unwrap();
        let digest = Aliases::read(&settings).unwrap().digest();
        settings
            .execute(
                "UPDATE settings SET value=?",
                [r#"{ "aliases": { "past": "present", "old": "new" } }"#],
            )
            .unwrap();
        assert_eq!(digest, Aliases::read(&settings).unwrap().digest());
        assert_ne!(missing, digest);
    }

    #[tokio::test]
    async fn existing_metadata_adds_nullable_alias_stamp_idempotently() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        storage
            .board_header_recount_connection()
            .with_conn(|work| {
                work.execute_batch(
                    "ALTER TABLE work_current_metadata DROP COLUMN applied_aliases_digest",
                )?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        storage.ensure_board_header_metadata().await.unwrap();
        storage.ensure_board_header_metadata().await.unwrap();
        storage
            .board_header_recount_connection()
            .with_conn(|work| {
                let stamp: Option<String> = work.query_row(
                    "SELECT applied_aliases_digest FROM work_current_metadata",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(stamp, None);
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn unchanged_header_values_still_stamp_and_matching_stamp_skips_graph() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        storage
            .board_header_recount_connection()
            .with_conn(|work| {
                let aliases = Aliases::default();
                let tx =
                    work.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                assert!(!repair_aliases_in_transaction(&tx, Some(&aliases))?);
                let stamp: String = tx.query_row(
                    "SELECT applied_aliases_digest FROM work_current_metadata",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(stamp, aliases.digest());
                let revision: i64 =
                    tx.query_row("SELECT revision FROM work_current_metadata", [], |row| {
                        row.get(0)
                    })?;
                assert_eq!(revision, 0);
                // A graph read would now fail, so this also checks the hot-path boundary.
                tx.execute_batch("DROP TABLE nodes")?;
                assert!(!repair_aliases_in_transaction(&tx, Some(&aliases))?);
                tx.rollback()?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
    }

    #[test]
    fn receipt_uses_current_identity_on_each_item() {
        let (_settings, aliases) = fixture();
        assert_eq!(
            aliases
                .outstanding(&names(&["old"]), &names(&["new"]))
                .unwrap(),
            0
        );
        assert_eq!(
            aliases
                .outstanding(&names(&["new"]), &names(&["old"]))
                .unwrap(),
            0
        );
        // A's receipt cannot clear B's delivery.
        assert_eq!(
            aliases
                .outstanding(&names(&["old"]), &names(&["new"]))
                .unwrap()
                + aliases.outstanding(&names(&["old"]), &[]).unwrap(),
            1
        );
        assert_eq!(
            aliases
                .outstanding(&names(&["old", "other"]), &names(&["new"]))
                .unwrap(),
            1
        );
    }

    #[test]
    fn recipients_are_deduplicated_after_canonicalization() {
        let (_settings, aliases) = fixture();
        assert_eq!(
            aliases
                .outstanding(&names(&["old", "new", "old", ""]), &[])
                .unwrap(),
            1
        );
        assert_eq!(
            aliases
                .outstanding(&names(&["old", "new"]), &names(&["new", "new"]))
                .unwrap(),
            0
        );
    }

    #[test]
    fn sqlite_receipts_stay_item_local() {
        let (settings, aliases) = fixture();
        settings
            .execute_batch(
                "CREATE TABLE receipts(item TEXT,recipient TEXT,stage TEXT);
            INSERT INTO receipts VALUES('A','new','received'),('B','new','delivered');",
            )
            .unwrap();
        let mut statement = settings
            .prepare("SELECT recipient FROM receipts WHERE item=? AND stage='received'")
            .unwrap();
        let received = |item: &str, statement: &mut rusqlite::Statement<'_>| {
            statement
                .query_map([item], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            aliases
                .outstanding(&names(&["old", "new"]), &received("A", &mut statement))
                .unwrap(),
            0
        );
        assert_eq!(
            aliases
                .outstanding(&names(&["old", "new"]), &received("B", &mut statement))
                .unwrap(),
            1
        );
    }

    #[test]
    fn missing_is_empty_but_invalid_maps_fail() {
        let (settings, _) = fixture();
        settings.execute("DELETE FROM settings", []).unwrap();
        assert_eq!(
            Aliases::read(&settings)
                .unwrap()
                .outstanding(&names(&["old"]), &names(&["new"]))
                .unwrap(),
            1
        );
        for raw in [
            "null",
            "{}",
            "{\"aliases\":{\"old\":\"new\",\"new\":\"third\"}}",
            "{\"aliases\":{\"a\":7}}",
        ] {
            settings
                .execute(
                    "INSERT OR REPLACE INTO settings VALUES('board.aliases',?)",
                    [raw],
                )
                .unwrap();
            assert!(matches!(
                Aliases::read(&settings),
                Err(SqliteError::BoardHeaderAliases(_))
            ));
        }
    }
}
