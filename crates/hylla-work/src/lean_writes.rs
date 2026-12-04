//! The board's writes on a Lean file. Each action is one
//! [`Storage::lean_board_write`], so it takes one number from the board clock
//! and writes the rows the board design names for it, and nothing else: no
//! version row, no column or order node, no thread line for a change.
//!
//! - A new card: its item row and its place row; a parent is the place row's
//!   `parent`, never a `child_of` link. No change row: the row's own start
//!   and maker record who made it and when.
//! - A comment: its item row and its links (its `on` link to the card). No
//!   change row. Activity on a card ends a saved order, so a card whose place
//!   holds a saved rank gets that rank cleared in the same write.
//! - An edit of a card's title or text: the item row rewritten in place, one
//!   `title` change row holding the older title, one `text` change row
//!   holding a backward patch, or the older text whole every
//!   [`WHOLE_TEXT_EVERY`]th text change and whenever the patch would be
//!   larger.
//! - A move to another column: the place row and one `column` change row
//!   holding the older column; no text.
//!
//! A card's row keeps the column, pin, archive flag and colour it was made
//! with in its text; on a Lean file its place row is where each lives from
//! then on.
//!
//! A change names the card's `changed_seq` as its writer read it, never a
//! version uuid: a Lean edit keeps the row and its uuid, so only the number
//! tells a stale write. A write that finds another number is refused as
//! [`WorkError::LeanDrift`] and writes nothing.
//!
//! The reads of a Lean board are not built yet. A Lean graph is opened only
//! by [`WorkGraph::open_lean_writes_at`], which no production path calls.

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::Utf8Path;
use hylla_config::Cascade;
use hylla_model::{ArtifactRef, NodeId, Scope, Snapshot, SnapshotWindow};
use hylla_storage::{
    BoardFormat, LeanBoardWrite, LeanChange, LeanChangeField, LeanOp, LeanPlace, Storage,
    StorageError,
};
use hylla_storage_sqlite::LeanItemState;

use super::{
    BoardChange, CardChange, ChangeLine, DeclaredColumns, Payload, Rider, WORK_ARTIFACT_ID,
    WORK_BRANCH, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, check_recipients,
    decode, encode, expect_kind, lean_not_built, line_patch, now_rfc3339, one_plain_line,
    open_sqlite_at,
};

/// A text change row holds the older text whole once in this many text
/// changes of an item, so a rebuild never walks more patches than this.
/// The developer's answer on the board design: "20".
pub(crate) const WHOLE_TEXT_EVERY: u64 = 20;

/// What a `text` change row stores to rebuild the older text.
#[derive(Debug, PartialEq, Eq)]
struct TextChange {
    /// A backward patch, or the older text whole.
    bytes: Vec<u8>,
    /// Whether `bytes` is the older text whole.
    whole: bool,
    /// The first 8 bytes of the SHA-256 of the older text.
    hash: [u8; 8],
}

/// The change row's bytes for a text going from `old` to `new`, when the
/// item already has `earlier` text change rows.
fn text_change(old: &str, new: &str, earlier: u64) -> TextChange {
    let patch = line_patch::diff(old, new);
    let whole = patch.is_larger_than_whole() || (earlier + 1).is_multiple_of(WHOLE_TEXT_EVERY);
    TextChange {
        bytes: if whole {
            old.as_bytes().to_vec()
        } else {
            patch.to_bytes()
        },
        whole,
        hash: patch.old_hash(),
    }
}

impl WorkGraph {
    /// Opens the Lean board file at `path` for the Lean writes alone. Its
    /// reads are not built yet, so no production path opens one: only tests
    /// do, until they are.
    ///
    /// # Errors
    /// [`StorageError::LeanOnly`] for a file that is not Lean; as
    /// [`open_sqlite_at`]; schema failure.
    #[doc(hidden)]
    pub async fn open_lean_writes_at(
        path: &Utf8Path,
        cascade: &Cascade,
    ) -> Result<Self, WorkError> {
        let storage = Arc::new(open_sqlite_at(path, cascade).await?);
        let refused = StorageError::LeanOnly {
            feature: "the Lean board writes",
        };
        // Read, not written: a file of another format is refused before the
        // schema open could change it.
        let stamped = storage
            .load_board_format()
            .await
            .map_err(StorageError::from)?;
        if stamped != BoardFormat::Lean {
            return Err(refused.into());
        }
        Storage::ensure_schema(storage.as_ref()).await?;
        let format =
            Storage::board_format(storage.as_ref()).ok_or(StorageError::BoardFormatUnreported)?;
        if format != BoardFormat::Lean {
            return Err(refused.into());
        }
        let artifact = ArtifactRef::new(WORK_ARTIFACT_ID, WORK_BRANCH)?;
        let scope = Scope::Artifact(artifact.clone());
        Ok(Self {
            format,
            storage: Arc::clone(&storage) as Arc<dyn Storage>,
            artifact,
            scope,
            hylla_data: path.parent().map(|dir| dir.as_std_path().to_path_buf()),
            path: Some(path.to_owned()),
            author_ids: None,
            lock: storage.write_contention(),
            file: Some(storage),
            #[cfg(test)]
            after_vector_scan: None,
            receipt_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            addressed_projection_failure: Arc::new(tokio::sync::Mutex::new(None)),
            board: tokio::sync::Mutex::new(None),
            unknown_edge_kinds: Arc::default(),
        })
    }

    /// Writes a new card or comment on a Lean board, after every check a
    /// create makes has passed: one write with its rows, as the module says.
    ///
    /// # Errors
    /// [`WorkError::AlreadyExists`] when the id has a row; a not-built
    /// refusal for any other kind, for files or links riding the item, and
    /// for a create held under open nodes; [`WorkError::LeanDrift`];
    /// storage failure.
    pub(crate) async fn lean_insert(
        &self,
        fresh: WorkNode,
        key: &str,
        links: &[(WorkEdgeKind, NodeId)],
        riders: &[Rider],
        under: &BTreeSet<NodeId>,
    ) -> Result<(WorkNode, Vec<WorkNode>), WorkError> {
        if !riders.is_empty() {
            return Err(lean_not_built("files or links riding a new item"));
        }
        if !under.is_empty() {
            return Err(lean_not_built("a new item held under open nodes"));
        }
        let open = SnapshotWindow::open(Snapshot::new(0));
        let mut ops = vec![LeanOp::MakeNode {
            node: self.row(&fresh, key, open)?,
            maker: fresh.author.as_str().to_owned(),
        }];
        match fresh.kind {
            WorkNodeKind::Card => {
                let column = fresh
                    .column
                    .clone()
                    .ok_or_else(|| lean_not_built("a run's card"))?;
                let mut parent = None;
                let mut edges = Vec::new();
                for (kind, to) in links {
                    if *kind == WorkEdgeKind::ChildOf {
                        parent = Some(to.clone());
                    } else {
                        edges.push(LeanOp::MakeEdge {
                            edge: self.edge(&fresh.id, *kind, to, open),
                        });
                    }
                }
                ops.push(LeanOp::PutPlace {
                    place: LeanPlace {
                        card: fresh.id.clone(),
                        column,
                        saved_rank: None,
                        pinned: fresh.pinned,
                        archived: fresh.archived,
                        colour: fresh.colour.clone(),
                        parent,
                    },
                    expected: None,
                });
                ops.extend(edges);
            }
            WorkNodeKind::Comment => {
                for (kind, to) in links {
                    ops.push(LeanOp::MakeEdge {
                        edge: self.edge(&fresh.id, *kind, to, open),
                    });
                }
                for (_, card) in links.iter().filter(|(kind, _)| *kind == WorkEdgeKind::On) {
                    if let Some(clear) = self.saved_rank_cleared(card).await? {
                        ops.push(clear);
                    }
                }
            }
            _ => return Err(lean_not_built("this kind of item on a Lean board")),
        }
        match self
            .land_lean(LeanBoardWrite {
                ops,
                changes: Vec::new(),
            })
            .await
        {
            Ok(_) => Ok((fresh, Vec::new())),
            Err(WorkError::LeanDrift {
                item,
                expected: None,
                found: Some(_),
            }) if item == fresh.id.as_str() => Err(WorkError::AlreadyExists { id: fresh.id }),
            Err(other) => Err(other),
        }
    }

    /// The place write that ends `card`'s saved order, anchored on the
    /// number read with it; `None` when it holds none or is no placed card.
    async fn saved_rank_cleared(&self, card: &NodeId) -> Result<Option<LeanOp>, WorkError> {
        let Some(state) = self.lean_state(card).await? else {
            return Ok(None);
        };
        Ok(state
            .place
            .filter(|place| place.saved_rank.is_some())
            .map(|place| LeanOp::PutPlace {
                place: LeanPlace {
                    saved_rank: None,
                    ..place
                },
                expected: Some(state.changed_seq),
            }))
    }

    /// Changes the board card `card` on a Lean board in ONE write, anchored
    /// on `expected`, the card's `changed_seq` as its writer read it: a new
    /// title or text in place, a move to another column, or both, with the
    /// change rows the module names. `line` gives who made the change and
    /// whom it is sent to; its words are not stored, as a reader builds them
    /// from the change rows. A change that changes nothing writes nothing
    /// and answers `expected`.
    ///
    /// Answers the write's number, the card's `changed_seq` from then on.
    ///
    /// # Errors
    /// A not-built refusal for a pin, archive, style, recipients or editors
    /// change, and for a place within a column;
    /// [`WorkError::UndeclaredColumn`]; [`WorkError::EmptyTitle`] or
    /// [`WorkError::BadTitle`]; [`WorkError::BadRecipient`];
    /// [`WorkError::WrongKind`] or [`WorkError::NotABoardCard`];
    /// [`WorkError::LeanDrift`] when the card is no longer at `expected`;
    /// a missing card or storage failure.
    pub async fn lean_change_card(
        &self,
        card: &NodeId,
        expected: Snapshot,
        change: CardChange,
        line: ChangeLine,
        columns: &DeclaredColumns,
    ) -> Result<Snapshot, WorkError> {
        let CardChange {
            column,
            pinned,
            archived,
            title,
            body,
            card_kind,
            colour,
            to,
            editors,
        } = change;
        if pinned.is_some()
            || archived.is_some()
            || card_kind.is_some()
            || colour.is_some()
            || to.is_some()
            || editors.is_some()
        {
            return Err(lean_not_built(
                "a pin, archive, style, recipients or editors change on a Lean board",
            ));
        }
        if matches!(
            line.change,
            BoardChange::Reordered { .. }
                | BoardChange::Moved {
                    position: Some(_),
                    ..
                }
        ) {
            return Err(lean_not_built("a place within a column on a Lean board"));
        }
        if let Some(column) = &column {
            columns.admit(column)?;
        }
        if let Some(title) = &title {
            if title.trim().is_empty() {
                return Err(WorkError::EmptyTitle);
            }
            one_plain_line(title)?;
        }
        check_recipients(&line.to)?;
        let author = self.identified(line.author).await?;

        let stored = self.storage.get_node(&self.scope, card).await?;
        let now = decode(&stored)?;
        expect_kind(&now, WorkNodeKind::Card)?;
        let state = self
            .lean_state(card)
            .await?
            .ok_or_else(|| StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: card.clone(),
            })?;
        if state.changed_seq != expected {
            return Err(WorkError::LeanDrift {
                item: card.as_str().to_owned(),
                expected: Some(expected.value()),
                found: Some(state.changed_seq.value()),
            });
        }
        let place = state
            .place
            .ok_or_else(|| WorkError::NotABoardCard { id: card.clone() })?;

        let at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
        let to_list = if line.to.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&line.to).map_err(|error| WorkError::Corrupt {
                    id: card.clone(),
                    reason: error.to_string(),
                })?,
            )
        };
        let row = |field| LeanChange {
            item: card.clone(),
            at: at.clone(),
            author: author.as_str().to_owned(),
            field,
            old_value: None,
            old_written_seq: Some(expected),
            patch: None,
            whole: false,
            text_hash: None,
            to_list: to_list.clone(),
        };

        let mut changes = Vec::new();
        let mut next = now.clone();
        if let Some(title) = title.filter(|title| now.title.as_ref() != Some(title)) {
            changes.push(LeanChange {
                old_value: now.title.clone(),
                ..row(LeanChangeField::Title)
            });
            next.title = Some(title);
        }
        if let Some(body) = body.filter(|body| *body != now.body) {
            let text = text_change(&now.body, &body, state.text_changes);
            changes.push(LeanChange {
                patch: Some(text.bytes),
                whole: text.whole,
                text_hash: Some(text.hash),
                ..row(LeanChangeField::Text)
            });
            next.body = body;
        }
        let into = column.filter(|column| *column != place.column);
        if into.is_some() {
            changes.push(LeanChange {
                old_value: Some(place.column.clone()),
                ..row(LeanChangeField::Column)
            });
        }

        let edited = next != now;
        let mut ops = Vec::new();
        if edited {
            let mut node = stored;
            node.core.content = Some(encode(card, &Payload::of(&next))?);
            ops.push(LeanOp::UpdateNode { node, expected });
        }
        // Activity ends a saved order, and a move puts the card in a column
        // with none.
        if into.is_some() || (edited && place.saved_rank.is_some()) {
            ops.push(LeanOp::PutPlace {
                place: LeanPlace {
                    column: into.unwrap_or_else(|| place.column.clone()),
                    saved_rank: None,
                    ..place
                },
                // The update above already checked the number under the lock.
                expected: (!edited).then_some(expected),
            });
        }
        if ops.is_empty() {
            return Ok(expected);
        }
        self.land_lean(LeanBoardWrite { ops, changes }).await
    }

    /// The write state of `id`, read from the file this graph opened.
    async fn lean_state(&self, id: &NodeId) -> Result<Option<LeanItemState>, WorkError> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| lean_not_built("a Lean write over storage handed in whole"))?;
        Ok(file
            .lean_item_state(&self.scope, id)
            .await
            .map_err(StorageError::from)?)
    }

    /// Lands one Lean write, its item drift told as [`WorkError::LeanDrift`].
    async fn land_lean(&self, write: LeanBoardWrite) -> Result<Snapshot, WorkError> {
        match self.storage.lean_board_write(&self.scope, &write).await {
            Ok(written) => Ok(written.seq),
            Err(StorageError::LeanWriteDrift {
                item,
                expected,
                found,
            }) => Err(WorkError::LeanDrift {
                item,
                expected,
                found,
            }),
            Err(other) => Err(other.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text change row holds a backward patch, or the older text whole on
    /// every twentieth text change and whenever the patch would be larger;
    /// each rebuilds the older text and carries its hash.
    #[test]
    fn a_text_change_holds_a_patch_or_the_older_text_whole() {
        let old: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 7\n", "line seven\n");
        let cases = [
            ("the first change", old.as_str(), new.as_str(), 0, false),
            (
                "the nineteenth change",
                old.as_str(),
                new.as_str(),
                18,
                false,
            ),
            ("the twentieth change", old.as_str(), new.as_str(), 19, true),
            ("the fortieth change", old.as_str(), new.as_str(), 39, true),
            ("a patch larger than the text", "a\n", "b\n", 0, true),
        ];
        for (case, old, new, earlier, whole) in cases {
            let change = text_change(old, new, earlier);
            assert_eq!(change.whole, whole, "{case}");
            let rebuilt = if change.whole {
                String::from_utf8(change.bytes.clone()).expect("text")
            } else {
                let patch = line_patch::Patch::from_bytes(&change.bytes).expect("patch");
                assert_eq!(patch.old_hash(), change.hash, "{case}");
                line_patch::apply(&patch, new).expect("apply")
            };
            assert_eq!(rebuilt, old, "{case}");
            assert_eq!(change.hash, line_patch::diff(old, new).old_hash(), "{case}");
        }
    }
}
