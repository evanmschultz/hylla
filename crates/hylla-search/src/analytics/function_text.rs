//! Read declaration bytes from the graph, independently of the working tree.

use futures::TryStreamExt;
use hylla_model::{Node, NodeQuery, SnapshotPredicate, node::SOURCE_FILE_KIND};
use hylla_storage::Storage;

use crate::SearchError;

/// Most functions fit in one reply without hitting client display limits.
const PAGE_BYTES: usize = 32 * 1024;

/// A position in the source of one node at a resolved snapshot.
pub struct SourcePosition<'a> {
    id: &'a str,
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
        ceiling: hylla_model::Snapshot,
        cursor: Option<&str>,
    ) -> Result<Self, SearchError> {
        let Some(cursor) = cursor else {
            return Ok(Self {
                id,
                snapshot: ceiling,
                offset: 0,
            });
        };
        let invalid = || {
            SearchError::IncompleteSource(
                "invalid cursor for this node or snapshot; restart without the cursor".into(),
            )
        };
        let mut parts = cursor.splitn(3, ':');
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
        if parts.next() != Some(id)
            || offset == 0
            || snapshot.value() <= 0
            || !snapshot.is_committed()
            || snapshot.value() > ceiling.value()
        {
            return Err(invalid());
        }
        Ok(Self {
            id,
            snapshot,
            offset,
        })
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
            .ok_or_else(|| SearchError::IncompleteSource("cursor outside node text".into()))?;
        let cut = if rest.len() > PAGE_BYTES {
            let boundary = rest.floor_char_boundary(PAGE_BYTES);
            rest[..boundary].rfind('\n').map_or(boundary, |i| i + 1)
        } else {
            rest.len()
        };
        let end = self.offset + cut;
        let next = (end < total).then(|| format!("{}:{end}:{}", self.snapshot.value(), self.id));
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

/// Fills a function container from the content-bearing pieces of its pinned file.
/// Returns the physical ids when the declaration spans several stored nodes.
/// A child can cross a parent cut, so the file, not a single edge, bounds the read.
///
/// # Errors
/// Refuses inconsistent coverage or hidden source instead of returning partial text.
pub async fn fill_function_text(
    storage: &dyn Storage,
    at: SnapshotPredicate,
    node: &mut Node,
    visible: impl Fn(&str) -> bool,
) -> Result<Vec<hylla_model::NodeId>, SearchError> {
    let kind = node.core.kind.to_ascii_lowercase();
    if (node.core.content.is_some() && piece_id(node.core.id.as_str()).is_none())
        || !kind.starts_with("code.")
        || !(kind.contains("function") || kind.contains("method"))
    {
        return Ok(Vec::new());
    }
    let Some(target) = &node.core.locator else {
        return Ok(Vec::new());
    };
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
    if run.is_empty() && node.core.content.is_some() {
        return Ok(Vec::new());
    }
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
    let file = rows
        .iter()
        .find(|row| row.core.kind == SOURCE_FILE_KIND)
        .and_then(|row| row.core.locator.as_ref())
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
    node.core.content = Some(
        text.get(range)
            .ok_or_else(|| SearchError::IncompleteSource("invalid function span".into()))?
            .to_owned(),
    );
    Ok(run.iter().map(|row| row.core.id.clone()).collect())
}
