//! FTS5 keyword search — the [`hylla_storage::Storage::search`] capability
//! surface for the embedded SQLite adapter.
//!
//! **Why FTS5, and why triggers instead of touching `crate::apply`:** the
//! bundled SQLite is compiled with `-DSQLITE_ENABLE_FTS5` (verified
//! live below, per this unit's acceptance criteria — see
//! `fts5_virtual_table_creation_and_match_query_syntax_works_live`), so a
//! `CREATE VIRTUAL TABLE ... USING fts5(...)` index is available with no
//! extra dependency. Rather than hand-writing a second insert call inside
//! [`crate::apply`] (out of this unit's file scope, and a second write path
//! for the same data is exactly the kind of write-primitive duplication the
//! "ONE atomic `apply`" ruling exists to avoid), `nodes_fts` is kept
//! in sync by `AFTER INSERT`/`AFTER UPDATE`/`AFTER DELETE` triggers on
//! `nodes` declared here: every row `crate::apply` ever writes to `nodes`
//! (today or in any future unit) is mirrored automatically, with zero
//! Rust-side coupling between the two modules.
//!
//! `nodes_fts` indexes `name` and `content` (bm25-ranked across both,
//! unqualified `MATCH` searches every indexed column) as an EXTERNAL-content
//! index over `nodes`, so the text itself is stored once.
//! A search hit is reconstructed by joining back to `nodes`
//! on `rowid` so `search()` can apply the temporal predicate (HEAD =
//! `snapshot_end IS NULL`, or a typed [`hylla_model::SnapshotPredicate`] pin —
//! see [`crate::window::push_snapshot_predicate`]) and the scope filter — a matched window
//! outside the pin (a stale/newer version, or an uncommitted GDD working-band
//! row on a range read) must never surface as a search result.
//!
//! **Kind filter (bake-off fix):** a verified bake-off run showed
//! `kind:"code.struct_item"` returning mixed kinds at identical bm25 scores
//! — [`hylla_model::SearchQuery::kind`], when present, was not applied at
//! all before this fix, so the caller-supplied kind was silently ignored
//! rather than narrowing the result set. [`SqliteStorage::search`] now applies
//! it as a strict `n.kind = ?` SQL `WHERE` predicate (never a ranking
//! boost/tiebreak) so a kind-filtered query can only ever return that exact
//! kind. A query that names no kind leaves out lock files and their packages
//! (see `push_lock_graph_exclusion`).
//!
//! Known, honestly-documented limitations of this MVP unit (not silently
//! papered over): [`hylla_model::SearchQuery::fields`] and `::imports` are
//! not applied (this adapter indexes only `name`, and does not track
//! import-site data yet); [`hylla_model::SearchHit::language`] is always
//! `None` (the `nodes` schema this crate landed in the prior unit — out of
//! this unit's file scope — has no `language` column to project).
//! [`hylla_model::SearchQuery::language`] is a real filter, not merely
//! unpopulated output: for the same "no `language` column on `nodes`"
//! reason, this adapter cannot honor it, and rather than silently returning
//! every-language hits when a caller asked to narrow by language,
//! [`SqliteStorage::search`] rejects the request loudly with
//! [`SqliteError::UnsupportedLanguageFilter`] (NO SILENT CAPS —
//! a filter parameter that silently does nothing is exactly the failure
//! class that invariant forbids).
//!
//! **Paging:** a truncated page's `next_cursor` is `"search-offset:N"` — an
//! `OFFSET` into this same `ORDER BY relevance DESC` result set. Passing that
//! token back as [`hylla_model::SearchQuery::after`] resumes exactly where
//! the previous page stopped; a cursor this adapter did not itself produce
//! (wrong prefix, non-numeric tail) is rejected loudly via
//! [`SqliteError::CorruptRow`] rather than silently resumed from offset zero
//! (NO SILENT CAPS).
//!
//! **Multi-word queries:** free text is split into whitespace tokens and
//! sent as an FTS5 boolean-OR of individually-quoted phrases (each token
//! double-quoted, doubling any embedded `"`, so no token can be
//! reinterpreted as FTS5 operator syntax), alongside the whole query quoted
//! as one phrase. A single-token query degenerates to exactly the old
//! whole-string phrase match, unchanged. This recalls any row containing at
//! least one query word (ranked union) while a row matching every word
//! consecutively (the whole-phrase operand) still contributes the extra
//! phrase-match weight bm25 gives it, so an exact/near-exact match still
//! ranks highest.

use hylla_model::{
    NodeId, NodeIdBuilder, Page, SearchHit, SearchQuery, Snapshot, SnapshotPredicate,
};
use rusqlite::types::Value;
use rusqlite::{Connection, Row, TransactionBehavior};

use crate::board_text::PinCheck;
use crate::window::{ALIASED_NODE_IDENTITY, push_snapshot_predicate};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// The FTS5 virtual table + sync triggers, run once by
/// [`SqliteStorage::ensure_search_schema`]. Depends on `nodes` already
/// existing (created by [`SqliteStorage::ensure_schema`] in `crate::schema`),
/// so callers must run that first — [`crate::SqliteStorage`]'s `impl Storage` wires
/// the order.
///
/// External content (`content='nodes'`): content is stored once, in `nodes`.
/// FTS5 then keeps only terms, so a row leaves the index
/// through the `'delete'` command carrying the OLD values — a plain `DELETE`
/// cannot, because the index no longer holds the text it would need to
/// un-tokenize. `node_id UNINDEXED` stays so bm25's column layout, and with it
/// every score, is unchanged.
const SEARCH_SCHEMA_SQL: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
    node_id UNINDEXED,
    name,
    content,
    content='nodes',
    content_rowid='rowid'
);

CREATE TRIGGER IF NOT EXISTS nodes_fts_ai AFTER INSERT ON nodes BEGIN
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;

CREATE TRIGGER IF NOT EXISTS nodes_fts_ad AFTER DELETE ON nodes BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
END;
"#;

/// The update trigger, in the exact text `sqlite_master` stores. It fires only
/// for the indexed columns: closing a window or setting a flag leaves the text
/// unchanged, and re-indexing it would rewrite the index for nothing.
const SEARCH_UPDATE_TRIGGER_SQL: &str = "CREATE TRIGGER nodes_fts_au AFTER UPDATE OF node_id, name, content ON nodes BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END";

/// Puts the update trigger in place when it is missing or another build wrote
/// another definition. Either definition keeps the index in step with `nodes`,
/// so the swap needs no rebuild, and an up-to-date file writes nothing.
fn ensure_search_update_trigger(conn: &Connection) -> Result<(), SqliteError> {
    if crate::schema::trigger_sql(conn, "nodes_fts_au")?.as_deref()
        != Some(SEARCH_UPDATE_TRIGGER_SQL)
    {
        conn.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS nodes_fts_au; {SEARCH_UPDATE_TRIGGER_SQL};"
        ))?;
    }
    Ok(())
}

/// Retires a self-contained index and its plain-`DELETE` triggers; those
/// triggers would corrupt an external-content index if left in place.
const DROP_LEGACY_SEARCH_SQL: &str = r#"
DROP TRIGGER IF EXISTS nodes_fts_ai;
DROP TRIGGER IF EXISTS nodes_fts_au;
DROP TRIGGER IF EXISTS nodes_fts_ad;
DROP TABLE IF EXISTS nodes_fts;
"#;

/// Re-tokenizes every `nodes` row, so rows written before the index existed
/// or under the self-contained shape stay searchable.
const REBUILD_SEARCH_SQL: &str = "INSERT INTO nodes_fts(nodes_fts) VALUES ('rebuild')";

/// Shape of `nodes_fts` as `sqlite_master` records it.
#[derive(Debug, PartialEq, Eq)]
enum FtsShape {
    Absent,
    ExternalContent,
    SelfContained,
}

/// The `nodes_fts` definition `sqlite_master` holds, `None` when absent.
fn fts_ddl(conn: &Connection) -> Result<Option<String>, SqliteError> {
    let mut stmt =
        conn.prepare("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'nodes_fts'")?;
    let mut rows = stmt.query(())?;
    Ok(match rows.next()? {
        Some(row) => Some(row.get(0)?),
        None => None,
    })
}

/// Whether the schema step would write nothing: an external-content index,
/// both `IF NOT EXISTS` triggers by name, and the update trigger as written.
pub(crate) fn search_schema_current(conn: &Connection) -> Result<bool, SqliteError> {
    if classify_fts(fts_ddl(conn)?.as_deref()) != FtsShape::ExternalContent {
        return Ok(false);
    }
    for name in ["nodes_fts_ai", "nodes_fts_ad"] {
        if crate::schema::trigger_sql(conn, name)?.is_none() {
            return Ok(false);
        }
    }
    Ok(crate::schema::trigger_sql(conn, "nodes_fts_au")?.as_deref()
        == Some(SEARCH_UPDATE_TRIGGER_SQL))
}

fn classify_fts(ddl: Option<&str>) -> FtsShape {
    match ddl {
        None => FtsShape::Absent,
        Some(sql) if sql.contains("content='nodes'") => FtsShape::ExternalContent,
        Some(_) => FtsShape::SelfContained,
    }
}

/// Single-page result cap for `search()`. `Storage::search`'s signature
/// (already landed by an earlier unit) takes no `limit`/`after` — this is
/// the adapter's own documented default bound, and [`hylla_model::Page::truncated`]
/// still reports honestly when more than this many rows matched (NO
/// SILENT CAPS: the cap itself is not silent, it is named and
/// surfaced).
const DEFAULT_SEARCH_LIMIT: u32 = 20;

impl SqliteStorage {
    /// Idempotently creates the FTS5 index + sync triggers. Safe to call on
    /// an already-initialized database.
    ///
    /// # Errors
    /// Returns [`SqliteError::Backend`] if the underlying `execute_batch`
    /// call fails.
    pub async fn ensure_search_schema(&self) -> Result<(), SqliteError> {
        let role = self.role();
        self.conn
            .with_conn(move |conn| {
                // The stamp decides which index the file keeps, so a Compact
                // file never gets the Legacy one from this door either.
                let format = crate::schema::read_board_format(conn, role)?;
                let layout = crate::schema::layout_of(format);
                crate::schema::ensure_search_schema_for(conn, layout, format)
            })
            .await
    }

    /// Search-schema body for an operation that already holds the connection.
    ///
    /// Probe, drop, create and rebuild share ONE immediate transaction: a
    /// crash between create and rebuild would otherwise leave a correctly
    /// shaped but empty index that every later probe accepts as done. A file
    /// whose index and triggers are already in place takes no lock.
    pub(crate) fn ensure_search_schema_ungated(conn: &mut Connection) -> Result<(), SqliteError> {
        if search_schema_current(conn)? {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match classify_fts(fts_ddl(&tx)?.as_deref()) {
            FtsShape::ExternalContent => {
                // Re-running the IF NOT EXISTS DDL restores a dropped trigger
                // without touching an intact index.
                tx.execute_batch(SEARCH_SCHEMA_SQL)?;
                ensure_search_update_trigger(&tx)?;
            }
            FtsShape::Absent | FtsShape::SelfContained => {
                tx.execute_batch(DROP_LEGACY_SEARCH_SQL)?;
                tx.execute_batch(SEARCH_SCHEMA_SQL)?;
                ensure_search_update_trigger(&tx)?;
                tx.execute(REBUILD_SEARCH_SQL, ())?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Runs `q` against the file's keyword index (`nodes_fts`, or `board_text`
    /// on a Compact board file; see [`KeywordIndex`]), joined back to
    /// `nodes` to filter by the temporal predicate (`q.snapshot`: `None` = HEAD
    /// open window, `Some(pred)` = typed time-travel) and, when `q.scope` is
    /// set, to that scope only — mirrors [`hylla_storage::Storage::search`].
    ///
    /// **Snapshot honoring (unit G14-B1):** the filter is bound-parameterized
    /// and applied INSIDE the FTS join, never as a post-fetch prune — a matched
    /// row outside the pinned window (a newer/older version, or an in-flight GDD
    /// working-band row on a range read) is excluded by SQL before `LIMIT`, so
    /// there is no side-channel returning unbounded pre-filter rows. See
    /// [`crate::window::push_snapshot_predicate`] for per-comparator semantics.
    ///
    /// `q.query` is split into whitespace tokens and bound as an FTS5
    /// boolean-OR of individually-quoted phrases (see this module's doc
    /// comment) rather than passed through raw, so free text containing
    /// FTS5 query-syntax punctuation (e.g. a hyphenated identifier like
    /// `distinctive-search-target-xyz123`, or a multi-word query like
    /// `trait Storage apply`) is matched literally/unioned instead of being
    /// parsed as FTS5 operator syntax or an implicit exact-phrase AND.
    ///
    /// `q.after`, if set, resumes a previously-truncated page — see this
    /// module's doc comment for the cursor contract.
    ///
    /// # Errors
    /// Returns [`SqliteError::Backend`] on a SQLite/FTS5 query failure,
    /// [`SqliteError::CorruptRow`] if a matched row's `node_id` was not
    /// written by this adapter's own [`crate::apply`], or if `q.after` is
    /// not a cursor this adapter itself produced, or
    /// [`SqliteError::UnsupportedLanguageFilter`] if `q.language` is set —
    /// see this module's doc comment for why that facet cannot be silently
    /// ignored. On a Compact board file, [`SqliteError::KeywordHistoryUnsupported`]
    /// for a range or an unscoped pin, and [`SqliteError::KeywordPinOutrun`]
    /// when a row the pin saw has closed since. On a Lean board file,
    /// [`SqliteError::NotBuiltForLean`].
    pub async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, SqliteError> {
        if let Some(language) = &q.language {
            return Err(SqliteError::UnsupportedLanguageFilter {
                language: language.to_string(),
            });
        }

        let offset = match &q.after {
            Some(cursor) => parse_search_offset(cursor)?,
            None => 0,
        };

        let index = self.keyword_index()?;
        let pin_check = match index {
            KeywordIndex::Legacy => None,
            KeywordIndex::Compact => PinCheck::of(q.scope.as_ref(), q.snapshot)?,
        };
        let limit = page_rows(&q);
        let (sql, params) = search_sql(&q, offset, limit, index);
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut items = Vec::new();
                while let Some(row) = rows.next()? {
                    items.push(row_to_hit(row)?);
                }
                drop(rows);
                steps.add(&stmt);
                Ok(build_search_page(items, offset, limit))
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::keyword_prefix_ids`]: one FTS5 prefix
    /// match, `"<prefix>" *`, at the pin `search` applies, ids only, so no
    /// row's content is read. Without a prefix index the match walks the
    /// index's words that begin with `prefix`, not every row.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a query failure; [`SqliteError::CorruptRow`]
    /// for an id this adapter did not write; [`SqliteError::NotBuiltForLean`]
    /// on a Lean file.
    pub async fn keyword_prefix_ids(
        &self,
        scope: &hylla_model::Scope,
        prefix: &str,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, SqliteError> {
        let index = self.keyword_index()?;
        let pin_check = match index {
            KeywordIndex::Legacy => None,
            KeywordIndex::Compact => PinCheck::of(Some(scope), Some(SnapshotPredicate::At(at)))?,
        };
        let (sql, params) = prefix_ids_sql(scope, prefix, at, index);
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut ids = Vec::new();
                while let Some(row) = rows.next()? {
                    let id: String = row.get(0)?;
                    ids.push(parse_node_id(&id)?);
                }
                drop(rows);
                steps.add(&stmt);
                Ok(ids)
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::keyword_terms_at`] from the Compact
    /// index's word list ([`crate::board_text::VOCAB`]): each of `words`, and
    /// each word that begins with `prefix`, with every row of `scope` at the
    /// pin `search` applies that holds it and the column it is in, read from
    /// the index alone. `None` on a Legacy file, whose index holds each row's
    /// stored JSON, and on a file without the word list.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a query failure; [`SqliteError::CorruptRow`]
    /// for an id this adapter did not write; [`SqliteError::KeywordPinOutrun`]
    /// when a row the pin saw has closed since; [`SqliteError::NotBuiltForLean`]
    /// on a Lean file.
    pub async fn keyword_terms_at(
        &self,
        scope: &hylla_model::Scope,
        words: &[String],
        prefix: Option<&str>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, SqliteError> {
        if self.keyword_index()? != KeywordIndex::Compact {
            return Ok(None);
        }
        let mut asks: Vec<(String, Vec<Value>)> = words
            .iter()
            .map(|word| terms_sql(scope, TermAsk::Word(word), at))
            .collect();
        if let Some(prefix) = prefix {
            asks.push(terms_sql(scope, TermAsk::Prefix(prefix), at));
        }
        self.read_terms(scope, asks, at).await
    }

    /// Runs each of `asks` on the word list at `at`: each word on each row
    /// once, with its column. `None` on a file without the word list.
    async fn read_terms(
        &self,
        scope: &hylla_model::Scope,
        asks: Vec<(String, Vec<Value>)>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, SqliteError> {
        let pin_check = PinCheck::of(Some(scope), Some(SnapshotPredicate::At(at)))?;
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if !crate::board_text::vocab_present(conn)? {
                    return Ok(None);
                }
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                // The list names a word once for each place it holds it.
                let mut seen = std::collections::HashSet::new();
                let mut terms = Vec::new();
                for (sql, params) in &asks {
                    let mut stmt = conn.prepare(sql)?;
                    let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                    while let Some(row) = rows.next()? {
                        let id: String = row.get(0)?;
                        let column: String = row.get(2)?;
                        let term = hylla_storage::KeywordTerm {
                            id: parse_node_id(&id)?,
                            term: row.get(1)?,
                            in_key: column == "key",
                        };
                        if seen.insert(term.clone()) {
                            terms.push(term);
                        }
                    }
                    drop(rows);
                    steps.add(&stmt);
                }
                Ok(Some(terms))
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::keyword_hits_of`]: the statement
    /// [`Self::search`] runs for `q`, kept to the rows of `rows`, uncut.
    /// FTS5 scores a row by the counts of the whole index, never by the rows a
    /// statement keeps, so each hit carries the score the full search gives
    /// it.
    ///
    /// # Errors
    /// As [`Self::search`].
    pub async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, SqliteError> {
        if let Some(language) = &q.language {
            return Err(SqliteError::UnsupportedLanguageFilter {
                language: language.to_string(),
            });
        }
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let index = self.keyword_index()?;
        let pin_check = match index {
            KeywordIndex::Legacy => None,
            KeywordIndex::Compact => PinCheck::of(q.scope.as_ref(), q.snapshot)?,
        };
        let (sql, params) = keyword_sql(&q, index, Some(&ids_json(rows)), None);
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut items = Vec::new();
                while let Some(row) = rows.next()? {
                    items.push(row_to_hit(row)?);
                }
                drop(rows);
                steps.add(&stmt);
                Ok(items)
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::keyword_terms_of`]: what
    /// [`Self::keyword_terms_at`] reads for `words`, kept to the rows of
    /// `rows` before any row is joined.
    ///
    /// # Errors
    /// As [`Self::keyword_terms_at`].
    pub async fn keyword_terms_of(
        &self,
        scope: &hylla_model::Scope,
        words: &[String],
        rows: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, SqliteError> {
        if self.keyword_index()? != KeywordIndex::Compact {
            return Ok(None);
        }
        let only = ids_json(rows);
        let asks: Vec<(String, Vec<Value>)> = if rows.is_empty() {
            Vec::new()
        } else {
            words
                .iter()
                .map(|word| {
                    let (mut sql, mut params) = terms_sql(scope, TermAsk::Word(word), at);
                    sql.push_str(&format!(
                        " AND v.doc IN ({})",
                        rowids_of(scope, &mut params)
                    ));
                    params.push(Value::Text(only.clone()));
                    (sql, params)
                })
                .collect()
        };
        self.read_terms(scope, asks, at).await
    }

    /// The keyword index this file keeps, from its format stamp.
    ///
    /// # Errors
    /// [`SqliteError::NotBuiltForLean`] on a Lean file, whose keyword read
    /// is not built.
    pub(crate) fn keyword_index(&self) -> Result<KeywordIndex, SqliteError> {
        self.refuse_on_lean("the keyword index")?;
        Ok(if self.is_compact() {
            KeywordIndex::Compact
        } else {
            KeywordIndex::Legacy
        })
    }
}

/// The FTS5 table a keyword read matches against: `nodes_fts` on a Legacy or
/// corpus file, `board_text` on a Compact board file. Both are keyed on
/// `nodes.rowid` with two indexed columns, so one statement shape serves both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeywordIndex {
    Legacy,
    Compact,
}

impl KeywordIndex {
    pub(crate) fn table(self) -> &'static str {
        match self {
            Self::Legacy => "nodes_fts",
            Self::Compact => crate::board_text::TABLE,
        }
    }
}

fn prefix_ids_sql(
    scope: &hylla_model::Scope,
    prefix: &str,
    at: Snapshot,
    index: KeywordIndex,
) -> (String, Vec<Value>) {
    let table = index.table();
    let mut clauses = vec![format!("{table} MATCH ?1")];
    let mut params: Vec<Value> = vec![Value::Text(format!("{} *", fts5_phrase(prefix)))];
    push_snapshot_predicate(
        &mut clauses,
        &mut params,
        Some(SnapshotPredicate::At(at)),
        ALIASED_NODE_IDENTITY,
    );
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    clauses.push("n.scope_kind = ?".to_string());
    params.push(Value::Text(scope_kind.to_string()));
    clauses.push("n.artifact_id = ?".to_string());
    params.push(Value::Text(artifact_id.to_string()));
    clauses.push("n.branch = ?".to_string());
    params.push(Value::Text(branch.to_string()));
    // FTS drives the join, as in `search_sql`.
    let sql = format!(
        "SELECT DISTINCT n.node_id FROM {table}
             CROSS JOIN nodes n ON n.rowid = {table}.rowid
             WHERE {}
             ORDER BY n.node_id",
        clauses.join(" AND ")
    );
    (sql, params)
}

/// One ask of the Compact word list.
enum TermAsk<'a> {
    /// This word, whole.
    Word(&'a str),
    /// Every word that begins with this.
    Prefix(&'a str),
}

/// The rows of `scope` open at `at` that hold the words `ask` names, read
/// from the word list, which drives the join as the index drives `search_sql`.
fn terms_sql(scope: &hylla_model::Scope, ask: TermAsk<'_>, at: Snapshot) -> (String, Vec<Value>) {
    let (mut clauses, mut params) = match ask {
        TermAsk::Word(word) => (
            vec!["v.term = ?1".to_owned()],
            vec![Value::Text(word.to_owned())],
        ),
        // No word the index holds has U+10FFFF in it: it is no letter, digit
        // or private-use character, so the tokenizer splits on it. Every word
        // from `prefix` up to `prefix` and it begins with `prefix`.
        TermAsk::Prefix(prefix) => (
            vec!["v.term >= ?1 AND v.term < ?2".to_owned()],
            vec![
                Value::Text(prefix.to_owned()),
                Value::Text(format!("{prefix}\u{10FFFF}")),
            ],
        ),
    };
    push_snapshot_predicate(
        &mut clauses,
        &mut params,
        Some(SnapshotPredicate::At(at)),
        ALIASED_NODE_IDENTITY,
    );
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    clauses.push("n.scope_kind = ?".to_string());
    params.push(Value::Text(scope_kind.to_string()));
    clauses.push("n.artifact_id = ?".to_string());
    params.push(Value::Text(artifact_id.to_string()));
    clauses.push("n.branch = ?".to_string());
    params.push(Value::Text(branch.to_string()));
    let sql = format!(
        "SELECT n.node_id, v.term, v.col FROM {} v
             CROSS JOIN nodes n ON n.rowid = v.doc
             WHERE {}",
        crate::board_text::VOCAB,
        clauses.join(" AND ")
    );
    (sql, params)
}

/// The page size `q` asks for, or [`DEFAULT_SEARCH_LIMIT`].
fn page_rows(q: &SearchQuery) -> usize {
    q.page_rows
        .map_or(DEFAULT_SEARCH_LIMIT, std::num::NonZeroU32::get) as usize
}

fn search_sql(
    q: &SearchQuery,
    offset: usize,
    limit: usize,
    index: KeywordIndex,
) -> (String, Vec<Value>) {
    keyword_sql(q, index, None, Some((offset, limit)))
}

/// The keyword statement for `q`: kept to the rows of `only` (a JSON list of
/// node ids) when given, and one page of it, `(offset, limit)`, when given.
fn keyword_sql(
    q: &SearchQuery,
    index: KeywordIndex,
    only: Option<&str>,
    page: Option<(usize, usize)>,
) -> (String, Vec<Value>) {
    let table = index.table();
    let mut clauses = vec![format!("{table} MATCH ?1")];
    let mut params: Vec<Value> = vec![Value::Text(fts5_match_expr(&q.query))];

    // The temporal filter: `None` = HEAD (open window), `Some(pred)` =
    // typed time-travel with the SAME comparator + working-band exclusion
    // the node/edge reads apply. Pushed right after the MATCH operand so the
    // positional param order stays MATCH → snapshot → scope → kind → limit.
    push_snapshot_predicate(&mut clauses, &mut params, q.snapshot, ALIASED_NODE_IDENTITY);

    if let Some(scope) = &q.scope {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        clauses.push("n.scope_kind = ?".to_string());
        params.push(Value::Text(scope_kind.to_string()));
        clauses.push("n.artifact_id = ?".to_string());
        params.push(Value::Text(artifact_id.to_string()));
        clauses.push("n.branch = ?".to_string());
        params.push(Value::Text(branch.to_string()));
    }

    if let Some(kind) = &q.kind {
        // Strict exact-match filter, not a ranking boost — a
        // kind-filtered query must only ever return that exact kind (see
        // this module's doc comment for the bake-off bug this fixes).
        clauses.push("n.kind = ?".to_string());
        params.push(Value::Text(kind.to_string()));
    } else {
        push_lock_graph_exclusion(&mut clauses, &mut params);
    }

    if let Some(only) = only {
        // Kept to the rows before the join, so no other hit is joined.
        let rowids = match &q.scope {
            Some(scope) => rowids_of(scope, &mut params),
            None => ROWIDS_OF_IDS.to_owned(),
        };
        clauses.push(format!("{table}.rowid IN ({rowids})"));
        params.push(Value::Text(only.to_owned()));
    }

    // FTS must drive the join so temporal indexes cannot repeat MATCH for each node.
    let sql = format!(
        "SELECT n.node_id, n.kind, n.name, -bm25({table}) AS relevance, n.veracity
             FROM {table}
             CROSS JOIN nodes n ON n.rowid = {table}.rowid
             WHERE {}
             ORDER BY relevance DESC, n.rowid ASC{}",
        clauses.join(" AND "),
        if page.is_some() {
            "\n             LIMIT ? OFFSET ?"
        } else {
            ""
        }
    );
    if let Some((offset, limit)) = page {
        // Fetch one more than the page size so a real "more rows exist"
        // check never depends on a second COUNT(*) round trip — same
        // over-fetch pattern `reads.rs`'s `nodes_page` uses.
        #[allow(clippy::cast_possible_wrap)]
        params.push(Value::Integer(limit as i64 + 1));
        #[allow(clippy::cast_possible_wrap)]
        params.push(Value::Integer(offset as i64));
    }
    (sql, params)
}

/// The rowids of the rows a JSON list of node ids names, any version: the
/// statement around it keeps the version its pin sees. Its one `?` takes the
/// list.
const ROWIDS_OF_IDS: &str =
    "SELECT rowid FROM nodes WHERE node_id IN (SELECT value FROM json_each(?))";

/// [`ROWIDS_OF_IDS`] within `scope`, so the read seeks the key: pushes the
/// scope's values; the caller pushes the list last.
fn rowids_of(scope: &hylla_model::Scope, params: &mut Vec<Value>) -> String {
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    params.push(Value::Text(scope_kind.to_string()));
    params.push(Value::Text(artifact_id.to_string()));
    params.push(Value::Text(branch.to_string()));
    "SELECT rowid FROM nodes WHERE scope_kind = ? AND artifact_id = ? AND branch = ? \
     AND node_id IN (SELECT value FROM json_each(?))"
        .to_owned()
}

/// `ids` as the JSON list [`ROWIDS_OF_IDS`] reads.
fn ids_json(ids: &[NodeId]) -> String {
    serde_json::Value::Array(
        ids.iter()
            .map(|id| serde_json::Value::String(id.to_string()))
            .collect(),
    )
    .to_string()
}

/// The clause a search that names no kind carries: no lock file and no package
/// it pins ([`hylla_model::LOCK_GRAPH_KIND_PREFIXES`]). They stay in the graph
/// for walking the dependency chain; a search finds them only by naming their
/// kind. The clause sits in the statement, before its `LIMIT`, so a left-out
/// row never takes a place on the page; the index still drives the join, and
/// the clause reads only the `kind` of a row the join has already fetched.
///
/// Each prefix is a half-open range: every kind from the prefix up to the
/// prefix and U+10FFFF begins with it, since no kind holds that character.
fn push_lock_graph_exclusion(clauses: &mut Vec<String>, params: &mut Vec<Value>) {
    for prefix in hylla_model::LOCK_GRAPH_KIND_PREFIXES {
        clauses.push("NOT (n.kind >= ? AND n.kind < ?)".to_string());
        params.push(Value::Text(prefix.to_owned()));
        params.push(Value::Text(format!("{prefix}\u{10FFFF}")));
    }
}

/// Wraps free text as a double-quoted FTS5 phrase literal, doubling any
/// embedded `"` per FTS5's own quoting rule — this is what lets `search()`
/// treat query punctuation (hyphens, etc.) as literal tokenized content
/// rather than FTS5 query-syntax operators.
pub(crate) fn fts5_phrase(query: &str) -> String {
    format!("\"{}\"", query.replace('"', "\"\""))
}

/// Builds the FTS5 `MATCH` right-hand side for `query`: a single-token query
/// degenerates to the old whole-string phrase match unchanged; a multi-word
/// query becomes a boolean-OR of the whole phrase (so an exact/near-exact
/// consecutive match still contributes its bm25 phrase weight) unioned with
/// each individually-quoted token (so a row containing any one query word is
/// recalled at all — the bug this fixes: raw juxtaposed FTS5 tokens are an
/// implicit AND, so `trait Storage` previously matched nothing unless both
/// words appeared, quoted together, as one literal consecutive phrase).
fn fts5_match_expr(query: &str) -> String {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.len() <= 1 {
        return fts5_phrase(query);
    }
    let mut operands = Vec::with_capacity(tokens.len() + 1);
    operands.push(fts5_phrase(query));
    operands.extend(tokens.into_iter().map(fts5_phrase));
    operands.join(" OR ")
}

/// The prefix a `"search-offset:N"` cursor token carries — see this module's
/// doc comment for the paging contract.
const SEARCH_OFFSET_PREFIX: &str = "search-offset:";

/// Decodes a cursor previously produced by [`build_search_page`] back into
/// the `OFFSET` to resume `search()` from.
///
/// # Errors
/// [`SqliteError::CorruptRow`] if `cursor` was not produced by this adapter's
/// own encoding (wrong prefix, non-numeric tail) — a cursor is
/// caller-supplied input, so a malformed one is reported loudly rather than
/// silently resuming from offset zero.
fn parse_search_offset(cursor: &hylla_model::Cursor) -> Result<usize, SqliteError> {
    let raw = cursor.as_str();
    raw.strip_prefix(SEARCH_OFFSET_PREFIX)
        .and_then(|tail| tail.parse::<usize>().ok())
        .ok_or_else(|| SqliteError::CorruptRow(format!("malformed search cursor: {raw:?}")))
}

/// Turns an over-fetched (`limit + 1`) batch into a
/// `Page<SearchHit>`, resuming from `offset` (0 on the first page) —
/// mirrors `crate::page::build_page`'s truncation logic, kept separate
/// because that helper's `resume_key` closure is typed over
/// `crate::cursor::ResumeKey`, which has no offset-based search variant.
fn build_search_page(mut items: Vec<SearchHit>, offset: usize, limit: usize) -> Page<SearchHit> {
    if items.len() > limit {
        items.truncate(limit);
        let next_offset = offset + limit;
        let cursor = hylla_model::Cursor::new(format!("{SEARCH_OFFSET_PREFIX}{next_offset}"));
        Page::truncated(items, cursor)
    } else {
        Page::complete(items)
    }
}

/// Reconstructs a hit's [`hylla_model::Veracity`] from the stored `nodes.veracity` column.
///
/// The column is `REAL` and the store is a file on disk, so the write path's
/// range check is not this read's evidence. A value outside the domain is a
/// broken store and fails as [`SqliteError::CorruptRow`] naming the node —
/// never a clamp, and never a rank blend running on a number that promotes.
pub(crate) fn hit_veracity(
    stored: Option<f64>,
    node_id: &str,
) -> Result<Option<hylla_model::Veracity>, SqliteError> {
    stored
        .map(|v| {
            #[allow(clippy::cast_possible_truncation)]
            hylla_model::Veracity::new(v as f32)
                .map_err(|refused| SqliteError::CorruptRow(format!("node {node_id:?}: {refused}")))
        })
        .transpose()
}

/// Reconstructs the [`NodeId`] a stored `node_id` column value represents.
///
/// Duplicated from `crate::reads`'s private `parse_node_id` rather than
/// reused: that function is not `pub(crate)` and `reads.rs` is out of this
/// unit's file scope, so this module (and `crate::vector`, which re-exports
/// this one) carries its own copy of the same reconstruction logic. See
/// `reads.rs`'s `parse_node_id` doc comment for why the split is safe: every
/// stored `node_id` is always exactly what `NodeIdBuilder` itself produces.
pub(crate) fn parse_node_id(raw: &str) -> Result<NodeId, SqliteError> {
    let at = raw
        .find('@')
        .ok_or_else(|| SqliteError::CorruptRow(format!("stored node id missing '@': {raw:?}")))?;
    let artifact_id = &raw[..at];
    let after_at = &raw[at + 1..];

    let (branch, rest) = match after_at.find('/') {
        Some(slash) => (&after_at[..slash], Some(&after_at[slash + 1..])),
        None => (after_at, None),
    };

    let artifact = hylla_model::ArtifactRef::new(artifact_id, branch)
        .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
    let builder = NodeIdBuilder::new(&artifact);
    Ok(match rest {
        Some(segment) => builder.segment(segment).build(),
        None => builder.build(),
    })
}

/// Reconstructs one [`SearchHit`] from a `search()` result row.
fn row_to_hit(row: &Row<'_>) -> Result<SearchHit, SqliteError> {
    let node_id: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let name: String = row.get(2)?;
    let relevance: f64 = row.get(3)?;
    // Projected straight from `nodes.veracity` so a reranker (Wt4) never
    // per-hit-fetches the node; NULL → `None` (no external fact asserted).
    let veracity: Option<f64> = row.get(4)?;

    let id = parse_node_id(&node_id)?;

    Ok(SearchHit {
        id,
        kind: kind.into(),
        name: name.into(),
        // Not tracked by this adapter's `nodes` schema yet — see this
        // module's doc comment.
        language: None,
        #[allow(clippy::cast_possible_truncation)]
        score: relevance as f32,
        veracity: hit_veracity(veracity, &node_id)?,
        matched_facet: None,
        approximate: None,
        match_tier: hylla_model::MatchTier::Blended,
        explored: None,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Scope};
    use hylla_test_support::fixtures::{make_changeset, make_node, test_artifact};
    use hylla_test_support::rows::open_sql;
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        storage
    }

    #[tokio::test]
    async fn search_plan_drives_fts_before_node_filters_at_every_pin() {
        let storage = store().await;
        let artifact = test_artifact();
        let pin = Snapshot::new(Snapshot::SCALE * 3);
        let predicates = [
            None,
            Some(SnapshotPredicate::At(pin)),
            Some(SnapshotPredicate::At(Snapshot::new(pin.value() + 1))),
            Some(SnapshotPredicate::Before(pin)),
            Some(SnapshotPredicate::AtOrBefore(pin)),
            Some(SnapshotPredicate::After(pin)),
            Some(SnapshotPredicate::AtOrAfter(pin)),
            Some(SnapshotPredicate::ClosedAfter(pin)),
        ];
        for snapshot in predicates {
            for scoped in [false, true] {
                // A search that names no kind carries the lock file exclusion
                // instead of the kind filter; both must read the same plan.
                let mut plans = Vec::new();
                for kind in [None, Some("work.card".into())] {
                    let query = SearchQuery {
                        query: "wave wind".into(),
                        scope: scoped.then(|| Scope::Artifact(artifact.clone())),
                        snapshot,
                        kind,
                        ..SearchQuery::default()
                    };
                    let (sql, params) = search_sql(
                        &query,
                        20,
                        DEFAULT_SEARCH_LIMIT as usize,
                        KeywordIndex::Legacy,
                    );
                    let plan: Vec<String> = storage
                        .conn
                        .with_read(move |conn| {
                            let mut statement =
                                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                            let rows = statement
                                .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                                    row.get::<_, String>(3)
                                })?;
                            rows.collect::<Result<Vec<_>, _>>()
                                .map_err(SqliteError::from)
                        })
                        .await
                        .expect("query plan");
                    assert!(
                        plan.first()
                            .is_some_and(|step| step.starts_with("SCAN nodes_fts VIRTUAL TABLE")),
                        "FTS must drive snapshot={snapshot:?} scoped={scoped}: {plan:?}"
                    );
                    assert!(
                        plan.iter()
                            .any(|step| step == "SEARCH n USING INTEGER PRIMARY KEY (rowid=?)"),
                        "node lookup must use FTS rowid: {plan:?}"
                    );
                    plans.push(plan);
                }
                assert_eq!(
                    plans[0], plans[1],
                    "the exclusion changes no step of the plan: snapshot={snapshot:?} scoped={scoped}"
                );
            }
        }
    }

    /// The acceptance test this unit exists for: PROVE the
    /// `CREATE VIRTUAL TABLE ... USING fts5` syntax actually works against
    /// the real bundled SQLite, standalone (no dependency on the
    /// `nodes` table or the sync triggers) — written FIRST, before the
    /// higher-level `search()` tests below.
    #[tokio::test]
    async fn fts5_virtual_table_creation_and_match_query_syntax_works_live() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch("CREATE VIRTUAL TABLE probe_fts USING fts5(body)")
            .await
            .expect("CREATE VIRTUAL TABLE ... USING fts5 must be supported live");

        storage
            .conn
            .execute(
                "INSERT INTO probe_fts(rowid, body) VALUES (1, 'hello fts5 world')",
                (),
            )
            .await
            .expect("insert into fts5 table");

        let mut rows = storage
            .conn
            .query(
                "SELECT rowid FROM probe_fts WHERE probe_fts MATCH ?1",
                ["fts5"],
            )
            .await
            .expect("fts5 MATCH query");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("MATCH must recall the inserted row");
        let rowid: i64 = row.get(0).expect("rowid column");
        assert_eq!(rowid, 1);
    }

    #[tokio::test]
    async fn ensure_search_schema_is_idempotent() {
        let storage = store().await;
        storage
            .ensure_search_schema()
            .await
            .expect("second ensure_search_schema call must not error");
    }

    #[tokio::test]
    async fn search_recalls_a_written_node_by_hyphenated_name() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = make_node(&artifact, "distinctive-search-target-xyz123", 1);
        let target_id = target.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![target]))
            .await
            .expect("apply");

        let q = SearchQuery {
            query: "distinctive-search-target-xyz123".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search");
        assert!(
            page.items.iter().any(|h| h.id == target_id),
            "hyphenated free text must recall the node it names"
        );
    }

    #[tokio::test]
    async fn search_is_scoped_and_excludes_other_artifacts() {
        let storage = store().await;
        let artifact = test_artifact();
        let other = ArtifactRef::new("github.com/hylla-io/other-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let other_scope = Scope::Artifact(other.clone());

        let target = make_node(&artifact, "sharedwordmatch", 1);
        let decoy = make_node(&other, "sharedwordmatch", 1);
        storage
            .apply(make_changeset(scope.clone(), vec![target.clone()]))
            .await
            .expect("apply target");
        storage
            .apply(make_changeset(other_scope, vec![decoy.clone()]))
            .await
            .expect("apply decoy");

        let q = SearchQuery {
            query: "sharedwordmatch".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search");
        assert!(page.items.iter().any(|h| h.id == target.core.id));
        assert!(
            !page.items.iter().any(|h| h.id == decoy.core.id),
            "a scope-filtered search must never surface a hit from a different artifact"
        );
    }

    #[tokio::test]
    async fn search_hits_carry_a_present_language_field() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = make_node(&artifact, "languagefieldprobe", 1);
        storage
            .apply(make_changeset(scope.clone(), vec![target]))
            .await
            .expect("apply");

        let q = SearchQuery {
            query: "languagefieldprobe".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search");
        assert_eq!(page.items.len(), 1);
        // `language` is present on the type (compiles) even though this
        // adapter has no data to populate it with yet.
        assert_eq!(page.items[0].language, None);
    }

    /// Wt1 AC4: a hit projects `veracity` straight from the `nodes.veracity`
    /// column — a fixture node written with `Some(0.0)` surfaces its exact
    /// value on the hit (Wt4 reranker never per-hit-fetches), while an
    /// unset-veracity node yields `None`.
    #[tokio::test]
    async fn search_hit_projects_veracity_from_the_nodes_column() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut with_verac = make_node(&artifact, "veracprobe_zero", 1);
        with_verac.core.name = "veracprobe".into();
        with_verac.core.veracity = Some(0.0);
        let mut without = make_node(&artifact, "veracprobe_none", 1);
        without.core.name = "veracprobe".into();
        without.core.veracity = None;
        let with_id = with_verac.core.id.clone();
        let without_id = without.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![with_verac, without]))
            .await
            .expect("apply");

        let page = storage
            .search(SearchQuery {
                query: "veracprobe".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");

        let hit_with = page
            .items
            .iter()
            .find(|h| h.id == with_id)
            .expect("Some hit");
        assert_eq!(
            hit_with.veracity.map(hylla_model::Veracity::get),
            Some(0.0),
            "Some(0.0) projected exactly"
        );
        let hit_without = page
            .items
            .iter()
            .find(|h| h.id == without_id)
            .expect("None hit");
        assert_eq!(hit_without.veracity, None, "unset veracity projects None");
    }

    /// The write path's range check is not this read's evidence: the column is
    /// a `REAL` in a file, and a row outside `[0, 1]` would hand the rank blend
    /// a factor that PROMOTES. It must refuse, naming the node.
    #[tokio::test]
    async fn a_veracity_column_outside_the_domain_refuses_the_search() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut node = make_node(&artifact, "veracprobe_corrupt", 1);
        node.core.name = "veraccorrupt".into();
        node.core.veracity = Some(1.0);
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("apply");

        for written in [5.0f64, -3.0] {
            storage
                .conn
                .execute(
                    &format!(
                        "UPDATE nodes SET veracity = ?1 WHERE {open}",
                        open = open_sql("")
                    ),
                    [written],
                )
                .await
                .expect("write the column directly");
            let err = storage
                .search(SearchQuery {
                    query: "veraccorrupt".to_string(),
                    scope: Some(scope.clone()),
                    ..Default::default()
                })
                .await
                .expect_err("a corrupt veracity column must refuse the search");
            assert!(
                matches!(&err, SqliteError::CorruptRow(msg)
                    if msg.contains("veracprobe_corrupt") && msg.contains(&written.to_string())),
                "{written} produced {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn search_reports_truncated_past_the_default_limit() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let total = (DEFAULT_SEARCH_LIMIT as usize) + 5;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = make_node(&artifact, &format!("truncprobe{i}"), 1);
            n.core.name = "commontargetterm".into();
            nodes.push(n);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("apply the over-limit fixture");

        let q = SearchQuery {
            query: "commontargetterm".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search");
        assert_eq!(page.items.len(), DEFAULT_SEARCH_LIMIT as usize);
        assert!(
            page.truncated,
            "matching more rows than DEFAULT_SEARCH_LIMIT must report truncated, never silently"
        );
        assert!(page.next_cursor.is_some());
    }

    /// A draining caller asks for a wide page so the whole match is read in
    /// one statement; the page still reports truncation past its own size.
    #[tokio::test]
    async fn search_honours_a_declared_page_size_and_still_reports_truncation() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let total = (DEFAULT_SEARCH_LIMIT as usize) * 3;
        let nodes = (0..total)
            .map(|i| {
                let mut n = make_node(&artifact, &format!("wideprobe{i}"), 1);
                n.core.name = "widepageterm".into();
                n
            })
            .collect();
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("apply the wide-page fixture");

        let query = |rows: u32, after| SearchQuery {
            query: "widepageterm".to_string(),
            scope: Some(scope.clone()),
            after,
            page_rows: std::num::NonZeroU32::new(rows),
            ..Default::default()
        };
        let whole = storage
            .search(query(u32::try_from(total).expect("fits"), None))
            .await
            .expect("whole-match page");
        assert_eq!(whole.items.len(), total);
        assert!(!whole.truncated, "a page as wide as the match is complete");

        let first = storage
            .search(query(u32::try_from(total - 1).expect("fits"), None))
            .await
            .expect("one-short page");
        assert_eq!(first.items.len(), total - 1);
        assert!(
            first.truncated,
            "one row past the declared size is reported"
        );
        let rest = storage
            .search(query(
                u32::try_from(total - 1).expect("fits"),
                first.next_cursor,
            ))
            .await
            .expect("resumed page");
        assert_eq!(rest.items.len(), 1);
        assert!(!rest.truncated);

        // Every score ties here, so only a stable order keeps pages disjoint.
        let mut seen: Vec<_> = first
            .items
            .iter()
            .chain(&rest.items)
            .map(|h| h.id.clone())
            .collect();
        let mut expected: Vec<_> = whole.items.iter().map(|h| h.id.clone()).collect();
        seen.sort();
        expected.sort();
        assert_eq!(
            seen, expected,
            "paged rows must be exactly the whole match, none repeated or lost"
        );
    }

    /// The bake-off bug this unit fixes: a multi-word natural-language query
    /// must recall a node matching only a subset of its words (an implicit
    /// FTS5 AND over raw juxtaposed tokens previously returned nothing for
    /// `"trait Storage"` even though `"Storage"` alone hit).
    #[tokio::test]
    async fn multi_word_query_recalls_a_node_matching_only_some_of_its_words() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut target = make_node(&artifact, "storage_trait.rs", 1);
        target.core.name = "Storage".into();
        storage
            .apply(make_changeset(scope.clone(), vec![target.clone()]))
            .await
            .expect("apply");

        let single = SearchQuery {
            query: "Storage".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let single_page = storage.search(single).await.expect("single-word search");
        assert!(
            single_page.items.iter().any(|h| h.id == target.core.id),
            "the single-word query must recall the node (sanity baseline)"
        );

        let multi = SearchQuery {
            query: "trait Storage apply".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let multi_page = storage.search(multi).await.expect("multi-word search");
        assert!(
            multi_page.items.iter().any(|h| h.id == target.core.id),
            "a multi-word natural-language query must still recall a node matching only one of its words, not implicitly AND every token"
        );
    }

    #[tokio::test]
    async fn search_cursor_pages_through_more_than_the_default_limit_with_no_overlap() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let total = (DEFAULT_SEARCH_LIMIT as usize) + 5;
        let mut nodes = Vec::with_capacity(total);
        for i in 0..total {
            let mut n = make_node(&artifact, &format!("cursorprobe{i}"), 1);
            n.core.name = "cursorpagingtargetterm".into();
            nodes.push(n);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("apply the over-limit fixture");

        let page1 = storage
            .search(SearchQuery {
                query: "cursorpagingtargetterm".to_string(),
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .await
            .expect("page 1 search");
        assert!(page1.truncated);
        let cursor = page1
            .next_cursor
            .clone()
            .expect("truncated page has a cursor");

        let page2 = storage
            .search(SearchQuery {
                query: "cursorpagingtargetterm".to_string(),
                scope: Some(scope),
                after: Some(cursor),
                ..Default::default()
            })
            .await
            .expect("page 2 search");

        assert_eq!(page2.items.len(), 5, "the remaining 5 rows land on page 2");
        assert!(!page2.truncated, "page 2 is the final page");

        let page1_ids: std::collections::HashSet<_> =
            page1.items.iter().map(|h| h.id.clone()).collect();
        let page2_ids: std::collections::HashSet<_> =
            page2.items.iter().map(|h| h.id.clone()).collect();
        assert!(
            page1_ids.is_disjoint(&page2_ids),
            "page 2 must not repeat any hit already returned on page 1"
        );
    }

    #[tokio::test]
    async fn search_rejects_a_malformed_cursor_instead_of_silently_resuming_at_zero() {
        let storage = store().await;
        let q = SearchQuery {
            query: "anything".to_string(),
            after: Some(hylla_model::Cursor::new("not-a-search-cursor")),
            ..Default::default()
        };
        let err = storage
            .search(q)
            .await
            .expect_err("a cursor this adapter did not produce must be rejected loudly");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// The bake-off bug this unit fixes: `kind` must be a strict WHERE-clause
    /// filter, never a ranking boost — two nodes matching the same query text
    /// at different kinds must not both surface once `kind` narrows the
    /// request to one of them.
    #[tokio::test]
    async fn search_with_a_kind_filter_returns_only_that_exact_kind() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut struct_node = make_node(&artifact, "kindfiltertarget_struct", 1);
        struct_node.core.name = "kindfiltertarget".into();
        struct_node.core.kind = "code.struct_item".into();
        let mut fn_node = make_node(&artifact, "kindfiltertarget_fn", 1);
        fn_node.core.name = "kindfiltertarget".into();
        fn_node.core.kind = "code.function_item".into();

        storage
            .apply(make_changeset(
                scope.clone(),
                vec![struct_node.clone(), fn_node.clone()],
            ))
            .await
            .expect("apply");

        let unfiltered = SearchQuery {
            query: "kindfiltertarget".to_string(),
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let unfiltered_page = storage.search(unfiltered).await.expect("unfiltered search");
        assert_eq!(
            unfiltered_page.items.len(),
            2,
            "sanity: both kinds match the same query text absent a kind filter"
        );

        let filtered = SearchQuery {
            query: "kindfiltertarget".to_string(),
            kind: Some("code.struct_item".into()),
            scope: Some(scope),
            ..Default::default()
        };
        let filtered_page = storage
            .search(filtered)
            .await
            .expect("kind-filtered search");
        assert_eq!(filtered_page.items.len(), 1);
        assert_eq!(filtered_page.items[0].id, struct_node.core.id);
        assert_eq!(filtered_page.items[0].kind.as_str(), "code.struct_item");
    }

    /// Nodes named `serde`: a code symbol, a package and a lock file whose
    /// text names the package.
    fn lock_graph_fixture(artifact: &ArtifactRef) -> Vec<hylla_model::Node> {
        let mut symbol = make_node(artifact, "src/serde.rs", 1);
        symbol.core.name = "serde".into();
        symbol.core.kind = "code.function_item".into();
        let mut package = make_node(artifact, "deps-package/cargo/serde@1.0.0", 1);
        package.core.name = "serde".into();
        package.core.kind = "deps.Package.cargo".into();
        let mut lock_file = make_node(artifact, "Cargo.lock", 1);
        lock_file.core.name = "Cargo.lock".into();
        lock_file.core.kind = "build.Lockfile.Cargo".into();
        lock_file.core.content = Some("name = \"serde\"".into());
        vec![symbol, package, lock_file]
    }

    /// A search that names no kind leaves out lock files and the packages they
    /// pin; one that names such a kind finds it. A code symbol that shares the
    /// package's name is found either way.
    #[tokio::test]
    async fn a_default_search_leaves_out_lock_files_and_packages_and_a_kind_filter_finds_them() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        storage
            .apply(make_changeset(scope.clone(), lock_graph_fixture(&artifact)))
            .await
            .expect("apply");
        let search = |kind: Option<&str>| {
            let query = SearchQuery {
                query: "serde".to_string(),
                kind: kind.map(Into::into),
                scope: Some(scope.clone()),
                ..Default::default()
            };
            let storage = &storage;
            async move {
                let page = storage.search(query).await.expect("search");
                page.items
                    .iter()
                    .map(|hit| hit.kind.to_string())
                    .collect::<Vec<_>>()
            }
        };
        let cases: [(Option<&str>, &[&str]); 4] = [
            (None, &["code.function_item"]),
            (Some("deps.Package.cargo"), &["deps.Package.cargo"]),
            (Some("build.Lockfile.Cargo"), &["build.Lockfile.Cargo"]),
            (Some("code.function_item"), &["code.function_item"]),
        ];
        for (kind, expected) in cases {
            assert_eq!(search(kind).await, expected, "kind filter {kind:?}");
        }
    }

    /// The lock file and package rows leave the match inside the statement,
    /// before its `LIMIT`: a page whose best matches are packages is still
    /// full of other rows, and says it is complete only when it is.
    #[tokio::test]
    async fn left_out_kinds_never_take_a_place_on_the_page() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut nodes = Vec::new();
        for n in 0..6 {
            let mut package = make_node(&artifact, &format!("deps-package/npm/tokio{n}@1.0.0"), 1);
            package.core.name = "tokio".into();
            package.core.kind = "deps.Package.npm".into();
            nodes.push(package);
        }
        for n in 0..3 {
            let mut symbol = make_node(&artifact, &format!("src/tokio{n}.rs"), 1);
            symbol.core.name = "tokio".into();
            symbol.core.content = Some("tokio tokio tokio and other words".into());
            nodes.push(symbol);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("apply");
        let page = |rows: u32| SearchQuery {
            query: "tokio".to_string(),
            scope: Some(scope.clone()),
            page_rows: std::num::NonZeroU32::new(rows),
            ..Default::default()
        };

        let two = storage.search(page(2)).await.expect("search");
        assert_eq!(two.items.len(), 2, "{:?}", two.items);
        assert!(two.items.iter().all(|hit| hit.kind == "code.Function"));
        assert!(two.truncated, "a third code row is left");

        let three = storage.search(page(3)).await.expect("search");
        assert_eq!(three.items.len(), 3, "{:?}", three.items);
        assert!(three.items.iter().all(|hit| hit.kind == "code.Function"));
        assert!(!three.truncated, "only packages are left past the page");
    }

    #[tokio::test]
    async fn search_with_a_language_filter_fails_loudly_instead_of_ignoring_it() {
        let storage = store().await;
        let q = SearchQuery {
            query: "anything".to_string(),
            language: Some("go".into()),
            ..Default::default()
        };
        let err = storage
            .search(q)
            .await
            .expect_err("a language filter this adapter cannot honor must error, not be ignored");
        assert!(matches!(
            err,
            SqliteError::UnsupportedLanguageFilter { language } if language == "go"
        ));
    }

    #[tokio::test]
    async fn search_excludes_a_closed_historical_window() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let mut v1 = make_node(&artifact, "versionedsearchtarget", 1);
        v1.core.name = "oldnameforsearch".into();
        storage
            .apply(make_changeset(scope.clone(), vec![v1]))
            .await
            .expect("apply v1");

        let mut v2 = make_node(&artifact, "versionedsearchtarget", 2);
        v2.core.name = "newnameforsearch".into();
        storage
            .apply(make_changeset(scope.clone(), vec![v2]))
            .await
            .expect("apply v2 over the same identity");

        let q = SearchQuery {
            query: "oldnameforsearch".to_string(),
            scope: Some(scope),
            ..Default::default()
        };
        let page = storage.search(q).await.expect("search for the old name");
        assert!(
            page.items.is_empty(),
            "a closed historical window's stale name must not be searchable at HEAD"
        );
    }

    /// Unit G14-B1 temporal-correctness lock (MIGRATED off the AF7(h) fixture):
    /// a `target` identity across THREE committed snapshots plus a
    /// SEPARATE in-flight GDD working-band `wip` identity, all sharing the FTS
    /// token `snaptok`. The OLD fixture seeded the working row on the SAME
    /// identity then superseded it with a committed apply — the AF7(h) clobber
    /// (`apply` closing a live working open row into the committed band) the
    /// re-landed plain-apply guard now typed-rejects. Rebuilt through LEGAL
    /// paths: committed lineage via `apply` on `target`, the working overlay via
    /// `seed_raw` on the non-conflicting `wip` identity (`apply` rejects a
    /// working-band write, and no committed apply touches `wip`). Proves the
    /// snapshot predicate is honored INSIDE the FTS join (never a post-fetch
    /// prune):
    ///   - `None` (HEAD) sees the latest COMMITTED window AND the live working
    ///     overlay (the working band IS the HEAD overlay).
    ///   - `At(committed(N))` sees window `N`'s content, NOT `N+1`'s, and
    ///     EXCLUDES the working overlay even when `wip.snapshot_start <= N·SCALE`
    ///     ([`push_exclude_working_band`], the RETRO ghost — the discriminating
    ///     assertion: pre-fix `At(c3)` leaked `gammawip`).
    ///   - `At(working)` reads the GDD session's own in-flight window back.
    ///   - an inequality range excludes the working band entirely.
    #[tokio::test]
    async fn search_honors_snapshot_predicate_across_committed_and_working() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        // wip.snapshot_start = 2·SCALE+5 — BELOW c3 (3·SCALE) so a committed
        // `At(c3)` read matches it by `snapshot_start <= v` and only the ruling-3
        // exclusion drops it (a genuine RETRO-ghost discriminator).
        let wip = Snapshot::working(2, 5).unwrap();

        let target = |snap: Snapshot, label: &str| {
            let mut n = make_node(&artifact, "target", snap.value());
            n.core.name = format!("snaptok {label}").into();
            n
        };
        storage
            .apply(make_changeset(scope.clone(), vec![target(c1, "alphaone")]))
            .await
            .expect("apply c1");
        storage
            .apply(make_changeset(scope.clone(), vec![target(c2, "bravotwo")]))
            .await
            .expect("apply c2");
        storage
            .apply(make_changeset(
                scope.clone(),
                vec![target(c3, "charliethree")],
            ))
            .await
            .expect("apply c3");
        // The working overlay is a DISTINCT identity — never clobbered by a
        // committed apply, so it stays open at HEAD as a live GDD edit would.
        let mut wip_node = make_node(&artifact, "wip", wip.value());
        wip_node.core.name = "snaptok gammawip".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![wip_node]))
            .await
            .expect("seed working overlay on a separate identity");

        let names = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let page = storage
                    .search(SearchQuery {
                        query: "snaptok".to_string(),
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    })
                    .await
                    .expect("search");
                let mut got: Vec<String> = page.items.iter().map(|h| h.name.to_string()).collect();
                got.sort();
                got
            }
        };

        assert_eq!(
            names(None).await,
            vec!["snaptok charliethree", "snaptok gammawip"],
            "HEAD sees the latest committed window AND the live working overlay"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::At(c3))).await,
            vec!["snaptok charliethree"],
            "committed At(c3) EXCLUDES the working overlay though wip.start <= c3 (RETRO ghost)"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::At(c2))).await,
            vec!["snaptok bravotwo"],
            "At(N) sees window N's content, not N+1's, and excludes the working row"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::At(c1))).await,
            vec!["snaptok alphaone"],
            "At(oldest) resolves the oldest committed window"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::At(wip))).await,
            vec!["snaptok bravotwo", "snaptok gammawip"],
            "At(working) reads the GDD overlay back AND the committed window covering that point"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrAfter(c1))).await,
            vec![
                "snaptok alphaone",
                "snaptok bravotwo",
                "snaptok charliethree"
            ],
            "a >= range returns every committed window but excludes the working band"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::ClosedAfter(c1))).await,
            vec!["snaptok alphaone", "snaptok bravotwo"],
            "closed after c1: the windows c2 and c3 closed, never the open one or the working band"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::ClosedAfter(c2))).await,
            vec!["snaptok bravotwo"],
            "a close AT the point is not after it"
        );
    }

    /// D6 P8 FTS discriminator: the `n.`-qualified twin of `crate::reads`'s
    /// `committed_at_drops_stranded_residue_below_later_committed_truth_p8`. A
    /// STRANDED band-1 first-edit-close residue (`[committed(1), working(1,1))`,
    /// a working end-stamp never promoted) sharing an FTS token with a LATER
    /// committed truth (`[committed(3), None)`) on the SAME identity must STOP
    /// resolving as an FTS hit once the later truth supersedes it — otherwise
    /// `search(At(committed(3)))` double-resolves BOTH. Pre-fix the FTS
    /// working-end-stamp honor disjunct (`n.snapshot_end % SCALE <> 0`) resurfaced
    /// the residue; the D6 correlated committed-successor `NOT EXISTS` withdraws
    /// the honor because `committed(3)` (`% SCALE = 0`, `> working(1,1)`, `<=
    /// 3·SCALE`) supersedes it → EXACTLY the later truth.
    #[tokio::test]
    async fn search_committed_at_drops_stranded_residue_below_later_truth_p8() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let w1 = Snapshot::working(1, 1).unwrap();

        // Stranded band-1 residue [committed(1), working(1,1)) — a first-edit
        // close never promoted (working end-stamp still on the row).
        let mut stale = make_node(&artifact, "orig", c1.value());
        stale.core.name = "p8tok staleresidue".into();
        stale.version.snapshot_end = Some(w1);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![stale]))
            .await
            .expect("seed stranded residue");
        // The LATER committed truth [committed(3), None) on the SAME identity.
        let mut truth = make_node(&artifact, "orig", c3.value());
        truth.core.name = "p8tok latertruth".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![truth]))
            .await
            .expect("seed later committed truth");

        let names = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let page = storage
                    .search(SearchQuery {
                        query: "p8tok".to_string(),
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    })
                    .await
                    .expect("search");
                let mut got: Vec<String> = page.items.iter().map(|h| h.name.to_string()).collect();
                got.sort();
                got
            }
        };

        // THE discriminator: At(committed(3)) returns EXACTLY the later truth —
        // the stranded residue no longer double-resolves as an FTS hit.
        assert_eq!(
            names(Some(SnapshotPredicate::At(c3))).await,
            vec!["p8tok latertruth"],
            "FTS At(committed(3)) resolves ONLY the later committed truth"
        );
        // Sanity: At(committed(1)) still sees the original at its own point (no
        // committed successor supersedes it at-or-before committed(1)).
        assert_eq!(
            names(Some(SnapshotPredicate::At(c1))).await,
            vec!["p8tok staleresidue"],
            "FTS At(committed(1)) still resolves the original at its own point"
        );
    }

    /// D6 SAME-BAND BOUNDARY FTS twin (finding 6): a stranded residue
    /// `[committed(1), working(3,1))` whose working close stamp
    /// (`working(3,1) = 3*SCALE+1`) sits ABOVE `committed(3) = 3*SCALE`. The
    /// ordinary `n.snapshot_end > v` arm (now committed-end-only) must not honor
    /// the working stamp, and the successor probe (now anchored on
    /// `snapshot_start`) must still detect the band-3 truth. `search(At(committed(3)))`
    /// resolves EXACTLY the truth — never both.
    #[tokio::test]
    async fn search_committed_at_drops_stranded_residue_at_same_band_boundary_d6() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let w31 = Snapshot::working(3, 1).unwrap(); // 3*SCALE+1 > committed(3)

        let mut stale = make_node(&artifact, "orig", c1.value());
        stale.core.name = "d6tok staleresidue".into();
        stale.version.snapshot_end = Some(w31);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![stale]))
            .await
            .expect("seed boundary residue");
        let mut truth = make_node(&artifact, "orig", c3.value());
        truth.core.name = "d6tok latertruth".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![truth]))
            .await
            .expect("seed later truth");

        let page = storage
            .search(SearchQuery {
                query: "d6tok".to_string(),
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(c3)),
                ..Default::default()
            })
            .await
            .expect("search");
        let mut got: Vec<String> = page.items.iter().map(|h| h.name.to_string()).collect();
        got.sort();
        assert_eq!(
            got,
            vec!["d6tok latertruth"],
            "FTS At(committed(3)) resolves ONLY the truth at the same-band boundary"
        );
    }

    async fn fts_ddl(storage: &SqliteStorage) -> Vec<(String, String)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE name LIKE 'nodes_fts%' ORDER BY name",
                (),
            )
            .await
            .expect("read fts schema");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("schema row") {
            out.push((row.get(0).expect("name"), row.get(1).expect("sql")));
        }
        out
    }

    /// Rank arg 1 makes FTS5 check the index against the EXTERNAL content
    /// table, so a trigger that indexes stale values fails here.
    async fn assert_index_matches_nodes(storage: &SqliteStorage) {
        storage
            .conn
            .execute(
                "INSERT INTO nodes_fts(nodes_fts, rank) VALUES ('integrity-check', 1)",
                (),
            )
            .await
            .expect("keyword index diverged from nodes");
    }

    async fn content_hits(storage: &SqliteStorage, scope: &Scope, token: &str) -> Vec<NodeId> {
        storage
            .search(SearchQuery {
                query: token.to_string(),
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .await
            .expect("search")
            .items
            .into_iter()
            .map(|h| h.id)
            .collect()
    }

    /// Content lives in `nodes` only: an FTS5 table without `content=` mints a
    /// `nodes_fts_content` shadow holding every node's text a second time.
    #[tokio::test]
    async fn keyword_index_holds_no_second_copy() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "onecopy", 1);
        node.core.content = Some("fn body qzvonlyincontent".into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node.clone()]))
            .await
            .expect("apply");

        let ddl = fts_ddl(&storage).await;
        assert!(
            !ddl.iter().any(|(name, _)| name == "nodes_fts_content"),
            "the keyword index stores its own copy of node content: {ddl:#?}"
        );
        let mut rows = storage
            .conn
            .query(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND sql LIKE '%qzvonlyincontent%'",
                (),
            )
            .await
            .expect("probe");
        let row = rows.next().await.expect("row").expect("count row");
        assert_eq!(row.get::<i64>(0).expect("count"), 0);

        assert_eq!(
            content_hits(&storage, &scope, "qzvonlyincontent").await,
            vec![id.clone()]
        );
        assert_index_matches_nodes(&storage).await;

        let mut next = node;
        next.version.snapshot_start = Snapshot::committed(2).unwrap();
        next.core.content = Some("fn body qzvsecondbody".into());
        storage
            .apply(make_changeset(scope.clone(), vec![next]))
            .await
            .expect("apply v2");
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvsecondbody").await,
            vec![id.clone()]
        );
        assert!(
            content_hits(&storage, &scope, "qzvonlyincontent")
                .await
                .is_empty(),
            "HEAD search must not surface the closed window's text"
        );

        // In-place rewrite of indexed text (the GDD working band edits rows
        // this way): the old terms must leave the index with the old values.
        storage
            .conn
            .execute(
                &format!(
                    "UPDATE nodes SET content = 'fn body qzvrewritten' WHERE {open}",
                    open = open_sql("")
                ),
                (),
            )
            .await
            .expect("rewrite in place");
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvrewritten").await,
            vec![id]
        );
        assert!(
            content_hits(&storage, &scope, "qzvsecondbody")
                .await
                .is_empty(),
            "a rewritten body's old terms still match"
        );
        storage
            .conn
            .execute("DELETE FROM nodes", ())
            .await
            .expect("delete rows");
        assert_index_matches_nodes(&storage).await;
        assert!(
            content_hits(&storage, &scope, "qzvrewritten")
                .await
                .is_empty()
        );
    }

    /// Every byte the keyword index holds, so any write to it shows.
    async fn index_bytes(storage: &SqliteStorage) -> Vec<String> {
        let mut out = Vec::new();
        for sql in [
            "SELECT COALESCE(group_concat(id || ':' || hex(block), ','), '') FROM (SELECT id, block FROM nodes_fts_data ORDER BY id)",
            "SELECT COALESCE(group_concat(segid || ':' || hex(term) || ':' || pgno, ','), '') FROM (SELECT * FROM nodes_fts_idx ORDER BY segid, term)",
            "SELECT COALESCE(group_concat(id || ':' || hex(sz), ','), '') FROM (SELECT id, sz FROM nodes_fts_docsize ORDER BY id)",
            "SELECT COALESCE(group_concat(k || ':' || v, ','), '') FROM (SELECT k, v FROM nodes_fts_config ORDER BY k)",
        ] {
            let mut rows = storage.conn.query(sql, ()).await.expect("index bytes");
            let row = rows.next().await.expect("row").expect("one row");
            out.push(row.get(0).expect("bytes"));
        }
        out
    }

    /// Closing a window and setting a flag leave the text as it was, so the
    /// index takes no write; editing the name or the content still re-indexes.
    #[tokio::test]
    async fn only_an_indexed_column_rewrites_the_keyword_index() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "quietrow", 1);
        node.core.content = Some("fn body qzvquietbody".into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("apply");
        let before = index_bytes(&storage).await;
        for sql in [
            "UPDATE nodes SET embedding_rejected = 1",
            "UPDATE nodes SET embedding_rejected = 0",
            "UPDATE nodes SET enrichment_json = '{}', enrichment_status = 'fixture'",
            "UPDATE nodes SET review_due = 1, review_pass = 1, veracity = 0.5",
            "UPDATE nodes SET snapshot_end = snapshot_start + 1000000",
            "UPDATE nodes SET snapshot_end = NULL",
        ] {
            storage.conn.execute(sql, ()).await.expect("update");
            assert_eq!(
                index_bytes(&storage).await,
                before,
                "{sql} wrote to the index"
            );
        }
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvquietbody").await,
            vec![id.clone()]
        );

        storage
            .conn
            .execute("UPDATE nodes SET content = 'fn body qzvloudbody'", ())
            .await
            .expect("edit content");
        assert_ne!(
            index_bytes(&storage).await,
            before,
            "a content edit re-indexes"
        );
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvloudbody").await,
            vec![id.clone()]
        );
        assert!(
            content_hits(&storage, &scope, "qzvquietbody")
                .await
                .is_empty(),
            "the old content still matches"
        );
        storage
            .conn
            .execute("UPDATE nodes SET name = 'qzvrenamedrow'", ())
            .await
            .expect("rename");
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvrenamedrow").await,
            vec![id]
        );
        assert!(
            content_hits(&storage, &scope, "quietrow").await.is_empty(),
            "the old name still matches"
        );
    }

    /// After a run of window closes, flag updates and edits, every query ranks the
    /// same ids in the same order, with the same scores, as an index rebuilt from
    /// `nodes` alone.
    #[tokio::test]
    async fn trigger_kept_index_ranks_as_a_rebuilt_one() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let bodies = [
            "wave wind water",
            "wind turbine blade",
            "water wheel mill wave",
            "solar panel wind",
            "tidal wave water water",
            "mill stone grain",
        ];
        let mut nodes = Vec::new();
        for (index, body) in bodies.iter().enumerate() {
            let mut node = make_node(&artifact, &format!("rankrow{index}"), 1);
            node.core.content = Some((*body).into());
            nodes.push(node);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes.clone()))
            .await
            .expect("seed");
        let mut next = nodes[1].clone();
        next.version.snapshot_start = Snapshot::committed(2).unwrap();
        next.core.content = Some("wind wave grain".into());
        storage
            .apply(make_changeset(scope.clone(), vec![next]))
            .await
            .expect("new window");
        for sql in [
            "UPDATE nodes SET embedding_rejected = 1 WHERE name = 'rankrow0'",
            "UPDATE nodes SET veracity = 0.25 WHERE name = 'rankrow2'",
            "UPDATE nodes SET content = 'water water mill' WHERE name = 'rankrow3'",
            "UPDATE nodes SET name = 'rankrow4b' WHERE name = 'rankrow4'",
        ] {
            storage.conn.execute(sql, ()).await.expect("update");
        }
        let queries = [
            "wave",
            "wind",
            "water",
            "mill",
            "wave water",
            "grain wind",
            "rankrow4b",
        ];
        let ranked = |storage: &SqliteStorage| {
            let storage = storage.clone();
            let scope = scope.clone();
            async move {
                let mut out = Vec::new();
                for query in queries {
                    let page = storage
                        .search(SearchQuery {
                            query: query.to_string(),
                            scope: Some(scope.clone()),
                            ..Default::default()
                        })
                        .await
                        .expect("search");
                    out.push(
                        page.items
                            .into_iter()
                            .map(|hit| (hit.id, hit.score.to_bits()))
                            .collect::<Vec<_>>(),
                    );
                }
                out
            }
        };
        let kept = ranked(&storage).await;
        assert!(
            kept.iter().all(|hits| !hits.is_empty()),
            "every query recalls: {kept:?}"
        );
        storage
            .conn
            .execute(REBUILD_SEARCH_SQL, ())
            .await
            .expect("rebuild");
        assert_eq!(ranked(&storage).await, kept);
    }

    /// A database whose index predates external content: the index is rebuilt
    /// over `nodes`, and rows written under the old triggers stay searchable.
    #[tokio::test]
    async fn legacy_standalone_keyword_index_is_rebuilt_over_nodes() {
        const LEGACY: &str = r#"
DROP TRIGGER nodes_fts_ai; DROP TRIGGER nodes_fts_au; DROP TRIGGER nodes_fts_ad;
DROP TABLE nodes_fts;
CREATE VIRTUAL TABLE nodes_fts USING fts5(node_id UNINDEXED, name, content);
CREATE TRIGGER nodes_fts_ai AFTER INSERT ON nodes BEGIN
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;
CREATE TRIGGER nodes_fts_au AFTER UPDATE ON nodes BEGIN
    DELETE FROM nodes_fts WHERE rowid = old.rowid;
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;
CREATE TRIGGER nodes_fts_ad AFTER DELETE ON nodes BEGIN
    DELETE FROM nodes_fts WHERE rowid = old.rowid;
END;
"#;
        let storage = store().await;
        storage.conn.execute_batch(LEGACY).await.expect("legacy");
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "legacyrow", 1);
        node.core.content = Some("qzvlegacybody".into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node.clone()]))
            .await
            .expect("apply under legacy triggers");
        assert!(
            fts_ddl(&storage)
                .await
                .iter()
                .any(|(name, _)| name == "nodes_fts_content"),
            "setup: legacy shape carries its own content copy"
        );

        storage.ensure_schema().await.expect("migrate");

        let ddl = fts_ddl(&storage).await;
        assert!(
            !ddl.iter().any(|(name, _)| name == "nodes_fts_content"),
            "migration left the second copy: {ddl:#?}"
        );
        assert_eq!(
            content_hits(&storage, &scope, "qzvlegacybody").await,
            vec![id.clone()]
        );
        assert_index_matches_nodes(&storage).await;

        let mut next = node;
        next.version.snapshot_start = Snapshot::committed(2).unwrap();
        next.core.content = Some("qzvmigratedbody".into());
        storage
            .apply(make_changeset(scope.clone(), vec![next]))
            .await
            .expect("apply after migration");
        assert_index_matches_nodes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvmigratedbody").await,
            vec![id]
        );
        storage.ensure_schema().await.expect("idempotent");
        assert_index_matches_nodes(&storage).await;
    }

    /// The Legacy statements are the ones every Legacy file has always run,
    /// to the byte: only a Compact file names the other index.
    #[test]
    fn legacy_keyword_sql_is_unchanged() {
        let artifact = test_artifact();
        let query = SearchQuery {
            query: "wave wind".into(),
            scope: Some(Scope::Artifact(artifact.clone())),
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(Snapshot::SCALE))),
            kind: Some("work.card".into()),
            ..SearchQuery::default()
        };
        let (sql, _) = search_sql(&query, 0, 20, KeywordIndex::Legacy);
        assert!(
            sql.starts_with(
                "SELECT n.node_id, n.kind, n.name, -bm25(nodes_fts) AS relevance, n.veracity
             FROM nodes_fts
             CROSS JOIN nodes n ON n.rowid = nodes_fts.rowid
             WHERE nodes_fts MATCH ?1 AND "
            ),
            "{sql}"
        );
        assert!(
            sql.ends_with(
                "
             ORDER BY relevance DESC, n.rowid ASC
             LIMIT ? OFFSET ?"
            ),
            "{sql}"
        );
        assert!(!sql.contains("board_text"));
        let (prefix, _) = prefix_ids_sql(
            &Scope::Artifact(artifact),
            "wav",
            Snapshot::new(Snapshot::SCALE),
            KeywordIndex::Legacy,
        );
        assert!(
            prefix.starts_with(
                "SELECT DISTINCT n.node_id FROM nodes_fts
             CROSS JOIN nodes n ON n.rowid = nodes_fts.rowid
             WHERE nodes_fts MATCH ?1 AND "
            ),
            "{prefix}"
        );
        assert!(
            prefix.ends_with(
                "
             ORDER BY n.node_id"
            ),
            "{prefix}"
        );
        assert!(!prefix.contains("board_text"));
        let (compact, _) = search_sql(&query, 0, 20, KeywordIndex::Compact);
        assert_eq!(compact, sql.replace("nodes_fts", "board_text"));
    }

    /// A Compact board store on its own file, its schema open.
    async fn compact_store() -> (SqliteStorage, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
        let storage = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        assert!(storage.is_compact(), "control: a Compact store");
        (storage, dir)
    }

    #[tokio::test]
    async fn compact_search_plan_drives_fts_first() {
        let (storage, _dir) = compact_store().await;
        let artifact = test_artifact();
        let pin = Snapshot::new(Snapshot::SCALE * 3);
        for snapshot in [None, Some(SnapshotPredicate::At(pin))] {
            for kind in [None, Some("work.card".into())] {
                let query = SearchQuery {
                    query: "wave wind".into(),
                    scope: Some(Scope::Artifact(artifact.clone())),
                    snapshot,
                    kind,
                    ..SearchQuery::default()
                };
                let (sql, params) = search_sql(
                    &query,
                    20,
                    DEFAULT_SEARCH_LIMIT as usize,
                    KeywordIndex::Compact,
                );
                let plan: Vec<String> = storage
                    .conn
                    .with_read(move |conn| {
                        let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                        let rows = statement
                            .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                                row.get::<_, String>(3)
                            })?;
                        rows.collect::<Result<Vec<_>, _>>()
                            .map_err(SqliteError::from)
                    })
                    .await
                    .expect("query plan");
                assert!(
                    plan.first()
                        .is_some_and(|step| step.starts_with("SCAN board_text VIRTUAL TABLE")),
                    "FTS must drive snapshot={snapshot:?}: {plan:?}"
                );
                assert!(
                    plan.iter()
                        .any(|step| step == "SEARCH n USING INTEGER PRIMARY KEY (rowid=?)"),
                    "node lookup must use FTS rowid: {plan:?}"
                );
            }
        }
    }

    /// Every byte the Compact index holds, so any write to it shows.
    async fn compact_index_bytes(storage: &SqliteStorage) -> Vec<String> {
        let mut out = Vec::new();
        for sql in [
            "SELECT COALESCE(group_concat(id || ':' || hex(block), ','), '') FROM (SELECT id, block FROM board_text_data ORDER BY id)",
            "SELECT COALESCE(group_concat(segid || ':' || hex(term) || ':' || pgno, ','), '') FROM (SELECT * FROM board_text_idx ORDER BY segid, term)",
            "SELECT COALESCE(group_concat(id || ':' || hex(sz), ','), '') FROM (SELECT id, sz FROM board_text_docsize ORDER BY id)",
            "SELECT COALESCE(group_concat(k || ':' || v, ','), '') FROM (SELECT k, v FROM board_text_config ORDER BY k)",
        ] {
            let mut rows = storage.conn.query(sql, ()).await.expect("index bytes");
            let row = rows.next().await.expect("row").expect("one row");
            out.push(row.get(0).expect("bytes"));
        }
        out
    }

    /// A flag or an embedding mark leaves the text as it was, so the Compact
    /// index takes no write; a change of text, key or window does.
    #[tokio::test]
    async fn only_a_read_column_rewrites_the_compact_index() {
        let (storage, _dir) = compact_store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "quietcard", Snapshot::SCALE);
        node.core.kind = "work.card".into();
        node.core.content =
            Some(r#"{"title":"a heading","body":"qzvquietbody","column":"todo"}"#.into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("apply");
        let before = compact_index_bytes(&storage).await;
        assert_eq!(
            content_hits(&storage, &scope, "qzvquietbody").await,
            vec![id.clone()]
        );
        for sql in [
            "UPDATE nodes SET embedding_rejected = 1",
            "UPDATE nodes SET embedding_rejected = 0",
            "UPDATE nodes SET enrichment_json = '{}', enrichment_status = 'fixture'",
            "UPDATE nodes SET review_due = 1, review_pass = 1, veracity = 0.5",
        ] {
            storage.conn.execute(sql, ()).await.expect("update");
            assert_eq!(
                compact_index_bytes(&storage).await,
                before,
                "{sql} wrote to the index"
            );
        }
        for (sql, word, found) in [
            (
                r#"UPDATE nodes SET content = '{"title":"a heading","body":"qzvloudbody","column":"todo"}'"#,
                "qzvloudbody",
                true,
            ),
            (
                "UPDATE nodes SET name = 'qzvrenamedcard'",
                "qzvrenamedcard",
                true,
            ),
            (
                "UPDATE nodes SET snapshot_end = snapshot_start + 1000000",
                "qzvloudbody",
                false,
            ),
            ("UPDATE nodes SET snapshot_end = NULL", "qzvloudbody", true),
        ] {
            let was = compact_index_bytes(&storage).await;
            storage.conn.execute(sql, ()).await.expect("update");
            assert_ne!(
                compact_index_bytes(&storage).await,
                was,
                "{sql} left the index"
            );
            let hits = content_hits(&storage, &scope, word).await;
            assert_eq!(
                hits,
                if found { vec![id.clone()] } else { Vec::new() },
                "{sql}"
            );
        }
        assert!(
            content_hits(&storage, &scope, "qzvquietbody")
                .await
                .is_empty(),
            "the old text still matches"
        );
        assert!(
            content_hits(&storage, &scope, "quietcard").await.is_empty(),
            "the old key still matches"
        );
    }
}
