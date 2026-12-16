//! Read declaration bytes from the graph, independently of the working tree.

use futures::TryStreamExt;
use hylla_model::{Node, NodeQuery, SnapshotPredicate, node::SOURCE_FILE_KIND};
use hylla_storage::Storage;

use crate::SearchError;

/// Fills a function container from the content-bearing pieces of its pinned file.
/// A child can cross a parent cut, so the file, not a single edge, bounds the read.
///
/// # Errors
/// Refuses inconsistent coverage or hidden source instead of returning partial text.
pub async fn fill_function_text(
    storage: &dyn Storage,
    at: SnapshotPredicate,
    node: &mut Node,
    visible: impl Fn(&str) -> bool,
) -> Result<(), SearchError> {
    let kind = node.core.kind.to_ascii_lowercase();
    if node.core.content.is_some()
        || !kind.starts_with("code.")
        || !(kind.contains("function") || kind.contains("method"))
    {
        return Ok(());
    }
    let Some(target) = &node.core.locator else {
        return Ok(());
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
    Ok(())
}
