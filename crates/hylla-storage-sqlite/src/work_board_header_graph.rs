//! Graph-native header facts. Recipient aliases belong to the settings boundary.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ChangeSet, NodeId, Scope, Snapshot};
use hylla_storage::WorkBoardHeader;
use rusqlite::Connection;
use serde_json::Value;

use crate::{SqliteError, scope_columns, work_board_headers};

fn corrupt(id: &NodeId, reason: impl Into<String>) -> SqliteError {
    SqliteError::WorkNodeCorrupt {
        id: id.clone(),
        reason: reason.into(),
    }
}

fn id(text: String) -> Result<NodeId, SqliteError> {
    serde_json::from_value(Value::String(text)).map_err(|e| SqliteError::CorruptRow(e.to_string()))
}

struct Row {
    id: NodeId,
    kind: String,
    name: String,
    start: Snapshot,
    payload: Value,
}

impl Row {
    fn text(&self, key: &str) -> Result<&str, SqliteError> {
        self.payload
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| corrupt(&self.id, format!("missing or invalid {key}")))
    }

    fn optional_text(&self, key: &str) -> Result<Option<String>, SqliteError> {
        match self.payload.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            _ => Err(corrupt(&self.id, format!("invalid {key}"))),
        }
    }

    fn flag(&self, key: &str) -> Result<bool, SqliteError> {
        match self.payload.get(key) {
            None => Ok(false),
            Some(Value::Bool(value)) => Ok(*value),
            _ => Err(corrupt(&self.id, format!("invalid {key}"))),
        }
    }

    fn order(&self) -> Result<Vec<NodeId>, SqliteError> {
        let order = self
            .payload
            .get("order")
            .ok_or_else(|| corrupt(&self.id, "order node carries no order"))?;
        let order: Vec<NodeId> =
            serde_json::from_value(order.clone()).map_err(|e| corrupt(&self.id, e.to_string()))?;
        if order.iter().collect::<BTreeSet<_>>().len() != order.len() {
            return Err(corrupt(&self.id, "order repeats a card"));
        }
        Ok(order)
    }
}

fn decode_row(
    node: NodeId,
    kind: String,
    name: String,
    start: i64,
    content: Option<String>,
) -> Result<Row, SqliteError> {
    let payload: Value = serde_json::from_str(
        content
            .as_deref()
            .ok_or_else(|| corrupt(&node, "no content"))?,
    )
    .map_err(|e| corrupt(&node, e.to_string()))?;
    if !payload.is_object() {
        return Err(corrupt(&node, "payload is not an object"));
    }
    let result = Row {
        id: node,
        kind,
        name,
        start: Snapshot::new(start),
        payload,
    };
    if result.start.value() < 0 {
        return Err(corrupt(&result.id, "negative graph sequence"));
    }
    hylla_storage::validate_work_embedding_uuid(result.text("uuid")?)
        .map_err(|e| corrupt(&result.id, e.to_string()))?;
    let author = result.text("author")?;
    if author.is_empty() || author.trim() != author || author.chars().any(char::is_control) {
        return Err(corrupt(&result.id, "invalid author"));
    }
    result.text("body")?;
    Ok(result)
}

fn ids_json(ids: &BTreeSet<NodeId>) -> Result<String, SqliteError> {
    serde_json::to_string(ids).map_err(|e| SqliteError::CorruptRow(e.to_string()))
}

/// Inputs live only as long as the caller's write transaction. Each expansion
/// seeks the entire ID set, so thread size does not multiply SQL statements.
#[derive(Default)]
struct Inputs {
    current: BTreeMap<NodeId, Row>,
    first: BTreeMap<NodeId, Row>,
    loaded: BTreeSet<NodeId>,
    links: BTreeMap<(NodeId, String, bool), Vec<NodeId>>,
    received: BTreeMap<NodeId, Vec<String>>,
    held: BTreeMap<NodeId, WorkBoardHeader>,
    orders: BTreeMap<NodeId, BTreeMap<NodeId, i64>>,
}

impl Inputs {
    fn load_nodes(
        &mut self,
        conn: &Connection,
        scope: &Scope,
        ids: &BTreeSet<NodeId>,
        first: bool,
    ) -> Result<(), SqliteError> {
        let ids: BTreeSet<_> = if first {
            ids.clone()
        } else {
            ids.difference(&self.loaded).cloned().collect()
        };
        if ids.is_empty() {
            return Ok(());
        }
        let (kind, artifact, branch) = scope_columns(scope);
        // First-version seeks must not hydrate or walk a card's whole history.
        let sql = if first {
            "SELECT n.node_id,n.kind,n.name,n.version_start,n.content FROM nodes n WHERE n.rowid IN (SELECT (SELECT f.rowid FROM nodes f INDEXED BY sqlite_autoindex_nodes_2 WHERE f.scope_kind=?1 AND f.artifact_id=?2 AND f.branch=?3 AND f.node_id=ids.value ORDER BY f.version_start LIMIT 1) FROM json_each(?4) ids)"
        } else {
            "SELECT n.node_id,n.kind,n.name,n.version_start,n.content FROM nodes n INDEXED BY sqlite_autoindex_nodes_2 WHERE n.scope_kind=?1 AND n.artifact_id=?2 AND n.branch=?3 AND n.node_id IN (SELECT value FROM json_each(?4)) AND n.version_end IS NULL"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query((kind, artifact, branch, ids_json(&ids)?))?;
        let target = if first {
            &mut self.first
        } else {
            &mut self.current
        };
        while let Some(row) = rows.next()? {
            let node = id(row.get(0)?)?;
            let decoded = decode_row(
                node.clone(),
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            )?;
            if target.insert(node.clone(), decoded).is_some() {
                return Err(corrupt(&node, "multiple current versions"));
            }
        }
        if !first {
            self.loaded.extend(ids);
        }
        Ok(())
    }

    fn load_edges(
        &mut self,
        conn: &Connection,
        scope: &Scope,
        ids: &BTreeSet<NodeId>,
        relations: &[&str],
        incoming: bool,
    ) -> Result<BTreeSet<NodeId>, SqliteError> {
        if ids.is_empty() {
            return Ok(BTreeSet::new());
        }
        let (kind, artifact, branch) = scope_columns(scope);
        let (selected, anchored, index) = if incoming {
            ("from_id", "to_id", "INDEXED BY idx_edges_open_by_to")
        } else {
            // The schema declares UUID UNIQUE before the composite primary key.
            // The incoming partial index cannot seek a source identity.
            ("to_id", "from_id", "INDEXED BY sqlite_autoindex_edges_2")
        };
        let relations_json =
            serde_json::to_string(relations).map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT DISTINCT {anchored},relation_kind,{selected} FROM edges {index} WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND {anchored} IN (SELECT value FROM json_each(?4)) AND relation_kind IN (SELECT value FROM json_each(?5)) AND version_end IS NULL ORDER BY {anchored},relation_kind,{selected}"
        ))?;
        let mut rows = stmt.query((kind, artifact, branch, ids_json(ids)?, relations_json))?;
        for node in ids {
            for relation in relations {
                self.links
                    .insert((node.clone(), (*relation).into(), incoming), Vec::new());
            }
        }
        let mut endpoints = BTreeSet::new();
        while let Some(row) = rows.next()? {
            let anchor = id(row.get(0)?)?;
            let relation: String = row.get(1)?;
            let endpoint = id(row.get(2)?)?;
            self.links
                .entry((anchor, relation, incoming))
                .or_default()
                .push(endpoint.clone());
            endpoints.insert(endpoint);
        }
        Ok(endpoints)
    }

    fn required(&self, node: &NodeId) -> Result<&Row, SqliteError> {
        self.current
            .get(node)
            .ok_or_else(|| corrupt(node, "header relationship names no current node"))
    }

    fn edges(&self, node: &NodeId, relation: &str, incoming: bool) -> &[NodeId] {
        self.links
            .get(&(node.clone(), relation.into(), incoming))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn one_target(&self, node: &NodeId, relation: &str) -> Result<Option<NodeId>, SqliteError> {
        let targets = self.edges(node, relation, false);
        if targets.len() > 1 {
            return Err(corrupt(node, format!("multiple {relation} targets")));
        }
        Ok(targets.first().cloned())
    }

    fn headers(
        conn: &Connection,
        scope: &Scope,
        cards: &BTreeSet<NodeId>,
    ) -> Result<Self, SqliteError> {
        let mut inputs = Self::default();
        inputs.load_nodes(conn, scope, cards, false)?;
        inputs.held = work_board_headers::get_many(conn, scope, cards)?;
        let first: BTreeSet<_> = cards
            .iter()
            .filter(|id| inputs.current.contains_key(*id) || !inputs.held.contains_key(*id))
            .cloned()
            .collect();
        inputs.load_nodes(conn, scope, &first, true)?;
        let live: BTreeSet<_> = cards
            .iter()
            .filter(|id| inputs.current.contains_key(*id))
            .cloned()
            .collect();
        let targets = inputs.load_edges(conn, scope, &live, &["step_of", "child_of"], false)?;
        inputs.load_nodes(conn, scope, &targets, false)?;
        let thread = inputs.load_edges(conn, scope, &live, &["on"], true)?;
        inputs.load_nodes(conn, scope, &thread, false)?;
        let questions = thread
            .iter()
            .filter_map(|id| {
                inputs
                    .current
                    .get(id)
                    .filter(|r| r.kind == "work.question")
                    .map(|_| id.clone())
            })
            .collect();
        let answers = inputs.load_edges(conn, scope, &questions, &["answers"], true)?;
        inputs.load_nodes(conn, scope, &answers, false)?;
        let holders: BTreeSet<_> = live
            .iter()
            .chain(thread.iter())
            .chain(answers.iter())
            .cloned()
            .collect();
        let files = inputs.load_edges(conn, scope, &holders, &["attached_to"], true)?;
        inputs.load_nodes(conn, scope, &files, false)?;
        let Scope::Artifact(artifact) = scope else {
            return Err(SqliteError::CorruptRow(
                "board header requires an artifact scope".into(),
            ));
        };
        let mut orders = BTreeSet::new();
        for card in &live {
            let row = inputs.required(card)?;
            let column = if let Some(column) = row.optional_text("column")? {
                column
            } else {
                row.text("body")?.to_owned()
            };
            orders.insert(
                hylla_model::NodeIdBuilder::new(artifact)
                    .segment("order")
                    .segment(hylla_model::work_order_key(&column))
                    .build(),
            );
        }
        inputs.load_nodes(conn, scope, &orders, false)?;
        for order_id in &orders {
            if let Some(order) = inputs.current.get(order_id) {
                let mut positions = BTreeMap::new();
                for (position, card) in order.order()?.into_iter().enumerate() {
                    positions.insert(
                        card,
                        i64::try_from(position).map_err(|e| corrupt(order_id, e.to_string()))?,
                    );
                }
                inputs.orders.insert(order_id.clone(), positions);
            }
        }
        if !holders.is_empty() {
            let (kind, artifact, branch) = scope_columns(scope);
            let mut stmt = conn.prepare_cached("SELECT item,recipient FROM work_current_receipts WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND item IN (SELECT value FROM json_each(?4)) AND stage='received'")?;
            let mut rows = stmt.query((kind, artifact, branch, ids_json(&holders)?))?;
            while let Some(row) = rows.next()? {
                inputs
                    .received
                    .entry(id(row.get(0)?)?)
                    .or_default()
                    .push(row.get(1)?);
            }
        }
        Ok(inputs)
    }
}

fn is_work(scope: &Scope) -> bool {
    let (kind, artifact, branch) = scope_columns(scope);
    kind == "artifact" && artifact == "hylla.work" && branch == "main"
}

/// Only Work writes participate when the physical header table exists.
pub(crate) fn installed(conn: &Connection, scope: &Scope) -> Result<bool, SqliteError> {
    if !is_work(scope) {
        return Ok(false);
    }
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_board_headers')", [], |row| row.get(0))?)
}

/// Capture before evictions, then resolve the same seeds after the write. Only
/// routing edges participate; child-of is not thread membership.
pub(crate) fn roots(
    conn: &Connection,
    scope: &Scope,
    seeds: &BTreeSet<NodeId>,
) -> Result<BTreeSet<NodeId>, SqliteError> {
    let mut roots = BTreeSet::new();
    let mut inputs = Inputs::default();
    let mut visited = BTreeSet::new();
    let mut pending = seeds.clone();
    while !pending.is_empty() {
        let (kind, artifact, branch) = scope_columns(scope);
        // Other kinds can carry legacy envelopes. Only routing kinds supply
        // header facts; their payloads must still pass the full validation.
        let mut stmt = conn.prepare_cached(
            "SELECT node_id FROM nodes WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3
             AND node_id IN (SELECT value FROM json_each(?4)) AND version_end IS NULL
             AND kind IN ('work.card','work.comment','work.question','work.outcome',
                          'work.answer','work.attachment','work.run','work.order')",
        )?;
        let routing = stmt
            .query_map((kind, artifact, branch, ids_json(&pending)?), |row| {
                row.get::<_, String>(0)
            })?
            .map(|row| id(row?))
            .collect::<Result<BTreeSet<_>, SqliteError>>()?;
        inputs.load_nodes(conn, scope, &routing, false)?;
        let mut routes: BTreeMap<(&str, bool), BTreeSet<NodeId>> = BTreeMap::new();
        let mut next = BTreeSet::new();
        for node in &pending {
            if !visited.insert(node.clone()) {
                continue;
            }
            let Some(held) = inputs.current.get(node) else {
                continue;
            };
            let route = match held.kind.as_str() {
                "work.card" => {
                    roots.insert(node.clone());
                    None
                }
                "work.comment" | "work.question" | "work.outcome" => Some(("on", false)),
                "work.answer" => Some(("answers", false)),
                "work.attachment" => Some(("attached_to", false)),
                "work.run" => Some(("step_of", true)),
                "work.order" => {
                    next.extend(held.order()?);
                    None
                }
                _ => None,
            };
            if let Some(route) = route {
                routes.entry(route).or_default().insert(node.clone());
            }
        }
        let outgoing = routes
            .iter()
            .filter(|((_, incoming), _)| !incoming)
            .flat_map(|(_, ids)| ids.iter().cloned())
            .collect();
        inputs.load_edges(
            conn,
            scope,
            &outgoing,
            &["on", "answers", "attached_to"],
            false,
        )?;
        if let Some(runs) = routes.get(&("step_of", true)) {
            inputs.load_edges(conn, scope, runs, &["step_of"], true)?;
        }
        for ((relation, incoming), ids) in routes {
            for node in ids {
                next.extend(inputs.edges(&node, relation, incoming).iter().cloned());
            }
        }
        pending = next.difference(&visited).cloned().collect();
    }
    Ok(roots)
}

pub(crate) fn batch_seeds(
    conn: &Connection,
    cs: &ChangeSet,
) -> Result<BTreeSet<NodeId>, SqliteError> {
    let mut seeds: BTreeSet<_> = cs.nodes.iter().map(|node| node.core.id.clone()).collect();
    for edge in &cs.edges {
        seeds.extend([edge.from.clone(), edge.to.clone()]);
    }
    let (kind, artifact, branch) = scope_columns(&cs.scope);
    if !cs.evict_file_paths.is_empty() {
        let paths = serde_json::to_string(&cs.evict_file_paths)
            .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
        let mut stmt = conn.prepare_cached("SELECT node_id FROM nodes INDEXED BY idx_nodes_open_by_file WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND file_path IN (SELECT value FROM json_each(?4)) AND version_end IS NULL")?;
        let rows = stmt.query_map((kind, artifact, branch, paths), |row| {
            row.get::<_, String>(0)
        })?;
        for node in rows {
            seeds.insert(id(node?)?);
        }
    }
    // Closing a parent/run can retire a child's relationship without changing
    // the child node. Do not inspect the card's incoming discussion here.
    let endpoints: BTreeSet<_> = cs
        .edges
        .iter()
        .flat_map(|edge| [&edge.from, &edge.to])
        .collect();
    let changed: BTreeSet<_> = cs
        .nodes
        .iter()
        .map(|node| node.core.id.clone())
        .chain(seeds.iter().filter(|id| !endpoints.contains(id)).cloned())
        .collect();
    seeds.extend(Inputs::default().load_edges(
        conn,
        &cs.scope,
        &changed,
        &["child_of", "step_of"],
        true,
    )?);
    Ok(seeds)
}

fn attached(inputs: &Inputs, target: &Row, latest: &mut Snapshot) -> Result<i64, SqliteError> {
    let files = inputs.edges(&target.id, "attached_to", true);
    for file in files {
        let file = inputs.required(file)?;
        if file.kind != "work.attachment"
            || !file.payload.get("attachment").is_some_and(Value::is_object)
        {
            return Err(corrupt(
                &file.id,
                "attached_to source is not an attachment with a file",
            ));
        }
        *latest = (*latest).max(file.start);
    }
    i64::try_from(files.len()).map_err(|e| corrupt(&target.id, e.to_string()))
}

fn outstanding(
    inputs: &Inputs,
    item: &Row,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<i64, SqliteError> {
    let to: Vec<String> = match item.payload.get("to") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => {
            serde_json::from_value(value.clone()).map_err(|e| corrupt(&item.id, e.to_string()))?
        }
    };
    if to.iter().all(String::is_empty) {
        return Ok(0);
    }
    let aliases = aliases.ok_or(SqliteError::BoardHeaderFenceRequired)?;
    let received = inputs
        .received
        .get(&item.id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    aliases.outstanding(&to, received)
}

/// Tests reconstruct independently of the stored projection.
#[cfg(test)]
pub(crate) fn reconstruct(
    conn: &Connection,
    scope: &Scope,
    card: &NodeId,
    _unreceived_count: i64,
) -> Result<Option<WorkBoardHeader>, SqliteError> {
    let inputs = Inputs::headers(conn, scope, &BTreeSet::from([card.clone()]))?;
    reconstruct_with_aliases(&inputs, scope, card, None)
}

fn reconstruct_with_aliases(
    inputs: &Inputs,
    scope: &Scope,
    card: &NodeId,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<Option<WorkBoardHeader>, SqliteError> {
    let mut unreceived_count = 0;
    let Some(current) = inputs.current.get(card) else {
        if let Some(mut held) = inputs.held.get(card).cloned() {
            held.deleted = true;
            return Ok(Some(held));
        }
        let Some(first) = inputs.first.get(card) else {
            return Ok(None);
        };
        if first.kind != "work.card" {
            return Ok(None);
        }
        let version = first.text("uuid")?.to_owned();
        return Ok(Some(WorkBoardHeader {
            uuid: version.clone(),
            card_id: card.clone(),
            card_version: version,
            title: first.optional_text("title")?,
            run_id: None,
            step_key: None,
            column_name: first.optional_text("column")?,
            parent_id: None,
            author: first.text("author")?.to_owned(),
            pinned: false,
            archived: false,
            deleted: true,
            kind: None,
            colour: None,
            created_seq: first.start,
            topped_seq: first.start,
            updated_seq: first.start,
            touched_seq: first.start,
            activity_seq: first.start,
            manual_order_key: None,
            manual_order_seq: None,
            comment_count: 0,
            open_question_count: 0,
            last_other_comment_seq: None,
            last_open_question_seq: None,
            attachment_count: 0,
            unreceived_count,
            last_change: 0,
        }));
    };
    if current.kind != "work.card" {
        return Err(corrupt(card, "header root is not a card"));
    }
    let first = inputs
        .first
        .get(card)
        .ok_or_else(|| corrupt(card, "card has no first version"))?;
    if first.kind != "work.card" {
        return Err(corrupt(card, "first version is not a card"));
    }
    let run = inputs.one_target(card, "step_of")?;
    let own_column = current.optional_text("column")?;
    let (column_name, step_key) = match (&run, own_column) {
        (None, Some(column)) => {
            if current.optional_text("title")?.is_none() {
                return Err(corrupt(card, "free card has no title"));
            }
            (column, None)
        }
        (Some(run), None) => {
            let run = inputs.required(run)?;
            if run.kind != "work.run" {
                return Err(corrupt(card, "step_of target is not a run"));
            }
            let step = current
                .name
                .strip_prefix(&run.name)
                .and_then(|name| name.strip_prefix(':'))
                .and_then(hylla_model::unescape_name_segment)
                .ok_or_else(|| corrupt(card, "step key is not under its run key"))?;
            (current.text("body")?.to_owned(), Some(step))
        }
        _ => {
            return Err(corrupt(
                card,
                "card must have exactly one of a column or a run",
            ));
        }
    };
    let parent_id = inputs.one_target(card, "child_of")?;
    if let Some(parent) = &parent_id {
        if inputs.required(parent)?.kind != "work.card" {
            return Err(corrupt(card, "child_of target is not a card"));
        }
    }
    unreceived_count += outstanding(inputs, current, aliases)?;
    let mut latest = current.start;
    let mut touched = current.start;
    let mut topped = first.start;
    let mut attachment_count = attached(inputs, current, &mut touched)?;
    let mut comment_count = 0_i64;
    let mut open_question_count = 0_i64;
    let mut last_other_comment_seq: Option<Snapshot> = None;
    let mut last_open_question_seq: Option<Snapshot> = None;
    for item in inputs.edges(card, "on", true) {
        let item = inputs.required(item)?;
        latest = latest.max(item.start);
        touched = touched.max(item.start);
        attachment_count += attached(inputs, item, &mut touched)?;
        match item.kind.as_str() {
            "work.comment" => {
                unreceived_count += outstanding(inputs, item, aliases)?;
                comment_count += 1;
                // Work's DEVELOPER name is the same literal used by the app's unseen filter.
                if item.text("author")? != "developer" {
                    last_other_comment_seq =
                        Some(last_other_comment_seq.map_or(item.start, |seq| seq.max(item.start)));
                }
                if item.flag("escalated")? {
                    topped = topped.max(item.start);
                }
            }
            "work.question" => {
                unreceived_count += outstanding(inputs, item, aliases)?;
                let answers = inputs.edges(&item.id, "answers", true);
                if answers.is_empty() {
                    open_question_count += 1;
                    last_open_question_seq =
                        Some(last_open_question_seq.map_or(item.start, |seq| seq.max(item.start)));
                }
                for answer in answers {
                    let answer = inputs.required(answer)?;
                    if answer.kind != "work.answer" {
                        return Err(corrupt(&answer.id, "answers source is not an answer"));
                    }
                    unreceived_count += outstanding(inputs, answer, aliases)?;
                    latest = latest.max(answer.start);
                    touched = touched.max(answer.start);
                    attachment_count += attached(inputs, answer, &mut touched)?;
                }
            }
            "work.outcome" => {}
            _ => return Err(corrupt(&item.id, "on source is not a thread entry")),
        }
    }
    let Scope::Artifact(artifact) = scope else {
        return Err(corrupt(card, "board header requires an artifact scope"));
    };
    let order_id = hylla_model::NodeIdBuilder::new(artifact)
        .segment("order")
        .segment(hylla_model::work_order_key(&column_name))
        .build();
    let mut manual_order_key = None;
    let mut manual_order_seq = None;
    if let Some(order) = inputs.current.get(&order_id) {
        if order.kind != "work.order" || order.text("body")? != column_name {
            return Err(corrupt(&order_id, "order identity differs from column"));
        }
        if let Some(index) = inputs
            .orders
            .get(&order_id)
            .and_then(|positions| positions.get(card))
        {
            manual_order_key = Some(*index);
            manual_order_seq = Some(order.start);
        }
    }
    let card_version = current.text("uuid")?.to_owned();
    Ok(Some(WorkBoardHeader {
        uuid: card_version.clone(),
        card_id: card.clone(),
        card_version,
        title: current.optional_text("title")?,
        run_id: run,
        step_key,
        column_name: Some(column_name),
        parent_id,
        author: first.text("author")?.to_owned(),
        pinned: current.flag("pinned")?,
        archived: current.flag("archived")?,
        deleted: false,
        kind: current.optional_text("card_kind")?,
        colour: current.optional_text("colour")?,
        created_seq: first.start,
        topped_seq: topped,
        updated_seq: latest,
        touched_seq: touched,
        activity_seq: latest.max(first.start),
        manual_order_key,
        manual_order_seq,
        comment_count,
        open_question_count,
        last_other_comment_seq,
        last_open_question_seq,
        attachment_count,
        unreceived_count,
        last_change: 0,
    }))
}

pub(crate) fn changed(
    conn: &Connection,
    scope: &Scope,
    roots: &BTreeSet<NodeId>,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<Vec<WorkBoardHeader>, SqliteError> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let inputs = Inputs::headers(conn, scope, roots)?;
    let mut proposed = Vec::new();
    for card in roots {
        if let Some(header) = reconstruct_with_aliases(&inputs, scope, card, aliases)? {
            proposed.push(header);
        }
    }
    work_board_headers::changed_from_held(&proposed, &inputs.held)
}

/// Reuse the repair's revision so one transaction publishes one feed change.
pub(crate) fn begin_publication(
    conn: &Connection,
    scope: &Scope,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<Option<i64>, SqliteError> {
    if installed(conn, scope)?
        && crate::board_header_settings::repair_aliases_in_transaction(conn, aliases)?
    {
        return Ok(Some(work_board_headers::revision(conn, scope)?));
    }
    Ok(None)
}

pub(crate) fn finish(
    conn: &Connection,
    scope: &Scope,
    before: BTreeSet<NodeId>,
    seeds: &BTreeSet<NodeId>,
    receipt_changed: bool,
    aliases: Option<&crate::board_header_settings::Aliases>,
    publication: Option<i64>,
) -> Result<(), SqliteError> {
    #[cfg(test)]
    let started = std::time::Instant::now();
    let roots: BTreeSet<_> = before.union(&roots(conn, scope, seeds)?).cloned().collect();
    #[cfg(test)]
    let routed = started.elapsed();
    let changed = changed(conn, scope, &roots, aliases)?;
    #[cfg(test)]
    if seeds.len() > 1_000 {
        eprintln!(
            "header write seeds={} roots={} route={routed:?} reconstruct={:?}",
            seeds.len(),
            roots.len(),
            started.elapsed().saturating_sub(routed)
        );
    }
    if receipt_changed || !changed.is_empty() {
        let revision = match publication {
            Some(revision) => revision.max(work_board_headers::revision(conn, scope)?),
            None => work_board_headers::bump_revision(conn, scope)?,
        };
        work_board_headers::upsert_changed(conn, scope, &changed, revision)?;
    }
    Ok(())
}

/// Physical table creation and graph backfill share the metadata transaction,
/// so a committed table already has its graph-native projection.
pub(crate) fn ensure_backfill(
    conn: &Connection,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<(), SqliteError> {
    let scope = Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main")?);
    let existed = installed(conn, &scope)?;
    let added_columns = work_board_headers::migrate_schema(conn)?;
    if existed && !added_columns {
        if aliases.is_some() {
            crate::board_header_settings::repair_aliases_in_transaction(conn, aliases)?;
        }
        return Ok(());
    }
    // An unattached opener can migrate graph fields, but its NULL input digest
    // prevents these provisional delivery counts being served as authoritative.
    let provisional = crate::board_header_settings::Aliases::default();
    let changed = backfill_with_aliases(conn, &scope, Some(aliases.unwrap_or(&provisional)))?;
    let revision = if existed && !changed.is_empty() {
        work_board_headers::bump_revision(conn, &scope)?
    } else {
        work_board_headers::revision(conn, &scope)?
    };
    work_board_headers::upsert_changed(conn, &scope, &changed, revision)?;
    conn.execute("UPDATE work_current_metadata SET applied_aliases_digest=? WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND format=1", [aliases.map(|aliases| aliases.digest())])?;
    Ok(())
}

/// Full reconstruction is reserved for migration or an alias-stamp mismatch.
pub(crate) fn backfill_with_aliases(
    conn: &Connection,
    scope: &Scope,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<Vec<WorkBoardHeader>, SqliteError> {
    let (kind, artifact, branch) = scope_columns(scope);
    let mut stmt = conn.prepare("SELECT DISTINCT node_id FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND kind='work.card' ORDER BY node_id")?;
    let cards = stmt
        .query_map((kind, artifact, branch), |row| row.get::<_, String>(0))?
        .map(|text| id(text?))
        .collect::<Result<BTreeSet<_>, _>>()?;
    changed(conn, scope, &cards, aliases)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SqliteStorage;
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        SnapshotWindow,
    };

    fn scope() -> Scope {
        Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap())
    }

    fn node(kind: &str, key: &str, at: i64) -> Node {
        let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
        let card = kind == "card";
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment(kind)
                    .segment(key)
                    .build(),
                scope: scope(),
                kind: format!("work.{kind}").into(),
                name: key.into(),
                locator: None,
                content: Some(
                    serde_json::json!({
                        "uuid": format!("00000000-0000-4000-8000-{at:012x}"),
                        "author": "builder", "body": "body", "title": card.then_some("Title"),
                        "column": card.then_some("Running")
                    })
                    .to_string(),
                ),
                own_content_fingerprint: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(at).unwrap()),
            enrichment: None,
        }
    }

    fn batch(nodes: Vec<Node>, edges: Vec<Edge>) -> ChangeSet {
        ChangeSet {
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        }
    }

    fn edge(from: &Node, to: &Node, relation: &str, at: i64) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            scope: scope(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(relation.into()),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(at).unwrap()),
            span: None,
        }
    }

    async fn store() -> SqliteStorage {
        let settings = hylla_sqlite::Conn::open(|| {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let storage = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(crate::BoardHeaderSettings::new(settings, None))
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        storage
    }

    #[tokio::test]
    async fn committed_aliases_repair_after_work_rollback_and_reopen() {
        let settings = hylla_sqlite::Conn::open(|| {
            let conn = rusqlite::Connection::open_in_memory()?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let participant = crate::BoardHeaderSettings::new(settings.clone(), None);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("work.db");
        let storage = SqliteStorage::open_local(&path)
            .await
            .unwrap()
            .with_board_header_settings(participant.clone())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let mut card = node("card", "alias-recovery", 1);
        let mut content: serde_json::Value =
            serde_json::from_str(card.core.content.as_ref().unwrap()).unwrap();
        content["to"] = serde_json::json!(["old", "new"]);
        card.core.content = Some(content.to_string());
        storage.apply(batch(vec![card], vec![])).await.unwrap();
        let before = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(before.headers[0].unreceived_count, 2);
        settings
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO settings VALUES('board.aliases',?)",
                    [r#"{"aliases":{"old":"new"}}"#],
                )?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        let paired = settings
            .with_pair(
                &storage.board_header_recount_connection(),
                |settings, work| {
                    settings.execute_batch("BEGIN IMMEDIATE")?;
                    let tx =
                        work.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    crate::BoardHeaderSettings::recount_in_pair(settings, &tx)?;
                    let count: i64 = tx.query_row(
                        "SELECT unreceived_count FROM work_board_headers",
                        [],
                        |row| row.get(0),
                    )?;
                    assert_eq!(count, 1);
                    tx.rollback()?;
                    settings.execute_batch("ROLLBACK")?;
                    Ok::<_, SqliteError>(())
                },
            )
            .await
            .unwrap();
        assert!(paired.cleanup.into_iter().all(|result| result.is_ok()));
        storage
            .conn
            .with_read(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT unreceived_count FROM work_board_headers",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(
                    count, 2,
                    "failed work transaction leaves its old count intact"
                );
                Ok(())
            })
            .await
            .unwrap();
        let rolled_back = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(
            rolled_back.headers[0].unreceived_count, 1,
            "live feed repairs the committed alias input"
        );
        assert_eq!(rolled_back.revision, before.revision + 1);
        drop(storage);
        let storage = SqliteStorage::open_local(&path)
            .await
            .unwrap()
            .with_board_header_settings(participant.clone())
            .unwrap();
        storage.ensure_board_header_metadata().await.unwrap();
        let repaired = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(repaired.headers[0].unreceived_count, 1);
        assert_eq!(repaired.revision, before.revision + 1);
        assert!(
            !participant
                .repair_work_headers(&storage.board_header_recount_connection())
                .await
                .unwrap()
        );
        storage.ensure_board_header_metadata().await.unwrap();
        assert_eq!(
            storage
                .work_board_header_feed(&scope(), None)
                .await
                .unwrap()
                .revision,
            repaired.revision
        );
    }

    async fn external_alias_fixture() -> (
        SqliteStorage,
        hylla_sqlite::Conn,
        Node,
        Node,
        tempfile::TempDir,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.db");
        let first_path = path.clone();
        let settings = hylla_sqlite::Conn::open(move || {
            let conn = Connection::open(first_path)?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let external = hylla_sqlite::Conn::open(move || Connection::open(path))
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(crate::BoardHeaderSettings::new(settings, None))
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let mut addressed = node("card", "addressed", 1);
        let mut content: Value =
            serde_json::from_str(addressed.core.content.as_ref().unwrap()).unwrap();
        content["to"] = serde_json::json!(["old", "new"]);
        addressed.core.content = Some(content.to_string());
        let mut other = node("card", "other", 1);
        let mut other_content: Value =
            serde_json::from_str(other.core.content.as_ref().unwrap()).unwrap();
        other_content["uuid"] = Value::String("00000000-0000-4000-9000-000000000001".into());
        other.core.content = Some(other_content.to_string());
        storage
            .apply(batch(vec![addressed.clone(), other.clone()], vec![]))
            .await
            .unwrap();
        external
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO settings VALUES('board.aliases',?)",
                    [r#"{"aliases":{"old":"new"}}"#],
                )?;
                Ok::<_, SqliteError>(())
            })
            .await
            .unwrap();
        (storage, external, addressed, other, directory)
    }

    async fn raw_publication(storage: &SqliteStorage) -> (i64, i64, i64, i64, Option<String>) {
        storage.conn.with_read(|conn| {
            Ok(conn.query_row(
                "SELECT m.revision,h.unreceived_count,o.comment_count,(SELECT count(*) FROM nodes WHERE version_end IS NULL),m.applied_aliases_digest FROM work_current_metadata m JOIN work_board_headers h ON h.card_id='hylla.work@main/card/addressed' JOIN work_board_headers o ON o.card_id='hylla.work@main/card/other'",
                [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )?)
        }).await.unwrap()
    }

    async fn alias_repair_with_comment(cas: bool) {
        use hylla_storage::{CasExpectation, CasIntent};
        let (storage, _external, _addressed, other, _directory) = external_alias_fixture().await;
        let before = raw_publication(&storage).await;
        assert_eq!(before.1, 2);
        let comment = node("comment", "publication", 2);
        let expectation = || CasExpectation {
            node_id: comment.core.id.clone(),
            expected_version_start: comment.version.version_start,
            intent: CasIntent::CreateGroup {
                anchors: Default::default(),
                moves: Default::default(),
            },
        };
        let mut bad = comment.clone();
        bad.core.content = Some("{}".into());
        let invalid = batch(vec![bad], vec![edge(&comment, &other, "on", 2)]);
        let failure = if cas {
            storage.apply_cas(invalid, expectation()).await
        } else {
            storage.apply(invalid).await
        };
        assert!(matches!(
            failure,
            Err(crate::SqliteError::WorkNodeCorrupt { .. })
        ));
        assert_eq!(
            raw_publication(&storage).await,
            before,
            "repair, stamp and graph must all roll back"
        );
        let changes = batch(vec![comment.clone()], vec![edge(&comment, &other, "on", 2)]);
        if cas {
            storage.apply_cas(changes, expectation()).await.unwrap();
        } else {
            storage.apply(changes).await.unwrap();
        }
        let after = raw_publication(&storage).await;
        assert_eq!(
            (after.0, after.1, after.2, after.3),
            (before.0 + 1, 1, 1, before.3 + 1)
        );
        assert_ne!(after.4, before.4);
        storage
            .conn
            .with_read(move |conn| {
                let revisions: Vec<i64> = conn
                    .prepare("SELECT last_change FROM work_board_headers ORDER BY card_id")?
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<_, _>>()?;
                assert_eq!(revisions, vec![before.0 + 1; 2]);
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn ordinary_comment_repairs_external_aliases_in_one_publication() {
        alias_repair_with_comment(false).await;
    }

    #[tokio::test]
    async fn cas_comment_repairs_external_aliases_in_one_publication() {
        alias_repair_with_comment(true).await;
    }

    #[tokio::test]
    async fn promotion_repairs_external_aliases_and_content_in_one_publication() {
        use hylla_storage::{PromoteWorking, WorkingAdvance};

        let (storage, _external, addressed, mut other, _directory) = external_alias_fixture().await;
        let initial = raw_publication(&storage).await;
        assert_eq!(
            initial.1, 2,
            "the external alias commit has not been repaired by a feed"
        );
        let mut addressed_last_change = None;

        // The second session is the accepted control with unchanged alias inputs.
        for band in [1, 2] {
            let before = raw_publication(&storage).await;
            let expected_snapshot = Snapshot::committed(band).unwrap();
            assert_eq!(other.version.version_start, expected_snapshot);
            let anchor = hylla_model::content_fingerprint(
                &other.core.kind,
                &other.core.name,
                other.core.content.as_deref(),
                None,
            );
            let mut edited = other.clone();
            let mut payload: Value =
                serde_json::from_str(edited.core.content.as_deref().unwrap()).unwrap();
            let promoted_uuid = format!("00000000-0000-4000-9000-{:012x}", band + 1);
            let title = format!("Promoted {band}");
            payload["uuid"] = Value::String(promoted_uuid.clone());
            payload["title"] = Value::String(title.clone());
            payload["pinned"] = Value::Bool(true);
            edited.core.content = Some(payload.to_string());
            let advance = storage
                .advance_working(WorkingAdvance {
                    node: edited.clone(),
                    expected_snapshot,
                    expected_region_hash: anchor,
                })
                .await
                .unwrap();
            assert!(advance.first_edit);
            assert_eq!(advance.new_snapshot, Snapshot::working(band, 1).unwrap());
            assert_eq!(
                raw_publication(&storage).await,
                before,
                "working edits must not repair aliases before promotion"
            );

            let promoted = Snapshot::committed(band + 1).unwrap();
            let report = storage
                .promote_working(PromoteWorking {
                    artifact: ArtifactRef::new("hylla.work", "main").unwrap(),
                    band,
                    version: None,
                    label: None,
                    git_hash: None,
                })
                .await
                .unwrap();
            assert_eq!(report.committed_snapshot, promoted);
            assert_eq!(report.rows_promoted, 1);
            assert_eq!(report.restamped_closes, 1);
            assert_eq!(report.residue_deleted, 0);
            assert!(report.other_working_bands.is_empty());
            let after = raw_publication(&storage).await;
            assert_eq!(
                (after.0, after.1, after.2, after.3),
                (before.0 + 1, 1, 0, before.3)
            );
            if band == 1 {
                assert_ne!(after.4, before.4);
                addressed_last_change = Some(after.0);
            } else {
                assert_eq!(after.4, before.4, "control keeps the applied alias digest");
            }
            let addressed_id = addressed.core.id.clone();
            let other_id = other.core.id.clone();
            let expected_title = title.clone();
            let expected_uuid = promoted_uuid.clone();
            let expected_addressed_change = addressed_last_change.unwrap();
            storage.conn.with_read(move |conn| {
                let repaired = work_board_headers::get(conn, &scope(), &addressed_id)?.unwrap();
                let changed = work_board_headers::get(conn, &scope(), &other_id)?.unwrap();
                assert_eq!(repaired.unreceived_count, 1);
                assert_eq!(repaired.last_change, expected_addressed_change);
                assert_eq!(changed.last_change, before.0 + 1);
                assert_eq!(changed.title.as_deref(), Some(expected_title.as_str()));
                assert_eq!(changed.card_version, expected_uuid);
                assert!(changed.pinned);
                assert_eq!(changed.updated_seq, promoted);
                let window: (i64, i64) = conn.query_row(
                    "SELECT version_start,version_end FROM nodes WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND node_id=? AND version_start=?",
                    (other_id.as_str(), expected_snapshot.value()), |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(window, (expected_snapshot.value(), promoted.value()));
                Ok(())
            }).await.unwrap();
            let head = storage.get_node(&scope(), &other.core.id).await.unwrap();
            assert_eq!(head.version, SnapshotWindow::open(promoted));
            assert_eq!(head.core.content, edited.core.content);
            let feed = storage
                .work_board_header_feed(&scope(), Some(before.0))
                .await
                .unwrap();
            assert_eq!(feed.graph_pin, promoted);
            assert_eq!(feed.revision, before.0 + 1);
            assert_eq!(feed.headers.len(), if band == 1 { 2 } else { 1 });
            assert!(feed.tombstones.is_empty());
            assert_eq!(
                raw_publication(&storage).await,
                after,
                "the first feed must not perform a delayed repair"
            );
            other = head;
        }
    }

    #[tokio::test]
    async fn noop_graph_write_still_publishes_external_alias_repair_once() {
        let (storage, _external, _addressed, _other, _directory) = external_alias_fixture().await;
        let before = raw_publication(&storage).await;
        storage.apply(batch(vec![], vec![])).await.unwrap();
        let after = raw_publication(&storage).await;
        assert_eq!(
            (after.0, after.1, after.2, after.3),
            (before.0 + 1, 1, 0, before.3)
        );
        assert_ne!(after.4, before.4);
        storage.apply(batch(vec![], vec![])).await.unwrap();
        assert_eq!(raw_publication(&storage).await, after);
    }

    fn metadata_receipt(item: &NodeId) -> hylla_storage::WorkReceiptMetadata {
        let escaped = item
            .as_str()
            .replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E");
        hylla_storage::WorkReceiptMetadata {
            id: serde_json::from_value(serde_json::json!(format!(
                "hylla.work@main/receipt/{escaped}.new.received"
            )))
            .unwrap(),
            uuid: "00000000-0000-4000-8000-000000000099".into(),
            item: item.clone(),
            recipient: "new".into(),
            stage: hylla_storage::WorkReceiptStage::Received,
            author_id: None,
            at: "2026-11-08T00:00:00Z".into(),
        }
    }

    #[tokio::test]
    async fn receipt_and_alias_repair_share_revision_and_rollback() {
        let (storage, _external, _addressed, other, _directory) = external_alias_fixture().await;
        let before = raw_publication(&storage).await;
        let receipt = metadata_receipt(&other.core.id);
        let missing = metadata_receipt(&node("card", "missing", 1).core.id);
        assert!(
            storage
                .write_work_receipt_metadata(&scope(), &[receipt.clone(), missing])
                .await
                .is_err()
        );
        assert_eq!(raw_publication(&storage).await, before);
        storage
            .conn
            .with_read(|conn| {
                let count: i64 =
                    conn.query_row("SELECT count(*) FROM work_current_receipts", [], |row| {
                        row.get(0)
                    })?;
                assert_eq!(count, 0);
                Ok(())
            })
            .await
            .unwrap();
        let result = storage
            .write_work_receipt_metadata(&scope(), std::slice::from_ref(&receipt))
            .await
            .unwrap();
        assert!(result[0].written);
        let after = raw_publication(&storage).await;
        assert_eq!(
            (after.0, after.1, after.2, after.3),
            (before.0 + 1, 1, 0, before.3)
        );
        assert_ne!(after.4, before.4);
        assert!(
            !storage
                .write_work_receipt_metadata(&scope(), &[receipt])
                .await
                .unwrap()[0]
                .written
        );
        assert_eq!(raw_publication(&storage).await, after);
    }

    #[tokio::test]
    async fn real_apply_create_comment_change_noop_delete_and_reconstruction() {
        let storage = store().await;
        let card = node("card", "one", 1);
        let card_id = card.core.id.clone();
        storage
            .apply(batch(vec![card.clone()], vec![]))
            .await
            .unwrap();
        let first = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(first.revision, 1);
        assert_eq!(first.headers.len(), 1);
        assert_eq!(first.headers[0].author, "builder");
        assert_eq!(
            first.headers[0].created_seq,
            Snapshot::committed(1).unwrap()
        );
        let comment = node("comment", "one", 2);
        let changes = batch(vec![comment.clone()], vec![edge(&comment, &card, "on", 2)]);
        storage.apply(changes.clone()).await.unwrap();
        let after_comment = storage
            .work_board_header_feed(&scope(), Some(1))
            .await
            .unwrap();
        assert_eq!(after_comment.revision, 2);
        assert_eq!(after_comment.headers[0].comment_count, 1);
        assert_eq!(
            after_comment.headers[0].activity_seq,
            Snapshot::committed(2).unwrap()
        );
        storage.apply(changes).await.unwrap();
        assert_eq!(storage.work_metadata_revision(&scope()).await.unwrap(), 2);
        let mut edited = node("card", "one", 3);
        let mut payload: Value =
            serde_json::from_str(edited.core.content.as_deref().unwrap()).unwrap();
        payload["author"] = Value::String("editor".into());
        payload["title"] = Value::String("Changed".into());
        edited.core.content = Some(payload.to_string());
        storage
            .apply(batch(
                vec![edited.clone()],
                vec![edge(&comment, &edited, "on", 3)],
            ))
            .await
            .unwrap();
        let current = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(current.headers[0].title.as_deref(), Some("Changed"));
        assert_eq!(current.headers[0].author, "builder");
        let expected = current.headers[0].clone();
        storage
            .conn
            .with_read(move |conn| {
                let mut rebuilt = reconstruct(conn, &scope(), &card_id, 0)?.unwrap();
                rebuilt.uuid.clone_from(&expected.uuid);
                rebuilt.last_change = expected.last_change;
                assert_eq!(
                    rebuilt, expected,
                    "stored projection must match graph reconstruction"
                );
                Ok(())
            })
            .await
            .unwrap();
        edited.version.version_end = Some(Snapshot::committed(4).unwrap());
        storage.apply(batch(vec![edited], vec![])).await.unwrap();
        let deleted = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert!(deleted.headers.is_empty());
        assert_eq!(deleted.tombstones.len(), 1);
        assert_eq!(deleted.tombstones[0].comment_count, 1);
    }

    #[tokio::test]
    async fn thread_files_count_and_escaped_manual_order_reach_the_header() {
        let storage = store().await;
        let column = "Review%/needs:eyes";
        let mut card = node("card", "files", 1);
        let mut payload: Value =
            serde_json::from_str(card.core.content.as_deref().unwrap()).unwrap();
        payload["column"] = Value::String(column.into());
        card.core.content = Some(payload.to_string());
        storage
            .apply(batch(vec![card.clone()], vec![]))
            .await
            .unwrap();
        let comment = node("comment", "files", 2);
        let question = node("question", "files", 2);
        let answer = node("answer", "files", 2);
        let outcome = node("outcome", "files", 2);
        storage
            .apply(batch(
                vec![
                    comment.clone(),
                    question.clone(),
                    answer.clone(),
                    outcome.clone(),
                ],
                vec![
                    edge(&comment, &card, "on", 2),
                    edge(&question, &card, "on", 2),
                    edge(&answer, &question, "answers", 2),
                    edge(&outcome, &card, "on", 2),
                ],
            ))
            .await
            .unwrap();
        let mut files = Vec::new();
        let mut links = Vec::new();
        for (index, holder) in [&card, &comment, &question, &answer, &outcome]
            .into_iter()
            .enumerate()
        {
            let mut file = node("attachment", &format!("file-{index}"), 3);
            let mut payload: Value =
                serde_json::from_str(file.core.content.as_deref().unwrap()).unwrap();
            payload["attachment"] = serde_json::json!({"path":"owned-fixture"});
            file.core.content = Some(payload.to_string());
            links.push(edge(&file, holder, "attached_to", 3));
            files.push(file);
        }
        storage.apply(batch(files, links)).await.unwrap();
        let mut order = node("order", &hylla_model::work_order_key(column), 4);
        let mut payload: Value =
            serde_json::from_str(order.core.content.as_deref().unwrap()).unwrap();
        payload["body"] = Value::String(column.into());
        payload["order"] = serde_json::json!([card.core.id]);
        order.core.content = Some(payload.to_string());
        storage.apply(batch(vec![order], vec![])).await.unwrap();
        let feed = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        let header = &feed.headers[0];
        assert_eq!(
            header.attachment_count, 5,
            "count files across every thread holder"
        );
        assert_eq!(header.manual_order_key, Some(0));
        assert_eq!(
            header.manual_order_seq,
            Some(Snapshot::committed(4).unwrap())
        );
    }

    #[tokio::test]
    async fn non_header_legacy_seed_does_not_block_header_routing() {
        let storage = store().await;
        let card = node("card", "selected", 1);
        let mut legacy = node("legacy", "opaque", 1);
        legacy.core.kind = "code.Function".into();
        legacy.core.content = Some("legacy plain text".into());
        storage
            .apply(batch(vec![card.clone(), legacy], vec![]))
            .await
            .expect("unrelated kinds do not require a Work envelope");
        let comment = node("comment", "selected", 2);
        storage
            .apply(batch(
                vec![comment.clone()],
                vec![edge(&comment, &card, "on", 2)],
            ))
            .await
            .expect("header route remains usable");
        let mut malformed = node("comment", "malformed", 3);
        malformed.core.content = Some("legacy plain text".into());
        let malformed_id = malformed.core.id.clone();
        assert!(matches!(
            storage.apply(batch(vec![malformed], vec![])).await,
            Err(SqliteError::WorkNodeCorrupt { id, .. }) if id == malformed_id
        ));
    }

    #[tokio::test]
    async fn batched_header_inputs_leave_unrelated_corruption_unread() {
        let storage = store().await;
        let card = node("card", "selected", 1);
        let mut unrelated = node("card", "unrelated", 1);
        let mut payload: Value =
            serde_json::from_str(unrelated.core.content.as_ref().unwrap()).unwrap();
        payload["uuid"] = Value::String("00000000-0000-4000-9000-000000000002".into());
        unrelated.core.content = Some(payload.to_string());
        let unrelated_id = unrelated.core.id.clone();
        storage
            .apply(batch(vec![card.clone(), unrelated], vec![]))
            .await
            .unwrap();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET content='{}' WHERE node_id=?",
                    [unrelated_id.as_str()],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let comment = node("comment", "selected", 2);
        storage
            .apply(batch(
                vec![comment.clone()],
                vec![edge(&comment, &card, "on", 2)],
            ))
            .await
            .unwrap();
        let selected = card.core.id.clone();
        storage
            .conn
            .with_read(move |conn| {
                let inputs = Inputs::headers(conn, &scope(), &BTreeSet::from([selected.clone()]))?;
                assert_eq!(
                    inputs.current.len(),
                    2,
                    "only selected card and its comment are hydrated"
                );
                assert_eq!(inputs.first.len(), 1);
                assert_eq!(inputs.held.len(), 1);
                assert!(inputs.current.contains_key(&selected));
                Ok(())
            })
            .await
            .unwrap();
        let next = node("card", "unrelated", 3);
        assert!(
            matches!(
                storage.apply(batch(vec![next], vec![])).await,
                Err(SqliteError::WorkNodeCorrupt { .. })
            ),
            "relevant corruption must still fail before mutation"
        );
    }

    #[tokio::test]
    async fn batched_headers_count_shared_files_per_holder_and_exclude_outcome_delivery() {
        let storage = store().await;
        let card = node("card", "shared-file", 1);
        let mut comment = node("comment", "shared-file", 2);
        let mut outcome = node("outcome", "shared-file", 2);
        for item in [&mut comment, &mut outcome] {
            let mut payload: Value =
                serde_json::from_str(item.core.content.as_deref().unwrap()).unwrap();
            payload["to"] = serde_json::json!(["builder"]);
            item.core.content = Some(payload.to_string());
        }
        let mut file = node("attachment", "shared-file", 2);
        let mut payload: Value =
            serde_json::from_str(file.core.content.as_deref().unwrap()).unwrap();
        payload["attachment"] = serde_json::json!({"path":"owned-fixture"});
        file.core.content = Some(payload.to_string());
        storage
            .apply(batch(
                vec![card.clone(), comment.clone(), outcome.clone(), file.clone()],
                vec![
                    edge(&comment, &card, "on", 2),
                    edge(&outcome, &card, "on", 2),
                    edge(&file, &card, "attached_to", 2),
                    edge(&file, &comment, "attached_to", 2),
                    edge(&file, &outcome, "attached_to", 2),
                ],
            ))
            .await
            .unwrap();
        let feed = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(feed.headers.len(), 1);
        assert_eq!(feed.headers[0].attachment_count, 3);
        assert_eq!(feed.headers[0].unreceived_count, 1);
        assert_eq!(feed.headers[0].comment_count, 1);
        let card_id = card.core.id.clone();
        let file_id = file.core.id.clone();
        storage
            .conn
            .with_read(move |conn| {
                let roots = roots(conn, &scope(), &BTreeSet::from([file_id.clone()]))?;
                assert_eq!(roots, BTreeSet::from([card_id.clone()]));
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn corrupt_card_rolls_back_graph_header_and_revision() {
        let storage = store().await;
        let card = node("card", "one", 1);
        storage
            .apply(batch(vec![card.clone()], vec![]))
            .await
            .unwrap();
        let before = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        let mut bad = node("card", "one", 2);
        bad.core.content = Some("{}".into());
        assert!(storage.apply(batch(vec![bad], vec![])).await.is_err());
        assert_eq!(
            storage
                .work_board_header_feed(&scope(), None)
                .await
                .unwrap(),
            before
        );
        assert_eq!(
            storage
                .get_node(&scope(), &card.core.id)
                .await
                .unwrap()
                .core
                .content,
            card.core.content
        );
    }

    #[tokio::test]
    async fn real_cas_comment_updates_header_once() {
        use hylla_storage::{CasExpectation, CasIntent};
        let storage = store().await;
        let card = node("card", "one", 1);
        storage
            .apply(batch(vec![card.clone()], vec![]))
            .await
            .unwrap();
        let comment = node("comment", "cas", 2);
        storage
            .apply_cas(
                batch(vec![comment.clone()], vec![edge(&comment, &card, "on", 2)]),
                CasExpectation {
                    node_id: comment.core.id.clone(),
                    expected_version_start: comment.version.version_start,
                    intent: CasIntent::CreateGroup {
                        anchors: Default::default(),
                        moves: Default::default(),
                    },
                },
            )
            .await
            .unwrap();
        let after = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(after.revision, 2);
        assert_eq!(after.headers[0].comment_count, 1);
        assert_eq!(
            after.headers[0].updated_seq,
            Snapshot::committed(2).unwrap()
        );
    }

    #[tokio::test]
    async fn existing_header_columns_backfill_before_commit_and_roll_back_together() {
        let storage = store().await;
        let card = node("card", "unseen-migration", 1);
        let comment = node("comment", "unseen-migration", 2);
        let question = node("question", "unseen-migration", 3);
        storage
            .apply(batch(vec![card.clone()], vec![]))
            .await
            .unwrap();
        storage
            .apply(batch(
                vec![comment.clone()],
                vec![edge(&comment, &card, "on", 2)],
            ))
            .await
            .unwrap();
        storage
            .apply(batch(
                vec![question.clone()],
                vec![edge(&question, &card, "on", 3)],
            ))
            .await
            .unwrap();
        let card_id = card.core.id.clone();
        storage
            .conn
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                tx.execute_batch(
                    "ALTER TABLE work_board_headers DROP COLUMN last_other_comment_seq;
                 ALTER TABLE work_board_headers DROP COLUMN last_open_question_seq;",
                )?;
                tx.commit()?;
                let before = work_board_headers::revision(conn, &scope())?;
                for commit in [false, true] {
                    let tx = conn.transaction()?;
                    ensure_backfill(&tx, Some(&crate::board_header_settings::Aliases::default()))?;
                    let migrated = work_board_headers::get(&tx, &scope(), &card_id)?.unwrap();
                    assert_eq!(
                        migrated.last_other_comment_seq,
                        Some(Snapshot::committed(2).unwrap())
                    );
                    assert_eq!(
                        migrated.last_open_question_seq,
                        Some(Snapshot::committed(3).unwrap())
                    );
                    assert_eq!(work_board_headers::revision(&tx, &scope())?, before + 1);
                    ensure_backfill(&tx, Some(&crate::board_header_settings::Aliases::default()))?;
                    assert_eq!(
                        work_board_headers::get(&tx, &scope(), &card_id)?,
                        Some(migrated)
                    );
                    assert_eq!(work_board_headers::revision(&tx, &scope())?, before + 1);
                    if commit {
                        tx.commit()?;
                    } else {
                        tx.rollback()?;
                        assert_eq!(work_board_headers::revision(conn, &scope())?, before);
                        let names = conn
                            .prepare("PRAGMA table_info(work_board_headers)")?
                            .query_map([], |row| row.get::<_, String>(1))?
                            .collect::<Result<BTreeSet<_>, _>>()?;
                        assert!(!names.contains("last_other_comment_seq"));
                        assert!(!names.contains("last_open_question_seq"));
                    }
                }
                Ok(())
            })
            .await
            .unwrap();
        let feed = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(
            feed.headers[0].last_other_comment_seq,
            Some(Snapshot::committed(2).unwrap())
        );
        assert_eq!(
            feed.headers[0].last_open_question_seq,
            Some(Snapshot::committed(3).unwrap())
        );
    }

    #[tokio::test]
    async fn migration_backfills_existing_graph_and_is_idempotent() {
        let settings = hylla_sqlite::Conn::open(|| {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let storage = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(crate::BoardHeaderSettings::new(settings, None))
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let card = node("card", "before-migration", 1);
        let card_id = card.core.id.clone();
        storage.apply(batch(vec![card], vec![])).await.unwrap();
        storage
            .conn
            .with_read(|conn| {
                assert!(
                    !installed(conn, &scope())?,
                    "base schema must not create headers before migration"
                );
                Ok(())
            })
            .await
            .unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        storage
            .conn
            .with_read(|conn| {
                assert!(
                    installed(conn, &scope())?,
                    "migration must create the physical header table"
                );
                Ok(())
            })
            .await
            .unwrap();
        let first = storage
            .work_board_header_feed(&scope(), None)
            .await
            .unwrap();
        assert_eq!(first.headers.len(), 1);
        assert_eq!(first.headers[0].card_id, card_id);
        assert_eq!(first.revision, 0);
        storage.ensure_work_receipt_schema().await.unwrap();
        assert_eq!(
            storage
                .work_board_header_feed(&scope(), None)
                .await
                .unwrap(),
            first
        );
    }
}
