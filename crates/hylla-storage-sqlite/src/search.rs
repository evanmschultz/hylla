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
//! SPEC's "ONE atomic `apply`" ruling exists to avoid), `nodes_fts` is kept
//! in sync by `AFTER INSERT`/`AFTER UPDATE`/`AFTER DELETE` triggers on
//! `nodes` declared here: every row `crate::apply` ever writes to `nodes`
//! (today or in any future unit) is mirrored automatically, with zero
//! Rust-side coupling between the two modules.
//!
//! `nodes_fts` indexes `name` and `content` (bm25-ranked across both,
//! unqualified `MATCH` searches every indexed column) as an EXTERNAL-content
//! index over `nodes`, so the text itself is stored once (DL-348 item 7).
//! A search hit is reconstructed by joining back to `nodes`
//! on `rowid` so `search()` can apply the temporal predicate (HEAD =
//! `version_end IS NULL`, or a typed [`hylla_model::SnapshotPredicate`] pin —
//! see [`push_snapshot_predicate`]) and the scope filter — a matched window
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
//! kind.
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
//! [`SqliteError::UnsupportedLanguageFilter`] (SPEC §1.1.22 NO SILENT CAPS —
//! a filter parameter that silently does nothing is exactly the failure
//! class that invariant forbids).
//!
//! **Paging:** a truncated page's `next_cursor` is `"search-offset:N"` — an
//! `OFFSET` into this same `ORDER BY relevance DESC` result set. Passing that
//! token back as [`hylla_model::SearchQuery::after`] resumes exactly where
//! the previous page stopped; a cursor this adapter did not itself produce
//! (wrong prefix, non-numeric tail) is rejected loudly via
//! [`SqliteError::CorruptRow`] rather than silently resumed from offset zero
//! (SPEC §1.1.22 NO SILENT CAPS).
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
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior};

use crate::{SqliteError, SqliteStorage, scope_columns};

/// The FTS5 virtual table + sync triggers, run once by
/// [`SqliteStorage::ensure_search_schema`]. Depends on `nodes` already
/// existing (created by [`SqliteStorage::ensure_schema`] in `crate::schema`),
/// so callers must run that first — [`crate::SqliteStorage`]'s `impl Storage` wires
/// the order.
///
/// External content (`content='nodes'`): content is stored once, in `nodes`
/// (DL-348 item 7). FTS5 then keeps only terms, so a row leaves the index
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

/// Window metadata does not change indexed terms. `IS NOT` preserves NULL
/// transitions and compares complete text values, including embedded NULs.
const SEARCH_UPDATE_TRIGGER_SQL: &str = r#"CREATE TRIGGER nodes_fts_au AFTER UPDATE ON nodes
WHEN old.rowid IS NOT new.rowid
  OR old.node_id IS NOT new.node_id
  OR old.name IS NOT new.name
  OR old.content IS NOT new.content
BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END"#;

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
/// still reports honestly when more than this many rows matched (SPEC
/// §1.1.22 NO SILENT CAPS: the cap itself is not silent, it is named and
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
        self.conn
            .with_conn(Self::ensure_search_schema_ungated)
            .await
    }

    /// Search-schema body for an operation that already holds the connection.
    ///
    /// Probe, drop, create and rebuild share ONE immediate transaction: a
    /// crash between create and rebuild would otherwise leave a correctly
    /// shaped but empty index that every later probe accepts as done.
    pub(crate) fn ensure_search_schema_ungated(conn: &mut Connection) -> Result<(), SqliteError> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ddl: Option<String> = {
            let mut stmt = tx.prepare(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'nodes_fts'",
            )?;
            let mut rows = stmt.query(())?;
            match rows.next()? {
                Some(row) => Some(row.get(0)?),
                None => None,
            }
        };
        match classify_fts(ddl.as_deref()) {
            FtsShape::ExternalContent => {
                // Re-running the IF NOT EXISTS DDL restores a dropped trigger
                // without touching an intact index.
                tx.execute_batch(SEARCH_SCHEMA_SQL)?;
            }
            FtsShape::Absent | FtsShape::SelfContained => {
                tx.execute_batch(DROP_LEGACY_SEARCH_SQL)?;
                tx.execute_batch(SEARCH_SCHEMA_SQL)?;
                tx.execute(REBUILD_SEARCH_SQL, ())?;
            }
        }
        let update_trigger: Option<String> = tx
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'nodes_fts_au'",
                (),
                |row| row.get(0),
            )
            .optional()?;
        // Replace only stale trigger definitions; an intact index needs no rebuild.
        if update_trigger.as_deref() != Some(SEARCH_UPDATE_TRIGGER_SQL) {
            tx.execute_batch("DROP TRIGGER IF EXISTS nodes_fts_au")?;
            tx.execute_batch(SEARCH_UPDATE_TRIGGER_SQL)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Runs `q` against the `nodes_fts` keyword index, joined back to
    /// `nodes` to filter by the temporal predicate (`q.snapshot`: `None` = HEAD
    /// open window, `Some(pred)` = typed time-travel) and, when `q.scope` is
    /// set, to that scope only — mirrors [`hylla_storage::Storage::search`].
    ///
    /// **Snapshot honoring (unit G14-B1):** the filter is bound-parameterized
    /// and applied INSIDE the FTS join, never as a post-fetch prune — a matched
    /// row outside the pinned window (a newer/older version, or an in-flight GDD
    /// working-band row on a range read) is excluded by SQL before `LIMIT`, so
    /// there is no side-channel returning unbounded pre-filter rows. See
    /// [`push_snapshot_predicate`] for per-comparator semantics.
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
    /// ignored.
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

        let limit = page_rows(&q);
        let (sql, params) = search_sql(&q, offset, limit);
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut items = Vec::new();
                while let Some(row) = rows.next()? {
                    items.push(row_to_hit(row)?);
                }
                Ok(build_search_page(items, offset, limit))
            })
            .await
    }
}

/// The page size `q` asks for, or [`DEFAULT_SEARCH_LIMIT`].
fn page_rows(q: &SearchQuery) -> usize {
    q.page_rows
        .map_or(DEFAULT_SEARCH_LIMIT, std::num::NonZeroU32::get) as usize
}

fn search_sql(q: &SearchQuery, offset: usize, limit: usize) -> (String, Vec<Value>) {
    let mut clauses = vec!["nodes_fts MATCH ?1".to_string()];
    let mut params: Vec<Value> = vec![Value::Text(fts5_match_expr(&q.query))];

    // The temporal filter: `None` = HEAD (open window), `Some(pred)` =
    // typed time-travel with the SAME comparator + working-band exclusion
    // the node/edge reads apply. Pushed right after the MATCH operand so the
    // positional param order stays MATCH → snapshot → scope → kind → limit.
    push_snapshot_predicate(&mut clauses, &mut params, q.snapshot);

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
    }

    // Fetch one more than the page size so a real "more rows exist"
    // check never depends on a second COUNT(*) round trip — same
    // over-fetch pattern `reads.rs`'s `nodes_page` uses.
    #[allow(clippy::cast_possible_wrap)]
    let fetch_limit = limit as i64 + 1;
    // FTS must drive the join so temporal indexes cannot repeat MATCH for each node.
    let sql = format!(
        "SELECT n.node_id, n.kind, n.name, -bm25(nodes_fts) AS relevance, n.veracity
             FROM nodes_fts
             CROSS JOIN nodes source ON source.rowid = nodes_fts.rowid
             CROSS JOIN nodes candidate
               ON candidate.scope_kind = source.scope_kind
              AND candidate.artifact_id = source.artifact_id
              AND candidate.branch = source.branch
              AND candidate.node_id = source.node_id
              AND (candidate.rowid = source.rowid
                   OR candidate.content_source_version = source.version_start)
             CROSS JOIN nodes n ON n.rowid = candidate.rowid
             WHERE source.content_source_version IS NULL AND {}
             ORDER BY relevance DESC, n.rowid ASC
             LIMIT ? OFFSET ?",
        clauses.join(" AND ")
    );
    params.push(Value::Integer(fetch_limit));
    #[allow(clippy::cast_possible_wrap)]
    params.push(Value::Integer(offset as i64));
    (sql, params)
}

/// Shared HEAD-vs-typed-[`SnapshotPredicate`] filter for the FTS join (SPEC
/// §3.1.2 typed temporal predicates). `None` selects the open (HEAD) window
/// (`n.version_end IS NULL`); a `Some(pred)` maps each comparator to
/// bound-parameterized SQL against the `nodes` alias `n`:
///
/// - [`At(v)`](SnapshotPredicate::At) — POINT-IN-TIME (`as_of`): the row whose
///   half-open window `[version_start, version_end)` CONTAINS `v`
///   (`version_start <= v` AND (`version_end IS NULL` OR `version_end > v`)),
///   including a closed history row. The window guard splits on `v`'s band,
///   the `n.`-qualified twin of `crate::reads`'s committed-`At` coherence
///   (DL-69 ruling 3 + DL-70 item d):
///   - a COMMITTED query point (`v % SCALE == 0`) is a release-history
///     question: it EXCLUDES the in-flight working-band overlay by
///     `version_start` ([`push_exclude_working_band`] — the RETRO ghost: a
///     `working(1,1)` row with `version_start <= v` must NOT surface as an FTS
///     hit at a later committed point), AND it honors only COMMITTED
///     `version_end` stamps — a WORKING `version_end` (a first-edit close not
///     yet promoted) does NOT hide the committed original from committed
///     time-travel, that honor being itself narrowed by a correlated
///     [`committed_successor_exists_sql`] `NOT EXISTS` (D6): honored ONLY while
///     no COMMITTED successor of the same identity already supersedes the row
///     at-or-before `v`, so a STRANDED band-(N-k) first-edit-close residue below
///     a LATER committed truth (P8) stops double-resolving as an FTS hit while
///     P1's open (non-committed) working successor keeps it resolvable.
///   - a WORKING query point (`v % SCALE != 0`) is a working-pinned read: the
///     plain half-open window resolves the GDD session's own in-flight overlay
///     row back.
/// - the four INEQUALITIES compare the row's `version_start` (`<`/`<=`/`>`/`>=`)
///   and are ADDITIONALLY restricted to COMMITTED-band rows
///   ([`push_committed_only`]): a range/history read is a release-lineage
///   question — an uncommitted GDD working-band row must never leak into it,
///   nor across a lagom snapshot-bound authority pin.
///
/// This is the `n.`-qualified twin of `crate::reads`'s private
/// `push_snapshot_predicate` (reads.rs:502 — out of this unit's file scope, and
/// not `pub(crate)`); like this module's own `parse_node_id`, it carries its own
/// copy of the tested pattern rather than reaching across the module boundary.
/// Exhaustive `match` so a new comparator forces a revisit here — no silent HEAD
/// fallthrough. Every bound is a `Value::Integer` (never string-interpolated),
/// matching this module's injection-safe posture.
fn push_snapshot_predicate(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    pred: Option<SnapshotPredicate>,
) {
    match pred {
        None => clauses.push("n.version_end IS NULL".to_string()),
        Some(SnapshotPredicate::At(v)) => {
            clauses.push("n.version_start <= ?".to_string());
            params.push(Value::Integer(v.value()));
            if v.is_committed() {
                // COMMITTED as_of (DL-69 r3 + DL-70 item d + D6): honor only
                // COMMITTED `version_end` stamps — a WORKING end-stamp (`>=
                // SCALE`, off a boundary) is a not-yet-promoted first-edit close
                // and must NOT hide the committed original from committed FTS
                // time-travel. D6 narrows that honor: a working end-stamp is
                // honored ONLY while no COMMITTED successor of the SAME identity
                // already supersedes it at-or-before `v` (correlated `NOT
                // EXISTS`) — P1's open working successor is NOT committed so the
                // original stays FTS-resolvable, but a STRANDED band-(N-k)
                // first-edit-close residue below a LATER committed truth (P8)
                // stops double-resolving. Then exclude the working-band overlay
                // by `version_start`. The `n.`-qualified twin of `crate::reads`'s
                // committed-`At` carve-out — the two MUST stay in lockstep.
                // Ordinary `n.version_end > v` arm honors ONLY COMMITTED
                // end-stamps (`% SCALE = 0`); ALL working end-stamps route through
                // the successor-guarded disjunct (lockstep with reads.rs — see the
                // same-band-boundary double-resolve note there).
                let successor_exists = committed_successor_exists_sql();
                clauses.push(format!(
                    "(n.version_end IS NULL OR (n.version_end > ? AND n.version_end % ? = 0) \
                       OR (n.version_end >= ? AND n.version_end % ? <> 0 \
                            AND NOT {successor_exists}))"
                ));
                params.push(Value::Integer(v.value())); // n.version_end > ?
                params.push(Value::Integer(Snapshot::SCALE)); // n.version_end % ? = 0
                params.push(Value::Integer(Snapshot::SCALE)); // n.version_end >= ?
                params.push(Value::Integer(Snapshot::SCALE)); // n.version_end % ? <> 0
                params.push(Value::Integer(Snapshot::SCALE)); // succ.version_start % ?
                params.push(Value::Integer(v.value())); // succ.version_start <= ?
                push_exclude_working_band(clauses, params);
            } else {
                // WORKING-pinned point-in-time: plain half-open window resolves
                // the GDD session's own in-flight overlay row.
                clauses.push("(n.version_end IS NULL OR n.version_end > ?)".to_string());
                params.push(Value::Integer(v.value()));
            }
        }
        Some(SnapshotPredicate::Before(v)) => {
            clauses.push("n.version_start < ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::AtOrBefore(v)) => {
            clauses.push("n.version_start <= ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::After(v)) => {
            clauses.push("n.version_start > ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::AtOrAfter(v)) => {
            clauses.push("n.version_start >= ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::ClosedAfter(v)) => {
            // As `crate::reads`: only a committed close counts.
            clauses.push(
                "n.version_end IS NOT NULL AND n.version_end > ? AND n.version_end % ? = 0"
                    .to_string(),
            );
            params.push(Value::Integer(v.value()));
            params.push(Value::Integer(Snapshot::SCALE));
            push_committed_only(clauses, params);
        }
    }
}

/// Restricts an inequality (release-range / history) read to COMMITTED-band
/// rows only — `n.version_start % SCALE = 0`. Working-band rows
/// (`version_start % SCALE != 0`) are in-flight GDD edit state and MUST stay
/// invisible to `Before`/`AtOrBefore`/`After`/`AtOrAfter`. `SCALE` is a
/// compile-time constant but bound as a `Value::Integer` param to keep this
/// module's zero-string-interpolation posture. Mirrors `crate::reads`'s
/// `push_committed_only` (reads.rs:580).
fn push_committed_only(clauses: &mut Vec<String>, params: &mut Vec<Value>) {
    clauses.push("n.version_start % ? = 0".to_string());
    params.push(Value::Integer(Snapshot::SCALE));
}

/// Excludes GDD working-band rows from a COMMITTED `At` FTS point-in-time read
/// by `version_start` (DL-69 ruling 3 — the RETRO ghost). A working-band row is
/// `version_start >= SCALE AND version_start % SCALE != 0`; the complement
/// `version_start < SCALE OR version_start % SCALE = 0` KEEPS committed rows AND
/// legacy band-0 raw-committed content (`1..SCALE`), dropping ONLY the in-flight
/// overlay. Distinct from [`push_committed_only`] (the stricter inequality-range
/// guard, which also excludes legacy raw rows): a committed point-in-time read
/// is answerable from committed OR legacy-raw history and must not silently hide
/// the latter. `n.`-qualified twin of `crate::reads::push_exclude_working_band`.
/// Both `SCALE` bounds are `Value::Integer` params (zero string interpolation).
fn push_exclude_working_band(clauses: &mut Vec<String>, params: &mut Vec<Value>) {
    clauses.push("(n.version_start < ? OR n.version_start % ? = 0)".to_string());
    params.push(Value::Integer(Snapshot::SCALE));
    params.push(Value::Integer(Snapshot::SCALE));
}

/// D6 committed-successor `EXISTS` probe for the FTS working-end-stamp honor
/// disjunct of a COMMITTED `At(v)` read — the `n.`-qualified twin of
/// `crate::reads::committed_successor_exists_sql` (specialized to the single
/// `nodes` identity FTS searches, aliased `n`). A committed original closed at a
/// not-yet-promoted WORKING end-stamp is honored ONLY while NO COMMITTED
/// successor of the SAME identity (`scope_kind`/`artifact_id`/`branch`/`node_id`
/// = the primary key's leading columns) already superseded it at-or-before `v`:
///
/// - P1 (open working successor, `version_start % SCALE != 0`) is NOT committed
///   → probe empty → guard passes → the committed original stays FTS-resolvable
///   mid-session (the locked P1-no-vanish contract).
/// - P8 (a STRANDED band-(N-k) first-edit-close residue below a LATER committed
///   truth: a row with `version_start % SCALE = 0` AND `> n.version_start` AND
///   `<= v`) → probe non-empty → guard fails → the stale residue stops
///   double-resolving as an FTS hit, leaving EXACTLY the later truth.
///
/// The discriminator is `succ.version_start > n.version_START` (NOT
/// `> n.version_end`): the residue's working close stamp can sit above the
/// later truth's committed `version_start` at a same-band boundary, so an
/// end-anchored probe misses that successor. Lockstep with
/// `crate::reads::committed_successor_exists_sql`.
///
/// Correlates `succ.<col> = n.<col>` on the outer FTS `nodes` alias. Emits two
/// `?` placeholders — `SCALE` then `v` — the caller binds in that order; zero
/// string interpolation of any runtime value.
fn committed_successor_exists_sql() -> String {
    "EXISTS (SELECT 1 FROM nodes succ \
       WHERE succ.scope_kind = n.scope_kind AND succ.artifact_id = n.artifact_id \
         AND succ.branch = n.branch AND succ.node_id = n.node_id \
         AND succ.version_start % ? = 0 \
         AND succ.version_start > n.version_start \
         AND succ.version_start <= ?)"
        .to_string()
}

/// Wraps free text as a double-quoted FTS5 phrase literal, doubling any
/// embedded `"` per FTS5's own quoting rule — this is what lets `search()`
/// treat query punctuation (hyphens, etc.) as literal tokenized content
/// rather than FTS5 query-syntax operators.
fn fts5_phrase(query: &str) -> String {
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
                for kind in [None, Some("work.card".into())] {
                    let query = SearchQuery {
                        query: "wave wind".into(),
                        scope: scoped.then(|| Scope::Artifact(artifact.clone())),
                        snapshot,
                        kind,
                        ..SearchQuery::default()
                    };
                    let (sql, params) = search_sql(&query, 20, DEFAULT_SEARCH_LIMIT as usize);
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
                }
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
    async fn canonical_content_search_returns_the_selected_successor() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut source = make_node(&artifact, "source", 1);
        source.core.content = Some("uniquecanonicalneedle".into());
        let id = source.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![source]))
            .await
            .expect("seed source");
        let fixture_id = id.clone();
        storage.conn.with_conn(move |conn| {
            conn.execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, content_source_version) \
                 SELECT scope_kind, artifact_id, branch, node_id, kind, 'selected successor', 2, version_start \
                 FROM nodes WHERE node_id=?1 AND version_start=1",
                [fixture_id.as_str()],
            )?;
            conn.execute("UPDATE nodes SET version_end=2 WHERE node_id=?1 AND version_start=1", [fixture_id.as_str()])?;
            Ok(())
        }).await.expect("seed successor");
        for (snapshot, name) in [
            (None, "selected successor"),
            (Some(SnapshotPredicate::At(Snapshot::new(1))), "source"),
            (
                Some(SnapshotPredicate::At(Snapshot::new(2))),
                "selected successor",
            ),
        ] {
            let page = storage
                .search(SearchQuery {
                    query: "uniquecanonicalneedle".into(),
                    scope: Some(scope.clone()),
                    snapshot,
                    ..Default::default()
                })
                .await
                .expect("search canonical bytes");
            assert_eq!(page.items.len(), 1, "one selected window at {snapshot:?}");
            assert_eq!(page.items[0].id, id);
            assert_eq!(page.items[0].name.as_str(), name);
        }
    }

    #[tokio::test]
    async fn canonical_search_work_does_not_grow_with_unmatched_identities() {
        let storage = store().await;
        let artifact = test_artifact();
        let mut source = make_node(&artifact, "canonical-target", 1);
        source.core.content = Some("boundedcanonicalneedle".into());
        let id = source.core.id.clone();
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![source],
            ))
            .await
            .expect("seed source");
        let query = SearchQuery {
            query: "boundedcanonicalneedle".into(),
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        };
        let (sql, params) = search_sql(&query, 0, DEFAULT_SEARCH_LIMIT as usize);
        storage.conn.with_conn(move |conn| {
            conn.execute("INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, content_source_version) \
                SELECT scope_kind, artifact_id, branch, node_id, kind, name, 2, version_start FROM nodes WHERE node_id=?1 AND version_start=1", [id.as_str()])?;
            conn.execute("UPDATE nodes SET version_end=2 WHERE node_id=?1 AND version_start=1", [id.as_str()])?;
            let measure = |conn: &Connection| -> Result<i32, SqliteError> {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut hits = Vec::new();
                while let Some(row) = rows.next()? { hits.push(row_to_hit(row)?); }
                drop(rows);
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].id, id);
                Ok(statement.get_status(rusqlite::StatementStatus::VmStep))
            };
            let before = measure(conn)?;
            conn.execute("WITH RECURSIVE noise(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM noise WHERE i<4096) \
                INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start) \
                SELECT scope_kind, artifact_id, branch, node_id || '/noise' || noise.i, kind, 'unmatched', 2 \
                FROM nodes CROSS JOIN noise WHERE node_id=?1 AND version_start=2", [id.as_str()])?;
            let after = measure(conn)?;
            assert!(after <= before + 1000, "unmatched identities must not drive work: {before} -> {after}");
            Ok(())
        }).await.expect("bounded search work");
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
                    "UPDATE nodes SET veracity = ?1 WHERE version_end IS NULL",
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

    /// Unit G14-B1 temporal-correctness lock (MIGRATED off the AF7(h) fixture,
    /// DL-70 item b): a `target` identity across THREE committed snapshots plus a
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
    ///     overlay (the working band IS the HEAD overlay — DL-69 r3).
    ///   - `At(committed(N))` sees window `N`'s content, NOT `N+1`'s, and
    ///     EXCLUDES the working overlay even when `wip.version_start <= N·SCALE`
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
        // wip.version_start = 2·SCALE+5 — BELOW c3 (3·SCALE) so a committed
        // `At(c3)` read matches it by `version_start <= v` and only the ruling-3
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
            "HEAD sees the latest committed window AND the live working overlay (DL-69 r3)"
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
    /// working-end-stamp honor disjunct (`n.version_end % SCALE <> 0`) resurfaced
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
        stale.version.version_end = Some(w1);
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
    /// ordinary `n.version_end > v` arm (now committed-end-only) must not honor
    /// the working stamp, and the successor probe (now anchored on
    /// `version_start`) must still detect the band-3 truth. `search(At(committed(3)))`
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
        stale.version.version_end = Some(w31);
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

    #[tokio::test]
    async fn metadata_only_close_does_not_write_keyword_index() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "closeprobe", 1);
        node.core.content = Some("closebodyneedle".into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed source");
        storage
            .apply(make_changeset(
                scope.clone(),
                vec![make_node(&artifact, "snapshotprobe", 2)],
            ))
            .await
            .expect("register close snapshot");
        storage
            .conn
            .with_conn(move |conn| {
                let before = conn.total_changes();
                conn.execute(
                    "UPDATE nodes SET version_end = 2 WHERE node_id = ?1",
                    [id.as_str()],
                )?;
                // Only the node and its locator close; snapshot 2 already exists.
                assert_eq!(conn.total_changes() - before, 2);
                let before = conn.total_changes();
                conn.execute(
                    "UPDATE nodes SET veracity = 0.5, name = name, content = content WHERE node_id = ?1",
                    [id.as_str()],
                )?;
                assert_eq!(conn.total_changes() - before, 1);
                Ok(())
            })
            .await
            .expect("close without FTS writes");
        assert_index_matches_nodes(&storage).await;
        assert!(
            content_hits(&storage, &scope, "closebodyneedle")
                .await
                .is_empty()
        );
        let history = storage
            .search(SearchQuery {
                query: "closebodyneedle".into(),
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(Snapshot::new(1))),
                ..Default::default()
            })
            .await
            .expect("historical search");
        assert_eq!(history.items.len(), 1);
    }

    #[tokio::test]
    async fn keyword_update_tracks_each_index_input_and_null_content() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "updateprobe", 1);
        node.core.content = None;
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed NULL content");
        for (sql, params, present, absent) in [
            (
                "UPDATE nodes SET content = ?1",
                vec![Value::Text("bodyfirstneedle".into())],
                "bodyfirstneedle",
                "neverpresentneedle",
            ),
            (
                "UPDATE nodes SET content = ?1",
                vec![Value::Null],
                "updateprobe",
                "bodyfirstneedle",
            ),
            (
                "UPDATE nodes SET name = ?1",
                vec![Value::Text("renamedneedle".into())],
                "renamedneedle",
                "updateprobe",
            ),
            (
                "UPDATE nodes SET node_id = ?1",
                vec![Value::Text(
                    NodeIdBuilder::new(&artifact)
                        .segment("renamed")
                        .build()
                        .to_string(),
                )],
                "renamedneedle",
                "updateprobe",
            ),
            (
                "UPDATE nodes SET rowid = rowid + 100",
                vec![],
                "renamedneedle",
                "updateprobe",
            ),
            (
                "UPDATE nodes SET content = ?1",
                vec![Value::Text("prefix\0nulfirstneedle".into())],
                "nulfirstneedle",
                "neverpresentneedle",
            ),
            (
                "UPDATE nodes SET content = ?1",
                vec![Value::Text("prefix\0nulsecondneedle".into())],
                "nulsecondneedle",
                "nulfirstneedle",
            ),
        ] {
            storage
                .conn
                .with_conn(move |conn| {
                    let before = conn.total_changes();
                    conn.execute(sql, rusqlite::params_from_iter(params.iter()))?;
                    assert!(
                        conn.total_changes() - before > 1,
                        "FTS must synchronize: {sql}"
                    );
                    Ok(())
                })
                .await
                .expect("update index input");
            assert_index_matches_nodes(&storage).await;
            assert_eq!(content_hits(&storage, &scope, present).await.len(), 1);
            assert!(content_hits(&storage, &scope, absent).await.is_empty());
        }
    }

    #[tokio::test]
    async fn external_content_update_trigger_is_upgraded_once_without_rebuild() {
        let dir = tempfile::tempdir().expect("scratch database");
        let path = dir.path().join("search.sqlite3");
        let storage = SqliteStorage::open_local(&path).await.expect("open file");
        storage.ensure_schema().await.expect("schema");
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "upgradeprobe", 1);
        node.core.content = Some("upgradeneedle".into());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed searchable row");
        storage
            .conn
            .execute_batch(
                "DROP TRIGGER nodes_fts_au;
CREATE TRIGGER nodes_fts_au AFTER UPDATE ON nodes BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;",
            )
            .await
            .expect("install unconditional external-content trigger");
        drop(storage);
        let storage = SqliteStorage::open_local(&path)
            .await
            .expect("reopen legacy trigger");
        storage
            .conn
            .with_conn(|conn| {
                let schema_before: i64 =
                    conn.query_row("PRAGMA schema_version", (), |row| row.get(0))?;
                let before = conn.total_changes();
                SqliteStorage::ensure_search_schema_ungated(conn)?;
                // Trigger DDL changes the schema, but no table rows or FTS terms.
                assert_eq!(conn.total_changes(), before);
                let schema_after: i64 =
                    conn.query_row("PRAGMA schema_version", (), |row| row.get(0))?;
                assert_eq!(schema_after, schema_before + 2);
                SqliteStorage::ensure_search_schema_ungated(conn)?;
                let schema_again: i64 =
                    conn.query_row("PRAGMA schema_version", (), |row| row.get(0))?;
                assert_eq!(
                    schema_again, schema_after,
                    "do not rewrite the trigger on reopen"
                );
                assert_eq!(conn.total_changes(), before);
                let trigger: String = conn.query_row(
                    "SELECT sql FROM sqlite_master WHERE name = 'nodes_fts_au'",
                    (),
                    |row| row.get(0),
                )?;
                assert_eq!(trigger, SEARCH_UPDATE_TRIGGER_SQL);
                Ok(())
            })
            .await
            .expect("upgrade once");
        assert_eq!(
            content_hits(&storage, &scope, "upgradeneedle").await,
            vec![id.clone()]
        );
        assert_index_matches_nodes(&storage).await;
        let upgraded_ddl = fts_ddl(&storage).await;
        drop(storage);
        let storage = SqliteStorage::open_local(&path)
            .await
            .expect("reopen upgraded file");
        storage
            .ensure_schema()
            .await
            .expect("idempotent persisted schema");
        assert_eq!(fts_ddl(&storage).await, upgraded_ddl);
        assert_eq!(
            content_hits(&storage, &scope, "upgradeneedle").await,
            vec![id]
        );
        assert_index_matches_nodes(&storage).await;
        drop(storage);
        let reader = SqliteStorage::open_read_only(&path)
            .await
            .expect("read-only reopen");
        reader
            .ensure_schema()
            .await
            .expect("current trigger needs no write");
        assert_eq!(fts_ddl(&reader).await, upgraded_ddl);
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
        next.version.version_start = Snapshot::committed(2).unwrap();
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
                "UPDATE nodes SET content = 'fn body qzvrewritten' WHERE version_end IS NULL",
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
        next.version.version_start = Snapshot::committed(2).unwrap();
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
}
