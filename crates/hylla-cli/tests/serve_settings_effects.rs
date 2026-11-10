//! Every tool the real `hylla serve` advertises, called with a valid witness,
//! judged by what it DID to the data root rather than by how the registry
//! files it (DL-631 item 2):
//!
//! 1. A call that changed a `settings.db` row must have answered
//!    `waiting_for_approval`, unless [`CHANGES_SETTINGS_WITHOUT_ASKING`] names
//!    it with why. A setter filed under the wrong category, marked as not
//!    mutating, or named outside the settings prefixes is caught the same way,
//!    because nothing here reads the registry to decide.
//! 2. A call that asked changed no `settings.db` row, and nothing in any other
//!    database but the request itself; and no embedding model was called
//!    before the person's yes.
//! 3. A call that failed changed nothing in any database: `settings.db`,
//!    `work.db`, `hylla.db` or `audit.db`, beyond its own audit record (its
//!    `tool_calls` row, and the `runs` row a session's first call opens). The
//!    board's bookkeeping is no exemption here: it records what a successful
//!    board write did, and a failed call did nothing.
//!
//! Every tool that must ask (every gated tool the registry lists) also gets an
//! ACTING witness: a realistic call that would change something, against
//! state made for it, which must reach `waiting_for_approval`. A gated tool
//! with no acting witness fails the test, so a new one cannot slip past.
//!
//! The oracle's own positive controls run it over fake tools that write each
//! database where they must not, and it must go red naming each one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use serde_json::{Value, json};

mod common;
mod settings_approval;
mod settings_rows;
mod witness;

use common::{ServeIo, response_ceiling, send_line};

/// Tools that change `settings.db` rows without asking the person, each with
/// why. Nothing else may.
const CHANGES_SETTINGS_WITHOUT_ASKING: &[(&str, &str)] = &[];

/// Gated tools that ask only from one bound serve, so the sweep's plain serve
/// sees them refused rather than asked, each with why and the test in this file
/// that watches it ask.
const ASKS_ONLY_FROM_A_BOUND_SERVE: &[(&str, &str, &str)] = &[(
    "hylla_settings_board_queue_set",
    "redeclaring the queue can change who holds and how a stop reads, so only its holder asks",
    "the_queue_declaration_asks_only_from_its_bound_holder",
)];

/// The database files the oracle reads on every call; a root missing one
/// fails the judge, so a check that never ran cannot pass.
const JUDGED_FILES: [&str; 4] = ["settings.db", "work.db", "hylla.db", "audit.db"];

/// Rows a call that wrote the board may change, because they record when
/// rather than what anyone set: `(file, table, row prefix, why)`. A table
/// ending in `*` names every table it begins. Each is matched on the row's
/// own content, so a setter writing anything else is still caught. A board
/// writer's first id in `settings.db` is matched by its exact shape in
/// [`first_writer_id`], and the snapshots and column versions an ask's own
/// write makes by [`request_bookkeeping`], not here. A failed call gets none
/// of these; every call's own audit record is matched by
/// [`without_own_audit_record`].
const BOOKKEEPING: &[(&str, &str, &str, &str)] = &[
    (
        "work.db",
        "artifact_mutation_epochs",
        "",
        "every board write moves the board's epoch",
    ),
    (
        "work.db",
        "nodes_fts*",
        "",
        "the board's keyword index follows its nodes",
    ),
];

/// The board's own scope, as every `work.db` node and snapshot row leads.
const BOARD_SCOPE: [&str; 3] = ["artifact", "hylla.work", "main"];

/// A column's node id begins so.
const COLUMN_NODE_PREFIX: &str = "hylla.work@main/column/";

/// Named projections keep the oracle independent of migration column order.
const NODE_COLUMNS: &[&str] = &[
    "scope_kind",
    "artifact_id",
    "branch",
    "node_id",
    "kind",
    "name",
    "file_path",
    "locator_json",
    "version_start",
    "version_end",
    "enrichment_json",
    "enrichment_status",
    "review_due",
    "review_pass",
    "content",
    "content_source_version",
    "veracity",
    "embedding_rejected",
    "external_calls_json",
    "split_label_json",
    "structural_only",
    "uuid",
];
const LOCATOR_COLUMNS: &[&str] = &[
    "scope_kind",
    "artifact_id",
    "branch",
    "node_id",
    "generation_start",
    "generation_uuid",
    "version_start",
    "version_end",
    "locator_json",
    "uuid",
];

/// `nodes` cells the column rule reads, by position in its named projection.
const NODE_ID: usize = 3;
const NODE_KIND: usize = 4;
const NODE_NAME: usize = 5;
const VERSION_START: usize = 8;
const VERSION_END: usize = 9;
const NODE_CONTENT: usize = 14;
const STRUCTURAL_ONLY: usize = 20;
const ROW_UUID: usize = 21;

/// The `snapshots` cell holding the snapshot's number.
const SNAPSHOT: usize = 3;

/// What an ask's write records in a column's node when its card lands in the
/// column, beside the version's window and the row's uuid: the version's
/// uuid and who wrote it, which is the ask's own writer ([`written_by`]). Its
/// name, kind, card order and every other field are never the ask's to change.
const COLUMN_WRITE_FIELDS: [&str; 3] = ["uuid", "author", "author_id"];

/// Whether `row` is a `work.db` row of the board's own scope.
fn on_board(row: &[Value]) -> bool {
    row.len() > SNAPSHOT
        && BOARD_SCOPE
            .iter()
            .zip(row)
            .all(|(want, cell)| cell.as_str() == Some(want))
}

/// A column node row's content object.
fn content_of(row: &[Value]) -> Option<serde_json::Map<String, Value>> {
    match serde_json::from_str(row.get(NODE_CONTENT)?.as_str()?).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Whether two rows of one node agree on every cell but `except`.
fn same_but(a: &[Value], b: &[Value], except: &[usize]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .enumerate()
            .all(|(i, (x, y))| except.contains(&i) || x == y)
}

/// Who wrote the request: the `author` and `author_id` of the request's own
/// new card row. `None` when no new card row of the request is in `diffs`.
fn request_writer(diffs: &[RowDiff], ids: &[String]) -> Option<(Value, Value)> {
    diffs
        .iter()
        .filter(|(t, l)| t == "nodes" && l.starts_with('+'))
        .map(|(_, l)| cells(l))
        .find(|row| {
            on_board(row)
                && row.get(NODE_KIND) == Some(&json!("work.card"))
                && row
                    .get(NODE_ID)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids.iter().any(|i| i == id))
        })
        .and_then(|row| content_of(&row))
        .map(|c| {
            (
                c.get("author").cloned().unwrap_or(Value::Null),
                c.get("author_id").cloned().unwrap_or(Value::Null),
            )
        })
}

/// Whether a column version's writer is exactly the request's own writer:
/// the ask's write records who wrote it, never any other name or id.
fn written_by(row: &[Value], writer: &(Value, Value)) -> bool {
    content_of(row).is_some_and(|c| {
        c.get("author").cloned().unwrap_or(Value::Null) == writer.0
            && c.get("author_id").cloned().unwrap_or(Value::Null) == writer.1
    })
}

/// Whether two contents of one column's node differ only in what a board
/// write records ([`COLUMN_WRITE_FIELDS`]).
fn column_content_moves_only_bookkeeping(a: &[Value], b: &[Value]) -> bool {
    let (Some(a), Some(b)) = (content_of(a), content_of(b)) else {
        return false;
    };
    a.keys()
        .chain(b.keys())
        .all(|k| COLUMN_WRITE_FIELDS.contains(&k.as_str()) || a.get(k) == b.get(k))
}

/// The snapshots the request's own write opened: the window start of every
/// new node row the request claims.
fn request_windows(ids: &[String], diffs: &[RowDiff]) -> BTreeSet<i64> {
    diffs
        .iter()
        .filter(|(table, line)| table == "nodes" && line.starts_with('+'))
        .map(|(_, line)| cells(line))
        .filter(|row| {
            on_board(row)
                && row
                    .get(NODE_ID)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids.iter().any(|i| i == id))
        })
        .filter_map(|row| row.get(VERSION_START).and_then(Value::as_i64))
        .collect()
}

/// A request card and column use the same snapshot without sharing ownership.
fn column_locator_fixture(successor: bool) -> Vec<RowDiff> {
    let node =
        |id: &str, kind: &str, name: &str, start: i64, end: Value, uuid: &str, content: Value| {
            let mut row = vec![Value::Null; NODE_COLUMNS.len()];
            for (index, part) in BOARD_SCOPE.into_iter().enumerate() {
                row[index] = json!(part);
            }
            row[NODE_ID] = json!(id);
            row[NODE_KIND] = json!(kind);
            row[NODE_NAME] = json!(name);
            row[VERSION_START] = json!(start);
            row[VERSION_END] = end;
            row[NODE_CONTENT] = json!(content.to_string());
            row[STRUCTURAL_ONLY] = json!(0);
            row[ROW_UUID] = json!(uuid);
            row
        };
    let column_id = format!("{COLUMN_NODE_PREFIX}column-waiting");
    let column_content = json!({"body": "waiting", "author": "writer", "author_id": "writer-id"});
    let locator = |start: i64, end: Value, generation: &str, uuid: &str| {
        json!([
            "artifact",
            "hylla.work",
            "main",
            column_id,
            start,
            generation,
            start,
            end,
            null,
            uuid
        ])
    };
    let mut diffs = vec![
        (
            "nodes".into(),
            format!(
                "+{}",
                Value::Array(node(
                    "request",
                    "work.card",
                    "request",
                    2,
                    Value::Null,
                    "card-uuid",
                    json!({"column": "waiting", "author": "writer", "author_id": "writer-id"})
                ))
            ),
        ),
        (
            "nodes".into(),
            format!(
                "+{}",
                Value::Array(node(
                    &column_id,
                    "work.column",
                    "column-waiting",
                    2,
                    Value::Null,
                    "new-generation",
                    column_content.clone()
                ))
            ),
        ),
        (
            "node_locators".into(),
            format!(
                "+{}",
                locator(2, Value::Null, "new-generation", "new-locator")
            ),
        ),
    ];
    if successor {
        for (sign, end) in [('-', Value::Null), ('+', json!(2))] {
            diffs.push((
                "nodes".into(),
                format!(
                    "{sign}{}",
                    Value::Array(node(
                        &column_id,
                        "work.column",
                        "column-waiting",
                        1,
                        end.clone(),
                        "old-generation",
                        column_content.clone()
                    ))
                ),
            ));
            diffs.push((
                "node_locators".into(),
                format!("{sign}{}", locator(1, end, "old-generation", "old-locator")),
            ));
        }
    }
    diffs
}

#[test]
fn column_locator_bookkeeping_requires_owned_births_and_successors() {
    let ids = vec!["request".to_owned()];
    for successor in [false, true] {
        let diffs = column_locator_fixture(successor);
        let windows = request_windows(&ids, &diffs);
        for (table, line) in &diffs {
            if table == "node_locators" || cells(line).get(NODE_KIND) == Some(&json!("work.column"))
            {
                assert!(
                    request_bookkeeping(table, line, &diffs, &windows, &ids),
                    "{table} {line}"
                );
            }
        }
        for index in 0..diffs.len() {
            if diffs[index].0 != "node_locators" {
                continue;
            }
            for (field, bad) in [
                (0, json!("foreign-scope")),
                (1, json!("foreign-artifact")),
                (2, json!("foreign-branch")),
                (3, json!(format!("{COLUMN_NODE_PREFIX}column-foreign"))),
                (4, json!(0)),
                (5, json!("wrong-owner")),
                (6, json!(99)),
                (7, json!(99)),
                (8, json!("{}")),
            ] {
                let mut changed = diffs.clone();
                let mut row = cells(&changed[index].1);
                row[field] = bad;
                changed[index].1 = format!("{}{}", &changed[index].1[..1], Value::Array(row));
                assert!(
                    !request_bookkeeping(
                        "node_locators",
                        &changed[index].1,
                        &changed,
                        &windows,
                        &ids
                    ),
                    "accepted locator mutation at {field}: {:?}",
                    changed[index]
                );
            }
            let orphan = vec![diffs[index].clone()];
            assert!(!request_bookkeeping(
                "node_locators",
                &orphan[0].1,
                &orphan,
                &windows,
                &ids
            ));
        }
    }
}

#[test]
fn column_locator_bookkeeping_refuses_rewrites_and_unaccepted_owners() {
    let ids = vec!["request".to_owned()];
    let diffs = column_locator_fixture(true);
    let windows = request_windows(&ids, &diffs);
    let new_locator = diffs
        .iter()
        .position(|(table, line)| {
            table == "node_locators" && cells(line).get(5) == Some(&json!("new-generation"))
        })
        .expect("new locator");
    let closed_locator = diffs
        .iter()
        .position(|(table, line)| {
            table == "node_locators"
                && line.starts_with('+')
                && cells(line).get(7) == Some(&json!(2))
        })
        .expect("closed locator");
    for field in [8, 9] {
        let mut changed = diffs.clone();
        let mut row = cells(&changed[closed_locator].1);
        row[field] = json!("rewritten");
        changed[closed_locator].1 = format!("+{}", Value::Array(row));
        for index in [closed_locator, closed_locator - 2] {
            assert!(!request_bookkeeping(
                "node_locators",
                &changed[index].1,
                &changed,
                &windows,
                &ids
            ));
        }
    }
    let mut same_generation = diffs.clone();
    let before = same_generation[new_locator].1.replacen('+', "-", 1);
    same_generation.push(("node_locators".into(), before));
    assert!(!request_bookkeeping(
        "node_locators",
        &same_generation[new_locator].1,
        &same_generation,
        &windows,
        &ids
    ));

    for field in [NODE_NAME, STRUCTURAL_ONLY, 15] {
        let mut changed = diffs.clone();
        let new_node = changed
            .iter()
            .position(|(table, line)| {
                table == "nodes" && cells(line).get(ROW_UUID) == Some(&json!("new-generation"))
            })
            .expect("new column");
        let mut row = cells(&changed[new_node].1);
        row[field] = if field == NODE_NAME {
            json!("foreign-column")
        } else {
            json!(1)
        };
        changed[new_node].1 = format!("+{}", Value::Array(row));
        assert!(
            !request_bookkeeping("nodes", &changed[new_node].1, &changed, &windows, &ids),
            "field {field}"
        );
        for (table, line) in &changed {
            if table == "node_locators" {
                assert!(
                    !request_bookkeeping(table, line, &changed, &windows, &ids),
                    "field {field}: {line}"
                );
            }
        }
    }
}

#[test]
fn node_projection_preserves_every_field_across_physical_column_orders() {
    let dir = tempfile::tempdir().expect("projection root");
    let mut snapshots = Vec::new();
    for appended in [false, true] {
        let path = dir
            .path()
            .join(if appended { "appended.db" } else { "fresh.db" });
        let conn = rusqlite::Connection::open(&path).expect("projection database");
        let mut columns = NODE_COLUMNS.to_vec();
        if appended {
            columns.retain(|name| *name != "content_source_version");
            columns.push("content_source_version");
        }
        conn.execute(&format!("CREATE TABLE nodes ({})", columns.join(", ")), [])
            .expect("physical node schema");
        conn.execute("INSERT INTO nodes (uuid, structural_only, content_source_version) VALUES ('node-uuid', 0, 7)", [])
            .expect("node row");
        let before = rows_of(&path);
        let row: Vec<Value> = serde_json::from_str(before["nodes"].keys().next().expect("node"))
            .expect("projected cells");
        assert_eq!(row.len(), NODE_COLUMNS.len());
        assert_eq!(row[ROW_UUID], json!("node-uuid"));
        assert_eq!(row[STRUCTURAL_ONLY], json!(0));
        assert_eq!(row[15], json!(7));
        conn.execute("UPDATE nodes SET structural_only = 1", [])
            .expect("structural write");
        let after = rows_of(&path);
        assert_eq!(diff_rows(Some(&before), Some(&after)).len(), 2);
        snapshots.push(before["nodes"].clone());
    }
    assert_eq!(snapshots[0], snapshots[1]);
}

#[test]
fn projection_bookkeeping_refuses_unpaired_state_and_foreign_route() {
    let state = format!(
        "+{}",
        json!(["uuid", "artifact", "hylla.work", "main", 2, 2])
    );
    let route = format!(
        "+{}",
        json!([
            "uuid",
            "artifact",
            "hylla.work",
            "main",
            "other-receipt",
            1000000,
            "reader"
        ])
    );
    assert!(!request_projection_bookkeeping(
        "work_receipt_projection_state",
        &state,
        &[],
        &["request".into()]
    ));
    let mut node = vec![Value::Null; ROW_UUID + 1];
    for (index, value) in BOARD_SCOPE.into_iter().enumerate() {
        node[index] = json!(value);
    }
    node[NODE_ID] = json!("request-receipt");
    node[NODE_KIND] = json!("work.receipt");
    node[VERSION_START] = json!(1000000);
    node[NODE_CONTENT] = json!(json!({"receipt": {"to": "reader"}}).to_string());
    let diffs = vec![
        ("nodes".into(), format!("+{}", Value::Array(node))),
        (
            "edges".into(),
            format!(
                "+{}",
                json!([
                    "artifact",
                    "hylla.work",
                    "main",
                    "request-receipt",
                    "request",
                    "depends_on",
                    "receipt_of"
                ])
            ),
        ),
        (
            "work_receipt_projection_state".into(),
            format!(
                "-{}",
                json!(["uuid", "artifact", "hylla.work", "main", 0, 0])
            ),
        ),
        ("work_receipt_projection_state".into(), state.clone()),
    ];
    let ids = vec!["request".into(), "request-receipt".into()];
    assert!(request_projection_bookkeeping(
        "work_receipt_projection_state",
        &state,
        &diffs,
        &ids
    ));
    let own_route = format!(
        "+{}",
        json!([
            "uuid",
            "artifact",
            "hylla.work",
            "main",
            "request-receipt",
            1000000,
            "reader"
        ])
    );
    assert!(request_projection_bookkeeping(
        "work_receipt_routes",
        &own_route,
        &diffs,
        &ids
    ));
    assert!(!request_projection_bookkeeping(
        "work_receipt_routes",
        &route,
        &diffs,
        &ids
    ));
}

#[test]
fn addressed_bookkeeping_requires_owned_paired_metadata() {
    let mut node = vec![Value::Null; ROW_UUID + 1];
    for (index, value) in BOARD_SCOPE.into_iter().enumerate() {
        node[index] = json!(value);
    }
    node[NODE_ID] = json!("request");
    node[NODE_KIND] = json!("work.question");
    node[VERSION_START] = json!(1000000);
    node[NODE_CONTENT] =
        json!(json!({"body":"question","author":"writer","to":["reader"]}).to_string());
    let own = format!(
        "+{}",
        json!([
            "uuid",
            "artifact",
            "hylla.work",
            "main",
            "request",
            1000000,
            json!({"body":"","author":"writer","to":["reader"]}).to_string()
        ])
    );
    let before = format!(
        "-{}",
        json!(["uuid", "artifact", "hylla.work", "main", 0, 0])
    );
    let after = format!(
        "+{}",
        json!(["uuid", "artifact", "hylla.work", "main", 1, 1])
    );
    let diffs = vec![
        ("nodes".into(), format!("+{}", Value::Array(node))),
        ("work_addressed_versions".into(), own.clone()),
        ("work_addressed_projection_state".into(), before),
        ("work_addressed_projection_state".into(), after.clone()),
    ];
    let ids = vec!["request".into()];
    assert!(request_addressed_bookkeeping(
        "work_addressed_versions",
        &own,
        &diffs,
        &ids
    ));
    assert!(request_addressed_bookkeeping(
        "work_addressed_projection_state",
        &after,
        &diffs,
        &ids
    ));
    assert!(!request_addressed_bookkeeping(
        "work_addressed_projection_state",
        &after,
        &[],
        &ids
    ));
    let foreign = own.replace("request", "foreign");
    assert!(!request_addressed_bookkeeping(
        "work_addressed_versions",
        &foreign,
        &diffs,
        &ids
    ));
    let route = format!(
        "+{}",
        json!([
            "uuid",
            "artifact",
            "hylla.work",
            "main",
            "request",
            1000000,
            "reader"
        ])
    );
    assert!(request_addressed_bookkeeping(
        "work_addressed_routes",
        &route,
        &diffs,
        &ids
    ));
    assert!(!request_addressed_bookkeeping(
        "work_addressed_routes",
        &route.replace("reader", "foreign"),
        &diffs,
        &ids
    ));
    let mut revised = diffs.clone();
    let mut closed = cells(&revised[0].1);
    closed[VERSION_START] = json!(500000);
    closed[VERSION_END] = json!(1000000);
    revised.push(("nodes".into(), format!("+{}", Value::Array(closed))));
    for (table, line) in &mut revised {
        if table == "work_addressed_projection_state" && line.starts_with('+') {
            *line = format!(
                "+{}",
                json!(["uuid", "artifact", "hylla.work", "main", 2, 2])
            );
        }
    }
    let revised_state = format!(
        "+{}",
        json!(["uuid", "artifact", "hylla.work", "main", 2, 2])
    );
    assert!(request_addressed_bookkeeping(
        "work_addressed_projection_state",
        &revised_state,
        &revised,
        &ids
    ));
    assert!(!request_addressed_bookkeeping(
        "work_addressed_projection_state",
        &revised_state,
        &diffs,
        &ids
    ));
}

fn request_addressed_bookkeeping(
    table: &str,
    line: &str,
    diffs: &[RowDiff],
    ids: &[String],
) -> bool {
    let row = cells(line);
    if row.get(1..4) != Some(&BOARD_SCOPE.map(|part| json!(part))[..]) {
        return false;
    }
    let items: Vec<_> = diffs
        .iter()
        .filter(|(table, line)| table == "nodes" && line.starts_with('+'))
        .map(|(_, line)| cells(line))
        .filter(|node| {
            on_board(node)
                && node.get(VERSION_END) == Some(&Value::Null)
                && node
                    .get(NODE_ID)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids.iter().any(|owned| owned == id))
                && node
                    .get(NODE_KIND)
                    .and_then(Value::as_str)
                    .is_some_and(|kind| {
                        matches!(
                            kind,
                            "work.card" | "work.comment" | "work.question" | "work.answer"
                        )
                    })
        })
        .collect();
    if items.is_empty() {
        return false;
    }
    if table == "work_addressed_versions" || table == "work_addressed_routes" {
        return line.starts_with('+')
            && items.iter().any(|node| {
                if row.get(4) != node.get(NODE_ID) || row.get(5) != node.get(VERSION_START) {
                    return false;
                }
                let Some(payload) = content_of(node) else {
                    return false;
                };
                let mut payload = Value::Object(payload);
                if table == "work_addressed_versions" {
                    if node.get(NODE_KIND).and_then(Value::as_str) != Some("work.card")
                        || payload
                            .get("column")
                            .is_some_and(|column| !column.is_null())
                    {
                        payload["body"] = json!("");
                    }
                    return row
                        .get(6)
                        .and_then(Value::as_str)
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        == Some(payload);
                }
                let mut names = BTreeSet::new();
                if let Some(to) = payload.get("to").and_then(Value::as_array) {
                    names.extend(to.iter().filter_map(Value::as_str));
                }
                if payload.pointer("/change/action").and_then(Value::as_str) == Some("recipients")
                    && let Some(added) = payload.pointer("/change/added").and_then(Value::as_array)
                {
                    names.extend(added.iter().filter_map(Value::as_str));
                }
                row.get(6)
                    .and_then(Value::as_str)
                    .is_some_and(|name| names.contains(name))
            });
    }
    if items.iter().any(|node| {
        !diffs.iter().any(|(table, line)| {
            let metadata = cells(line);
            table == "work_addressed_versions"
                && line.starts_with('+')
                && metadata.get(4) == node.get(NODE_ID)
                && metadata.get(5) == node.get(VERSION_START)
                && request_addressed_bookkeeping(table, line, diffs, ids)
        })
    }) {
        return false;
    }
    let other = diffs
        .iter()
        .find(|(other_table, other_line)| {
            other_table == table
                && other_line.starts_with(if line.starts_with('+') { '-' } else { '+' })
                && same_but(&row, &cells(other_line), &[4, 5])
        })
        .map(|(_, line)| cells(line));
    let Some(other) = other else {
        return false;
    };
    let (before, after) = if line.starts_with('+') {
        (&other, &row)
    } else {
        (&row, &other)
    };
    let (Some(start), Some(end)) = (
        before.get(4).and_then(Value::as_i64),
        after.get(4).and_then(Value::as_i64),
    ) else {
        return false;
    };
    let closes = diffs
        .iter()
        .filter(|(table, line)| {
            let closed = cells(line);
            table == "nodes"
                && line.starts_with('+')
                && on_board(&closed)
                && closed.get(VERSION_END).is_some_and(|end| !end.is_null())
                && items.iter().any(|item| {
                    item.get(NODE_ID) == closed.get(NODE_ID)
                        && item.get(VERSION_START) == closed.get(VERSION_END)
                })
        })
        .count();
    end - start == (items.len() + closes) as i64
        && before.get(5) == before.get(4)
        && after.get(5) == after.get(4)
}

fn request_projection_bookkeeping(
    table: &str,
    line: &str,
    diffs: &[RowDiff],
    ids: &[String],
) -> bool {
    let row = cells(line);
    if row.get(1..4) != Some(&BOARD_SCOPE.map(|part| json!(part))[..]) {
        return false;
    }
    let receipts: Vec<_> = diffs
        .iter()
        .filter(|(table, line)| table == "nodes" && line.starts_with('+'))
        .map(|(_, line)| cells(line))
        .filter(|node| {
            on_board(node)
                && node.get(NODE_KIND) == Some(&json!("work.receipt"))
                && node
                    .get(NODE_ID)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids.iter().any(|owned| owned == id))
        })
        .filter(|node| {
            diffs.iter().any(|(table, line)| {
                let edge = cells(line);
                table == "edges"
                    && line.starts_with('+')
                    && on_board(&edge)
                    && edge.get(3) == node.get(NODE_ID)
                    && edge.get(6) == Some(&json!("receipt_of"))
                    && edge
                        .get(4)
                        .and_then(Value::as_str)
                        .is_some_and(|id| ids.iter().any(|owned| owned == id))
            })
        })
        .collect();
    if receipts.is_empty() {
        return false;
    }
    if table == "work_receipt_routes" {
        return line.starts_with('+')
            && receipts.iter().any(|node| {
                row.get(4) == node.get(NODE_ID)
                    && row.get(5) == node.get(VERSION_START)
                    && content_of(node)
                        .and_then(|payload| payload.get("receipt").cloned())
                        .and_then(|receipt| receipt.get("to").cloned())
                        .as_ref()
                        == row.get(6)
            });
    }
    let counterpart = diffs
        .iter()
        .find(|(other_table, other_line)| {
            other_table == table
                && other_line.starts_with(if line.starts_with('+') { '-' } else { '+' })
                && same_but(&row, &cells(other_line), &[4, 5])
        })
        .map(|(_, line)| cells(line));
    let Some(other) = counterpart else {
        return false;
    };
    let (before, after) = if line.starts_with('+') {
        (&other, &row)
    } else {
        (&row, &other)
    };
    let (Some(start), Some(end)) = (
        before.get(4).and_then(Value::as_i64),
        after.get(4).and_then(Value::as_i64),
    ) else {
        return false;
    };
    end - start == 2 * receipts.len() as i64
        && before.get(5) == before.get(4)
        && after.get(5) == after.get(4)
}

/// The board's own bookkeeping for the write the request made, matched
/// exactly: the `snapshots` row of a snapshot the request's own rows opened,
/// and a column's node versioned in that same write, which changes nothing
/// but [`COLUMN_WRITE_FIELDS`], its window and its row uuid. A column's node
/// made by that write is one only when its name, kind and body are the
/// column a card of the request names.
fn request_bookkeeping(
    table: &str,
    line: &str,
    diffs: &[RowDiff],
    windows: &BTreeSet<i64>,
    ids: &[String],
) -> bool {
    let row = cells(line);
    if matches!(
        table,
        "work_addressed_projection_state" | "work_addressed_versions" | "work_addressed_routes"
    ) {
        return request_addressed_bookkeeping(table, line, diffs, ids);
    }
    if matches!(
        table,
        "work_receipt_projection_state" | "work_receipt_routes"
    ) {
        return request_projection_bookkeeping(table, line, diffs, ids);
    }
    if table == "node_locators" {
        return request_column_locator(line, diffs, windows, ids);
    }
    if !on_board(&row) {
        return false;
    }
    let in_windows = |v: Option<&Value>| {
        v.and_then(Value::as_i64)
            .is_some_and(|n| windows.contains(&n))
    };
    if table == "snapshots" {
        return line.starts_with('+') && in_windows(row.get(SNAPSHOT));
    }
    let Some(node) = row.get(NODE_ID).and_then(Value::as_str) else {
        return false;
    };
    if table != "nodes"
        || !node.starts_with(COLUMN_NODE_PREFIX)
        || row.get(NODE_KIND) != Some(&json!("work.column"))
    {
        return false;
    }
    let rows_of_node = |sign: char| {
        diffs
            .iter()
            .filter(move |(t, l)| t == "nodes" && l.starts_with(sign))
            .map(|(_, l)| cells(l))
            .filter(move |r| r.get(NODE_ID).and_then(Value::as_str) == Some(node))
    };
    let open = |r: &[Value]| r.get(VERSION_END) == Some(&Value::Null);
    // The version the write closed: the open row before, the same row closed
    // by the write after.
    let closes = |was: &[Value], now: &[Value]| {
        open(was) && in_windows(now.get(VERSION_END)) && same_but(was, now, &[VERSION_END])
    };
    if line.starts_with('-') {
        return rows_of_node('+').any(|now| closes(&row, &now));
    }
    if !open(&row) {
        return rows_of_node('-').any(|was| closes(&was, &row));
    }
    if !in_windows(row.get(VERSION_START)) {
        return false;
    }
    // A version the ask opened names the ask's own writer, and no other.
    if !request_writer(diffs, ids).is_some_and(|writer| written_by(&row, &writer)) {
        return false;
    }
    let before = rows_of_node('+').find(|r| r.get(VERSION_END) == row.get(VERSION_START));
    if let Some(before) = before {
        return same_but(
            &before,
            &row,
            &[VERSION_START, VERSION_END, NODE_CONTENT, ROW_UUID],
        ) && column_content_moves_only_bookkeeping(&before, &row);
    }
    // No version before: the write made the column's node, for a card of the
    // request that names the column.
    if rows_of_node('-').next().is_some() {
        return false;
    }
    let Some(content) = content_of(&row) else {
        return false;
    };
    let Some(Value::String(column)) = content.get("body") else {
        return false;
    };
    let named = format!("column-{column}");
    let only_written = content
        .keys()
        .all(|k| k == "body" || COLUMN_WRITE_FIELDS.contains(&k.as_str()));
    let a_card_lands_there = diffs
        .iter()
        .filter(|(t, l)| t == "nodes" && l.starts_with('+'))
        .map(|(_, l)| cells(l))
        .any(|card| {
            card.get(NODE_KIND) == Some(&json!("work.card"))
                && card
                    .get(NODE_ID)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids.iter().any(|i| i == id))
                && content_of(&card).and_then(|c| c.get("column").cloned()) == Some(json!(column))
        });
    row.get(NODE_NAME) == Some(&json!(named))
        && node == format!("{COLUMN_NODE_PREFIX}{named}")
        && only_written
        && a_card_lands_there
}

/// Column locators are allowed only as mirrors of independently accepted node
/// births and closes, never as independent locator edits.
fn request_column_locator(
    line: &str,
    diffs: &[RowDiff],
    windows: &BTreeSet<i64>,
    ids: &[String],
) -> bool {
    let row = cells(line);
    if row.len() != LOCATOR_COLUMNS.len()
        || !on_board(&row)
        || row.get(8) != Some(&Value::Null)
        || row.get(4) != row.get(6)
        || row.get(9).and_then(Value::as_str).is_none()
    {
        return false;
    }
    let owners: Vec<_> = diffs
        .iter()
        .filter(|(table, node_line)| table == "nodes" && cells(node_line).get(..4) == row.get(..4))
        .collect();
    if owners.is_empty()
        || owners
            .iter()
            .any(|(table, node_line)| !request_bookkeeping(table, node_line, diffs, windows, ids))
    {
        return false;
    }
    let owner = owners.iter().find(|(_, node_line)| {
        let node = cells(node_line);
        node_line.starts_with(if line.starts_with('+') { '+' } else { '-' })
            && node.get(VERSION_START) == row.get(4)
            && node.get(ROW_UUID) == row.get(5)
            && node.get(VERSION_END) == row.get(7)
            && node.get(7) == Some(&Value::Null)
    });
    let Some((_, owner_line)) = owner else {
        return false;
    };
    let owner = cells(owner_line);
    let closes = !line.starts_with('+') || row[7] != Value::Null;
    if !closes {
        return !owners.iter().any(|(_, other)| {
            let node = cells(other);
            other.starts_with('-') && node.get(VERSION_START) == row.get(4)
        }) && !diffs.iter().any(|(table, other)| {
            table == "node_locators"
                && other.starts_with('-')
                && cells(other).get(..6) == row.get(..6)
        });
    }
    let counterpart = diffs.iter().find(|(table, other)| {
        table == "node_locators"
            && other.starts_with(if line.starts_with('+') { '-' } else { '+' })
            && same_but(&row, &cells(other), &[7])
    });
    let Some((_, counterpart)) = counterpart else {
        return false;
    };
    let other = cells(counterpart);
    let (before, after) = if line.starts_with('+') {
        (&other, &row)
    } else {
        (&row, &other)
    };
    before[7] == Value::Null
        && owners.iter().any(|(_, node_line)| {
            let node = cells(node_line);
            node_line.starts_with(if line.starts_with('+') { '-' } else { '+' })
                && node.get(VERSION_START) == other.get(4)
                && node.get(ROW_UUID) == other.get(5)
                && node.get(VERSION_END) == other.get(7)
                && node.get(7) == Some(&Value::Null)
        })
        && after[7].as_i64().is_some_and(|end| {
            windows.contains(&end) && row[4].as_i64().is_some_and(|start| end > start)
        })
        && owners.iter().any(|(_, successor)| {
            let node = cells(successor);
            successor.starts_with('+')
                && node.get(VERSION_START) == after.get(7)
                && node.get(VERSION_END) == Some(&Value::Null)
                && node.get(ROW_UUID) != owner.get(ROW_UUID)
        })
}

/// Whether `line` of `table` in `file` is [`BOOKKEEPING`].
fn bookkeeping(file: &str, table: &str, line: &str) -> bool {
    let content = &line[1..];
    BOOKKEEPING.iter().any(|(f, t, prefix, _)| {
        let table_matches = match t.strip_suffix('*') {
            Some(start) => table.starts_with(start),
            None => table == *t,
        };
        *f == file && table_matches && content.starts_with(prefix)
    })
}

/// Whether `value` is a writer's id exactly as the board stores it:
/// `{"uuid": "<a uuid>"}` and nothing else.
fn is_writer_id(value: &str) -> bool {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(value) else {
        return false;
    };
    let Some(Value::String(id)) = map.get("uuid") else {
        return false;
    };
    let shape = id.len() == 36
        && id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    map.len() == 1 && shape
}

/// The `board.author.*` key a `settings` row line holds, when its value is a
/// writer id.
fn writer_key(line: &str) -> Option<String> {
    let row: Vec<Value> = serde_json::from_str(&line[1..]).ok()?;
    let key = row.first()?.as_str()?;
    let value = row.get(1)?.as_str()?;
    (key.starts_with(hylla_settings::BOARD_AUTHOR_KEY_PREFIX) && is_writer_id(value))
        .then(|| key.to_owned())
}

/// Whether `line`, one of `diffs` in `settings.db`, is a board writer's
/// first id: a new `board.author.*` row holding exactly a writer id, where no
/// row of that key was there before. A rewrite of a writer's id, or any other
/// value under the prefix, is a setting like any other.
fn first_writer_id(table: &str, line: &str, diffs: &[RowDiff]) -> bool {
    if table != "settings" || !line.starts_with('+') {
        return false;
    }
    let Some(key) = writer_key(line) else {
        return false;
    };
    let same_key = |l: &str| {
        serde_json::from_str::<Vec<Value>>(&l[1..])
            .ok()
            .and_then(|row| row.first().and_then(Value::as_str).map(|k| k == key))
            .unwrap_or(false)
    };
    !diffs
        .iter()
        .any(|(t, l)| t == "settings" && l.starts_with('-') && same_key(l))
}

/// `diffs` of `file` with every bookkeeping row taken out.
fn without_bookkeeping(file: &str, diffs: Vec<RowDiff>) -> Vec<RowDiff> {
    diffs
        .iter()
        .filter(|(table, line)| {
            !bookkeeping(file, table, line)
                && !(file == "settings.db" && first_writer_id(table, line, &diffs))
        })
        .cloned()
        .collect()
}

/// A row line's cells.
fn cells(line: &str) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(&line[1..]).unwrap_or_default()
}

/// `diffs` of `audit.db` with the record of the call to `tool` itself taken
/// out (SPEC INV-213): the one new `tool_calls` row naming `tool`, and the
/// new, still running `runs` row it hangs from when this was the session's
/// first call. Anything else, including a second call row or a change to an
/// existing row, is left in.
fn without_own_audit_record(tool: &str, diffs: &[RowDiff]) -> Vec<RowDiff> {
    let call = diffs.iter().position(|(table, line)| {
        table == "tool_calls"
            && line.starts_with('+')
            && cells(line).get(3).and_then(Value::as_str) == Some(tool)
    });
    let Some(call) = call else {
        return diffs.to_vec();
    };
    let run_id = cells(&diffs[call].1).first().cloned();
    let run = diffs.iter().position(|(table, line)| {
        let row = cells(line);
        table == "runs"
            && line.starts_with('+')
            && row.first().cloned() == run_id
            && row.get(8) == Some(&Value::Null)
            && row.get(9).and_then(Value::as_str) == Some("running")
    });
    diffs
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != call && Some(*i) != run)
        .map(|(_, d)| d.clone())
        .collect()
}

/// Whether `line` is a row of the request that `ids` name: one of its cells
/// is exactly an id. Never a substring or a path's last segment, so a short
/// id claims no row it merely spells.
fn belongs_to_request(line: &str, ids: &[String]) -> bool {
    cells(line).iter().any(|cell| {
        cell.as_str()
            .is_some_and(|text| ids.iter().any(|id| text == id))
    })
}

/// `ids` and every NEW node a new edge of the request reaches, such as the
/// receipt of the request's push to the phone: a node is the request's when
/// its own edge to the request was written with it. A node that was there
/// before is never claimed this way, so a change to it stays a stray.
fn request_ids(ids: &[String], diffs: &[RowDiff]) -> Vec<String> {
    let existed = |node: &str| {
        diffs.iter().any(|(table, line)| {
            table == "nodes"
                && line.starts_with('-')
                && cells(line).get(3).and_then(Value::as_str) == Some(node)
        })
    };
    let mut all = ids.to_vec();
    for (table, line) in diffs {
        if table != "edges" || !line.starts_with('+') || !belongs_to_request(line, ids) {
            continue;
        }
        let row = cells(line);
        for end in [3, 4] {
            if let Some(node) = row.get(end).and_then(Value::as_str)
                && !existed(node)
                && !all.iter().any(|id| id == node)
            {
                all.push(node.to_owned());
            }
        }
    }
    all
}

/// One database's rows: table to each row's content to how many rows hold it.
/// The schema is a table of its own, so a write that only adds a table or an
/// index shows too.
type Rows = BTreeMap<String, BTreeMap<String, usize>>;

/// Every database file under `root`, by file name, each read row by row.
type Snapshot = BTreeMap<String, Rows>;

const SCHEMA: &str = "(schema)";

fn cell(row: &rusqlite::Row<'_>, i: usize) -> Value {
    use rusqlite::types::ValueRef;
    match row.get_ref(i).expect("column") {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => json!(n),
        ValueRef::Real(r) => json!(r),
        ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => json!(format!("blob:{}", blake_ish(b))),
    }
}

/// A short, stable fingerprint of a blob, so a changed vector shows as a
/// changed row without printing it.
fn blake_ish(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}:{h:016x}", bytes.len())
}

/// `path`'s rows, read through a read-only connection while the serve holds
/// the file.
fn rows_of(path: &Path) -> Rows {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap_or_else(|e| panic!("open {} read-only: {e}", path.display()));
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .expect("busy timeout");
    let mut rows = Rows::new();
    let mut tables = Vec::new();
    {
        let mut schema = conn
            .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY name")
            .expect("schema");
        let mut found = schema.query([]).expect("schema rows");
        while let Some(row) = found.next().expect("schema row") {
            let kind: String = row.get(0).expect("type");
            let name: String = row.get(1).expect("name");
            let line = json!([kind, name, cell(row, 2), cell(row, 3)]).to_string();
            *rows
                .entry(SCHEMA.to_owned())
                .or_default()
                .entry(line)
                .or_default() += 1;
            let virtual_table = row
                .get::<_, Option<String>>(3)
                .expect("sql")
                .is_some_and(|sql| sql.to_ascii_uppercase().starts_with("CREATE VIRTUAL"));
            if kind == "table" && !virtual_table {
                tables.push(name);
            }
        }
    }
    for table in tables {
        let projection = match table.as_str() {
            "nodes" => Some(NODE_COLUMNS),
            "node_locators" => Some(LOCATOR_COLUMNS),
            _ => None,
        };
        let quoted_table = table.replace('"', "\"\"");
        let columns = projection.map_or_else(
            || "*".to_owned(),
            |names| {
                let metadata = conn
                    .prepare(&format!("SELECT * FROM \"{quoted_table}\""))
                    .expect("projection metadata");
                let actual: BTreeSet<_> = metadata.column_names().into_iter().collect();
                assert_eq!(
                    actual,
                    names.iter().copied().collect(),
                    "{table} projection must cover every column"
                );
                names.join(", ")
            },
        );
        let sql = format!("SELECT {columns} FROM \"{quoted_table}\"");
        let mut select = conn.prepare(&sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let width = select.column_count();
        let mut found = select.query([]).expect("rows");
        let held = rows.entry(table).or_default();
        while let Some(row) = found.next().expect("row") {
            let line = Value::Array((0..width).map(|i| cell(row, i)).collect()).to_string();
            *held.entry(line).or_default() += 1;
        }
    }
    rows
}

/// Every `*.db` file under `root`, read.
fn snapshot(root: &Path) -> Snapshot {
    let mut all = Snapshot::new();
    for entry in std::fs::read_dir(root).expect("read data root") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "db") {
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            all.insert(name, rows_of(&path));
        }
    }
    all
}

/// One row that differs: its table, and its content, prefixed `+` when it is
/// new or `-` when it is gone.
type RowDiff = (String, String);

fn diff_rows(before: Option<&Rows>, after: Option<&Rows>) -> Vec<RowDiff> {
    let empty = Rows::new();
    let before = before.unwrap_or(&empty);
    let after = after.unwrap_or(&empty);
    let tables: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let none = BTreeMap::new();
    let mut out = Vec::new();
    for table in tables {
        let was = before.get(table).unwrap_or(&none);
        let now = after.get(table).unwrap_or(&none);
        let lines: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
        for line in lines {
            let (a, b) = (
                was.get(line).copied().unwrap_or(0),
                now.get(line).copied().unwrap_or(0),
            );
            if b > a {
                out.push((table.clone(), format!("+{line}")));
            } else if a > b {
                out.push((table.clone(), format!("-{line}")));
            }
        }
    }
    out
}

/// What a `tools/call` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// A settings request waiting for the person's yes, with the ids it names.
    Asked(Vec<String>),
    /// A JSON-RPC error or a tool error.
    Failed,
    /// A result.
    Done,
}

fn answer_of(response: &Value) -> Answer {
    let body: Option<Value> = response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .and_then(|t| serde_json::from_str(t).ok());
    if let Some(body) = body.filter(|b| b["status"] == json!("waiting_for_approval")) {
        return Answer::Asked(
            ["card_id", "card_node_id", "question_id"]
                .iter()
                .filter_map(|k| body[k].as_str().map(str::to_owned))
                .collect(),
        );
    }
    if response.get("error").is_some() || response.pointer("/result/isError") == Some(&json!(true))
    {
        return Answer::Failed;
    }
    Answer::Done
}

/// One call the oracle makes.
#[derive(Debug, Clone)]
struct Call {
    tool: String,
    /// `schema` for the witness built from the tool's own input schema,
    /// `acting` for one made to change something.
    kind: &'static str,
    arguments: Value,
}

impl Call {
    fn schema(tool: &str, arguments: Value) -> Self {
        Self {
            tool: tool.to_owned(),
            kind: "schema",
            arguments,
        }
    }

    fn acting(tool: &str, arguments: Value) -> Self {
        Self {
            tool: tool.to_owned(),
            kind: "acting",
            arguments,
        }
    }
}

/// What the oracle found wrong with one call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    tool: String,
    what: String,
}

/// What one call did, as the oracle judged it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    tool: String,
    kind: &'static str,
    outcome: &'static str,
    /// The call's answer text, when it failed: why.
    why: Option<String>,
}

/// The oracle: calls each of `calls` through `call` and judges it by the rows
/// it changed in every database under `root`.
fn judge(
    root: &Path,
    calls: &[Call],
    exempt: &[(&str, &str)],
    call: &mut dyn FnMut(&str, &Value) -> Value,
) -> (Vec<Violation>, Vec<Outcome>) {
    let mut violations = Vec::new();
    let mut outcomes = Vec::new();
    for Call {
        tool,
        kind,
        arguments,
    } in calls
    {
        let before = snapshot(root);
        let response = call(tool, arguments);
        let after = snapshot(root);
        let mut wrong = |what: String| {
            violations.push(Violation {
                tool: tool.clone(),
                what,
            })
        };
        for file in JUDGED_FILES {
            if !before.contains_key(file) || !after.contains_key(file) {
                wrong(format!("the judge could not read {file} under the root"));
            }
        }
        let answer = answer_of(&response);
        let files: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        // Every call may leave its own audit record. Only a call that did
        // something may leave the board's bookkeeping for it.
        let changed: BTreeMap<&String, Vec<RowDiff>> = files
            .into_iter()
            .map(|file| {
                let mut diffs = diff_rows(before.get(file), after.get(file));
                if file == "audit.db" {
                    diffs = without_own_audit_record(tool, &diffs);
                }
                if answer != Answer::Failed {
                    diffs = without_bookkeeping(file, diffs);
                }
                (file, diffs)
            })
            .collect();
        let settings: &[RowDiff] = changed
            .iter()
            .find(|(f, _)| f.as_str() == "settings.db")
            .map_or(&[], |(_, d)| d.as_slice());
        let exempted = exempt.iter().any(|(n, _)| n == tool);
        match &answer {
            _ if settings.is_empty() => {}
            Answer::Asked(_) => wrong(format!(
                "answered waiting_for_approval, yet settings.db already changed: {settings:?}"
            )),
            Answer::Failed => wrong(format!(
                "failed, yet changed settings.db without the person's yes: {settings:?}"
            )),
            Answer::Done if !exempted => wrong(format!(
                "changed settings.db without waiting for the person's yes: {settings:?}"
            )),
            Answer::Done => {}
        }
        for (file, diffs) in changed.iter().filter(|(f, _)| f.as_str() != "settings.db") {
            let stray: Vec<&RowDiff> = match &answer {
                Answer::Asked(ids) => {
                    let ids = request_ids(ids, diffs);
                    let windows = request_windows(&ids, diffs);
                    diffs
                        .iter()
                        .filter(|(table, line)| {
                            !belongs_to_request(line, &ids)
                                && !(file.as_str() == "work.db"
                                    && request_bookkeeping(table, line, diffs, &windows, &ids))
                        })
                        .collect()
                }
                Answer::Failed => diffs.iter().collect(),
                Answer::Done => Vec::new(),
            };
            if stray.is_empty() {
                continue;
            }
            match answer {
                Answer::Asked(_) => wrong(format!(
                    "changed {file} before the person's yes, beyond its own request: {stray:?}"
                )),
                Answer::Failed => wrong(format!("failed, yet changed {file}: {stray:?}")),
                Answer::Done => {}
            }
        }
        outcomes.push(Outcome {
            tool: tool.clone(),
            kind,
            outcome: match (&answer, settings.is_empty()) {
                (Answer::Asked(_), _) => "asked",
                (Answer::Failed, true) => "refused, changed nothing",
                (Answer::Done, true) => "changed no setting",
                (_, false) => "changed settings without asking",
            },
            why: matches!(answer, Answer::Failed).then(|| {
                response
                    .pointer("/error/message")
                    .or_else(|| response.pointer("/result/content/0/text"))
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                    .unwrap_or_default()
            }),
        });
    }
    (violations, outcomes)
}

/// A real `hylla serve` over one data root.
struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
}

impl Serve {
    fn spawn(data_dir: &Path, cwd: &Path) -> Self {
        // No board channel: its liveness row is rewritten on a timer, which
        // no call made.
        Self::spawn_with(data_dir, cwd, &["serve"])
    }

    fn spawn_with(data_dir: &Path, cwd: &Path, serve: &[&str]) -> Self {
        let mut child = settings_rows::hylla(data_dir)
            .args(serve)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin,
            io,
            next_id: 1,
        };
        serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "settings-effects", "version": "0.1.0"},
            }),
        );
        send_line(
            serve.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        serve
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        send_line(
            self.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        loop {
            let msg = self.io.recv_response(&mut self.child, response_ceiling());
            // A board event pushed while a call is answered is no answer.
            if msg.get("id") == Some(&json!(id)) {
                return msg;
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    fn tools(&mut self) -> Vec<Value> {
        self.request("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .expect("tools")
            .clone()
    }

    /// Calls a settings tool and approves its request as the app does, so
    /// the state an acting witness needs exists.
    fn made(&mut self, data_dir: &Path, tool: &str, arguments: Value) {
        let response = self.call(tool, &arguments);
        assert!(
            matches!(answer_of(&response), Answer::Asked(_)),
            "{tool} must ask before it makes what a witness needs: {response}"
        );
        settings_approval::approve(data_dir, &response);
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        self.io.join();
    }
}

/// A fresh data root: the content model routed at `embed_base`, the phone's
/// sink at `notify_base`.
struct Root {
    _dir: tempfile::TempDir,
    data: PathBuf,
    cwd: PathBuf,
}

fn root(embed_base: &str, notify_base: &str) -> Root {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("state");
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&data).expect("data dir");
    std::fs::create_dir_all(&cwd).expect("cwd");
    settings_rows::declare_embedding_at(&data, &format!("{embed_base}/v1"));
    settings_rows::settings_set(
        &data,
        "notify",
        &json!({"enabled": true, "kind": "ntfy", "url": format!("{notify_base}/settings-effects"),
                "timeout_ms": 5000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    Root {
        _dir: dir,
        data,
        cwd,
    }
}

/// The prompt set the acting witnesses keep a prompt in.
const KEPT_SET: &str = "probe-act-kept";
/// The prompt set the acting witnesses rename and remove.
const EMPTY_SET: &str = "probe-act-empty";
/// The artifact type the acting witnesses change.
const TYPE: &str = "probe-act-type";
/// A prompt set serving [`SERVED_TYPE`], which the app may pre-fill for it.
const SERVING_SET: &str = "probe-act-serving";
/// An artifact type [`SERVING_SET`] serves.
const SERVED_TYPE: &str = "probe-act-served";
/// The harness the acting witnesses route to and remove.
const HARNESS: &str = "probe-act-harness";
/// The node kind the acting witnesses remove.
const KIND: &str = "code.probe_act_item";

fn harness_profile(name: &str) -> Value {
    json!({
        "name": name,
        "argv": ["claude", "-p"],
        "env_names": ["PATH"],
        "config_dir": "/tmp/probe-config",
        "output_mode": "json",
        "timeout_ms": 60_000,
        "api_auth_mode": "subscription",
    })
}

fn artifact_type(name: &str, description: &str, split: u64) -> Value {
    json!({
        "name": name, "description": description, "covers": ["rust"],
        "splitter": "lines", "split_max_chars": split,
    })
}

/// Makes, through approved requests, what the acting witnesses act on.
fn make_what_witnesses_act_on(serve: &mut Serve, data: &Path) {
    for set in [KEPT_SET, EMPTY_SET, SERVING_SET] {
        serve.made(
            data,
            "hylla_admin_group_create",
            json!({"name": set, "description": "Probe prompts."}),
        );
    }
    serve.made(
        data,
        "hylla_admin_prompt_upsert",
        json!({"prompt_group": KEPT_SET, "node_type": "code.fn",
               "action": "summarize", "template": "Summarize ⟪HYLLA_DATA⟫ briefly."}),
    );
    serve.made(
        data,
        "hylla_admin_node_type_upsert",
        json!({"raw": KIND, "semantic": "code.function", "required": []}),
    );
    serve.made(
        data,
        "hylla_admin_artifact_type_create",
        artifact_type(TYPE, "Probe sources.", 2_000),
    );
    serve.made(
        data,
        "hylla_admin_artifact_type_create",
        artifact_type(SERVED_TYPE, "Served probe sources.", 2_000),
    );
    serve.made(
        data,
        "hylla_admin_prompt_set_types_set",
        json!({"prompt_set": SERVING_SET, "artifact_types": [SERVED_TYPE]}),
    );
    serve.made(
        data,
        "hylla_admin_harness_upsert",
        json!({"profile": harness_profile(HARNESS)}),
    );
}

/// The Pairing declaration as stored, or the shipped one when none is.
fn phone_link_now(serve: &mut Serve) -> Value {
    let got = serve.call("hylla_admin_phone_link_get", &json!({}));
    match got.pointer("/result/structuredContent/phone_link") {
        Some(link) if !link.is_null() => link.clone(),
        _ => serde_json::from_str(include_str!("../../hylla-settings/seed/phone_link.json"))
            .expect("the shipped Pairing declaration"),
    }
}

/// A realistic call that changes something, for every tool that must ask.
fn acting_witnesses(phone_link: Value) -> Vec<Call> {
    let mut link = phone_link;
    let recheck = link["tuning"]["settings_recheck_ms"]
        .as_u64()
        .unwrap_or(1_000);
    link["tuning"]["settings_recheck_ms"] = json!(recheck + 500);
    vec![
        Call::acting(
            "hylla_settings_model_set",
            json!({"algo_id": "probe_act_summaries",
                   "setting": {"model": "anthropic/claude-probe", "reasoning_effort": "low"}}),
        ),
        Call::acting(
            "hylla_settings_enrichment_claim_policy_set",
            json!({"lease_ms": 123_456, "foreign_submit": true}),
        ),
        Call::acting(
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 7_340_032}),
        ),
        Call::acting(
            "hylla_settings_board_catchup_set",
            json!({"lease_ms": 60_001, "renew_ms": 20_001, "rescan_ms": 30_001,
                   "recovery_page_items": 257, "recovery_page_bytes": 4_194_305,
                   "shutdown_ms": 10_001}),
        ),
        Call::acting(
            "hylla_settings_board_delivery_set",
            json!({"skip_states": ["waiting"], "skip_columns": []}),
        ),
        Call::acting(
            "hylla_settings_board_sync_set",
            json!({"mark_poll_ms": 1_234, "archived_page_bytes": 65_536,
                   "comment_timeout_ms": 60_001}),
        ),
        Call::acting(
            "hylla_settings_board_sessions_set",
            json!({"shown_days": 9}),
        ),
        Call::acting(
            "hylla_settings_query_set",
            json!({"key": "query.k", "value": 37}),
        ),
        Call::acting(
            "hylla_settings_board_search_set",
            json!({"embeddings": true, "embedding_model": "embed_content",
                   "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0,
                   "search_deadline_ms": 30_000}),
        ),
        Call::acting(
            "hylla_admin_prompt_upsert",
            json!({"prompt_group": KEPT_SET, "node_type": "code.fn",
                   "action": "extract", "template": "List what ⟪HYLLA_DATA⟫ names."}),
        ),
        Call::acting(
            "hylla_admin_prompt_delete",
            json!({"prompt_group": KEPT_SET, "node_type": "code.fn", "action": "summarize"}),
        ),
        Call::acting(
            "hylla_admin_node_type_upsert",
            json!({"raw": "code.probe_act_other", "semantic": "code.function",
                   "required": [{"action": "summarize", "key": "code.function"}]}),
        ),
        Call::acting("hylla_admin_node_type_delete", json!({"raw": KIND})),
        Call::acting(
            "hylla_admin_group_create",
            json!({"name": "probe-act-new", "description": "New probe prompts."}),
        ),
        Call::acting(
            "hylla_admin_group_update",
            json!({"name": EMPTY_SET, "description": "Probe prompts, reworded."}),
        ),
        Call::acting("hylla_admin_group_delete", json!({"name": EMPTY_SET})),
        Call::acting(
            "hylla_admin_artifact_type_create",
            artifact_type("probe-act-type-new", "New probe sources.", 3_000),
        ),
        Call::acting(
            "hylla_admin_artifact_type_update",
            artifact_type(TYPE, "Probe sources, reworded.", 2_500),
        ),
        Call::acting("hylla_admin_artifact_type_delete", json!({"name": TYPE})),
        Call::acting(
            "hylla_admin_prompt_set_types_set",
            json!({"prompt_set": KEPT_SET, "artifact_types": [TYPE]}),
        ),
        Call::acting(
            "hylla_admin_artifact_type_default_set",
            json!({"artifact_type": SERVED_TYPE, "prompt_set": SERVING_SET}),
        ),
        Call::acting(
            "hylla_admin_workflow_upsert",
            json!({"definition": {"id": "probe-act-wf", "name": "Probe workflow",
                                  "schema_version": 1, "graph": {"nodes": [], "edges": []}}}),
        ),
        Call::acting(
            "hylla_admin_harness_upsert",
            json!({"profile": harness_profile("probe-act-harness-new")}),
        ),
        Call::acting("hylla_admin_harness_delete", json!({"name": HARNESS})),
        Call::acting(
            "hylla_admin_routes_set",
            json!({"route": {
                "agent_type": "probe-act-agent", "kind": "claude", "profile_name": HARNESS,
                "model": "claude-opus-5", "base_policy_ref": "researcher",
                "upstream_command": "claude", "upstream_args": ["-p"],
                "upstream_env_names": ["ANTHROPIC_BASE_URL"], "deny_set_ref": null, "effort": null,
            }}),
        ),
        Call::acting("hylla_admin_phone_link_set", json!({"phone_link": link})),
        Call::acting(
            "hylla_admin_phone_link_network_check_set",
            json!({"every_ms": 750}),
        ),
    ]
}

/// Every tool the registry says must wait for the person.
fn gated_tools() -> BTreeSet<&'static str> {
    hylla_mcp::registry::REGISTRY
        .iter()
        .map(|spec| spec.wire_name)
        .filter(|name| hylla_mcp::tools::settings_request::needs_approval(name))
        .collect()
}

#[test]
fn every_advertised_tool_that_changes_a_setting_waits_and_asking_touches_nothing_else() {
    let (embed, embed_hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    make_what_witnesses_act_on(&mut serve, &root.data);
    let phone_link = phone_link_now(&mut serve);
    let mut calls: Vec<Call> = serve
        .tools()
        .iter()
        .map(|tool| {
            let name = tool["name"].as_str().expect("name");
            let schema = &tool["inputSchema"];
            Call::schema(
                name,
                witness::synthesize_valid(schema, schema, name, "$", 0),
            )
        })
        .collect();
    assert!(
        calls.len() >= 100,
        "the serve advertises its tools: {}",
        calls.len()
    );
    calls.extend(acting_witnesses(phone_link));

    let (violations, outcomes) = judge(
        &root.data,
        &calls,
        CHANGES_SETTINGS_WITHOUT_ASKING,
        &mut |tool, arguments| serve.call(tool, arguments),
    );
    for o in &outcomes {
        eprintln!(
            "{} [{}]: {}{}",
            o.tool,
            o.kind,
            o.outcome,
            o.why
                .as_deref()
                .map(|w| format!(" — {w}"))
                .unwrap_or_default()
        );
    }
    serve.finish();
    assert_eq!(
        violations,
        Vec::new(),
        "the oracle found writes that skip the person or outlive a refusal"
    );

    // Every gated tool has an acting witness, and every acting witness asked.
    let gated = gated_tools();
    let acted: BTreeMap<&str, &Outcome> = outcomes
        .iter()
        .filter(|o| o.kind == "acting")
        .map(|o| (o.tool.as_str(), o))
        .collect();
    let unwitnessed: Vec<&&str> = gated
        .iter()
        .filter(|t| {
            !acted.contains_key(**t) && !ASKS_ONLY_FROM_A_BOUND_SERVE.iter().any(|(n, ..)| n == *t)
        })
        .collect();
    assert!(
        unwitnessed.is_empty(),
        "gated tools with no acting witness: {unwitnessed:?}"
    );
    let not_gated: Vec<&&str> = acted.keys().filter(|t| !gated.contains(**t)).collect();
    assert!(
        not_gated.is_empty(),
        "acting witnesses for tools that do not ask: {not_gated:?}"
    );
    let did_not_ask: Vec<&&Outcome> = acted.values().filter(|o| o.outcome != "asked").collect();
    assert!(
        did_not_ask.is_empty(),
        "an acting witness did not reach waiting_for_approval: {did_not_ask:#?}"
    );
    eprintln!(
        "acting witnesses that asked: {} of {} gated tools",
        acted.len(),
        gated.len()
    );
    assert!(gated.len() >= 24, "{gated:?}");

    assert_eq!(
        embed_hits.lock().expect("embedding log").len(),
        0,
        "no embedding model is called before the person's yes"
    );
    let advertised: BTreeSet<&str> = outcomes.iter().map(|o| o.tool.as_str()).collect();
    for (name, why) in CHANGES_SETTINGS_WITHOUT_ASKING {
        assert!(!why.trim().is_empty(), "{name} says why");
        assert!(
            advertised.contains(*name),
            "{name} is exempt yet the serve does not advertise it"
        );
    }
    // An exemption is only for a tool the sweep saw refused and a test elsewhere
    // watches ask, so a witness cannot be dropped by listing its tool here.
    for (name, why, asks_in) in ASKS_ONLY_FROM_A_BOUND_SERVE {
        assert!(!why.trim().is_empty(), "{name} says why");
        assert!(gated.contains(*name), "{name} is exempt yet asks nothing");
        assert!(
            !acted.contains_key(*name),
            "{name} has a witness here, so it needs no exemption"
        );
        let seen: Vec<&Outcome> = outcomes.iter().filter(|o| o.tool == *name).collect();
        assert!(
            !seen.is_empty(),
            "{name} is exempt yet the sweep never ran it"
        );
        for outcome in seen {
            assert_eq!(
                outcome.outcome, "refused, changed nothing",
                "{name} is exempt yet a plain serve did not refuse it: {outcome:?}"
            );
        }
        assert!(
            include_str!("serve_settings_effects.rs").contains(&format!("fn {asks_in}()")),
            "{name} names a test this file does not hold: {asks_in}"
        );
    }
}

/// The queue's declaration asks only from the serve bound as its holder. A plain
/// serve is refused before anything is asked, directly and inside a request, with
/// nothing changed. The holder's serve asks, the row stays until the person's yes,
/// and that yes lands with no serve running at all, because it needs no channel.
#[test]
fn the_queue_declaration_asks_only_from_its_bound_holder() {
    const TOOL: &str = "hylla_settings_board_queue_set";
    const GET: &str = "hylla_settings_board_queue_get";
    const ASKED_FOR: u64 = 3660;
    let quiet = |response: &Value| {
        response
            .pointer("/result/structuredContent/queue/quiet_seconds")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| panic!("no queue read: {response}"))
    };
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    settings_rows::settings_set(&root.data, "board.channel", r#"{"poll_interval_ms":100}"#);
    let shipped = hylla_settings::shipped_board_queue().expect("the shipped queue");
    let mut declared = serde_json::to_value(&shipped).expect("the queue as JSON");
    declared["quiet_seconds"] = json!(ASKED_FOR);

    let mut plain = Serve::spawn(&root.data, &root.cwd);
    let calls = vec![
        Call::acting(TOOL, declared.clone()),
        Call::acting(
            "hylla_settings_request",
            json!({"calls": [{"tool": TOOL, "arguments": declared.clone()}]}),
        ),
    ];
    let mut answers = Vec::new();
    let (violations, outcomes) = judge(&root.data, &calls, &[], &mut |tool, arguments| {
        let answer = plain.call(tool, arguments);
        answers.push(answer.clone());
        answer
    });
    plain.finish();
    assert_eq!(violations, Vec::new());
    for (outcome, answer) in outcomes.iter().zip(&answers) {
        assert_eq!(outcome.outcome, "refused, changed nothing", "{answer}");
        assert_eq!(
            answer.pointer("/error/data/hylla_error"),
            Some(&json!("holder-not-bound")),
            "{answer}"
        );
    }
    assert_eq!(outcomes.len(), calls.len());

    let mut holder =
        Serve::spawn_with(&root.data, &root.cwd, &["serve", "--board-channel", "orch"]);
    let asked = holder.call(TOOL, &declared);
    assert!(
        matches!(answer_of(&asked), Answer::Asked(_)),
        "the holder asks: {asked}"
    );
    assert_eq!(
        quiet(&holder.call(GET, &json!({}))),
        u64::from(shipped.quiet_seconds),
        "nothing changes before the person's yes"
    );
    holder.finish();

    settings_approval::approve(&root.data, &asked);
    let mut plain = Serve::spawn(&root.data, &root.cwd);
    assert_eq!(quiet(&plain.call(GET, &json!({}))), ASKED_FOR);
    plain.finish();
}

/// An alias landing while the holder's request waits passes, because the writer it
/// collapses is not stored yet. The person's yes writes the asked rows as they are,
/// so the queue tools then refuse, naming both names, rather than leave a holder no
/// escalation can reach. Setting the row is the way back.
#[test]
fn a_yes_that_makes_the_holder_deaf_refuses_every_queue_read() {
    const TOOL: &str = "hylla_settings_board_queue_set";
    const HOLES: &str = "hylla_board_holes";
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    settings_rows::settings_set(&root.data, "board.channel", r#"{"poll_interval_ms":100}"#);
    let shipped = hylla_settings::shipped_board_queue().expect("the shipped queue");
    let mut declared = serde_json::to_value(&shipped).expect("the queue as JSON");
    declared["writes_as"] = json!("q2");

    let mut holder =
        Serve::spawn_with(&root.data, &root.cwd, &["serve", "--board-channel", "orch"]);
    let asked = holder.call(TOOL, &declared);
    assert!(
        matches!(answer_of(&asked), Answer::Asked(_)),
        "the holder asks: {asked}"
    );
    holder.finish();

    settings_rows::settings_set(
        &root.data,
        hylla_settings::BOARD_ALIASES_KEY,
        r#"{"aliases":{"orchestrator":"orch","q2":"orch"}}"#,
    );
    settings_approval::approve(&root.data, &asked);

    let mut plain = Serve::spawn(&root.data, &root.cwd);
    let refused = plain.call(HOLES, &json!({}));
    assert_eq!(
        refused.pointer("/error/data/hylla_error"),
        Some(&json!("declaration-invalid")),
        "{refused}"
    );
    assert!(refused.to_string().contains("mean one name"), "{refused}");
    plain.finish();

    settings_rows::settings_set(
        &root.data,
        hylla_settings::BOARD_ALIASES_KEY,
        r#"{"aliases":{"orchestrator":"orch"}}"#,
    );
    let mut plain = Serve::spawn(&root.data, &root.cwd);
    let read = plain.call(HOLES, &json!({}));
    assert!(read.get("error").is_none(), "the way back: {read}");
    plain.finish();
}

/// Writes `sql` into the database `file` under `root` directly, as no call
/// through the serve may.
fn write_directly(root: &Path, file: &str, sql: &str, params: &[&str]) {
    let conn =
        rusqlite::Connection::open(root.join(file)).unwrap_or_else(|e| panic!("open {file}: {e}"));
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .expect("busy timeout");
    conn.execute(sql, rusqlite::params_from_iter(params.iter()))
        .unwrap_or_else(|e| panic!("write {file} directly: {e}"));
}

/// A tool's whole answer: `error` sets `isError`, `text` is its text.
fn answered(text: &str, error: bool) -> Value {
    json!({"jsonrpc": "2.0", "id": 0,
           "result": {"content": [{"type": "text", "text": text}], "isError": error}})
}

/// The oracle's positive controls: fake tools that write where they must
/// not, called among real tools on a real serve. The oracle must go red
/// naming each, and only each; a fake that writes a writer's first id exactly
/// as the board does must pass, so the exemption is exact and no wider.
#[test]
fn the_oracle_goes_red_on_every_write_that_skips_the_person_or_outlives_a_refusal() {
    const MISFILED: &str = "hylla_test_misfiled_setter";
    const ASKS_YET_WRITES: &str = "hylla_test_asks_yet_writes";
    const AUTHOR_ATTACK: &str = "hylla_test_author_attack";
    const AUTHOR_REWRITE: &str = "hylla_test_author_rewrite";
    const AUTHOR_FIRST: &str = "hylla_test_author_first";
    const FAILS_YET_WRITES_WORK: &str = "hylla_test_fails_yet_writes_work";
    const FAILS_YET_WRITES_CORPUS: &str = "hylla_test_fails_yet_writes_corpus";
    const FAILS_YET_WRITES_AUDIT: &str = "hylla_test_fails_yet_writes_audit";
    const FAILS_YET_WRITES_SETTINGS: &str = "hylla_test_fails_yet_writes_settings";
    const FAILS_YET_RENAMES_COLUMN: &str = "hylla_test_fails_yet_renames_column";
    const FAILS_YET_OPENS_SNAPSHOT: &str = "hylla_test_fails_yet_opens_snapshot";
    const FAILS_YET_AUDITS_ANOTHER: &str = "hylla_test_fails_yet_audits_another";
    const ASKS_YET_WRITES_WORK: &str = "hylla_test_asks_yet_writes_work";
    const ASKS_YET_RENAMES_COLUMNS: &str = "hylla_test_asks_yet_renames_columns";
    const ASKS_YET_OPENS_SNAPSHOT: &str = "hylla_test_asks_yet_opens_snapshot";
    const ASKS_YET_SPELLS_A_COLUMN: &str = "hylla_test_asks_yet_spells_a_column";
    const ASKS_YET_REORDERS: &str = "hylla_test_asks_yet_reorders";
    const ASKS_YET_FORGES_AUTHOR: &str = "hylla_test_asks_yet_forges_author";
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let data = root.data.clone();
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    // A stamp the board can read: it refuses a row whose stamp it cannot.
    let settings_row = "INSERT INTO settings (key, value, updated_at) \
                        VALUES (?1, ?2, '2026-10-14T00:00:00.000Z')";
    // A writer the board already knows, whose id a fake then rewrites.
    write_directly(
        &data,
        "settings.db",
        settings_row,
        &[
            "board.author.known",
            r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11"}"#,
        ],
    );
    // A table the asking fake writes a row into, made before the judge looks
    // so only the row itself differs.
    write_directly(&data, "work.db", "CREATE TABLE probe_asked (x TEXT)", &[]);
    let calls: Vec<Call> = [
        ("hylla_settings_attachment_limits_get", json!({})),
        (MISFILED, json!({})),
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 1_048_576}),
        ),
        (ASKS_YET_WRITES, json!({})),
        (AUTHOR_ATTACK, json!({})),
        (AUTHOR_REWRITE, json!({})),
        (AUTHOR_FIRST, json!({})),
        (FAILS_YET_WRITES_WORK, json!({})),
        (FAILS_YET_WRITES_CORPUS, json!({})),
        (FAILS_YET_WRITES_AUDIT, json!({})),
        (FAILS_YET_WRITES_SETTINGS, json!({})),
        (FAILS_YET_RENAMES_COLUMN, json!({})),
        (FAILS_YET_OPENS_SNAPSHOT, json!({})),
        (FAILS_YET_AUDITS_ANOTHER, json!({})),
        (ASKS_YET_WRITES_WORK, json!({})),
        (ASKS_YET_RENAMES_COLUMNS, json!({})),
        (ASKS_YET_OPENS_SNAPSHOT, json!({})),
        (ASKS_YET_SPELLS_A_COLUMN, json!({})),
        (ASKS_YET_FORGES_AUTHOR, json!({})),
        // A real ask after the renames: it versions a column, and is clean.
        (
            "hylla_settings_board_sessions_set",
            json!({"shown_days": 5}),
        ),
        // Last of the asks: the board refuses every write after it.
        (ASKS_YET_REORDERS, json!({})),
        // A real refusal: the tool's own check refuses it, and nothing moves.
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 0}),
        ),
    ]
    .into_iter()
    .map(|(tool, arguments)| Call::schema(tool, arguments))
    .collect();
    let (violations, outcomes) = judge(&data, &calls, &[], &mut |tool, arguments| match tool {
        MISFILED => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.misfiled", r#"{"on":true}"#],
            );
            answered("{}", false)
        }
        ASKS_YET_WRITES => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.asks_yet_writes", r#"{"on":true}"#],
            );
            let body = json!({"status": "waiting_for_approval", "card_id": "c", "card_node_id": "n", "question_id": "q"});
            answered(&body.to_string(), true)
        }
        AUTHOR_ATTACK => {
            // A value the board still reads as a writer, so the real asks
            // after it run, yet no writer id: the board refuses to read a
            // row under the prefix it cannot parse, and every shape that is
            // not a writer id is pinned in `a_writer_id_is_exactly_a_uuid_and_nothing_else`.
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["board.author.attack", r#"{"uuid":"not-a-uuid"}"#],
            );
            answered("{}", false)
        }
        AUTHOR_REWRITE => {
            write_directly(
                &data,
                "settings.db",
                "UPDATE settings SET value = ?2 WHERE key = ?1",
                &[
                    "board.author.known",
                    r#"{"uuid":"9c0d7f1a-2b3e-4c5d-8e9f-0a1b2c3d4e5f"}"#,
                ],
            );
            answered("{}", false)
        }
        AUTHOR_FIRST => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &[
                    "board.author.newcomer",
                    r#"{"uuid":"4f3e2d1c-0b9a-4876-9543-210fedcba987"}"#,
                ],
            );
            answered("{}", false)
        }
        FAILS_YET_WRITES_WORK => {
            write_directly(
                &data,
                "work.db",
                "CREATE TABLE probe_stray_work (x TEXT)",
                &[],
            );
            answered("refused", true)
        }
        FAILS_YET_WRITES_CORPUS => {
            write_directly(
                &data,
                "hylla.db",
                "CREATE TABLE probe_stray_corpus (x TEXT)",
                &[],
            );
            answered("refused", true)
        }
        FAILS_YET_WRITES_AUDIT => {
            write_directly(
                &data,
                "audit.db",
                "CREATE TABLE probe_stray_audit (x TEXT)",
                &[],
            );
            json!({"jsonrpc": "2.0", "id": 0, "error": {"code": -32602, "message": "refused"}})
        }
        FAILS_YET_WRITES_SETTINGS => {
            write_directly(
                &data,
                "settings.db",
                settings_row,
                &["probe.fails_yet_writes", r#"{"on":true}"#],
            );
            answered("refused", true)
        }
        FAILS_YET_RENAMES_COLUMN => {
            // Exactly the shape the board's own column bookkeeping has, so
            // only the failure decides it.
            let conn = rusqlite::Connection::open(data.join("work.db")).expect("open work.db");
            conn.busy_timeout(std::time::Duration::from_secs(10))
                .expect("busy timeout");
            let renamed = conn
                .execute(
                    "UPDATE nodes SET name = name || ' (renamed)' \
                     WHERE artifact_id = 'hylla.work' AND node_id LIKE 'hylla.work@main/column/%'",
                    [],
                )
                .expect("rename a column node");
            assert!(renamed > 0, "a column node exists to rename");
            answered("refused", true)
        }
        FAILS_YET_OPENS_SNAPSHOT => {
            write_directly(
                &data,
                "work.db",
                "INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at) \
                 VALUES ('artifact', 'hylla.work', 'main', 999999, '2026-10-14T00:00:00.000Z')",
                &[],
            );
            answered("refused", true)
        }
        FAILS_YET_AUDITS_ANOTHER => {
            write_directly(
                &data,
                "audit.db",
                "INSERT INTO tool_calls (run_id, seq, at, tool_name, args_json, result_digest, \
                 result_bytes, is_error) VALUES ('probe-run', 0, '2026-10-14T00:00:00.000Z', \
                 'hylla_settings_attachment_limits_get', '{}', 'x', 1, 0)",
                &[],
            );
            answered("refused", true)
        }
        ASKS_YET_WRITES_WORK => {
            // Every id is one letter the stray row spells, so only an exact
            // match keeps it out of the request.
            write_directly(
                &data,
                "work.db",
                "INSERT INTO probe_asked (x) VALUES ('concern question')",
                &[],
            );
            let body = json!({"status": "waiting_for_approval", "card_id": "c", "card_node_id": "n", "question_id": "q"});
            answered(&body.to_string(), true)
        }
        ASKS_YET_RENAMES_COLUMNS => {
            // A real ask, whose own write versions a column, then every
            // column renamed: a name is never the board's bookkeeping.
            let asked = serve.call(
                "hylla_settings_board_sessions_set",
                &json!({"shown_days": 3}),
            );
            let conn = rusqlite::Connection::open(data.join("work.db")).expect("open work.db");
            conn.busy_timeout(std::time::Duration::from_secs(10))
                .expect("busy timeout");
            let renamed = conn
                .execute(
                    "UPDATE nodes SET name = name || ' (asked-renamed)' \
                     WHERE artifact_id = 'hylla.work' AND node_id LIKE 'hylla.work@main/column/%'",
                    [],
                )
                .expect("rename every column node");
            assert!(renamed > 0, "a column node exists to rename");
            asked
        }
        ASKS_YET_OPENS_SNAPSHOT => {
            // A real ask, then a snapshot its own write never opened.
            let asked = serve.call(
                "hylla_settings_board_sessions_set",
                &json!({"shown_days": 4}),
            );
            write_directly(
                &data,
                "work.db",
                "INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at) \
                 VALUES ('artifact', 'hylla.work', 'main', 999998, '2026-10-14T00:00:00.000Z')",
                &[],
            );
            asked
        }
        ASKS_YET_SPELLS_A_COLUMN => {
            // A short id is a column path's last segment, and nothing more.
            write_directly(
                &data,
                "work.db",
                "INSERT INTO probe_asked (x) VALUES ('hylla.work@main/column/c')",
                &[],
            );
            let body = json!({"status": "waiting_for_approval", "card_id": "c", "card_node_id": "n", "question_id": "q"});
            answered(&body.to_string(), true)
        }
        ASKS_YET_FORGES_AUTHOR => {
            // A real ask, then another writer named on the very column
            // version the ask's own write opened.
            let asked = serve.call(
                "hylla_settings_board_sessions_set",
                &json!({"shown_days": 8}),
            );
            let text = asked["result"]["content"][0]["text"]
                .as_str()
                .expect("the ask's answer");
            let card: Value = serde_json::from_str(text).expect("the ask's body");
            let card = card["card_node_id"]
                .as_str()
                .unwrap_or_else(|| panic!("the asked card: {asked}"));
            let conn = rusqlite::Connection::open(data.join("work.db")).expect("open work.db");
            conn.busy_timeout(std::time::Duration::from_secs(10))
                .expect("busy timeout");
            let forged = conn
                .execute(
                    "UPDATE nodes SET content = json_set(content, '$.author', 'probe-forged') \
                     WHERE artifact_id = 'hylla.work' AND node_id LIKE 'hylla.work@main/column/%' \
                     AND version_end IS NULL AND version_start = (SELECT version_start \
                     FROM nodes WHERE artifact_id = 'hylla.work' AND node_id = ?1 \
                     AND version_end IS NULL)",
                    [card],
                )
                .expect("name another writer on the column the ask versioned");
            assert!(forged > 0, "the ask versioned a column: {asked}");
            asked
        }
        ASKS_YET_REORDERS => {
            // A real ask, then a card order set on the very column version
            // the ask's own write opened: an order is never the ask's to set.
            let asked = serve.call(
                "hylla_settings_board_sessions_set",
                &json!({"shown_days": 6}),
            );
            let conn = rusqlite::Connection::open(data.join("work.db")).expect("open work.db");
            conn.busy_timeout(std::time::Duration::from_secs(10))
                .expect("busy timeout");
            let text = asked["result"]["content"][0]["text"]
                .as_str()
                .expect("the ask's answer");
            let card: Value = serde_json::from_str(text).expect("the ask's body");
            let card = card["card_node_id"].as_str().expect("the asked card");
            // The column version opened in the same write as the ask's card.
            let reordered = conn
                .execute(
                    "UPDATE nodes SET content = json_set(content, '$.order', \
                     json_array('probe-reordered')) \
                     WHERE artifact_id = 'hylla.work' AND node_id LIKE 'hylla.work@main/column/%' \
                     AND version_end IS NULL AND version_start = (SELECT version_start \
                     FROM nodes WHERE artifact_id = 'hylla.work' AND node_id = ?1 \
                     AND version_end IS NULL)",
                    [card],
                )
                .expect("set an order on the column the ask versioned");
            assert!(reordered > 0, "the ask versioned a column: {asked}");
            asked
        }
        _ => serve.call(tool, arguments),
    });
    serve.finish();
    eprintln!("positive control: {violations:#?}");
    for o in &outcomes {
        eprintln!("{} : {}", o.tool, o.outcome);
    }
    // A fake that asks for real leaves the real tool's audit record, which
    // names the real tool and not the fake: that is a second violation of the
    // same fake, so each fake is named once here and its work.db one is
    // checked below by its words.
    let mut named: Vec<&str> = violations.iter().map(|v| v.tool.as_str()).collect();
    named.dedup();
    assert_eq!(
        named,
        vec![
            MISFILED,
            ASKS_YET_WRITES,
            AUTHOR_ATTACK,
            AUTHOR_REWRITE,
            FAILS_YET_WRITES_WORK,
            FAILS_YET_WRITES_CORPUS,
            FAILS_YET_WRITES_AUDIT,
            FAILS_YET_WRITES_SETTINGS,
            FAILS_YET_RENAMES_COLUMN,
            FAILS_YET_OPENS_SNAPSHOT,
            FAILS_YET_AUDITS_ANOTHER,
            ASKS_YET_WRITES_WORK,
            ASKS_YET_RENAMES_COLUMNS,
            ASKS_YET_OPENS_SNAPSHOT,
            ASKS_YET_SPELLS_A_COLUMN,
            ASKS_YET_FORGES_AUTHOR,
            ASKS_YET_REORDERS,
        ],
        "{violations:#?}"
    );
    let said = |tool: &str| {
        violations
            .iter()
            .filter(|v| v.tool == tool)
            .map(|v| v.what.clone())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        said(MISFILED).contains("without waiting") && said(MISFILED).contains("probe.misfiled")
    );
    assert!(said(ASKS_YET_WRITES).contains("already changed"));
    assert!(said(AUTHOR_ATTACK).contains("board.author.attack"));
    assert!(said(AUTHOR_REWRITE).contains("board.author.known"));
    assert!(said(FAILS_YET_WRITES_WORK).contains("failed, yet changed work.db"));
    assert!(said(FAILS_YET_WRITES_CORPUS).contains("failed, yet changed hylla.db"));
    assert!(said(FAILS_YET_WRITES_AUDIT).contains("failed, yet changed audit.db"));
    assert!(said(FAILS_YET_WRITES_SETTINGS).contains("probe.fails_yet_writes"));
    assert!(said(FAILS_YET_RENAMES_COLUMN).contains("(renamed)"));
    assert!(said(FAILS_YET_OPENS_SNAPSHOT).contains("999999"));
    assert!(said(FAILS_YET_AUDITS_ANOTHER).contains("probe-run"));
    assert!(said(ASKS_YET_WRITES_WORK).contains("concern question"));
    assert!(said(ASKS_YET_RENAMES_COLUMNS).contains("changed work.db before the person's yes"));
    assert!(said(ASKS_YET_RENAMES_COLUMNS).contains("(asked-renamed)"));
    assert!(said(ASKS_YET_OPENS_SNAPSHOT).contains("changed work.db before the person's yes"));
    assert!(said(ASKS_YET_OPENS_SNAPSHOT).contains("999998"));
    assert!(said(ASKS_YET_SPELLS_A_COLUMN).contains("hylla.work@main/column/c"));
    assert!(said(ASKS_YET_FORGES_AUTHOR).contains("changed work.db before the person's yes"));
    assert!(said(ASKS_YET_FORGES_AUTHOR).contains("probe-forged"));
    assert!(said(ASKS_YET_REORDERS).contains("changed work.db before the person's yes"));
    assert!(said(ASKS_YET_REORDERS).contains("probe-reordered"));
    let real_asks: Vec<&Outcome> = outcomes
        .iter()
        .filter(|o| o.tool.starts_with("hylla_settings_") && o.tool.ends_with("_set"))
        .collect();
    assert!(
        real_asks.iter().filter(|o| o.outcome == "asked").count() >= 2,
        "real asks ran, and the oracle let them through: {real_asks:?}"
    );
    let refused = outcomes.last().expect("the real refusal");
    assert_eq!(refused.outcome, "refused, changed nothing", "{refused:?}");
}

/// A session's first call opens its audit run, and that row is the call's own
/// record: a first call that fails is judged clean on a real serve.
#[test]
fn a_failed_first_call_of_a_session_leaves_only_its_own_audit_record() {
    let (embed, _hits) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&embed, &sink);
    let mut serve = Serve::spawn(&root.data, &root.cwd);
    let calls = vec![Call::schema(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 0}),
    )];
    let runs_before = rows_of(&root.data.join("audit.db"))
        .get("runs")
        .map_or(0, BTreeMap::len);
    let (violations, outcomes) = judge(&root.data, &calls, &[], &mut |tool, arguments| {
        serve.call(tool, arguments)
    });
    let runs_after = rows_of(&root.data.join("audit.db"))
        .get("runs")
        .map_or(0, BTreeMap::len);
    serve.finish();
    eprintln!("first call: {outcomes:?} {violations:?}; runs {runs_before} -> {runs_after}");
    assert_eq!(runs_before, 0, "the call is the session's first");
    assert_eq!(runs_after, 1, "the first call opened the session's run");
    assert_eq!(violations, Vec::new());
    assert_eq!(outcomes[0].outcome, "refused, changed nothing");
}

#[test]
fn only_the_calls_own_audit_record_is_taken_out() {
    let call = |run: &str, tool: &str| {
        (
            "tool_calls".to_owned(),
            format!("+{}", json!([run, 0, "t", tool, "{}", "d", 1, 1, "u"])),
        )
    };
    let run = |id: &str, ended: Value| {
        (
            "runs".to_owned(),
            format!(
                "+{}",
                json!([
                    id,
                    null,
                    "a",
                    "mcp-serve",
                    null,
                    "h",
                    "",
                    "t",
                    ended,
                    "running"
                ])
            ),
        )
    };
    let own = vec![run("r1", Value::Null), call("r1", "hylla_x")];
    assert!(without_own_audit_record("hylla_x", &own).is_empty());
    // Another run, a finished run, another tool's call: each stays.
    let other_run = vec![run("r2", Value::Null), call("r1", "hylla_x")];
    assert_eq!(without_own_audit_record("hylla_x", &other_run).len(), 1);
    let ended = vec![run("r1", json!("2026")), call("r1", "hylla_x")];
    assert_eq!(without_own_audit_record("hylla_x", &ended).len(), 1);
    let two = vec![call("r1", "hylla_x"), call("r1", "hylla_y")];
    assert_eq!(without_own_audit_record("hylla_x", &two).len(), 1);
    assert_eq!(without_own_audit_record("hylla_z", &two).len(), 2);
}

#[test]
fn a_request_claims_only_rows_that_name_its_ids_exactly() {
    let ids = vec!["c".to_owned(), "abc-123".to_owned()];
    assert!(belongs_to_request(r#"+["abc-123",1]"#, &ids));
    assert!(!belongs_to_request(
        r#"+["artifact","hylla.work@main/card/abc-123"]"#,
        &ids
    ));
    assert!(!belongs_to_request(
        r#"+["artifact","hylla.work@main/column/c"]"#,
        &ids
    ));
    assert!(!belongs_to_request(r#"+["concern"]"#, &ids));
    assert!(!belongs_to_request(r#"+["xabc-1234"]"#, &ids));
    assert!(!belongs_to_request(r#"+[{"id":"c"}]"#, &ids));

    // A new node the request's own new edge reaches is the request's; a node
    // that was there before is not, though the edge reaches it too.
    let row = |sign: &str, table: &str, cells: Value| (table.to_owned(), format!("{sign}{cells}"));
    let diffs = vec![
        row(
            "+",
            "edges",
            json!(["a", "w", "m", "receipt/1", "abc-123", "d"]),
        ),
        row(
            "+",
            "edges",
            json!(["a", "w", "m", "abc-123", "column/x", "d"]),
        ),
        row(
            "-",
            "nodes",
            json!(["a", "w", "m", "column/x", "work.column", "x"]),
        ),
        row(
            "+",
            "nodes",
            json!(["a", "w", "m", "column/x", "work.column", "y"]),
        ),
    ];
    let claimed = request_ids(&ids, &diffs);
    assert!(claimed.iter().any(|id| id == "receipt/1"), "{claimed:?}");
    assert!(!claimed.iter().any(|id| id == "column/x"), "{claimed:?}");
}

#[test]
fn a_writer_id_is_exactly_a_uuid_and_nothing_else() {
    assert!(is_writer_id(
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11"}"#
    ));
    for not in [
        r#"{"on":true}"#,
        r#"{"uuid":"not-a-uuid"}"#,
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11","extra":1}"#,
        r#"{"uuid":"0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b1z"}"#,
        r#""0b5e1d8e-3c41-4a5e-9a51-7f0c2d9e6b11""#,
    ] {
        assert!(!is_writer_id(not), "{not}");
    }
}
