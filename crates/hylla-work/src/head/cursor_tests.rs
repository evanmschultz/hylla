//! The cursor against today's full read, on both board-file formats: after
//! every step, the head a cursor keeps shows a reader what
//! [`WorkGraph::recipient_head_cached_at`] builds for the same names at the
//! same mark; each fallback reads whole and still matches; and what an
//! advance costs follows what changed, not what the reader was ever sent.

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_settings::{BoardRecipients, SettingsDb};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkChange, WorkChanges, WorkReceiptRow, WorkReceiptStamp, WorkReceiptStamped,
};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};

use super::{CursorAdvance, CursorWake, FullReadReason, RecipientCursor};
use crate::head::WorkHead;
use crate::{
    ArchivePurgePolicy, Author, Board, BoardChange, DeclaredColumns, NewCard, NewQuestion,
    NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
    board_columns,
};

#[path = "cursor_pinned_tests.rs"]
mod pinned;

#[path = "cursor_delete_tests.rs"]
mod deleted;

const READER: &str = "reader";
const OTHER: &str = "planner";
/// More changes than any step here writes.
const ROOMY: u32 = 10_000;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

fn limit(changes: u32) -> NonZeroU32 {
    NonZeroU32::new(changes).expect("a limit above zero")
}

/// A real `work.db` of one format and a real `settings.db` beside it.
struct Stores {
    _dir: tempfile::TempDir,
    path: Utf8PathBuf,
    work: WorkGraph,
    settings: SettingsDb,
    columns: DeclaredColumns,
}

async fn stores(format: BoardFormat) -> Stores {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let path = root.join("work.db");
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("work.db");
    assert_eq!(work.format(), format);
    let settings = SettingsDb::open(root.join("settings.db"))
        .await
        .expect("settings.db");
    settings
        .board_recipients_set(&BoardRecipients {
            default: vec![OTHER.to_owned()],
        })
        .await
        .expect("recipients");
    let columns = board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    Stores {
        _dir: dir,
        path,
        work,
        settings,
        columns,
    }
}

impl Stores {
    async fn card(&self, key: &str, to: &[&str]) -> WorkNode {
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: who(crate::DEVELOPER),
                    title: format!("card {key}"),
                    column: "backlog".to_owned(),
                    body: "body".to_owned(),
                    to: names(to),
                },
                &self.columns,
            )
            .await
            .expect("card")
    }

    async fn comment(&self, on: &NodeId, key: &str, by: &str, to: &[&str]) -> WorkNode {
        self.work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: key.to_owned(),
                    author: who(by),
                    body: format!("words of {key}"),
                    to: names(to),
                },
                &[(WorkEdgeKind::On, on.clone())],
            )
            .await
            .expect("comment")
    }

    async fn ask(&self, on: &NodeId, key: &str) -> WorkNode {
        let limits = WorkLimits::resolve(&cascade()).expect("limits");
        self.work
            .ask(
                on,
                NewQuestion {
                    key: key.to_owned(),
                    author: who(OTHER),
                    title: format!("question {key}"),
                    body: "Ready?".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                &limits,
                &[],
            )
            .await
            .expect("question")
    }

    async fn receipt(&self, item: &NodeId, by: &str, stage: ReceiptStage) {
        self.work
            .record_receipt(item, &who(by), stage)
            .await
            .expect("receipt");
    }
}

/// What a reader going by `names` is shown from a head: the items owed, every
/// row and edge but receipts, and each receipt by the names, except on an
/// item in `sent`, whose own Delivered receipt the cursor may not have read.
#[derive(Debug, PartialEq)]
struct Shown {
    owed: Vec<NodeId>,
    rows: BTreeMap<NodeId, Node>,
    edges: Vec<(NodeId, NodeId, Option<String>, Snapshot)>,
    receipts: BTreeMap<NodeId, Vec<(String, String, String)>>,
}

fn shown(head: &WorkHead, names: &[String], sent: &HashSet<NodeId>) -> Shown {
    let mut owed: Vec<NodeId> = head.delivery_candidates.iter().flatten().cloned().collect();
    owed.sort();
    let rows: BTreeMap<NodeId, Node> = head
        .rows
        .iter()
        .filter(|(_, row)| row.core.kind.as_str() != WorkNodeKind::Receipt.as_str())
        .map(|(id, row)| (id.clone(), (**row).clone()))
        .collect();
    let mut edges: Vec<_> = head
        .from
        .values()
        .flatten()
        .filter(|edge| edge.relation_kind.as_deref() != Some(WorkEdgeKind::ReceiptOf.as_str()))
        .map(|edge| {
            (
                edge.from.clone(),
                edge.to.clone(),
                edge.relation_kind.as_deref().map(str::to_owned),
                edge.version.snapshot_start,
            )
        })
        .collect();
    edges.sort();
    let mut receipts = BTreeMap::new();
    for id in rows.keys().filter(|id| !sent.contains(*id)) {
        let mut theirs: Vec<_> = head
            .receipts_of(id)
            .expect("receipts")
            .into_iter()
            .filter(|receipt| names.contains(&receipt.to))
            .map(|receipt| (receipt.to, format!("{:?}", receipt.stage), receipt.at))
            .collect();
        theirs.sort();
        if !theirs.is_empty() {
            receipts.insert(id.clone(), theirs);
        }
    }
    Shown {
        owed,
        rows,
        edges,
        receipts,
    }
}

/// One reader and its cursor.
struct Reader {
    cursor: RecipientCursor,
    names: Vec<String>,
    sent: HashSet<NodeId>,
    waiting: bool,
}

impl Reader {
    fn new(names_of: &[&str], changes: u32) -> Self {
        Self {
            cursor: RecipientCursor::new(limit(changes)),
            names: names(names_of),
            sent: HashSet::new(),
            waiting: false,
        }
    }

    async fn advance(&mut self, work: &WorkGraph) -> CursorAdvance {
        let wake = CursorWake {
            sent: &self.sent,
            waiting: self.waiting,
        };
        self.cursor
            .advance(work, &self.names, wake)
            .await
            .expect("advance")
    }

    /// Advances to the latest write and holds the head to a full read there.
    // The script calls this after each change. At opt-level 0, inline calls
    // reserve a full comparison future for every step in its poll frame.
    fn step(&mut self, work: &WorkGraph, step: &str) -> impl Future<Output = CursorAdvance> {
        Box::pin(self.advance_and_compare(work, step))
    }

    async fn advance_and_compare(&mut self, work: &WorkGraph, step: &str) -> CursorAdvance {
        let advance = self.advance(work).await;
        assert_eq!(
            self.cursor.upto(),
            Some(work.high_water().await.expect("mark")),
            "{step}: the cursor is at the latest write"
        );
        self.matches_full_read(work, step, advance).await;
        advance
    }

    async fn matches_full_read(&self, work: &WorkGraph, step: &str, advance: CursorAdvance) {
        let upto = self.cursor.upto().expect("a held cursor");
        let head = self.cursor.head().expect("a held cursor");
        if !advance.is_skip() {
            assert_eq!(head.at(), upto, "{step}: the head is read at the cursor");
        }
        let (full, _, _) = work
            .recipient_head_cached_at(&self.names, upto, None)
            .await
            .expect("full read");
        assert_eq!(
            shown(head, &self.names, &self.sent),
            shown(&full, &self.names, &self.sent),
            "{step} ({advance:?}): the cursor's head is not what a full read builds"
        );
    }

    fn owes(&self, id: &NodeId) -> bool {
        self.cursor
            .held
            .as_ref()
            .is_some_and(|held| held.owed.contains(id))
    }
}

fn applied(advance: CursorAdvance) -> bool {
    matches!(advance, CursorAdvance::Applied { .. })
}

/// The main proof: a scripted board, and after every step the cursor's head
/// shows what a fresh full read does. A wrong relevance rule fails the step
/// whose change it misses; a wrong re-check fails the step whose item it
/// misjudges; a cursor moved to the largest number seen fails the mark check.
#[tokio::test]
async fn a_cursor_keeps_what_a_full_read_builds_after_every_step() {
    for format in BOARD_FORMATS {
        script(format).await;
    }
}

async fn script(format: BoardFormat) {
    let s = stores(format).await;
    let board = Board::new(&s.work, &s.settings);
    let developer = who(crate::DEVELOPER);
    let at = |step: &str| format!("{format:?}: {step}");
    let mut r = Reader::new(&[READER], ROOMY);
    r.waiting = true;
    assert_eq!(
        r.step(&s.work, &at("an empty board")).await,
        CursorAdvance::Full(FullReadReason::NoCursor)
    );

    // Cards and comments to the reader.
    let c1 = s.card("c1", &[READER]).await;
    let said = s.comment(&c1.id, "c1-said", OTHER, &[READER]).await;
    assert!(applied(r.step(&s.work, &at("cards and comments")).await));
    assert!(r.owes(&c1.id) && r.owes(&said.id));

    // Receipts by another recipient, then by the reader.
    let c2 = s.card("c2", &[READER, OTHER]).await;
    r.step(&s.work, &at("a card to two")).await;
    s.receipt(&c2.id, OTHER, ReceiptStage::Received).await;
    assert_eq!(
        r.step(&s.work, &at("another recipient's receipt")).await,
        CursorAdvance::Skipped
    );
    s.receipt(&c2.id, READER, ReceiptStage::Received).await;
    assert!(applied(
        r.step(&s.work, &at("the reader's own receipt")).await
    ));
    assert!(!r.owes(&c2.id));

    // A recipient added, then removed.
    let c3 = s.card("c3", &[OTHER]).await;
    r.step(&s.work, &at("a card to someone else")).await;
    let c3 = board
        .set_recipients(&c3, &developer, names(&[OTHER, READER]))
        .await
        .expect("added");
    r.step(&s.work, &at("a recipient added")).await;
    assert!(r.owes(&c3.id));
    board
        .set_recipients(&c3, &developer, names(&[OTHER]))
        .await
        .expect("removed");
    s.comment(&c3.id, "c3-after", crate::DEVELOPER, &[OTHER])
        .await;
    r.step(&s.work, &at("a recipient removed")).await;

    // The reader goes by a second name.
    let by_old = s.comment(&c1.id, "to-old", OTHER, &["old-reader"]).await;
    r.step(&s.work, &at("to a name not yet the reader's")).await;
    assert!(!r.owes(&by_old.id));
    r.names = names(&[READER, "old-reader"]);
    assert_eq!(
        r.step(&s.work, &at("a second name")).await,
        CursorAdvance::Full(FullReadReason::NamesChanged)
    );
    assert!(r.owes(&by_old.id));

    // A card into another column and back: a private column is the
    // channel's setting; here it is the card's new version.
    let c4 = s.card("c4", &[READER]).await;
    r.step(&s.work, &at("a card to move")).await;
    let c4 = s
        .work
        .move_card(&c4, developer.clone(), "done", &s.columns)
        .await
        .expect("into done");
    let hidden = s.comment(&c4.id, "c4-hidden", OTHER, &[READER]).await;
    r.step(&s.work, &at("moved, then a comment")).await;
    s.work
        .move_card(&c4, developer.clone(), "backlog", &s.columns)
        .await
        .expect("back to todo");
    assert!(applied(r.step(&s.work, &at("moved back")).await));
    assert!(r.owes(&hidden.id));

    // Archive and restore.
    let c5 = s.card("c5", &[]).await;
    r.step(&s.work, &at("a card to archive")).await;
    let c5 = s
        .work
        .archive_card(&c5, developer.clone())
        .await
        .expect("archive");
    let shelved = s.comment(&c5.id, "c5-shelved", OTHER, &[READER]).await;
    r.step(&s.work, &at("archived, then a comment")).await;
    assert!(r.owes(&shelved.id));
    let c5 = s
        .work
        .unarchive_card(&c5, developer.clone())
        .await
        .expect("restore");
    assert!(applied(r.step(&s.work, &at("restored")).await));

    // A question and its answer, with Waiting declared.
    let c6 = s.card("c6", &[]).await;
    let question = s.ask(&c6.id, "c6-q").await;
    let held = s.comment(&c6.id, "c6-held", OTHER, &[READER]).await;
    r.step(&s.work, &at("a waiting card")).await;
    assert!(r.owes(&held.id));
    s.work
        .answer(&question, developer.clone(), "Yes.")
        .await
        .expect("answer");
    assert!(applied(r.step(&s.work, &at("the answer")).await));

    // Two commits between advances.
    let one = s.comment(&c1.id, "one", OTHER, &[READER]).await;
    let two = s.comment(&c1.id, "two", OTHER, &[READER]).await;
    r.step(&s.work, &at("two commits")).await;
    assert!(r.owes(&one.id) && r.owes(&two.id));

    // The reader's own delivery of an item it handed over, then its receipt.
    r.sent.insert(one.id.clone());
    s.receipt(&one.id, READER, ReceiptStage::Delivered).await;
    assert_eq!(
        r.step(&s.work, &at("its own delivery")).await,
        CursorAdvance::Skipped
    );
    s.receipt(&one.id, READER, ReceiptStage::Received).await;
    assert!(applied(r.step(&s.work, &at("its own receipt")).await));
    assert!(!r.owes(&one.id));
    r.sent.clear();
    r.matches_full_read(&s.work, &at("nothing sent"), CursorAdvance::Skipped)
        .await;

    // A purge of the archived card.
    s.work
        .archive_card(&c5, developer.clone())
        .await
        .expect("archive again");
    r.step(&s.work, &at("archived again")).await;
    let policy = ArchivePurgePolicy::new(vec!["keeper".into()], Vec::new())
        .expect("policy")
        .with_declaration(hylla_settings::shipped_archive_purge().expect("declared"));
    let plan = s.work.plan_archive_purge(&policy).await.expect("plan");
    s.work.execute_archive_purge(&plan).await.expect("purge");
    r.step(&s.work, &at("a purge")).await;
    assert_eq!(
        r.step(&s.work, &at("nothing written")).await,
        CursorAdvance::Skipped
    );
}

/// An answer on a card the reader holds nothing of moves the head only
/// while delivery holds back waiting cards. Catches a cursor that ignores
/// Waiting, and one that reads again on every answer anywhere.
#[tokio::test]
async fn an_answer_elsewhere_moves_the_head_only_while_waiting_is_declared() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut waiting = Reader::new(&[READER], ROOMY);
        waiting.waiting = true;
        let mut quiet = Reader::new(&[READER], ROOMY);
        let c = s.card("c", &[]).await;
        let question = s.ask(&c.id, "q").await;
        let elsewhere = s.card("elsewhere", &[]).await;
        s.comment(&elsewhere.id, "held", OTHER, &[READER]).await;
        waiting.step(&s.work, &format!("{format:?}: start")).await;
        quiet.step(&s.work, &format!("{format:?}: start")).await;
        s.work
            .answer(&question, who(crate::DEVELOPER), "Yes.")
            .await
            .expect("answer");
        let step = format!("{format:?}: an answer");
        assert!(applied(waiting.step(&s.work, &step).await), "{step}");
        assert_eq!(
            quiet.step(&s.work, &step).await,
            CursorAdvance::Skipped,
            "{step}"
        );
    }
}

/// Fallback: the first advance reads whole. Catches a cursor that starts
/// from an empty head.
#[tokio::test]
async fn the_first_advance_reads_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let c = s.card("c", &[READER]).await;
        s.comment(&c.id, "said", OTHER, &[READER]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        assert_eq!(
            r.step(&s.work, &format!("{format:?}: first")).await,
            CursorAdvance::Full(FullReadReason::NoCursor)
        );
        assert!(r.owes(&c.id));
    }
}

/// Fallback: new names read whole. Catches a cursor that keeps folding
/// changes for the names it was read for.
#[tokio::test]
async fn new_names_read_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let c = s.card("c", &[READER]).await;
        let to_other = s
            .comment(&c.id, "to-other", crate::DEVELOPER, &[OTHER])
            .await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&s.work, &format!("{format:?}: first")).await;
        assert!(!r.owes(&to_other.id));
        r.names = names(&[READER, OTHER]);
        assert_eq!(
            r.step(&s.work, &format!("{format:?}: new names")).await,
            CursorAdvance::Full(FullReadReason::NamesChanged)
        );
        assert!(r.owes(&to_other.id));
    }
}

/// Fallback: more changes than the limit read whole. Catches a cursor that
/// folds a cut list.
#[tokio::test]
async fn more_changes_than_the_limit_read_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut r = Reader::new(&[READER], 1);
        r.step(&s.work, &format!("{format:?}: first")).await;
        let c = s.card("c", &[READER]).await;
        let said = s.comment(&c.id, "said", OTHER, &[READER]).await;
        assert_eq!(
            r.step(&s.work, &format!("{format:?}: overflow")).await,
            CursorAdvance::Full(FullReadReason::Overflow)
        );
        assert!(r.owes(&c.id) && r.owes(&said.id));
    }
}

/// Fallback: a mark below the cursor reads whole, at that mark. Catches a
/// cursor that keeps a head the file no longer holds.
#[tokio::test]
async fn a_mark_below_the_cursor_reads_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let (store, reader) = faulty(&s).await;
        let c = s.card("c", &[READER]).await;
        let early = s.work.high_water().await.expect("mark");
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &format!("{format:?}: first")).await;
        let later = s.comment(&c.id, "later", OTHER, &[READER]).await;
        assert!(applied(
            r.step(&reader, &format!("{format:?}: later")).await
        ));
        store.set(Fault::Behind(early));
        let step = format!("{format:?}: put back");
        let advance = r.advance(&reader).await;
        assert_eq!(
            advance,
            CursorAdvance::Full(FullReadReason::MarkBelowCursor)
        );
        assert_eq!(r.cursor.upto(), Some(early), "{step}");
        r.matches_full_read(&reader, &step, advance).await;
        assert!(
            !r.owes(&later.id),
            "{step}: the put-back file has no later item"
        );
    }
}

/// Fallback: a store that refuses the change read reads whole, every time.
/// Catches a cursor that treats the refusal as an error or as no change.
#[tokio::test]
async fn a_store_that_refuses_changes_reads_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let (store, reader) = faulty(&s).await;
        store.set(Fault::Refuse);
        let c = s.card("c", &[READER]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &format!("{format:?}: first")).await;
        let said = s.comment(&c.id, "said", OTHER, &[READER]).await;
        for step in ["refused", "refused again"] {
            assert_eq!(
                r.step(&reader, &format!("{format:?}: {step}")).await,
                CursorAdvance::Full(FullReadReason::Unsupported)
            );
        }
        assert!(r.owes(&said.id));
    }
}

/// Fallback: an unreadable receipt reads whole, and its id is never handed
/// on. Catches a cursor that folds it as a receipt or as a row.
#[tokio::test]
async fn an_unreadable_receipt_reads_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let (store, reader) = faulty(&s).await;
        let c = s.card("c", &[READER]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &format!("{format:?}: first")).await;
        let bogus = s
            .work
            .id_for(WorkNodeKind::Receipt, "unreadable")
            .expect("id");
        store.set(Fault::Unreadable(bogus.clone()));
        s.comment(&c.id, "said", OTHER, &[READER]).await;
        assert_eq!(
            r.step(&reader, &format!("{format:?}: unreadable")).await,
            CursorAdvance::Full(FullReadReason::Unreadable)
        );
        let head = r.cursor.head().expect("held");
        assert!(!head.ids_contains(&bogus) && !r.owes(&bogus));
    }
}

/// A write that lands after the store pinned its mark, seen only in part, is
/// read again from that mark next time. Here the store reports the comment's
/// edge but not its node. Catches a cursor that moves to the largest number
/// among the changes: it would pass the comment and never owe it.
#[tokio::test]
async fn a_write_seen_in_part_above_the_mark_comes_again() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let (store, reader) = faulty(&s).await;
        let elsewhere = s.card("elsewhere", &[]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &format!("{format:?}: first")).await;
        let pin = r.cursor.upto().expect("held");
        let late = s.comment(&elsewhere.id, "late", OTHER, &[READER]).await;
        store.set(Fault::Torn(pin));
        let step = format!("{format:?}: seen in part");
        let advance = r.advance(&reader).await;
        assert_eq!(advance, CursorAdvance::Skipped, "{step}");
        assert_eq!(
            r.cursor.upto(),
            Some(pin),
            "{step}: the cursor is at the mark the store reported"
        );
        r.matches_full_read(&reader, &step, advance).await;
        store.set(Fault::Off);
        let step = format!("{format:?}: seen whole");
        assert!(applied(r.step(&reader, &step).await), "{step}");
        assert!(r.owes(&late.id), "{step}: the late comment is owed");
    }
}

/// A failed advance leaves the cursor holding nothing, so the next advance
/// reads whole and loses nothing written meanwhile. Catches a cursor that
/// keeps its old holding, or moves its mark, on a failed change read.
#[tokio::test]
async fn a_failed_advance_leaves_no_cursor_and_the_next_reads_whole() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let (store, reader) = faulty(&s).await;
        let c = s.card("c", &[READER]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &format!("{format:?}: first")).await;
        let said = s.comment(&c.id, "said", OTHER, &[READER]).await;
        let missing = s.work.id_for(WorkNodeKind::Comment, "missing").expect("id");
        store.set(Fault::Fail(missing));
        let step = format!("{format:?}: failed");
        let wake = CursorWake {
            sent: &r.sent,
            waiting: r.waiting,
        };
        let failed = r.cursor.advance(&reader, &r.names, wake).await;
        assert!(failed.is_err(), "{step}: {failed:?}");
        assert!(
            r.cursor.head().is_none() && r.cursor.upto().is_none(),
            "{step}: the cursor holds nothing"
        );
        store.set(Fault::Off);
        let step = format!("{format:?}: after the failure");
        assert_eq!(
            r.step(&reader, &step).await,
            CursorAdvance::Full(FullReadReason::NoCursor),
            "{step}"
        );
        assert!(r.owes(&c.id) && r.owes(&said.id), "{step}");
    }
}

/// An item the reader wrote is never owed to it, even when it names the
/// reader. Catches a cursor that owes every new version addressed to it.
#[tokio::test]
async fn an_item_the_reader_wrote_is_not_owed() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let c = s.card("c", &[READER]).await;
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&s.work, &format!("{format:?}: first")).await;
        let own = s.comment(&c.id, "own", READER, &[READER, OTHER]).await;
        let step = format!("{format:?}: its own comment");
        assert!(applied(r.step(&s.work, &step).await), "{step}");
        assert!(!r.owes(&own.id), "{step}: its own comment is not owed");
        assert!(r.owes(&c.id), "{step}");
    }
}

/// The thread line that adds the reader back to a card it already received
/// stays owed after the reader's own Received receipt on that line. The full
/// read keeps an item owed despite such a receipt while the item's version at
/// the mark is a change line whose recipients-added names one of the reader's
/// names. Catches a cursor whose re-check drops that rule and so misses the
/// re-add notice; the receipt also lands on an item opened exactly at the
/// cursor's mark, so a cursor that reads such an item whole fails too.
#[tokio::test]
async fn a_line_that_adds_the_reader_back_stays_owed_after_its_receipt() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let board = Board::new(&s.work, &s.settings);
        let developer = who(crate::DEVELOPER);
        let at = |step: &str| format!("{format:?}: {step}");
        let mut r = Reader::new(&[READER], ROOMY);
        let c = s.card("c", &[READER]).await;
        r.step(&s.work, &at("first")).await;
        assert!(r.owes(&c.id));
        s.receipt(&c.id, READER, ReceiptStage::Received).await;
        r.step(&s.work, &at("received")).await;
        assert!(!r.owes(&c.id));
        let c = board
            .set_recipients(&c, &developer, names(&[OTHER]))
            .await
            .expect("removed");
        r.step(&s.work, &at("removed")).await;
        board
            .set_recipients(&c, &developer, names(&[OTHER, READER]))
            .await
            .expect("added back");
        r.step(&s.work, &at("added back")).await;
        assert!(
            !r.owes(&c.id),
            "{}: the card was received",
            at("added back")
        );
        let head = r.cursor.head().expect("held");
        let line = head
            .delivery_candidates
            .iter()
            .flatten()
            .find(|id| {
                let node = head.node_ref(id).expect("held row");
                matches!(
                    &node.change,
                    Some(BoardChange::Recipients { added, .. })
                        if added.iter().any(|name| name == READER)
                )
            })
            .cloned()
            .expect("the line that adds the reader back is owed");
        s.receipt(&line, READER, ReceiptStage::Received).await;
        let step = at("the line received");
        let advance = r.step(&s.work, &step).await;
        assert!(applied(advance), "{step}: {advance:?}");
        assert!(r.owes(&line), "{step}: the line stays owed");
    }
}

/// What one advance cost the graph's own file reader.
#[derive(Debug, PartialEq, Eq)]
struct Cost {
    payload_rows: u64,
    steps: u64,
}

async fn measured(r: &mut Reader, work: &WorkGraph) -> (CursorAdvance, Cost) {
    let rows = work.reader_payload_row_count().expect("own file reader");
    let steps = work.reader_vm_step_count().expect("own file reader");
    let advance = r.advance(work).await;
    let cost = Cost {
        payload_rows: work.reader_payload_row_count().expect("own file reader") - rows,
        steps: work.reader_vm_step_count().expect("own file reader") - steps,
    };
    (advance, cost)
}

/// One new item among N the reader was ever sent costs the same payload
/// rows and the same SQLite steps at N = 100 as at N = 2,000. Catches an
/// advance that reads the reader's whole history, as the full read does.
#[tokio::test]
async fn one_new_item_costs_the_same_however_many_were_sent_before() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut r = Reader::new(&[READER], 64);
        let pile = s.card("pile", &[]).await;
        let mut sent_before = 0;
        let mut costs = Vec::new();
        for total in [100, 2_000] {
            let mut ids = Vec::new();
            while sent_before < total {
                let old = s
                    .comment(&pile.id, &format!("old-{sent_before}"), OTHER, &[READER])
                    .await;
                ids.push(old.id);
                sent_before += 1;
            }
            s.work
                .record_receipts(&ids, &who(READER), ReceiptStage::Received)
                .await
                .expect("received");
            r.advance(&s.work).await;
            let fresh = s.card(&format!("fresh-{total}"), &[]).await;
            assert_eq!(r.advance(&s.work).await, CursorAdvance::Skipped);
            let new = s
                .comment(&fresh.id, &format!("new-{total}"), OTHER, &[READER])
                .await;
            let (advance, cost) = measured(&mut r, &s.work).await;
            let step = format!("{format:?}: one new among {total}");
            assert!(applied(advance), "{step}: {advance:?}");
            assert!(r.owes(&new.id), "{step}");
            r.matches_full_read(&s.work, &step, advance).await;
            println!("{step}: {cost:?}");
            assert!(cost.payload_rows > 0, "{step}: the read is counted");
            costs.push(cost);
            // `new` opened exactly at the cursor's mark: its receipt is folded
            // in, not read whole.
            s.receipt(&new.id, READER, ReceiptStage::Received).await;
            let advance = r.advance(&s.work).await;
            assert!(applied(advance), "{step}: received: {advance:?}");
            assert!(!r.owes(&new.id), "{step}: received");
        }
        assert_eq!(
            costs[0], costs[1],
            "{format:?}: one new item costs more after more were sent"
        );
    }
}

/// A write that reaches nothing the reader holds is a skip that reads no
/// payload row: another recipient's receipt on an owed item, a card to
/// someone else, and a comment on it. Catches a cursor that reads the head
/// again, or maps payload, for a write that is not its reader's.
#[tokio::test]
async fn writes_that_reach_nothing_held_are_skips_that_read_no_payload() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let mut r = Reader::new(&[READER], ROOMY);
        let c = s.card("c", &[READER, OTHER]).await;
        r.step(&s.work, &format!("{format:?}: first")).await;
        assert!(r.owes(&c.id));
        s.receipt(&c.id, OTHER, ReceiptStage::Received).await;
        skips(&mut r, &s.work, format, "another recipient's receipt").await;
        let other = s.card("other", &[OTHER]).await;
        skips(&mut r, &s.work, format, "a card to someone else").await;
        s.comment(&other.id, "elsewhere", crate::DEVELOPER, &[OTHER])
            .await;
        skips(&mut r, &s.work, format, "a comment on it").await;
    }
}

/// Advances `r` and holds it to a skip that read no payload row.
async fn skips(r: &mut Reader, work: &WorkGraph, format: BoardFormat, step: &str) {
    let step = format!("{format:?}: {step}");
    let (advance, cost) = measured(r, work).await;
    assert_eq!(advance, CursorAdvance::Skipped, "{step}");
    assert_eq!(cost.payload_rows, 0, "{step}: {cost:?}");
    r.matches_full_read(work, &step, advance).await;
}

/// What the faulty store does to the change read.
#[derive(Debug, Clone)]
enum Fault {
    Off,
    /// Refuses it, as a store without it does.
    Refuse,
    /// Reports this mark, as a file put back from an older copy does.
    Behind(Snapshot),
    /// Adds an unreadable receipt with this id.
    Unreadable(NodeId),
    /// Reports this mark and drops every node change above it, as a read
    /// that a write lands in after the pin and is seen only in part.
    Torn(Snapshot),
    /// Fails with a missing-node error on this id, as a storage failure does.
    Fail(NodeId),
}

/// A second handle on the board file that forwards every read the cursor and
/// the full read make, and bends the change read as told.
struct Faulty {
    inner: Arc<dyn Storage>,
    fault: Mutex<Fault>,
}

impl Faulty {
    fn set(&self, fault: Fault) {
        *self.fault.lock().expect("fault") = fault;
    }
}

async fn faulty(s: &Stores) -> (Arc<Faulty>, WorkGraph) {
    let inner = crate::open_sqlite_at(&s.path, &cascade())
        .await
        .expect("second handle");
    let store = Arc::new(Faulty {
        inner: Arc::new(inner),
        fault: Mutex::new(Fault::Off),
    });
    let reader = WorkGraph::from_storage(Arc::clone(&store) as Arc<dyn Storage>)
        .await
        .expect("reader");
    (store, reader)
}

#[async_trait]
impl Storage for Faulty {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
    }
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.inner.upsert_artifact(r, m).await
    }
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner.get_artifact(r).await
    }
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.inner.delete_artifact(r).await
    }
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.inner.list_artifacts().await
    }
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.inner.snapshot_versions(r).await
    }
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply(cs).await
    }
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas(cs, expect).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_node(scope, id).await
    }
    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.inner.get_node_at(scope, id, at).await
    }
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.inner.get_node_pairs(scope, pairs).await
    }
    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_addressed_ids(scope, at, recipients)
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
    }
    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.work_validation_nodes_at(scope, ids, at)
    }
    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }
    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.work_receipt_edges_at(scope, ids, recipients, at)
    }
    async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[WorkReceiptStamp],
    ) -> Result<WorkReceiptStamped, StorageError> {
        self.inner.stamp_work_receipts(scope, stamps).await
    }
    fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_items(scope, items)
    }
    fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_recipients(scope, recipients)
    }
    fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: Snapshot,
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_changed_since(scope, since)
    }
    async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: Snapshot,
        limit: NonZeroU32,
    ) -> Result<WorkChanges, StorageError> {
        let fault = self.fault.lock().expect("fault").clone();
        match &fault {
            Fault::Refuse => {
                return Err(StorageError::WorkChangesUnsupported {
                    method: "work_changes_since",
                });
            }
            Fault::Fail(id) => {
                return Err(StorageError::NodeNotFound {
                    scope: scope.clone(),
                    id: id.clone(),
                });
            }
            Fault::Off | Fault::Behind(_) | Fault::Unreadable(_) | Fault::Torn(_) => {}
        }
        let mut changes = self
            .inner
            .work_changes_since(scope, recipients, since, limit)
            .await?;
        match fault {
            Fault::Behind(mark) => changes.upto = mark,
            Fault::Unreadable(id) => changes.changes.push(WorkChange::Unreadable {
                id,
                seq: changes.upto,
            }),
            Fault::Torn(mark) => {
                changes.upto = mark;
                changes.changes.retain(|change| match change {
                    WorkChange::Node { seq, .. } => *seq <= mark,
                    _ => true,
                });
            }
            Fault::Off | Fault::Refuse | Fault::Fail(_) => {}
        }
        Ok(changes)
    }
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes(q)
    }
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.inner.nodes_page(q, limit, after).await
    }
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges(q)
    }
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.inner.edges_page(q, limit, after).await
    }
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.inner.high_water(scope).await
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}
