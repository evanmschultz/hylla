//! Shared DQL query-building + row-parsing helpers used by this crate's read
//! side (`reads.rs`) and search projection (`search.rs`).
//!
//! Centralizing predicate-filter construction and the node/edge row shapes
//! here means both modules build their DQL query bodies from the exact same
//! escaping/filter logic `crate::apply`/`crate::schema` already established
//! for writes, rather than each re-deriving it — and a single `NodeRow`/
//! `EdgeRow` shape is the one place a stored row is reconstructed back into a
//! [`Node`]/[`Edge`] domain value.
//!
//! # Ordering + pagination key: `hylla.identity`
//!
//! Every node/edge row already carries a globally-unique `hylla.identity`
//! string (`@index(exact) @upsert`, per `schema.rs`) that fully encodes its
//! composite key — including `version_start`, so it is unique even across a
//! re-opened identity's history rows. `@index(exact)` on a string predicate
//! supports BOTH `orderasc` and inequality filters (`gt`) in DQL, so this one
//! predicate is exactly what `reads.rs` needs to give every paged/streamed
//! read a stable total order and an opaque, resumable cursor — without
//! needing a second, edge-specific composite ordering the way
//! `hylla-storage-turso::cursor::ResumeKey` does for SQL's row-value
//! comparisons.

use hylla_model::{
    ArtifactRef, ConfidenceTier, Cursor, Edge, Enrichment, Locator, Node, NodeCore, NodeId,
    NodeIdBuilder, Page, Scope, Version, VersionWindow,
};
use serde::Deserialize;

use crate::apply::DgraphError;
use crate::schema::{dql_string_literal, scope_identity_segments};

/// Predicates projected back for a full [`Node`] row (`reads.rs`).
pub(crate) const NODE_FIELDS: &str = "hylla.identity hylla.scope_kind hylla.artifact_id \
     hylla.branch hylla.node_id hylla.kind hylla.name hylla.locator_json hylla.version_start \
     hylla.version_end hylla.enrichment_json hylla.content";

/// Predicates projected back for a full [`Edge`] row (`reads.rs`).
pub(crate) const EDGE_FIELDS: &str = "hylla.identity hylla.scope_kind hylla.artifact_id \
     hylla.branch hylla.from_id hylla.to_id hylla.edge_kind hylla.algo_provenance \
     hylla.confidence hylla.confidence_tier hylla.version_start hylla.version_end";

/// One deserialized row from a [`NODE_FIELDS`]-shaped DQL query result.
#[derive(Debug, Deserialize)]
pub(crate) struct NodeRow {
    #[serde(rename = "hylla.identity")]
    pub(crate) identity: String,
    #[serde(rename = "hylla.scope_kind")]
    scope_kind: String,
    #[serde(rename = "hylla.artifact_id")]
    artifact_id: String,
    #[serde(rename = "hylla.branch")]
    branch: String,
    #[serde(rename = "hylla.node_id")]
    node_id: String,
    #[serde(rename = "hylla.kind")]
    kind: String,
    #[serde(rename = "hylla.name")]
    name: String,
    #[serde(rename = "hylla.locator_json")]
    locator_json: Option<String>,
    #[serde(rename = "hylla.version_start")]
    version_start: i64,
    #[serde(rename = "hylla.version_end")]
    version_end: Option<i64>,
    #[serde(rename = "hylla.enrichment_json")]
    enrichment_json: Option<String>,
    #[serde(rename = "hylla.content")]
    content: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct NodeRowsResponse {
    #[serde(default)]
    pub(crate) q: Vec<NodeRow>,
}

/// One deserialized row from an [`EDGE_FIELDS`]-shaped DQL query result.
#[derive(Debug, Deserialize)]
pub(crate) struct EdgeRow {
    #[serde(rename = "hylla.identity")]
    pub(crate) identity: String,
    #[serde(rename = "hylla.scope_kind")]
    scope_kind: String,
    #[serde(rename = "hylla.artifact_id")]
    artifact_id: String,
    #[serde(rename = "hylla.branch")]
    branch: String,
    #[serde(rename = "hylla.from_id")]
    from_id: String,
    #[serde(rename = "hylla.to_id")]
    to_id: String,
    #[serde(rename = "hylla.edge_kind")]
    kind: String,
    #[serde(rename = "hylla.algo_provenance")]
    algo_provenance: String,
    #[serde(rename = "hylla.confidence")]
    confidence: f64,
    #[serde(rename = "hylla.confidence_tier")]
    confidence_tier: String,
    #[serde(rename = "hylla.version_start")]
    version_start: i64,
    #[serde(rename = "hylla.version_end")]
    version_end: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct EdgeRowsResponse {
    #[serde(default)]
    pub(crate) q: Vec<EdgeRow>,
}

/// Parses `json` (a DQL query response body) into `T`, treating an empty
/// body as "matched nothing" — the same permissive parse
/// `crate::apply::parse_query_json` uses for its own query responses.
pub(crate) fn parse_rows<T: serde::de::DeserializeOwned>(json: &[u8]) -> Result<T, DgraphError> {
    if json.is_empty() {
        return Ok(serde_json::from_slice(b"{}")?);
    }
    serde_json::from_slice(json).map_err(DgraphError::from)
}

/// Builds the one DQL query body every `reads.rs`/`search.rs` read issues:
/// a single named block over `type_name` (`"HyllaNode"`/`"HyllaEdge"`),
/// ordered ascending by `hylla.identity`, filtered by `clauses` (ANDed
/// together), optionally capped by `first`.
pub(crate) fn build_query(
    type_name: &str,
    fields: &str,
    clauses: &[String],
    first: Option<i64>,
) -> String {
    let mut root_args = format!("func: type({type_name}), orderasc: hylla.identity");
    if let Some(first) = first {
        root_args.push_str(&format!(", first: {first}"));
    }
    let filter = if clauses.is_empty() {
        String::new()
    } else {
        format!(" @filter({})", clauses.join(" AND "))
    };
    format!("{{ q({root_args}){filter} {{ {fields} }} }}")
}

/// Renders the `(scope_kind, artifact_id, branch)` equality clause shared by
/// every scoped node/edge read — the read-side mirror of
/// `crate::apply`'s identical write-side filter fragment.
pub(crate) fn scope_clause(scope: &Scope) -> String {
    let (kind, id, branch) = scope_identity_segments(scope);
    format!(
        "eq(hylla.scope_kind, {}) AND eq(hylla.artifact_id, {}) AND eq(hylla.branch, {})",
        dql_string_literal(kind),
        dql_string_literal(id),
        dql_string_literal(branch),
    )
}

/// Renders an `(eq(pred, k1) OR eq(pred, k2) OR ...)` clause for a non-empty
/// kind allow-list, or `None` when `kinds` is empty — an empty list means
/// "any kind" (no filter), matching `hylla_model::NodeQuery`/`EdgeQuery`'s own
/// documented convention.
pub(crate) fn kinds_clause<S: AsRef<str>>(pred: &str, kinds: &[S]) -> Option<String> {
    if kinds.is_empty() {
        return None;
    }
    let parts: Vec<String> = kinds
        .iter()
        .map(|k| format!("eq({pred}, {})", dql_string_literal(k.as_ref())))
        .collect();
    Some(format!("({})", parts.join(" OR ")))
}

/// Renders the shared HEAD-vs-`as_of_version` predicate: `None` selects the
/// open (HEAD) window; `Some(v)` selects whichever row's
/// `[version_start, version_end)` window actually contains `v`, including a
/// closed history row — mirrors `hylla-storage-turso::reads::push_version_predicate`.
pub(crate) fn version_clause(as_of: Option<Version>) -> String {
    match as_of {
        Some(v) => format!(
            "le(hylla.version_start, {v}) AND (NOT has(hylla.version_end) OR gt(hylla.version_end, {v}))",
            v = v.value()
        ),
        None => "NOT has(hylla.version_end)".to_string(),
    }
}

/// Renders the cursor-resume clause: only rows whose `hylla.identity` sorts
/// strictly after `after` (this adapter's opaque cursor payload).
pub(crate) fn after_clause(after: &Cursor) -> String {
    format!("gt(hylla.identity, {})", dql_string_literal(after.as_str()))
}

/// Turns an over-fetched (`limit + 1`) batch of `T` into a `Page<T>`,
/// deriving the resume cursor from `identity_of`'s last KEPT item — the
/// generic sibling of `hylla-storage-turso::page::build_page`, parameterized
/// over this adapter's single `hylla.identity` cursor key instead of that
/// crate's node/edge-specific `ResumeKey`.
pub(crate) fn build_page<T>(
    mut items: Vec<T>,
    limit: std::num::NonZeroU32,
    identity_of: impl Fn(&T) -> &str,
) -> Page<T> {
    let limit = limit.get() as usize;
    if items.len() > limit {
        items.truncate(limit);
        let cursor = items
            .last()
            .map(|t| Cursor::new(identity_of(t)))
            .expect("truncate(limit) with limit >= 1 always leaves at least one item");
        Page::truncated(items, cursor)
    } else {
        Page::complete(items)
    }
}

/// Reconstructs a [`Scope`] from a row's `(scope_kind, artifact_id, branch)`
/// columns — the inverse of `crate::schema::scope_identity_segments`.
///
/// # Errors
/// [`DgraphError::CorruptRow`] if `scope_kind` is neither `"artifact"` nor
/// `"corpus"`, or the stored `artifact_id`/`branch` no longer construct a
/// valid [`ArtifactRef`].
fn scope_from_columns(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<Scope, DgraphError> {
    match scope_kind {
        "artifact" => {
            let r = ArtifactRef::new(artifact_id, branch)
                .map_err(|e| DgraphError::CorruptRow(e.to_string()))?;
            Ok(Scope::Artifact(r))
        }
        "corpus" => Ok(Scope::Corpus),
        other => Err(DgraphError::CorruptRow(format!(
            "unknown stored scope_kind: {other:?}"
        ))),
    }
}

/// Reconstructs the [`NodeId`] a stored `hylla.node_id`/`hylla.from_id`/
/// `hylla.to_id` value represents — the read-side inverse of
/// `NodeIdBuilder`'s `"<artifact_id>@<branch>[/<segment>]"` encoding.
/// Mirrors `hylla-storage-turso::reads::parse_node_id` exactly (see that
/// function's doc comment for why re-deriving the prefix+segment split and
/// replaying it through the real builder is safe).
pub(crate) fn parse_node_id(raw: &str) -> Result<NodeId, DgraphError> {
    let at = raw
        .find('@')
        .ok_or_else(|| DgraphError::CorruptRow(format!("stored node id missing '@': {raw:?}")))?;
    let artifact_id = &raw[..at];
    let after_at = &raw[at + 1..];

    let (branch, rest) = match after_at.find('/') {
        Some(slash) => (&after_at[..slash], Some(&after_at[slash + 1..])),
        None => (after_at, None),
    };

    let artifact = ArtifactRef::new(artifact_id, branch)
        .map_err(|e| DgraphError::CorruptRow(e.to_string()))?;
    let builder = NodeIdBuilder::new(&artifact);
    Ok(match rest {
        Some(segment) => builder.segment(segment).build(),
        None => builder.build(),
    })
}

/// Maps a stored `hylla.confidence_tier` value back to [`ConfidenceTier`] —
/// the inverse of `crate::apply::confidence_tier_str`.
fn confidence_tier_from_str(raw: &str) -> Result<ConfidenceTier, DgraphError> {
    match raw {
        "EXTRACTED" => Ok(ConfidenceTier::Extracted),
        "INFERRED" => Ok(ConfidenceTier::Inferred),
        "AMBIGUOUS" => Ok(ConfidenceTier::Ambiguous),
        other => Err(DgraphError::CorruptRow(format!(
            "unknown stored confidence_tier: {other:?}"
        ))),
    }
}

/// Reconstructs a [`Node`] from one [`NodeRow`].
pub(crate) fn row_to_node(row: NodeRow) -> Result<Node, DgraphError> {
    let scope = scope_from_columns(&row.scope_kind, &row.artifact_id, &row.branch)?;
    let id = parse_node_id(&row.node_id)?;
    let locator = row
        .locator_json
        .map(|json| serde_json::from_str::<Locator>(&json))
        .transpose()?;
    let enrichment = row
        .enrichment_json
        .map(|json| serde_json::from_str::<Enrichment>(&json))
        .transpose()?;

    Ok(Node {
        core: NodeCore {
            id,
            scope,
            kind: row.kind.into(),
            name: row.name.into(),
            locator,
            content: row.content,
        },
        version: VersionWindow {
            version_start: Version::new(row.version_start),
            version_end: row.version_end.map(Version::new),
        },
        enrichment,
    })
}

/// Reconstructs an [`Edge`] from one [`EdgeRow`].
pub(crate) fn row_to_edge(row: EdgeRow) -> Result<Edge, DgraphError> {
    let scope = scope_from_columns(&row.scope_kind, &row.artifact_id, &row.branch)?;
    let from = parse_node_id(&row.from_id)?;
    let to = parse_node_id(&row.to_id)?;
    let confidence_tier = confidence_tier_from_str(&row.confidence_tier)?;

    Ok(Edge {
        from,
        to,
        kind: row.kind.into(),
        scope,
        algo_provenance: row.algo_provenance.into(),
        #[allow(clippy::cast_possible_truncation)]
        confidence: row.confidence as f32,
        confidence_tier,
        version: VersionWindow {
            version_start: Version::new(row.version_start),
            version_end: row.version_end.map(Version::new),
        },
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn parse_rows_treats_empty_body_as_no_matches() {
        let parsed: NodeRowsResponse = parse_rows(b"").unwrap();
        assert!(parsed.q.is_empty());
    }

    #[test]
    fn build_query_with_no_clauses_omits_the_filter_block() {
        let q = build_query("HyllaNode", NODE_FIELDS, &[], None);
        assert!(!q.contains("@filter"));
        assert!(q.contains("func: type(HyllaNode), orderasc: hylla.identity"));
    }

    #[test]
    fn build_query_appends_first_and_joins_clauses_with_and() {
        let clauses = vec![
            "eq(hylla.kind, \"x\")".to_string(),
            "NOT has(y)".to_string(),
        ];
        let q = build_query("HyllaNode", NODE_FIELDS, &clauses, Some(11));
        assert!(q.contains("first: 11"));
        assert!(q.contains("@filter(eq(hylla.kind, \"x\") AND NOT has(y))"));
    }

    #[test]
    fn kinds_clause_is_none_for_an_empty_list() {
        let empty: Vec<String> = Vec::new();
        assert_eq!(kinds_clause("hylla.kind", &empty), None);
    }

    #[test]
    fn kinds_clause_ors_multiple_kinds() {
        let kinds = vec!["a".to_string(), "b".to_string()];
        let clause = kinds_clause("hylla.kind", &kinds).unwrap();
        assert_eq!(clause, "(eq(hylla.kind, \"a\") OR eq(hylla.kind, \"b\"))");
    }

    #[test]
    fn version_clause_head_requires_no_version_end() {
        assert_eq!(version_clause(None), "NOT has(hylla.version_end)");
    }

    #[test]
    fn version_clause_as_of_bounds_both_ends() {
        let clause = version_clause(Some(Version::new(3)));
        assert!(clause.contains("le(hylla.version_start, 3)"));
        assert!(clause.contains("gt(hylla.version_end, 3)"));
    }

    #[test]
    fn after_clause_embeds_the_escaped_cursor() {
        let clause = after_clause(&Cursor::new("artifact|a|main|x|1"));
        assert_eq!(clause, "gt(hylla.identity, \"artifact|a|main|x|1\")");
    }

    #[test]
    fn build_page_reports_truncated_and_derives_cursor_from_last_kept_item() {
        let limit = std::num::NonZeroU32::new(2).unwrap();
        let page = build_page(vec!["a", "b", "c"], limit, |s| s);
        assert_eq!(page.items, vec!["a", "b"]);
        assert!(page.truncated);
        assert_eq!(page.next_cursor, Some(Cursor::new("b")));
    }

    #[test]
    fn build_page_under_limit_is_complete() {
        let limit = std::num::NonZeroU32::new(5).unwrap();
        let page = build_page(vec!["a"], limit, |s| s);
        assert!(!page.truncated);
        assert_eq!(page.next_cursor, None);
    }

    #[test]
    fn parse_node_id_round_trips_a_segment_id() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let parsed = parse_node_id(id.as_str()).unwrap();
        assert_eq!(parsed, id);
    }

    #[test]
    fn parse_node_id_rejects_a_string_with_no_at_sign() {
        let err = parse_node_id("no-at-sign").unwrap_err();
        assert!(matches!(err, DgraphError::CorruptRow(_)));
    }

    #[test]
    fn confidence_tier_from_str_round_trips_every_variant() {
        assert!(matches!(
            confidence_tier_from_str("EXTRACTED").unwrap(),
            ConfidenceTier::Extracted
        ));
        assert!(matches!(
            confidence_tier_from_str("INFERRED").unwrap(),
            ConfidenceTier::Inferred
        ));
        assert!(matches!(
            confidence_tier_from_str("AMBIGUOUS").unwrap(),
            ConfidenceTier::Ambiguous
        ));
        assert!(matches!(
            confidence_tier_from_str("bogus"),
            Err(DgraphError::CorruptRow(_))
        ));
    }

    #[test]
    fn scope_from_columns_reconstructs_corpus_and_artifact() {
        assert_eq!(scope_from_columns("corpus", "", "").unwrap(), Scope::Corpus);
        let scope = scope_from_columns("artifact", "github.com/me/foo", "main").unwrap();
        assert_eq!(
            scope,
            Scope::Artifact(ArtifactRef::new("github.com/me/foo", "main").unwrap())
        );
        assert!(matches!(
            scope_from_columns("bogus", "", ""),
            Err(DgraphError::CorruptRow(_))
        ));
    }
}
