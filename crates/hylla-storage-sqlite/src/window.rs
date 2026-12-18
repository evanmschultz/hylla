//! The one home of a row's validity window in this crate.
//!
//! A `nodes`, `edges` or `node_embeddings` row is current over the half-open
//! window `[snapshot_start, snapshot_end)`; a NULL `snapshot_end` means it is
//! still open. An end equal to [`OPEN`] means open too: every decode reads it
//! as no end ([`end_from_stored`]), and every statement about closed rows or
//! the high water leaves it out ([`open_end`], [`null_open::not_open_end`]). The tests
//! "this row is open", "this row is closed" and a reader's snapshot predicate
//! are spelled here, once, with the working-band test. A statement that
//! compares a window with a bound or with another row's window in its own way
//! still writes that comparison where it is used.
//!
//! Each fragment is spelled once for each [`Layout`] ([`null_open`],
//! [`max_open`]), and a statement takes the fragments of its file's layout
//! through [`per_layout`] or [`in_layout`].
//!
//! The text these items produce is load-bearing, byte for byte:
//! - a partial index is used only by a query that repeats its predicate as the
//!   index wrote it, and a query naming an index with `INDEXED BY` fails to
//!   prepare when it no longer does;
//! - the statement cache and the write-cost tests key on a statement's text;
//! - the stored text of a trigger or an index is compared with the text this
//!   crate would write, and rewritten when they differ.
//!
//! So an index definition and the queries that ride it take the same fragment
//! from here, and the tests below pin each fragment to its text.

use hylla_model::axes::OPEN;
use hylla_model::{Snapshot, SnapshotPredicate};
use rusqlite::types::Value;

/// The column a window starts at: the snapshot the row became current at.
pub(crate) const START: &str = "snapshot_start";

/// The column a window ends at; NULL or [`OPEN`] while the row is open.
pub(crate) const END: &str = "snapshot_end";

/// How a file keeps the end of an open window, read from its stamp. Every
/// statement about an open or a closed row, and every index and trigger that
/// names one, is rendered in the file's layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// An open end is NULL.
    NullOpen,
    /// An open end is [`OPEN`]. Until a format writes it, it renders the
    /// text of [`Layout::NullOpen`].
    MaxOpen,
}

impl Layout {
    /// Every layout, in the order [`PerLayout`] holds them.
    #[cfg(test)]
    pub(crate) const ALL: [Self; 2] = [Self::NullOpen, Self::MaxOpen];

    /// This layout's place in a [`PerLayout`].
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::NullOpen => 0,
            Self::MaxOpen => 1,
        }
    }
}

/// One statement's text in each [`Layout`], made by [`per_layout`] at
/// compile time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PerLayout([&'static str; 2]);

impl PerLayout {
    /// The texts in the order of [`Layout::index`].
    pub(crate) const fn new(texts: [&'static str; 2]) -> Self {
        Self(texts)
    }

    /// The text in `layout`.
    pub(crate) const fn get(self, layout: Layout) -> &'static str {
        self.0[layout.index()]
    }
}

/// A statement in each [`Layout`], as a [`PerLayout`]: `per_layout!(|w| body)`
/// renders `body` once for each layout, with `w` naming that layout's
/// fragments ([`null_open`], [`max_open`]). `body` is a `concat!` or a
/// literal; use it in a `const`.
macro_rules! per_layout {
    (|$w:ident| $body:expr) => {
        $crate::window::PerLayout::new([
            {
                use $crate::window::null_open as $w;
                $body
            },
            {
                use $crate::window::max_open as $w;
                $body
            },
        ])
    };
}
pub(crate) use per_layout;

/// `body` in `layout`, with `w` naming that layout's fragments, as in
/// [`per_layout`]: `in_layout!(layout, |w| w::open!("n."))`. A `format!`
/// cannot take a fragment inside its own literal this way; it takes the
/// fragment as an argument instead.
macro_rules! in_layout {
    ($layout:expr, |$w:ident| $body:expr) => {
        match $layout {
            $crate::window::Layout::NullOpen => {
                use $crate::window::null_open as $w;
                $body
            }
            $crate::window::Layout::MaxOpen => {
                use $crate::window::max_open as $w;
                $body
            }
        }
    };
}
pub(crate) use in_layout;

/// The window fragments of [`Layout::NullOpen`], as SQL text for a `const`
/// or a `concat!`. With no argument a fragment's column is unqualified; with
/// a literal such as `"n."` it is qualified by that table alias.
pub(crate) mod null_open {
    /// "This row is open".
    macro_rules! open {
        ($($qualifier:literal)?) => {
            concat!($($qualifier,)? "snapshot_end IS NULL")
        };
    }
    pub(crate) use open;

    /// "This row is closed".
    macro_rules! closed {
        ($($qualifier:literal)?) => {
            concat!($($qualifier,)? "snapshot_end IS NOT NULL")
        };
    }
    pub(crate) use closed;

    /// The open end: the literal of [`OPEN`](hylla_model::axes::OPEN). A
    /// literal, never a bound value, so a statement's text, and with it the
    /// statement cache and its plan, is the same on every call.
    macro_rules! open_end {
        () => {
            "9223372036854775807"
        };
    }
    pub(crate) use open_end;

    /// "This row's end is not the open end". A statement about closed rows or
    /// about the high water adds it beside [`closed`], so a row whose end
    /// holds [`OPEN`](hylla_model::axes::OPEN) never counts as closed. A NULL
    /// end fails it as well, so it never stands alone where an open NULL row
    /// must still count. It is `<`, not `<>`: no end lies above the open
    /// end, so both say the same, but only `<` bounds a range on an index
    /// whose last column is the end, so a seek on the closed rows stops short
    /// of the open-end entries.
    macro_rules! not_open_end {
        ($($qualifier:literal)?) => {
            concat!(
                $($qualifier,)?
                "snapshot_end < ",
                $crate::window::null_open::open_end!()
            )
        };
    }
    pub(crate) use not_open_end;
}

/// The window fragments of [`Layout::MaxOpen`], spelled as in
/// [`null_open`]. Each renders the [`null_open`] text until a format keeps
/// an open end as [`OPEN`].
pub(crate) mod max_open {
    /// "This row is open".
    macro_rules! open {
        ($($qualifier:literal)?) => {
            $crate::window::null_open::open!($($qualifier)?)
        };
    }
    pub(crate) use open;

    /// "This row is closed".
    macro_rules! closed {
        ($($qualifier:literal)?) => {
            $crate::window::null_open::closed!($($qualifier)?)
        };
    }
    pub(crate) use closed;

    /// "This row's end is not the open end".
    macro_rules! not_open_end {
        ($($qualifier:literal)?) => {
            $crate::window::null_open::not_open_end!($($qualifier)?)
        };
    }
    pub(crate) use not_open_end;
}

/// The open end, for a statement that does not take a layout yet.
macro_rules! open_end {
    () => {
        $crate::window::null_open::open_end!()
    };
}
pub(crate) use open_end;

/// A stored end as the end of its window: NULL and [`OPEN`] both mean the
/// window is open, so both read as `None`.
pub(crate) fn end_from_stored(end: Option<i64>) -> Option<i64> {
    end.filter(|&value| value != OPEN)
}

/// "This row is open" in `layout`, for a qualifier known only at run time,
/// such as `NEW.` in a trigger. `qualifier` is `""` or ends in a dot.
pub(crate) fn open(layout: Layout, qualifier: &str) -> String {
    format!("{qualifier}{}", in_layout!(layout, |w| w::open!()))
}

/// "This row is closed" in `layout`, as [`open`].
fn closed(layout: Layout, qualifier: &str) -> String {
    format!("{qualifier}{}", in_layout!(layout, |w| w::closed!()))
}

/// `true` when `s` lands in a GDD working band: at or above band 1
/// (`>= SCALE`) and off a committed `SCALE` boundary (`% SCALE != 0`).
///
/// This is the only Rust arbiter of the working band. `apply` (the
/// working-band mint reject), [`crate::advance`] (the open-mint reject and an
/// edge's committed close) and the SQL in [`crate::reconcile`], which spells
/// the same test as `snapshot_start >= SCALE AND snapshot_start % SCALE != 0`,
/// must never disagree, or reconcile would delete rows `apply` accepted.
///
/// A raw band-0 snapshot (`1..SCALE-1`) is committed content, not working
/// residue, and is excluded: the working band starts at band 1.
pub(crate) fn is_gdd_working_band(s: Snapshot) -> bool {
    let v = s.value();
    v >= Snapshot::SCALE && v % Snapshot::SCALE != 0
}

/// Which rows a snapshot predicate is written against: the table, how the
/// query names its outer row, and the columns that make one row's identity
/// across its windows.
///
/// `identity_cols` are the leading columns of the table's primary key, before
/// `snapshot_start`, so the successor probe of [`committed_successor_exists_sql`]
/// is covered by the primary key's own index.
#[derive(Clone, Copy)]
pub(crate) struct SnapshotIdentity {
    /// The table the rows are in.
    pub(crate) table: &'static str,
    /// The name the query gives its outer row: the table itself, or its alias.
    pub(crate) outer: &'static str,
    /// What goes before a column of the outer row: `""`, or the alias and a dot.
    pub(crate) qualifier: &'static str,
    /// The columns that stay the same across one row's windows.
    pub(crate) identity_cols: &'static [&'static str],
}

/// A node read against the unaliased `nodes` table.
pub(crate) const NODE_IDENTITY: SnapshotIdentity = SnapshotIdentity {
    table: "nodes",
    outer: "nodes",
    qualifier: "",
    identity_cols: &["scope_kind", "artifact_id", "branch", "node_id"],
};

/// An edge read against the unaliased `edges` table.
pub(crate) const EDGE_IDENTITY: SnapshotIdentity = SnapshotIdentity {
    table: "edges",
    outer: "edges",
    qualifier: "",
    identity_cols: &[
        "scope_kind",
        "artifact_id",
        "branch",
        "from_id",
        "to_id",
        "edge_family",
        "relation_kind",
    ],
};

/// A node read that joins `nodes` under the alias `n`, as the keyword search
/// does.
pub(crate) const ALIASED_NODE_IDENTITY: SnapshotIdentity = SnapshotIdentity {
    table: "nodes",
    outer: "n",
    qualifier: "n.",
    identity_cols: &["scope_kind", "artifact_id", "branch", "node_id"],
};

/// "A committed row of the same identity already replaced this one at or
/// before `v`", as a correlated `EXISTS`.
///
/// A committed read at `v` uses it to decide whether a row closed by a working
/// end-stamp still counts. While only an open working successor exists, that
/// successor is not committed, the probe is empty, and the committed original
/// stays readable during the session. Once a later committed row of the same
/// identity starts at or before `v`, the probe finds it and the stale row stops
/// resolving beside it.
///
/// The successor is defined by starting above this row's own start, not above
/// its end: the end is a working stamp that can sit above the later committed
/// row's start, so a test on the end would miss that row.
///
/// Emits two `?` placeholders, `SCALE` then `v`; the caller binds them in that
/// order.
fn committed_successor_exists_sql(id: SnapshotIdentity) -> String {
    let correlate = successor_identity_sql(id);
    format!(
        "EXISTS (SELECT 1 FROM {table} succ WHERE {correlate} \
           AND succ.{START} % ? = 0 \
           AND succ.{START} > {outer}.{START} \
           AND succ.{START} <= ?)",
        table = id.table,
        outer = id.outer,
    )
}

fn successor_identity_sql(id: SnapshotIdentity) -> String {
    id.identity_cols
        .iter()
        .map(|c| format!("succ.{c} = {}.{c}", id.outer))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// The row that survives abandon, on this identity's own clock. A later
/// published successor ends the predecessor even if its end is a working stamp.
fn published_window_sql(layout: Layout, id: SnapshotIdentity) -> String {
    let q = id.outer;
    let open = open(layout, &format!("{q}."));
    let correlate = successor_identity_sql(id);
    format!(
        "(({q}.{START} < {scale} OR {q}.{START} % {scale} = 0) AND \
          ({open} OR ({q}.{END} >= {scale} AND {q}.{END} % {scale} <> 0 AND NOT EXISTS \
            (SELECT 1 FROM {table} succ WHERE {correlate} AND succ.{START} > {q}.{START} \
             AND (succ.{START} < {scale} OR succ.{START} % {scale} = 0)))))",
        scale = Snapshot::SCALE,
        table = id.table,
    )
}

/// A persistent write can only see an open edge or one provisionally closed
/// in the working band. Match the partial indexes before checking successors.
pub(crate) fn guard_candidate_sql(layout: Layout) -> String {
    let open = open(layout, "");
    format!(
        "({open} OR ({END} >= {scale} AND {END} % {scale} <> 0))",
        scale = Snapshot::SCALE
    )
}

/// A persistent Corpus write guards the published edge and its exact bound
/// endpoints. A NULL binding supplies no endpoint row to check.
pub(crate) fn published_edge_sql(layout: Layout) -> String {
    let mut clauses = vec![published_window_sql(layout, EDGE_IDENTITY)];
    let endpoint = published_window_sql(layout, ALIASED_NODE_IDENTITY);
    for column in ["from_row", "to_row"] {
        clauses.push(format!(
            "(edges.{column} IS NULL OR EXISTS (SELECT 1 FROM nodes n \
             WHERE n.uuid = edges.{column} AND {endpoint}))"
        ));
    }
    clauses.join(" AND ")
}

/// Pushes the window test for `pred` onto `clauses`, and its bounds onto
/// `params` in placeholder order.
///
/// `None` reads HEAD: the open row. Each comparator of [`SnapshotPredicate`]
/// then has its own test:
///
/// - `At(v)` is the point-in-time read: the row whose window contains `v`,
///   closed history included. When `v` is a working point, that is the plain
///   half-open test, so a session reads back its own in-flight rows. When `v`
///   is a committed point, it is a question about committed history, and two
///   guards join it. Only a committed end-stamp closes a row; a working
///   end-stamp is a first edit not yet promoted, and it hides the committed
///   original only once a committed successor exists
///   ([`committed_successor_exists_sql`]). And rows that start in a working
///   band are left out ([`exclude_working_band`]), so an in-flight row
///   never shows at a later committed point.
/// - `Before`, `AtOrBefore`, `After` and `AtOrAfter` compare the row's start,
///   so one identity can give several rows. Each keeps committed rows only
///   ([`push_committed_only`]): a range read asks about released history, and
///   an in-flight row must not leak into it or across a snapshot-bound pin.
/// - `ClosedAfter` counts a committed close only: a working end-stamp belongs
///   to an edit that may still be abandoned.
///
/// Every bound is a bound parameter, never text. The `match` is exhaustive, so
/// a new comparator cannot fall through to HEAD.
pub(crate) fn push_snapshot_predicate(
    layout: Layout,
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    pred: Option<SnapshotPredicate>,
    id: SnapshotIdentity,
) {
    let q = id.qualifier;
    let open = open(layout, q);
    match pred {
        None => clauses.push(open),
        Some(SnapshotPredicate::At(v)) => {
            clauses.push(format!("{q}{START} <= ?"));
            params.push(Value::Integer(v.value()));
            if v.is_committed() {
                // The plain `end > v` arm takes committed end-stamps only. Every
                // working end-stamp goes through the successor-guarded arm:
                // without that split, a working close just above `v` would
                // resolve here and show a stale row beside its committed
                // successor at a same-band boundary.
                let successor_exists = committed_successor_exists_sql(id);
                clauses.push(format!(
                    "({open} OR ({q}{END} > ? AND {q}{END} % ? = 0) \
                       OR ({q}{END} >= ? AND {q}{END} % ? <> 0 \
                            AND NOT {successor_exists}))"
                ));
                params.push(Value::Integer(v.value())); // end > ?
                params.push(Value::Integer(Snapshot::SCALE)); // end % ? = 0
                params.push(Value::Integer(Snapshot::SCALE)); // end >= ?
                params.push(Value::Integer(Snapshot::SCALE)); // end % ? <> 0
                params.push(Value::Integer(Snapshot::SCALE)); // succ start % ?
                params.push(Value::Integer(v.value())); // succ start <= ?
                clauses.push(exclude_working_band(params, q));
            } else {
                clauses.push(format!("({open} OR {q}{END} > ?)"));
                params.push(Value::Integer(v.value()));
            }
        }
        Some(SnapshotPredicate::Before(v)) => {
            clauses.push(format!("{q}{START} < ?"));
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params, q);
        }
        Some(SnapshotPredicate::AtOrBefore(v)) => {
            clauses.push(format!("{q}{START} <= ?"));
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params, q);
        }
        Some(SnapshotPredicate::After(v)) => {
            clauses.push(format!("{q}{START} > ?"));
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params, q);
        }
        Some(SnapshotPredicate::AtOrAfter(v)) => {
            clauses.push(format!("{q}{START} >= ?"));
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params, q);
        }
        Some(SnapshotPredicate::ClosedAfter(v)) => {
            clauses.push(format!(
                "{} AND {q}{END} > ? AND {q}{END} % ? = 0",
                closed(layout, q)
            ));
            params.push(Value::Integer(v.value()));
            params.push(Value::Integer(Snapshot::SCALE));
            push_committed_only(clauses, params, q);
        }
    }
}

/// Corpus point reads require the edge and each recorded endpoint row to be visible.
pub(crate) fn push_edge_visibility(
    layout: Layout,
    role: crate::StoreRole,
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    pred: Option<SnapshotPredicate>,
) {
    // Edges 7a removes the corpus edge window after writers stop closing edges independently.
    push_snapshot_predicate(layout, clauses, params, pred, EDGE_IDENTITY);
    if role == crate::StoreRole::Corpus {
        push_edge_endpoint_visibility(layout, clauses, params, pred);
    }
}

/// Adds the bound endpoint checks for a Corpus edge point read.
/// The caller supplies the edge's own window predicate separately.
pub(crate) fn push_edge_endpoint_visibility(
    layout: Layout,
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    pred: Option<SnapshotPredicate>,
) {
    if !matches!(pred, None | Some(SnapshotPredicate::At(_))) {
        return;
    }

    // NULL cannot distinguish a legacy, foreign or absent end. Only a writer or re-ingest can supply the binding.
    for column in ["from_row", "to_row"] {
        let mut point = vec![format!("n.uuid = edges.{column}")];
        push_snapshot_predicate(layout, &mut point, params, pred, ALIASED_NODE_IDENTITY);
        clauses.push(format!(
            "(edges.{column} IS NULL OR EXISTS (SELECT 1 FROM nodes n WHERE {}))",
            point.join(" AND ")
        ));
    }
}

/// Keeps rows that start on a committed boundary only: `start % SCALE = 0`.
///
/// Stricter than [`exclude_working_band`]: it also drops raw band-0 rows.
/// `SCALE` is bound as a parameter like every other bound here.
fn push_committed_only(clauses: &mut Vec<String>, params: &mut Vec<Value>, q: &str) {
    clauses.push(format!("{q}{START} % ? = 0"));
    params.push(Value::Integer(Snapshot::SCALE));
}

/// Drops rows that start in a working band, and nothing else:
/// `start < SCALE OR start % SCALE = 0`.
///
/// It keeps committed rows and raw band-0 rows, which a committed
/// point-in-time read must still answer from.
fn exclude_working_band(params: &mut Vec<Value>, q: &str) -> String {
    params.push(Value::Integer(Snapshot::SCALE));
    params.push(Value::Integer(Snapshot::SCALE));
    format!("({q}{START} < ? OR {q}{START} % ? = 0)")
}

/// The clause [`push_snapshot_predicate`] pushes for `At` and `AtOrBefore` on an
/// unaliased read.
const START_AT_OR_BEFORE: &str = "snapshot_start <= ?";

/// Returns `clause` with its start bound made unusable as an index range, when
/// it is the start bound of an unaliased read; any other clause comes back as
/// it was.
///
/// A read that seeks each row by its key wants the planner on the primary key.
/// A usable `snapshot_start <= ?` draws it to a range over every row opened
/// before the pin instead. The unary `+` keeps the test and hides the column
/// from the planner.
pub(crate) fn without_start_seek(clause: String) -> String {
    if clause == START_AT_OR_BEFORE {
        format!("+{START_AT_OR_BEFORE}")
    } else {
        clause
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The predicate and its bounds for `pred` against `id`, which every
    /// layout writes the same.
    fn predicate(
        pred: Option<SnapshotPredicate>,
        id: SnapshotIdentity,
    ) -> (Vec<String>, Vec<Value>) {
        let [first, rest @ ..] = Layout::ALL.map(|layout| {
            let mut clauses = Vec::new();
            let mut params = Vec::new();
            push_snapshot_predicate(layout, &mut clauses, &mut params, pred, id);
            (clauses, params)
        });
        for other in rest {
            assert_eq!(other, first, "{pred:?} is written the same in each layout");
        }
        first
    }

    fn ints(values: &[i64]) -> Vec<Value> {
        values.iter().copied().map(Value::Integer).collect()
    }

    #[test]
    fn the_open_and_closed_tests_keep_their_text_in_each_layout() {
        for layout in Layout::ALL {
            let cases = [
                ("open", open(layout, ""), "snapshot_end IS NULL"),
                (
                    "qualified open",
                    open(layout, "NEW."),
                    "NEW.snapshot_end IS NULL",
                ),
                ("closed", closed(layout, ""), "snapshot_end IS NOT NULL"),
                (
                    "qualified closed",
                    closed(layout, "n."),
                    "n.snapshot_end IS NOT NULL",
                ),
            ];
            for (name, rendered, today) in cases {
                assert_eq!(rendered, today, "{name} in {layout:?}");
            }
        }
    }

    /// The ids of the rows of `t` that `predicate` selects, in id order.
    fn selected(conn: &rusqlite::Connection, predicate: &str) -> Vec<i64> {
        let sql = format!("SELECT id FROM t WHERE {predicate} ORDER BY id");
        let mut stmt = conn.prepare(&sql).expect("prepare");
        stmt.query_map([], |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    /// Tests that write their own SQL take the open and closed tests from the
    /// test-support rows module; it must select the same rows as this home.
    #[test]
    fn the_test_support_window_tests_match_this_home() {
        use hylla_test_support::rows::{closed_sql, open_sql};
        let conn = rusqlite::Connection::open_in_memory().expect("open");
        conn.execute_batch(&format!(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, snapshot_end INTEGER);
             INSERT INTO t VALUES (1, NULL), (2, {OPEN}), (3, 5);"
        ))
        .expect("seed");
        assert_eq!(selected(&conn, &open_sql("")), [1, 2]);
        assert_eq!(selected(&conn, &closed_sql("")), [3]);
        assert_eq!(selected(&conn, &open_sql("t.")), [1, 2]);
        assert_eq!(selected(&conn, &closed_sql("t.")), [3]);
        // Production's own tests, on the stored shapes of today: the NULL
        // row (1) and the closed row (3).
        let today = |predicate: &str| selected(&conn, &format!("id <> 2 AND {predicate}"));
        for layout in Layout::ALL {
            assert_eq!(today(&open(layout, "")), [1], "{layout:?}");
            assert_eq!(today(&closed(layout, "")), [3], "{layout:?}");
            assert_eq!(today(&open(layout, "t.")), [1], "{layout:?}");
        }
        for stored in [None, Some(OPEN), Some(OPEN - 1), Some(0)] {
            let test_support = hylla_test_support::rows::end_from_stored(stored);
            assert_eq!(test_support, end_from_stored(stored), "{stored:?}");
        }
    }

    #[test]
    fn each_layout_spells_the_fragments_as_today() {
        for layout in Layout::ALL {
            let cases = [
                (
                    "open",
                    in_layout!(layout, |w| w::open!()),
                    "snapshot_end IS NULL",
                ),
                (
                    "qualified open",
                    in_layout!(layout, |w| w::open!("n.")),
                    "n.snapshot_end IS NULL",
                ),
                (
                    "closed",
                    in_layout!(layout, |w| w::closed!()),
                    "snapshot_end IS NOT NULL",
                ),
                (
                    "qualified closed",
                    in_layout!(layout, |w| w::closed!("later.")),
                    "later.snapshot_end IS NOT NULL",
                ),
                (
                    "not the open end",
                    in_layout!(layout, |w| w::not_open_end!()),
                    "snapshot_end < 9223372036854775807",
                ),
                (
                    "qualified not the open end",
                    in_layout!(layout, |w| w::not_open_end!("c.")),
                    "c.snapshot_end < 9223372036854775807",
                ),
            ];
            for (name, rendered, today) in cases {
                assert_eq!(rendered, today, "{name} in {layout:?}");
            }
            let open = per_layout!(|w| concat!("WHERE ", w::open!("e.")));
            assert_eq!(
                open.get(layout),
                "WHERE e.snapshot_end IS NULL",
                "{layout:?}"
            );
        }
    }

    #[test]
    fn the_open_end_literal_is_the_open_end() {
        assert_eq!(open_end!().parse::<i64>(), Ok(OPEN));
        assert_eq!(
            null_open::not_open_end!(),
            "snapshot_end < 9223372036854775807"
        );
        assert_eq!(
            null_open::not_open_end!("later."),
            "later.snapshot_end < 9223372036854775807"
        );
    }

    #[test]
    fn a_stored_end_of_null_or_the_open_end_reads_as_open() {
        let cases = [
            ("null", None, None),
            ("the open end", Some(OPEN), None),
            ("one below the open end", Some(OPEN - 1), Some(OPEN - 1)),
            (
                "a committed end",
                Some(Snapshot::SCALE),
                Some(Snapshot::SCALE),
            ),
            ("zero", Some(0), Some(0)),
        ];
        for (name, stored, read) in cases {
            assert_eq!(end_from_stored(stored), read, "{name}");
        }
    }

    #[test]
    fn head_reads_the_open_row() {
        assert_eq!(
            predicate(None, NODE_IDENTITY),
            (vec!["snapshot_end IS NULL".to_owned()], Vec::new())
        );
        assert_eq!(
            predicate(None, ALIASED_NODE_IDENTITY),
            (vec!["n.snapshot_end IS NULL".to_owned()], Vec::new())
        );
    }

    #[test]
    fn a_working_point_reads_the_plain_half_open_window() {
        let v = Snapshot::new(2 * Snapshot::SCALE + 3);
        assert_eq!(
            predicate(Some(SnapshotPredicate::At(v)), EDGE_IDENTITY),
            (
                vec![
                    "snapshot_start <= ?".to_owned(),
                    "(snapshot_end IS NULL OR snapshot_end > ?)".to_owned(),
                ],
                ints(&[v.value(), v.value()])
            )
        );
        assert_eq!(
            predicate(Some(SnapshotPredicate::At(v)), ALIASED_NODE_IDENTITY).0,
            vec![
                "n.snapshot_start <= ?".to_owned(),
                "(n.snapshot_end IS NULL OR n.snapshot_end > ?)".to_owned(),
            ]
        );
    }

    #[test]
    fn a_committed_point_keeps_its_text_for_an_unaliased_read() {
        let v = Snapshot::new(2 * Snapshot::SCALE);
        let scale = Snapshot::SCALE;
        assert_eq!(
            predicate(Some(SnapshotPredicate::At(v)), NODE_IDENTITY),
            (
                vec![
                    "snapshot_start <= ?".to_owned(),
                    "(snapshot_end IS NULL OR (snapshot_end > ? AND snapshot_end % ? = 0) \
                     OR (snapshot_end >= ? AND snapshot_end % ? <> 0 \
                     AND NOT EXISTS (SELECT 1 FROM nodes succ \
                     WHERE succ.scope_kind = nodes.scope_kind \
                     AND succ.artifact_id = nodes.artifact_id \
                     AND succ.branch = nodes.branch AND succ.node_id = nodes.node_id \
                     AND succ.snapshot_start % ? = 0 \
                     AND succ.snapshot_start > nodes.snapshot_start \
                     AND succ.snapshot_start <= ?)))"
                        .to_owned(),
                    "(snapshot_start < ? OR snapshot_start % ? = 0)".to_owned(),
                ],
                ints(&[
                    v.value(),
                    v.value(),
                    scale,
                    scale,
                    scale,
                    scale,
                    v.value(),
                    scale,
                    scale
                ])
            )
        );
    }

    #[test]
    fn a_committed_point_keeps_its_text_for_an_aliased_read() {
        let v = Snapshot::new(2 * Snapshot::SCALE);
        assert_eq!(
            predicate(Some(SnapshotPredicate::At(v)), ALIASED_NODE_IDENTITY).0,
            vec![
                "n.snapshot_start <= ?".to_owned(),
                "(n.snapshot_end IS NULL OR (n.snapshot_end > ? AND n.snapshot_end % ? = 0) \
                 OR (n.snapshot_end >= ? AND n.snapshot_end % ? <> 0 \
                 AND NOT EXISTS (SELECT 1 FROM nodes succ \
                 WHERE succ.scope_kind = n.scope_kind AND succ.artifact_id = n.artifact_id \
                 AND succ.branch = n.branch AND succ.node_id = n.node_id \
                 AND succ.snapshot_start % ? = 0 \
                 AND succ.snapshot_start > n.snapshot_start \
                 AND succ.snapshot_start <= ?)))"
                    .to_owned(),
                "(n.snapshot_start < ? OR n.snapshot_start % ? = 0)".to_owned(),
            ]
        );
    }

    #[test]
    fn the_edge_successor_probe_correlates_on_every_identity_column() {
        assert_eq!(
            committed_successor_exists_sql(EDGE_IDENTITY),
            "EXISTS (SELECT 1 FROM edges succ WHERE succ.scope_kind = edges.scope_kind \
             AND succ.artifact_id = edges.artifact_id AND succ.branch = edges.branch \
             AND succ.from_id = edges.from_id AND succ.to_id = edges.to_id \
             AND succ.edge_family = edges.edge_family \
             AND succ.relation_kind = edges.relation_kind \
             AND succ.snapshot_start % ? = 0 \
             AND succ.snapshot_start > edges.snapshot_start \
             AND succ.snapshot_start <= ?)"
        );
    }

    #[test]
    fn a_range_read_compares_the_start_and_keeps_committed_rows() {
        let v = Snapshot::new(3 * Snapshot::SCALE);
        let scale = Snapshot::SCALE;
        let cases = [
            (SnapshotPredicate::Before(v), "snapshot_start < ?"),
            (SnapshotPredicate::AtOrBefore(v), "snapshot_start <= ?"),
            (SnapshotPredicate::After(v), "snapshot_start > ?"),
            (SnapshotPredicate::AtOrAfter(v), "snapshot_start >= ?"),
        ];
        for (pred, bound) in cases {
            assert_eq!(
                predicate(Some(pred), NODE_IDENTITY),
                (
                    vec![bound.to_owned(), "snapshot_start % ? = 0".to_owned()],
                    ints(&[v.value(), scale])
                )
            );
            assert_eq!(
                predicate(Some(pred), ALIASED_NODE_IDENTITY).0,
                vec![format!("n.{bound}"), "n.snapshot_start % ? = 0".to_owned()]
            );
        }
    }

    #[test]
    fn closed_after_counts_a_committed_close_only() {
        let v = Snapshot::new(3 * Snapshot::SCALE);
        let scale = Snapshot::SCALE;
        assert_eq!(
            predicate(Some(SnapshotPredicate::ClosedAfter(v)), NODE_IDENTITY),
            (
                vec![
                    "snapshot_end IS NOT NULL AND snapshot_end > ? AND snapshot_end % ? = 0"
                        .to_owned(),
                    "snapshot_start % ? = 0".to_owned(),
                ],
                ints(&[v.value(), scale, scale])
            )
        );
        assert_eq!(
            predicate(
                Some(SnapshotPredicate::ClosedAfter(v)),
                ALIASED_NODE_IDENTITY
            )
            .0,
            vec![
                "n.snapshot_end IS NOT NULL AND n.snapshot_end > ? AND n.snapshot_end % ? = 0"
                    .to_owned(),
                "n.snapshot_start % ? = 0".to_owned(),
            ]
        );
    }

    #[test]
    fn only_the_unaliased_start_bound_loses_its_seek() {
        assert_eq!(
            without_start_seek("snapshot_start <= ?".to_owned()),
            "+snapshot_start <= ?"
        );
        for kept in [
            "n.snapshot_start <= ?",
            "snapshot_start < ?",
            "snapshot_end IS NULL",
        ] {
            assert_eq!(without_start_seek(kept.to_owned()), kept);
        }
    }

    #[test]
    fn the_working_band_starts_at_band_one_off_a_boundary() {
        let scale = Snapshot::SCALE;
        assert!(is_gdd_working_band(Snapshot::new(scale + 1)));
        assert!(!is_gdd_working_band(Snapshot::new(scale)));
        assert!(!is_gdd_working_band(Snapshot::new(scale - 1)));
        assert!(!is_gdd_working_band(Snapshot::new(7)));
    }
}
