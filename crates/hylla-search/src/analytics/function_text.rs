//! Read declaration bytes from the graph, independently of the working tree.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, NodeQuery, SnapshotPredicate, node::SOURCE_FILE_KIND};
use hylla_storage::Storage;

use crate::SearchError;

/// Most functions fit in one reply without hitting client display limits.
const PAGE_BYTES: usize = 32 * 1024;

/// A position in the source of one node at a resolved snapshot.
pub struct SourcePosition<'a> {
    id: &'a str,
    issuer: &'a RandomState,
    snapshot: hylla_model::Snapshot,
    offset: usize,
}

impl<'a> SourcePosition<'a> {
    /// Resolve a continuation only after the caller has checked the scope and pin.
    ///
    /// # Errors
    /// Rejects another node, a future snapshot, working history or a bad offset.
    pub fn resolve(
        id: &'a str,
        issuer: &'a RandomState,
        ceiling: hylla_model::Snapshot,
        cursor: Option<&'a str>,
    ) -> Result<Self, SearchError> {
        let Some(cursor) = cursor else {
            return Ok(Self {
                id,
                issuer,
                snapshot: ceiling,
                offset: 0,
            });
        };
        let invalid = || SearchError::InvalidSourceCursor;
        let (check, position) = cursor.split_once(':').ok_or_else(invalid)?;
        if check != format!("{:016x}", issuer.hash_one(position)) {
            return Err(invalid());
        }
        let mut parts = position.splitn(3, ':');
        let snapshot = hylla_model::Snapshot::new(
            parts
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(invalid)?,
        );
        let offset = parts
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(invalid)?;
        let issued = parts.next().ok_or_else(invalid)?;
        let possible_alias = piece_id(issued).is_some_and(|(base, ordinal)| {
            ordinal == 0 && (id == base || piece_id(id).is_some_and(|(stem, _)| stem == base))
        });
        if (issued != id && !possible_alias)
            || offset == 0
            || snapshot.value() <= 0
            || !snapshot.is_committed()
            || snapshot.value() > ceiling.value()
        {
            return Err(invalid());
        }
        Ok(Self {
            id: issued,
            issuer,
            snapshot,
            offset,
        })
    }

    /// Only a verified split run makes two different request ids equivalent.
    ///
    /// # Errors
    /// Rejects a similarly named node that does not belong to the run.
    pub fn bind(&mut self, node: &'a NodeId, pieces: &'a [NodeId]) -> Result<(), SearchError> {
        let canonical = pieces.first().unwrap_or(node).as_str();
        if self.offset != 0 && self.id != canonical {
            return Err(SearchError::InvalidSourceCursor);
        }
        self.id = canonical;
        Ok(())
    }

    /// The read predicate to use for the node and all of its pieces.
    pub fn at(&self) -> SnapshotPredicate {
        SnapshotPredicate::At(self.snapshot)
    }

    /// Keep the source unchanged, breaking only an overlong line inside the line.
    ///
    /// # Errors
    /// Refuses an offset outside the text or inside a UTF-8 character.
    pub fn page(
        &self,
        content: &mut Option<String>,
    ) -> Result<(usize, usize, Option<String>), SearchError> {
        let text = content.as_deref().unwrap_or_default();
        let total = text.len();
        let rest = text
            .get(self.offset..)
            .filter(|s| self.offset == 0 || !s.is_empty())
            .ok_or(SearchError::InvalidSourceCursor)?;
        let cut = if rest.len() > PAGE_BYTES {
            let boundary = rest.floor_char_boundary(PAGE_BYTES);
            rest[..boundary].rfind('\n').map_or(boundary, |i| i + 1)
        } else {
            rest.len()
        };
        let end = self.offset + cut;
        let next = (end < total).then(|| {
            let position = format!("{}:{end}:{}", self.snapshot.value(), self.id);
            format!("{:016x}:{position}", self.issuer.hash_one(&position))
        });
        if self.offset != 0 || end != total {
            *content = Some(rest[..cut].to_owned());
        }
        Ok((total, total - end, next))
    }
}

fn piece_id(id: &str) -> Option<(&str, u32)> {
    let (base, digits) = id.rsplit_once('_')?;
    let ordinal = digits.parse::<u32>().ok()?;
    (ordinal.to_string() == digits).then_some((base, ordinal))
}

/// A numbered suffix alone can be part of a declaration's real name.
fn siblings<'a>(node: &Node, rows: &'a [Node]) -> Vec<&'a Node> {
    let Some((base, requested)) = piece_id(node.core.id.as_str()) else {
        return Vec::new();
    };
    let mut run: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let (stem, ordinal) = piece_id(row.core.id.as_str())?;
            (stem == base && row.core.kind == node.core.kind && row.core.name == node.core.name)
                .then_some((ordinal, row, row.core.locator.as_ref()?))
        })
        .collect();
    run.sort_unstable_by_key(|item| item.0);
    if run.len() < 2
        || requested as usize >= run.len()
        || run.iter().enumerate().any(|(i, &(ordinal, _, span))| {
            ordinal as usize != i || (i > 0 && run[i - 1].2.end_byte != span.start_byte)
        })
    {
        return Vec::new();
    }
    run.into_iter().map(|(_, row, _)| row).collect()
}

fn is_function_kind(kind: &str) -> bool {
    let kind = kind.to_ascii_lowercase();
    kind.starts_with("code.") && (kind.contains("function") || kind.contains("method"))
}

/// A cheap rejection before fetching any source metadata for a frontier.
pub(super) fn possible_piece(id: &NodeId, kind: &str) -> bool {
    piece_id(id.as_str()).is_some() && is_function_kind(kind)
}

/// Fetch candidate rows together, then check all candidates from the same
/// pinned file in one pass. Return verified runs and singleton misses for
/// all numbered declarations so a later hop never reloads the same file.
pub(super) async fn frontier_pieces(
    storage: &dyn Storage,
    scope: &hylla_model::Scope,
    at: SnapshotPredicate,
    ids: &[NodeId],
) -> Result<Vec<Vec<NodeId>>, SearchError> {
    let SnapshotPredicate::At(pin) = at else {
        return Ok(Vec::new());
    };
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut files = std::collections::HashSet::new();
    let mut candidates = storage.nodes_by_ids_at(scope, ids, pin);
    while let Some(node) = candidates.try_next().await? {
        if let Some(span) = &node.core.locator {
            files.insert((span.file_path.clone(), node.core.kind.clone()));
        }
    }
    let mut groups = Vec::new();
    for (file, kind) in files {
        let rows: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(at),
                file_path: Some(file),
                kinds: vec![kind],
                ..Default::default()
            })
            .try_collect()
            .await?;
        let mut stems = std::collections::HashMap::new();
        for row in rows {
            if let Some((stem, _)) = piece_id(row.core.id.as_str()) {
                stems
                    .entry((stem.to_owned(), row.core.name.clone()))
                    .or_insert_with(Vec::new)
                    .push(row);
            }
        }
        for rows in stems.into_values() {
            let run = siblings(&rows[0], &rows);
            if run.is_empty() {
                groups.extend(rows.into_iter().map(|row| vec![row.core.id]));
            } else {
                groups.push(run.into_iter().map(|row| row.core.id.clone()).collect());
            }
        }
    }
    Ok(groups)
}

/// Resolve a possible piece only at a single snapshot. Never infer a split
/// from the spelling of a name, or combine rows from different versions.
pub(super) async fn call_pieces(
    storage: &dyn Storage,
    scope: &hylla_model::Scope,
    at: SnapshotPredicate,
    id: &NodeId,
) -> Result<Vec<NodeId>, SearchError> {
    let SnapshotPredicate::At(pin) = at else {
        return Ok(Vec::new());
    };
    if piece_id(id.as_str()).is_none() {
        return Ok(Vec::new());
    }
    let node = match storage.get_node_at(scope, id, pin).await {
        Ok(node) => node,
        Err(hylla_storage::StorageError::NodeNotFound { .. }) => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let Some(target) = node
        .core
        .locator
        .as_ref()
        .filter(|_| is_function_kind(&node.core.kind))
    else {
        return Ok(Vec::new());
    };
    let rows: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(at),
            file_path: Some(target.file_path.clone()),
            kinds: vec![node.core.kind.clone()],
            ..Default::default()
        })
        .try_collect()
        .await?;
    Ok(siblings(&node, &rows)
        .into_iter()
        .map(|row| row.core.id.clone())
        .collect())
}

/// Source metadata survives even if the stored bytes cannot be verified.
#[derive(Default)]
pub struct FunctionSource {
    /// Physical ids of a verified split declaration in source order.
    pub pieces: Vec<NodeId>,
    /// Why a declaration with a source span has no safe text to return.
    pub unavailable: Option<String>,
}

/// Fills a function container from the content-bearing pieces of its pinned file.
/// Returns the physical ids when the declaration spans several stored nodes.
/// A child can cross a parent cut, so the file, not a single edge, bounds the read.
///
/// # Errors
/// Propagates storage failures. Unsafe source leaves the node intact without text.
pub async fn fill_function_text(
    storage: &dyn Storage,
    at: SnapshotPredicate,
    node: &mut Node,
    visible: impl Fn(&str) -> bool,
    hash: impl Fn(&[u8], usize, usize) -> String,
) -> Result<FunctionSource, SearchError> {
    if !is_function_kind(&node.core.kind) {
        return Ok(FunctionSource::default());
    }
    let Some(target) = &node.core.locator else {
        return Ok(FunctionSource::default());
    };
    if let Some(text) = &node.core.content
        && piece_id(node.core.id.as_str()).is_none()
    {
        let mut source = FunctionSource::default();
        if target.region_hash.as_str() != hash(text.as_bytes(), 0, text.len()) {
            source.unavailable = Some("stored text does not match its region hash".into());
            node.core.content = None;
        }
        return Ok(source);
    }
    let rows: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(node.core.scope.clone()),
            snapshot: Some(at),
            file_path: Some(target.file_path.clone()),
            ..Default::default()
        })
        .try_collect()
        .await?;
    let run = siblings(node, &rows);
    let target = node.core.locator.as_mut().expect("located function");
    if let (Some(first), Some(last)) = (run.first(), run.last()) {
        let start = first.core.locator.as_ref().expect("located first piece");
        let end = last.core.locator.as_ref().expect("located last piece");
        target.start_byte = start.start_byte;
        target.start_line = start.start_line;
        target.start_col = start.start_col;
        target.end_byte = end.end_byte;
        target.end_line = end.end_line;
        target.end_col = end.end_col;
    }
    let mut source = FunctionSource {
        pieces: run.iter().map(|row| row.core.id.clone()).collect(),
        unavailable: None,
    };
    node.core.content = match assemble(&rows, target, visible, hash) {
        Ok(text) => Some(text),
        Err(error) => {
            source.unavailable = Some(error.to_string());
            None
        }
    };
    Ok(source)
}

fn assemble(
    rows: &[Node],
    target: &hylla_model::Locator,
    visible: impl Fn(&str) -> bool,
    hash: impl Fn(&[u8], usize, usize) -> String,
) -> Result<String, SearchError> {
    let file = rows
        .iter()
        .filter(|row| row.core.kind == SOURCE_FILE_KIND)
        .filter_map(|row| row.core.locator.as_ref())
        .max_by_key(|span| span.end_byte)
        .ok_or_else(|| SearchError::IncompleteSource("missing file span".into()))?;
    let mut pieces: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            Some((
                row.core.locator.as_ref()?,
                row.core.content.as_deref()?,
                row.core.kind.as_str(),
            ))
        })
        .collect();
    pieces.sort_unstable_by_key(|(span, _, _)| span.start_byte);
    let mut text = String::new();
    for (span, bytes, kind) in pieces {
        let start = text.len() as u64;
        if span.start_byte != start {
            return Err(SearchError::IncompleteSource(format!(
                "gap or overlap between bytes {start} and {}",
                span.start_byte
            )));
        }
        if span.file_raw_hash != target.file_raw_hash || span.end_byte != start + bytes.len() as u64
        {
            return Err(SearchError::IncompleteSource(format!(
                "inconsistent piece at byte {start}"
            )));
        }
        if start < target.end_byte && span.end_byte > target.start_byte && !visible(kind) {
            return Err(SearchError::IncompleteSource(
                "source outside the visible scope".into(),
            ));
        }
        if span.region_hash.as_str() != hash(bytes.as_bytes(), 0, bytes.len()) {
            return Err(SearchError::IncompleteSource(format!(
                "region hash mismatch at byte {start}"
            )));
        }
        text.push_str(bytes);
    }
    if text.len() as u64 != file.end_byte {
        return Err(SearchError::IncompleteSource(format!(
            "expected bytes through {}, found {}",
            file.end_byte,
            text.len()
        )));
    }
    let offset = |byte| {
        usize::try_from(byte)
            .map_err(|_| SearchError::IncompleteSource("invalid byte offset".into()))
    };
    let range = offset(target.start_byte)?..offset(target.end_byte)?;
    text.get(range)
        .map(str::to_owned)
        .ok_or_else(|| SearchError::IncompleteSource("invalid function span".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::Snapshot;
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::{make_changeset, make_located_node, test_artifact};

    #[test]
    fn source_pages_keep_lines_characters_and_the_issuing_snapshot() {
        let issuer = RandomState::new();
        let pin = Snapshot::committed(1).unwrap();
        let later = Snapshot::committed(2).unwrap();
        let source = format!("first\nx{}", "é".repeat(17000));
        let mut cursor = None;
        for (length, remaining) in [(6, 34001), (32767, 1234), (1234, 0)] {
            let ceiling = if cursor.is_some() { later } else { pin };
            let page = SourcePosition::resolve("a:b", &issuer, ceiling, cursor.as_deref()).unwrap();
            assert_eq!(page.at(), SnapshotPredicate::At(pin));
            let mut text = Some(source.clone());
            let (total, left, next) = page.page(&mut text).unwrap();
            assert_eq!(total, 34007);
            assert_eq!(text.unwrap().len(), length);
            assert_eq!(left, remaining);
            assert_eq!(next.is_some(), remaining > 0);
            if let Some(token) = &next {
                assert!(SourcePosition::resolve("other", &issuer, pin, Some(token)).is_err());
                assert!(
                    SourcePosition::resolve("a:b", &RandomState::new(), pin, Some(token)).is_err()
                );
            }
            cursor = next;
        }
    }

    #[tokio::test]
    async fn adjacent_same_name_functions_do_not_share_source() {
        let artifact = test_artifact();
        let pin = Snapshot::committed(1).unwrap();
        let row = |id: &str, kind: &str, start, end, text: Option<&str>| {
            let mut node = make_located_node(&artifact, id, pin.value(), "1111111111111111");
            node.core.kind = kind.into();
            node.core.name = "same".into();
            node.core.content = text.map(str::to_owned);
            let span = node.core.locator.as_mut().unwrap();
            span.start_byte = start;
            span.end_byte = end;
            node
        };
        for (case, cut, hidden) in [
            ("whole", 2, false),
            ("hole", 3, false),
            ("overlap", 1, false),
            ("hidden", 2, true),
        ] {
            let storage = SqliteStorage::open_in_memory().await.unwrap();
            storage.ensure_schema().await.unwrap();
            let mut target = row("f_1", "code.Function", 2, 4, None);
            let head = row("f_0", "code.Function", 0, 2, None);
            let ids = vec![head.core.id.clone(), target.core.id.clone()];
            let rows = vec![
                row("file", SOURCE_FILE_KIND, 0, 8, None),
                target.clone(),
                head,
                row("next_0", "code.Function", 4, 6, Some("ef")),
                row("next_1", "code.Function", 6, 8, Some("gh")),
                row("z", "code.interstitial", 0, 2, Some("ab")),
                row("a", "code.interstitial", cut, 4, Some("cd")),
            ];
            storage
                .apply(make_changeset(target.core.scope.clone(), rows))
                .await
                .unwrap();
            if case == "whole" {
                // Valid bytes elsewhere must not be mistaken for overlapping source.
                let mut other = row("other", "code.Function", 0, 2, Some("xy"));
                other.core.locator.as_mut().unwrap().file_path = "other.rs".into();
                let mut later = row("later", "code.Function", 0, 2, Some("uv"));
                later.version = hylla_model::SnapshotWindow::open(Snapshot::committed(2).unwrap());
                for node in [other, later] {
                    storage
                        .apply(make_changeset(node.core.scope.clone(), vec![node]))
                        .await
                        .unwrap();
                }
                let foreign = hylla_model::ArtifactRef::new("other", "main").unwrap();
                let node = make_located_node(&foreign, "foreign", pin.value(), "1111111111111111");
                storage
                    .apply(make_changeset(node.core.scope.clone(), vec![node]))
                    .await
                    .unwrap();
            }
            let result = fill_function_text(
                &storage,
                SnapshotPredicate::At(pin),
                &mut target,
                |_| !hidden,
                |_, _, _| "1111111111111111".to_owned(),
            )
            .await
            .unwrap();
            assert_eq!(result.pieces, ids);
            if case == "whole" {
                assert!(result.unavailable.is_none());
                assert_eq!(target.core.content.as_deref(), Some("abcd"));
            } else {
                assert!(target.core.content.is_none());
                let message = result.unavailable.unwrap();
                assert!(
                    message.contains(if hidden { "visible" } else { "gap or overlap" }),
                    "{case}: {message}"
                );
            }
        }
    }
}
