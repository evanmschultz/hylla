//! This adapter's opaque continuation-token encoding for `nodes_page`/
//! `edges_page`.
//!
//! [`hylla_model::Cursor`] is deliberately an opaque newtype (see its own
//! module doc): only the adapter that produced a token may interpret it.
//! A token carries EVERY key the page's read orders by — the same keys its
//! stream resumes on — so a page resumes exactly where the previous one left
//! off (SPEC §1.1.22 NO SILENT CAPS: `truncated` + `next_cursor` must let a
//! caller walk the whole result set). A token naming only the identity would
//! skip every later window of that identity in a history read.

use hylla_model::Cursor;
use rusqlite::types::Value;

use crate::SqliteError;

/// Which read a token belongs to, so one read's token is refused by the
/// other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResumeKind {
    /// A `nodes_page` token.
    Node,
    /// An `edges_page` token.
    Edge,
}

impl ResumeKind {
    fn tag(self) -> char {
        match self {
            Self::Node => 'n',
            Self::Edge => 'e',
        }
    }
}

/// The key values of the last row a page returned, in the read's key order.
///
/// Every value is TEXT or INTEGER: those are the only types a key column
/// holds, and a value of any other type is refused rather than encoded.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResumeKey {
    kind: ResumeKind,
    values: Vec<Value>,
}

impl ResumeKey {
    /// # Errors
    /// [`SqliteError::CorruptRow`] for a key value that is neither TEXT nor
    /// INTEGER.
    pub(crate) fn new(kind: ResumeKind, values: Vec<Value>) -> Result<Self, SqliteError> {
        if let Some(bad) = values
            .iter()
            .find(|v| !matches!(v, Value::Text(_) | Value::Integer(_)))
        {
            return Err(SqliteError::CorruptRow(format!(
                "a page key holds {bad:?}, which is neither text nor an integer"
            )));
        }
        Ok(Self { kind, values })
    }

    /// The values to resume strictly after.
    pub(crate) fn values(&self) -> &[Value] {
        &self.values
    }

    /// Encodes this position as the opaque [`Cursor`] a `Page` carries.
    ///
    /// Each text is length-prefixed, so no byte it holds can be mistaken for
    /// a delimiter.
    pub(crate) fn into_cursor(self) -> Cursor {
        let mut token = String::from(self.kind.tag());
        for value in &self.values {
            match value {
                Value::Text(text) => {
                    token.push('t');
                    token.push_str(&text.len().to_string());
                    token.push(':');
                    token.push_str(text);
                }
                Value::Integer(n) => {
                    token.push('i');
                    token.push_str(&n.to_string());
                    token.push(';');
                }
                // `new` admits only the two arms above.
                Value::Null | Value::Real(_) | Value::Blob(_) => {
                    unreachable!("ResumeKey::new refuses {value:?}")
                }
            }
        }
        Cursor::new(token)
    }

    /// Decodes a token [`Self::into_cursor`] produced for a `kind` read whose
    /// keys are `keys`.
    ///
    /// # Errors
    /// [`SqliteError::CorruptRow`] when the token is not this adapter's, is a
    /// token of the other read, or does not carry exactly one value of the
    /// right type per key — a cursor is caller input, and resuming from a
    /// position it does not state would skip rows or repeat them silently.
    pub(crate) fn decode(
        cursor: &Cursor,
        kind: ResumeKind,
        keys: &[&str],
    ) -> Result<Self, SqliteError> {
        let raw = cursor.as_str();
        let corrupt = || SqliteError::CorruptRow(format!("malformed page cursor: {raw:?}"));
        let mut rest = raw.strip_prefix(kind.tag()).ok_or_else(corrupt)?;
        let mut values = Vec::new();
        while let Some(tag) = rest.chars().next() {
            let body = &rest[tag.len_utf8()..];
            match tag {
                't' => {
                    let (len, body) = body.split_once(':').ok_or_else(corrupt)?;
                    let len: usize = len.parse().map_err(|_| corrupt())?;
                    let text = body.get(..len).ok_or_else(corrupt)?;
                    values.push(Value::Text(text.to_owned()));
                    rest = &body[len..];
                }
                'i' => {
                    let (n, body) = body.split_once(';').ok_or_else(corrupt)?;
                    values.push(Value::Integer(n.parse().map_err(|_| corrupt())?));
                    rest = body;
                }
                _ => return Err(corrupt()),
            }
        }
        let fits = values.len() == keys.len()
            && values.iter().zip(keys).all(|(value, key)| {
                if matches!(*key, "version_start" | "edit_start" | "edit_end") {
                    matches!(value, Value::Integer(_))
                } else {
                    matches!(value, Value::Text(_))
                }
            });
        if !fits {
            return Err(corrupt());
        }
        Ok(Self { kind, values })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const EDGE_KEYS: [&str; 8] = [
        "scope_kind",
        "artifact_id",
        "branch",
        "from_id",
        "to_id",
        "edge_family",
        "relation_kind",
        "version_start",
    ];

    fn text(raw: &str) -> Value {
        Value::Text(raw.to_owned())
    }

    /// Every key survives the round trip, including an empty text, a text
    /// holding the characters the encoding itself uses, and a negative
    /// integer.
    #[test]
    fn a_resume_key_round_trips_every_key_through_a_cursor() {
        let values = vec![
            text("artifact"),
            text("github.com/me/foo"),
            text("main"),
            text("a:1;t2:\u{1f}"),
            text("b"),
            text("depends_on"),
            text(""),
            Value::Integer(-7),
        ];
        let key = ResumeKey::new(ResumeKind::Edge, values.clone()).expect("key");
        let decoded =
            ResumeKey::decode(&key.into_cursor(), ResumeKind::Edge, &EDGE_KEYS).expect("decode");
        assert_eq!(decoded.values(), values.as_slice());
    }

    #[test]
    fn node_and_edge_history_cursors_keep_the_integer_edit_start() {
        for kind in [ResumeKind::Node, ResumeKind::Edge] {
            let keys: &[&str] = match kind {
                ResumeKind::Node => &["node_id", "edit_start"],
                ResumeKind::Edge => &["from_id", "to_id", "edit_start"],
            };
            let mut values = vec![text("identity"); keys.len() - 1];
            values.push(Value::Integer(2_000_000));
            let cursor = ResumeKey::new(kind, values.clone()).unwrap().into_cursor();
            assert_eq!(
                ResumeKey::decode(&cursor, kind, keys).unwrap().values(),
                values
            );
            let mut invalid = values;
            *invalid.last_mut().unwrap() = text("2000000");
            let cursor = ResumeKey::new(kind, invalid).unwrap().into_cursor();
            assert!(ResumeKey::decode(&cursor, kind, keys).is_err());
        }
    }

    #[test]
    fn closed_delta_cursors_keep_both_integer_edit_stamps() {
        for (kind, keys, old_keys) in [
            (
                ResumeKind::Node,
                &["edit_end", "node_id", "edit_start"][..],
                &["node_id", "edit_start"][..],
            ),
            (
                ResumeKind::Edge,
                &[
                    "edit_end",
                    "from_id",
                    "to_id",
                    "edge_family",
                    "relation_kind",
                    "edit_start",
                ][..],
                &[
                    "from_id",
                    "to_id",
                    "edge_family",
                    "relation_kind",
                    "edit_start",
                ][..],
            ),
        ] {
            let mut values = vec![Value::Integer(3_000_000)];
            values.extend((1..keys.len() - 1).map(|_| text("identity")));
            values.push(Value::Integer(1_000_000));
            let cursor = ResumeKey::new(kind, values.clone()).unwrap().into_cursor();
            assert_eq!(
                ResumeKey::decode(&cursor, kind, keys).unwrap().values(),
                values
            );
            assert!(ResumeKey::decode(&cursor, kind, old_keys).is_err());
            let old = ResumeKey::new(kind, values[1..].to_vec())
                .unwrap()
                .into_cursor();
            assert!(ResumeKey::decode(&old, kind, keys).is_err());
            for position in [0, values.len() - 1] {
                let mut invalid = values.clone();
                invalid[position] = text("3000000");
                let invalid = ResumeKey::new(kind, invalid).unwrap().into_cursor();
                assert!(ResumeKey::decode(&invalid, kind, keys).is_err());
            }
        }
    }

    #[test]
    fn one_reads_cursor_is_refused_by_the_other() {
        let cursor = ResumeKey::new(ResumeKind::Node, vec![text("x")])
            .expect("key")
            .into_cursor();
        let err = ResumeKey::decode(&cursor, ResumeKind::Edge, &["node_id"]).unwrap_err();
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// A cursor from a read keyed differently — a HEAD page's cursor handed to
    /// a history read, or a scoped one to an unscoped read — is refused rather
    /// than resumed from a position it does not state.
    #[test]
    fn a_cursor_for_other_keys_is_refused() {
        let cursor = ResumeKey::new(ResumeKind::Node, vec![text("x")])
            .expect("key")
            .into_cursor();
        for keys in [&["node_id", "version_start"][..], &[][..]] {
            let err = ResumeKey::decode(&cursor, ResumeKind::Node, keys).unwrap_err();
            assert!(matches!(err, SqliteError::CorruptRow(_)), "{keys:?}");
        }
        let err = ResumeKey::decode(&cursor, ResumeKind::Node, &["version_start"]).unwrap_err();
        assert!(matches!(err, SqliteError::CorruptRow(_)), "wrong type");
    }

    #[test]
    fn a_foreign_or_truncated_cursor_is_refused() {
        for raw in ["rowid:42", "n", "nt5:ab", "nt:ab", "ni12", "nx", "n\u{e9}"] {
            let decoded = ResumeKey::decode(&Cursor::new(raw), ResumeKind::Node, &["node_id"]);
            assert!(
                matches!(decoded, Err(SqliteError::CorruptRow(_))),
                "{raw}: {decoded:?}"
            );
        }
    }

    #[test]
    fn a_key_value_that_is_neither_text_nor_integer_is_refused() {
        for bad in [Value::Null, Value::Real(1.0), Value::Blob(vec![1])] {
            let err = ResumeKey::new(ResumeKind::Node, vec![bad]).unwrap_err();
            assert!(matches!(err, SqliteError::CorruptRow(_)));
        }
    }
}
