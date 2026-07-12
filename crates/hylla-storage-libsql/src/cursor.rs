//! libsql-adapter opaque continuation-token encoding for `nodes_page`/
//! `edges_page`.
//!
//! [`hylla_model::Cursor`] is deliberately an opaque newtype (see its own
//! module doc): only the adapter that produced a token may interpret it.
//! This adapter's resume key mirrors the `ORDER BY` clause `reads.rs` uses
//! for pagination — a single `node_id` for nodes, and the composite
//! `(from_id, to_id, edge_family, relation_kind)` identity tuple for edges —
//! so a page's
//! `next_cursor` always resumes exactly where the previous page's ordering
//! left off (SPEC §1.1.22 NO SILENT CAPS: `truncated` + `next_cursor` must
//! actually let a caller walk the rest of the result set).

use hylla_model::Cursor;

use crate::LibsqlError;

/// The unit-separator byte (`\x1f`) delimits this token's fields.
///
/// Chosen because it is a C0 control character that can never appear inside
/// a `node_id`/`from_id`/`to_id`/`edge_family`/`relation_kind` string (all of
/// those are built from printable path segments and structural identifiers),
/// so splitting on it is unambiguous without needing to escape the identity
/// strings themselves. The `relation_kind` field may be the empty-string
/// sentinel (contains / defines_value_of edges), which the encoding handles.
const SEP: char = '\u{1f}';

/// The adapter-internal resume position a paged read continues from.
///
/// Kept as an enum (rather than always encoding the edge tuple) so a node
/// cursor stays a single short string instead of empty trailing fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResumeKey {
    /// Resume after this `node_id`.
    Node(String),
    /// Resume after this `(from_id, to_id, edge_family, relation_kind)` edge
    /// identity. `relation_kind` is the empty-string sentinel for non-
    /// `depends_on` edges.
    Edge(String, String, String, String),
}

impl ResumeKey {
    /// Encodes this resume position as the opaque [`Cursor`] a `Page`
    /// carries in its `next_cursor` field.
    pub(crate) fn into_cursor(self) -> Cursor {
        match self {
            ResumeKey::Node(id) => Cursor::new(format!("n{SEP}{id}")),
            ResumeKey::Edge(from, to, family, relation) => {
                Cursor::new(format!("e{SEP}{from}{SEP}{to}{SEP}{family}{SEP}{relation}"))
            }
        }
    }

    /// Decodes a cursor previously produced by [`Self::into_cursor`] for a
    /// node page back into the `node_id` to resume after.
    ///
    /// # Errors
    /// [`LibsqlError::CorruptRow`] if `cursor` was not produced by this
    /// adapter's node encoding (wrong tag, wrong field count) — a cursor is
    /// caller-supplied input, so a malformed one is reported loudly rather
    /// than silently resuming from the wrong position.
    pub(crate) fn node_id_from(cursor: &Cursor) -> Result<String, LibsqlError> {
        let raw = cursor.as_str();
        let mut parts = raw.splitn(2, SEP);
        match (parts.next(), parts.next()) {
            (Some("n"), Some(id)) if !id.is_empty() => Ok(id.to_string()),
            _ => Err(LibsqlError::CorruptRow(format!(
                "malformed node page cursor: {raw:?}"
            ))),
        }
    }

    /// Decodes a cursor previously produced by [`Self::into_cursor`] for an
    /// edge page back into the `(from_id, to_id, edge_family, relation_kind)`
    /// tuple to resume after. `relation_kind` may legitimately be empty (the
    /// non-`depends_on` sentinel), so only the other three fields are
    /// non-empty-checked.
    ///
    /// # Errors
    /// [`LibsqlError::CorruptRow`] under the same condition as
    /// [`Self::node_id_from`].
    pub(crate) fn edge_key_from(
        cursor: &Cursor,
    ) -> Result<(String, String, String, String), LibsqlError> {
        let raw = cursor.as_str();
        let mut parts = raw.split(SEP);
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (Some("e"), Some(from), Some(to), Some(family), Some(relation), None)
                if !from.is_empty() && !to.is_empty() && !family.is_empty() =>
            {
                Ok((
                    from.to_string(),
                    to.to_string(),
                    family.to_string(),
                    relation.to_string(),
                ))
            }
            _ => Err(LibsqlError::CorruptRow(format!(
                "malformed edge page cursor: {raw:?}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn node_resume_key_round_trips_through_a_cursor() {
        let cursor = ResumeKey::Node("github.com/me/foo@main/a".to_string()).into_cursor();
        let decoded = ResumeKey::node_id_from(&cursor).expect("decode");
        assert_eq!(decoded, "github.com/me/foo@main/a");
    }

    #[test]
    fn edge_resume_key_round_trips_through_a_cursor() {
        let cursor = ResumeKey::Edge(
            "a".to_string(),
            "b".to_string(),
            "depends_on".to_string(),
            "imports".to_string(),
        )
        .into_cursor();
        let decoded = ResumeKey::edge_key_from(&cursor).expect("decode");
        assert_eq!(
            decoded,
            (
                "a".to_string(),
                "b".to_string(),
                "depends_on".to_string(),
                "imports".to_string()
            )
        );
    }

    #[test]
    fn node_decode_rejects_an_edge_cursor() {
        let cursor = ResumeKey::Edge(
            "a".to_string(),
            "b".to_string(),
            "depends_on".to_string(),
            "imports".to_string(),
        )
        .into_cursor();
        let err = ResumeKey::node_id_from(&cursor).unwrap_err();
        assert!(matches!(err, LibsqlError::CorruptRow(_)));
    }

    #[test]
    fn edge_decode_rejects_a_node_cursor() {
        let cursor = ResumeKey::Node("x".to_string()).into_cursor();
        let err = ResumeKey::edge_key_from(&cursor).unwrap_err();
        assert!(matches!(err, LibsqlError::CorruptRow(_)));
    }

    #[test]
    fn node_decode_rejects_a_foreign_cursor() {
        let foreign = Cursor::new("rowid:42");
        let err = ResumeKey::node_id_from(&foreign).unwrap_err();
        assert!(matches!(err, LibsqlError::CorruptRow(_)));
    }
}
