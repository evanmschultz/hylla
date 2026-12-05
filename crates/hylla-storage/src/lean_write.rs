//! The write of a Lean board file: one call, one transaction, one write
//! number from the board clock.
//!
//! A Lean board file keeps one current row per item, edited in place, and
//! the history of each change in a change table. Each write raises the board
//! clock once and stamps every row it touches with that one number. These
//! types carry what a write does, in order; the storage adapter checks and
//! writes them. Building the patch, the text hash and the change line is the
//! board graph's work: the adapter stores the bytes it is given.

use hylla_model::{Edge, EdgeFamily, Node, NodeId, Snapshot};

/// One write on a Lean board file: its row operations, in order, and its
/// change rows. Every change row takes the write's one number; the change
/// table is keyed by (number, item, field), so a write holds at most one
/// change row per item and field.
#[derive(Debug, Clone, PartialEq)]
pub struct LeanBoardWrite {
    /// The row operations, applied in order. Each check reads the rows as
    /// the operations before it left them.
    pub ops: Vec<LeanOp>,
    /// The change rows this write appends, each numbered with the write's
    /// number, zero or more. Each names an item that has a row after the
    /// operations, or one an operation of this write removed.
    pub changes: Vec<LeanChange>,
}

/// One row operation of a [`LeanBoardWrite`].
#[derive(Debug, Clone, PartialEq)]
pub enum LeanOp {
    /// Makes a new item row. Its start and its `changed_seq` are the write's
    /// number; the node's own window is not read, and a closed one is
    /// refused. An item of that id must not exist. A removal trace of that id
    /// is deleted, since the item exists again.
    MakeNode {
        /// The item.
        node: Node,
        /// Who made it. Never empty.
        maker: String,
    },
    /// Rewrites an item row in place: every stored field but the row's
    /// start and its maker, and `changed_seq` becomes the write's number. The
    /// node's own window is not read, and a closed one is refused.
    UpdateNode {
        /// The item as it is after the write.
        node: Node,
        /// The item's `changed_seq` as the writer last read it. Any other
        /// value refuses the write as drift.
        expected: Snapshot,
    },
    /// Deletes an item row and its place row, and records its removal under
    /// the item's id. A link that still names the item, or a place row that
    /// names it as parent, refuses the write: remove each link and move each
    /// child first, in the same write.
    RemoveNode {
        /// The item.
        id: NodeId,
        /// The item's `changed_seq` as the writer last read it.
        expected: Snapshot,
        /// The removal trace, kept under the item's id.
        trace: LeanTrace,
    },
    /// Writes a card's place row whole, and stamps the card's row with the
    /// write's number, so a reader of what changed sees the move. The item
    /// must be a card, and a parent must have a row.
    PutPlace {
        /// The place.
        place: LeanPlace,
        /// The card's `changed_seq` as the writer last read it, or `None` to
        /// write without that check. The card's row must exist.
        expected: Option<Snapshot>,
    },
    /// Ends a card's saved order: when its place row holds a saved rank,
    /// sets it to none and stamps the card's row with the write's number; a
    /// place with no saved rank is left as it is, the card's number too.
    /// Every other field of the place stays as stored, and no number is
    /// checked, so a move that landed since the writer read the card neither
    /// refuses the write nor is undone by it. The card must have a place row.
    ClearSavedRank {
        /// The card.
        card: NodeId,
    },
    /// Makes a link row that opens at the write's number. That link must not
    /// exist, and both its ends must have a row. The link's removal trace,
    /// under [`lean_link_trace_id`], is deleted.
    MakeEdge {
        /// The link. Its scope must be the write's scope; its own window is
        /// not read, and a closed one is refused.
        edge: Edge,
    },
    /// Deletes a link row and records its removal under
    /// [`lean_link_trace_id`].
    RemoveEdge {
        /// The link's source.
        from: NodeId,
        /// The link's target.
        to: NodeId,
        /// The link's family.
        edge_family: EdgeFamily,
        /// The link's relation, `None` for a link stored without one.
        relation_kind: Option<String>,
        /// The write number the link opened at, as the writer last read it.
        /// A link that opened at another number, or is gone, refuses the
        /// write as drift.
        expected: Snapshot,
        /// The removal trace.
        trace: LeanTrace,
    },
}

/// The id a link's removal trace is kept under, beside items' traces, which
/// are kept under their node ids.
///
/// It starts with U+001F, the unit separator, and its fields are parted by
/// it. No item's id can start with it: an item's id begins with its scope's
/// artifact id, which is never empty and holds no control character. The two
/// ends carry their byte lengths, so an end that holds the separator itself
/// never makes two links share an id. The family's names hold no separator,
/// and the relation is last, so it may hold anything.
#[must_use]
pub fn lean_link_trace_id(
    from: &NodeId,
    to: &NodeId,
    edge_family: EdgeFamily,
    relation_kind: Option<&str>,
) -> String {
    const SEP: char = '\u{1f}';
    let (from, to) = (from.as_str(), to.as_str());
    format!(
        "{SEP}link{SEP}{}{SEP}{from}{SEP}{}{SEP}{to}{SEP}{}{SEP}{}",
        from.len(),
        to.len(),
        edge_family.as_str(),
        relation_kind.unwrap_or("")
    )
}

/// What a removal trace records beside its id and the write's number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeanTrace {
    /// What was removed: an item's kind, or a link's. Never empty.
    pub kind: String,
    /// The card the removed thing belonged to, when it had one.
    pub card: Option<NodeId>,
    /// The column that card sat in, when known.
    pub column: Option<String>,
}

/// Where a card sits on the board: one row per card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeanPlace {
    /// The card.
    pub card: NodeId,
    /// Its column. Never empty.
    pub column: String,
    /// Its saved order key in base 62, or `None` when no saved order holds.
    pub saved_rank: Option<String>,
    /// Whether it is pinned.
    pub pinned: bool,
    /// Whether it is archived.
    pub archived: bool,
    /// Its colour, when it has one.
    pub colour: Option<String>,
    /// Its parent card, when it has one.
    pub parent: Option<NodeId>,
}

/// What one change row records about one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeanChangeField {
    /// The body text.
    Text,
    /// The title.
    Title,
    /// The column.
    Column,
    /// The pin.
    Pin,
    /// The archive flag.
    Archive,
    /// The colour.
    Colour,
    /// The kind.
    Kind,
    /// The parent card.
    Parent,
    /// Who holds the item.
    Owner,
    /// A link.
    Link,
    /// A question's settle.
    Settle,
    /// The item's removal.
    Delete,
}

impl LeanChangeField {
    /// Every field, in declaration order.
    pub const ALL: [Self; 12] = [
        Self::Text,
        Self::Title,
        Self::Column,
        Self::Pin,
        Self::Archive,
        Self::Colour,
        Self::Kind,
        Self::Parent,
        Self::Owner,
        Self::Link,
        Self::Settle,
        Self::Delete,
    ];

    /// The stored name. This enum is the one list of stored names: the
    /// table holds no list of its own, so a new field needs no table rebuild.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Title => "title",
            Self::Column => "column",
            Self::Pin => "pin",
            Self::Archive => "archive",
            Self::Colour => "colour",
            Self::Kind => "kind",
            Self::Parent => "parent",
            Self::Owner => "owner",
            Self::Link => "link",
            Self::Settle => "settle",
            Self::Delete => "delete",
        }
    }
}

/// One change row: what one write changed on one field of one item, with
/// what it takes to rebuild the older version. The adapter stores these
/// bytes as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeanChange {
    /// The item, by id.
    pub item: NodeId,
    /// When, as RFC 3339 text, stored verbatim. At least 20 characters.
    pub at: String,
    /// Who made the change. Never empty.
    pub author: String,
    /// What changed.
    pub field: LeanChangeField,
    /// The older value of a field that is not text.
    pub old_value: Option<String>,
    /// The write number the older version was written at.
    pub old_written_seq: Option<Snapshot>,
    /// The bytes that turn the newer text into the older one.
    pub patch: Option<Vec<u8>>,
    /// Whether the row holds the older text whole.
    pub whole: bool,
    /// The first 8 bytes of the SHA-256 of the text this row rebuilds.
    pub text_hash: Option<[u8; 8]>,
    /// Who the change was sent to, as the board writes the list.
    pub to_list: Option<String>,
}

/// What one [`crate::Storage::lean_board_write`] call wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeanBoardWritten {
    /// The write's number: the board clock's new value, the `changed_seq` of
    /// every row it touched, and the number of each of its change rows.
    pub seq: Snapshot,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each field keeps its own stored name, and no two share one.
    #[test]
    fn every_change_field_has_its_own_stored_name() {
        let cases = [
            ("text", LeanChangeField::Text),
            ("title", LeanChangeField::Title),
            ("column", LeanChangeField::Column),
            ("pin", LeanChangeField::Pin),
            ("archive", LeanChangeField::Archive),
            ("colour", LeanChangeField::Colour),
            ("kind", LeanChangeField::Kind),
            ("parent", LeanChangeField::Parent),
            ("owner", LeanChangeField::Owner),
            ("link", LeanChangeField::Link),
            ("settle", LeanChangeField::Settle),
            ("delete", LeanChangeField::Delete),
        ];
        assert_eq!(cases.len(), LeanChangeField::ALL.len());
        for ((name, field), listed) in cases.iter().zip(LeanChangeField::ALL) {
            assert_eq!(field.as_str(), *name, "{name}");
            assert_eq!(*field, listed, "{name}: ALL keeps the declaration order");
        }
    }

    fn node_id(text: &str) -> NodeId {
        serde_json::from_value(serde_json::Value::String(text.into())).expect("id")
    }

    /// No two links share a trace id, even when an end holds the separator,
    /// and no item id, which starts with its artifact id, equals one.
    #[test]
    fn link_trace_ids_are_distinct_and_never_an_item_id() {
        let sep = "\u{1f}";
        let links = [
            ("plain", "w@m/a", "w@m/b", EdgeFamily::DependsOn, Some("on")),
            (
                "separator in from",
                &*format!("w@m/a{sep}5{sep}w@m/b"),
                "w@m/c",
                EdgeFamily::DependsOn,
                Some("on"),
            ),
            (
                "separator in to",
                "w@m/a",
                &*format!("w@m/b{sep}5{sep}w@m/c"),
                EdgeFamily::DependsOn,
                Some("on"),
            ),
            ("other family", "w@m/a", "w@m/b", EdgeFamily::Contains, None),
            (
                "other relation",
                "w@m/a",
                "w@m/b",
                EdgeFamily::DependsOn,
                Some("on2"),
            ),
            (
                "swapped ends",
                "w@m/b",
                "w@m/a",
                EdgeFamily::DependsOn,
                Some("on"),
            ),
        ];
        let mut seen = std::collections::BTreeMap::new();
        for (case, from, to, family, relation) in links {
            let link = lean_link_trace_id(&node_id(from), &node_id(to), family, relation);
            assert!(link.starts_with(sep), "{case}: {link:?}");
            if let Some(other) = seen.insert(link.clone(), case) {
                panic!("{case} and {other} share {link:?}");
            }
        }
        let item = |id: &str| hylla_model::NodeCore {
            id: node_id(id),
            scope: hylla_model::Scope::Artifact(
                hylla_model::ArtifactRef::new("w", "m").expect("artifact"),
            ),
            kind: "work.card".into(),
            name: "x".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        };
        let items = [
            (
                "separator inside an item id",
                format!("w@m/x{sep}link{sep}"),
            ),
            ("a plain item id", "w@m/a".to_owned()),
            ("the artifact root", "w@m".to_owned()),
        ];
        for (case, id) in items {
            hylla_model::Validate::validate(&item(&id)).expect(case);
            assert!(!seen.contains_key(&id), "{case}");
        }
        // The control: an id that starts with the separator is no item's id.
        let refused = item(&format!("{sep}link{sep}"));
        assert!(hylla_model::Validate::validate(&refused).is_err());
    }
}
