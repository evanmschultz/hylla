//! Keyword search on a Compact board file, which answers from its own index of
//! plain card text: a word at the start of a line is found, a word only in
//! stored metadata is not even read, a closed version leaves the index in the
//! write that closes it, no private name or column reaches it, and a close
//! that lands after the search's pin makes it search again from a newer one.
//! Real `work.db` files of each format, read raw where the index is the subject.

use std::collections::{BTreeSet, VecDeque};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::future::BoxFuture;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, Storage, StorageError, VectorIndex, WorkCardFacts,
};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::rows::{end_from_stored, open_sql};
use hylla_work::{
    AttachPolicy, AttachmentFile, Author, BoardChange, BoardQuery, BoardSearch, BoardSearchPage,
    CardChange, CardKind, ChangeLine, DeclaredColumns, MatchField, NewCard, NewWorkNode,
    WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn columns() -> DeclaredColumns {
    DeclaredColumns::new(["backlog", "running", "done", "hideout"]).expect("declared columns")
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn board_path(dir: &tempfile::TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path")
}

async fn open_as(dir: &tempfile::TempDir, format: BoardFormat) -> WorkGraph {
    let path = board_path(dir);
    prepare_board_file(path.as_std_path(), format).expect("board file");
    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph");
    assert_eq!(work.format(), format, "control: the file's format");
    work
}

async fn card_by(
    work: &WorkGraph,
    author: Author,
    key: &str,
    column: &str,
    title: &str,
    body: &str,
) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author,
            title: title.to_owned(),
            column: column.to_owned(),
            body: body.to_owned(),
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("card")
}

async fn card(work: &WorkGraph, key: &str, column: &str, title: &str, body: &str) -> WorkNode {
    card_by(work, orch(), key, column, title, body).await
}

async fn comment(work: &WorkGraph, key: &str, on: &WorkNode, body: &str, to: &[&str]) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: orch(),
            body: body.to_owned(),
            to: to.iter().map(|name| (*name).to_owned()).collect(),
        },
        &[(WorkEdgeKind::On, on.id.clone())],
    )
    .await
    .expect("comment")
}

async fn attach(work: &WorkGraph, on: &WorkNode, path: &std::path::Path) {
    std::fs::write(path, b"notes").expect("file");
    let policy = work.attach_policy(AttachPolicy::new(
        std::num::NonZeroU64::new(1024).expect("non-zero"),
    ));
    let file = AttachmentFile::probe(path, Some("text/plain"), &policy).expect("probe");
    work.attach(&on.id, orch(), file).await.expect("attach");
}

fn keyword(text: &str) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        ..BoardSearch::default()
    }
}

fn keys(page: &BoardSearchPage) -> Vec<&str> {
    page.cards.iter().map(|c| c.key.as_str()).collect()
}

async fn find(work: &WorkGraph, text: &str) -> BoardSearchPage {
    work.search_board(&keyword(text), None)
        .await
        .unwrap_or_else(|error| panic!("{text:?}: {error:?}"))
}

/// Rows `MATCH` names in the Compact index, raw.
fn index_matches(path: &Utf8PathBuf, query: &str) -> i64 {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row(
            "SELECT count(*) FROM board_text WHERE board_text MATCH ?1",
            [query],
            |row| row.get(0),
        )
        .expect("index match")
}

/// Every rowid the Compact index holds, raw.
fn indexed_rowids(path: &Utf8PathBuf) -> Vec<i64> {
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    let mut stmt = conn
        .prepare("SELECT id FROM board_text_docsize ORDER BY id")
        .expect("docsize");
    stmt.query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("rowids")
}

/// The rowids of `nodes` the index must hold, decided here from each stored
/// row and not by the adapter's own rule: open, a kind of card text, JSON
/// that parses, and no board change.
fn qualifying_rowids(path: &Utf8PathBuf) -> Vec<i64> {
    let text_kinds: BTreeSet<&str> = [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
        WorkNodeKind::Outcome,
        WorkNodeKind::Attachment,
    ]
    .iter()
    .map(|kind| kind.as_str())
    .collect();
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    let mut stmt = conn
        .prepare("SELECT rowid, kind, snapshot_end, content FROM nodes ORDER BY rowid")
        .expect("nodes");
    let rows: Vec<(i64, String, Option<i64>, Option<String>)> = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                end_from_stored(row.get(2)?),
                row.get(3)?,
            ))
        })
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("nodes rows");
    rows.into_iter()
        .filter(|(_, kind, end, content)| {
            end.is_none()
                && text_kinds.contains(kind.as_str())
                && content
                    .as_deref()
                    .and_then(|c| serde_json::from_str::<serde_json::Value>(c).ok())
                    .is_some_and(|v| v.get("change").is_none())
        })
        .map(|(rowid, ..)| rowid)
        .collect()
}

#[test]
fn the_index_holds_the_kinds_of_card_text_the_board_names() {
    let named: Vec<&str> = [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
        WorkNodeKind::Outcome,
        WorkNodeKind::Attachment,
    ]
    .iter()
    .map(|kind| kind.as_str())
    .collect();
    assert_eq!(hylla_storage_sqlite::BOARD_TEXT_KINDS.to_vec(), named);
}

/// The stored JSON writes a line break as `\n`, so the Legacy index reads the
/// word after one as `n<word>`. The Compact index reads the text itself.
#[tokio::test]
async fn a_word_only_at_a_line_start_is_found_whole_and_begun() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = open_as(&dir, format).await;
        let lined = card(
            &work,
            "lined",
            "backlog",
            "plain heading",
            "first line\nzorilla here",
        )
        .await;
        comment(&work, "lined-c", &lined, "x\nquagga", &[]).await;
        for (text, field, term) in [
            ("zorilla ", MatchField::Body, "zorilla"),
            ("zori", MatchField::Body, "zorilla"),
            ("quagga ", MatchField::Comment, "quagga"),
            ("quag", MatchField::Comment, "quagga"),
        ] {
            let page = find(&work, text).await;
            match format {
                BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
                BoardFormat::Compact => {
                    assert_eq!(keys(&page), vec!["lined"], "{format} {text:?}");
                    let reasons = &page.cards[0].reasons;
                    assert!(
                        reasons
                            .iter()
                            .all(|r| r.field == field && r.terms == vec![term.to_owned()]),
                        "{format} {text:?}: {reasons:?}"
                    );
                    assert_eq!(page.report.metadata_only_hits, 0, "{format} {text:?}");
                }
                // The known Legacy defect, kept as the control until the
                // cutover retires Legacy files.
                BoardFormat::Legacy => {
                    assert!(
                        page.cards.is_empty(),
                        "{format} {text:?}: {:?}",
                        keys(&page)
                    );
                }
            }
        }
        // Control: a word in the middle of a line is found on both.
        assert_eq!(
            keys(&find(&work, "first ").await),
            vec!["lined"],
            "{format}"
        );
    }
}

/// Authors, recipients, keys of rows other than cards, file paths and JSON
/// keys are no card text: on a Compact board a word found only there is not
/// even read from the index.
#[tokio::test]
async fn metadata_words_find_nothing_on_a_compact_board() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let work = open_as(&dir, format).await;
        let plain = card_by(
            &work,
            Author::new("zebrawriter").expect("author"),
            "plain",
            "backlog",
            "plain heading",
            "plain words",
        )
        .await;
        comment(&work, "wolverinekey", &plain, "a remark", &["tapirreader"]).await;
        let folder = files.path().join("okapidir");
        std::fs::create_dir(&folder).expect("folder");
        attach(&work, &plain, &folder.join("notes.txt")).await;
        let mut legacy_metadata_hits = Vec::new();
        for text in [
            "zebrawriter ",
            "tapirreader ",
            "wolverinekey ",
            "okapidir ",
            "author ",
            "body ",
            "title ",
            "column ",
            "to ",
            "uuid ",
            "orch",
        ] {
            let page = find(&work, text).await;
            assert!(
                page.cards.is_empty(),
                "{format} {text:?}: {:?}",
                keys(&page)
            );
            match format {
                BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
                BoardFormat::Compact => {
                    assert_eq!(page.report.metadata_only_hits, 0, "{format} {text:?}");
                    assert_eq!(page.report.keyword_hits_read, 0, "{format} {text:?}");
                }
                BoardFormat::Legacy => {
                    legacy_metadata_hits.push((text, page.report.metadata_only_hits));
                }
            }
        }
        if format == BoardFormat::Legacy {
            println!("Legacy metadata-only hits by word: {legacy_metadata_hits:?}");
            // Control: the Legacy index holds the author, so the measure sees
            // a metadata hit when there is one.
            assert_eq!(legacy_metadata_hits[0], ("zebrawriter ", 1));
        }
        // Control: the card's own words are found on both.
        assert_eq!(
            keys(&find(&work, "plain ").await),
            vec!["plain"],
            "{format}"
        );
    }
}

/// A card's key and a run step's key are in the index, and so is a file's
/// name; a run step's body, its column, is not. A word only in a board card's
/// key answers on Compact exactly as it does on Legacy.
#[tokio::test]
async fn card_key_step_key_and_file_name_reach_the_index() {
    let mut key_only = Vec::new();
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = tempfile::tempdir().expect("files");
        let work = open_as(&dir, format).await;
        let run = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: "run1".to_owned(),
                    author: orch(),
                    body: "wf".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: "run1:bisonstep".to_owned(),
                author: orch(),
                body: "running".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("step card");
        let filed = card(
            &work,
            "kinkajou-k",
            "backlog",
            "plain heading",
            "plain words",
        )
        .await;
        attach(&work, &filed, &files.path().join("gecko-notes.txt")).await;

        let step = find(&work, "bisonstep ").await;
        assert_eq!(keys(&step), vec!["run1:bisonstep"], "{format}");
        assert_eq!(step.cards[0].kind, CardKind::RunStep, "{format}");
        assert_eq!(
            step.cards[0].reasons[0].field,
            MatchField::StepKey,
            "{format}"
        );

        let file = find(&work, "gecko ").await;
        assert_eq!(keys(&file), vec!["kinkajou-k"], "{format}");
        assert_eq!(
            file.cards[0].reasons[0].field,
            MatchField::Attachment,
            "{format}"
        );

        let key = find(&work, "kinkajou ").await;
        println!(
            "{format}: a word only in a board card's key returns {:?}, metadata-only hits {}, index hits read {}",
            keys(&key),
            key.report.metadata_only_hits,
            key.report.keyword_hits_read
        );
        key_only.push((
            keys(&key)
                .iter()
                .map(|k| (*k).to_owned())
                .collect::<Vec<_>>(),
            key.report.metadata_only_hits,
            key.report.not_matched,
        ));

        let body = find(&work, "running ").await;
        assert!(body.cards.is_empty(), "{format}: {:?}", keys(&body));
        if format == BoardFormat::Compact {
            assert_eq!(
                body.report.keyword_hits_read, 0,
                "a step's column is no text of it"
            );
        }
    }
    // What Legacy does today, and Compact the same.
    assert_eq!(key_only[0], (Vec::new(), 1, 2), "Legacy");
    assert_eq!(key_only[1], key_only[0], "Compact answers as Legacy");
}

/// Every write leaves the index holding exactly the open card-text rows, so a
/// replaced text is gone from it in the write that replaced it.
#[tokio::test]
async fn a_closed_version_leaves_the_index_in_the_same_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, BoardFormat::Compact).await;
    let path = board_path(&dir);
    let held = |what: &str| {
        assert_eq!(
            indexed_rowids(&path),
            qualifying_rowids(&path),
            "after {what}"
        );
    };
    let first = card(&work, "beast", "backlog", "a heading", "aardwolf").await;
    comment(&work, "beast-c", &first, "a remark", &[]).await;
    held("create");
    assert_eq!(
        index_matches(&path, "aardwolf"),
        1,
        "control: the text is indexed"
    );

    let edited = work
        .change_card(
            &first,
            CardChange {
                body: Some("binturong".to_owned()),
                ..CardChange::default()
            },
            Vec::new(),
            ChangeLine {
                author: orch(),
                body: "Edited the text.".to_owned(),
                change: BoardChange::Edited {
                    title: false,
                    body: true,
                },
                to: Vec::new(),
            },
            &columns(),
        )
        .await
        .expect("edit");
    held("edit");
    assert_eq!(
        index_matches(&path, "aardwolf"),
        0,
        "the old text left with its version"
    );
    assert_eq!(index_matches(&path, "binturong"), 1);
    let gone = find(&work, "aardwolf ").await;
    assert!(gone.cards.is_empty(), "{:?}", keys(&gone));
    assert_eq!(gone.report.keyword_hits_read, 0);
    assert_eq!(keys(&find(&work, "binturong ").await), vec!["beast"]);

    let archived = work.archive_card(&edited, orch()).await.expect("archive");
    held("archive");
    let restored = work
        .unarchive_card(&archived, orch())
        .await
        .expect("unarchive");
    held("unarchive");
    assert_eq!(index_matches(&path, "binturong"), 1);
    work.delete_card(&restored).await.expect("delete");
    held("delete");
    assert_eq!(index_matches(&path, "binturong"), 0);
    assert!(find(&work, "binturong ").await.cards.is_empty());
}

/// Moves `card` to `done` the way board control does, writing its line.
async fn move_with_line(work: &WorkGraph, card: &WorkNode, body: &str, change: BoardChange) {
    work.change_card(
        card,
        CardChange {
            column: Some("done".to_owned()),
            ..CardChange::default()
        },
        Vec::new(),
        ChangeLine {
            author: orch(),
            body: body.to_owned(),
            change,
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("move");
}

/// The ids of every change line on `card`.
async fn change_lines(work: &WorkGraph, card: &NodeId) -> Vec<NodeId> {
    let head = work.head().await.expect("head");
    head.sources_into(card, WorkEdgeKind::On)
        .into_iter()
        .filter(|id| head.node(id).expect("entry").change.is_some())
        .collect()
}

/// The rowid of `id`'s open row, raw.
fn rowid_of(path: &Utf8PathBuf, id: &NodeId) -> i64 {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row(
            &format!(
                "SELECT rowid FROM nodes WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ),
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("rowid")
}

/// A board-change line is the board's own record, never card text, so the
/// Compact index never holds it.
#[tokio::test]
async fn a_status_line_is_not_in_the_compact_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, BoardFormat::Compact).await;
    let path = board_path(&dir);
    let moving = card(&work, "m", "backlog", "moving heading", "otters").await;
    move_with_line(
        &work,
        &moving,
        "Moved from Backlog to Done.",
        BoardChange::Moved {
            from: "backlog".to_owned(),
            to: "done".to_owned(),
            position: None,
            revealed: false,
            concealed: false,
        },
    )
    .await;
    let lines = change_lines(&work, &moving.id).await;
    assert_eq!(lines.len(), 1, "control: the move wrote one change line");
    let line = rowid_of(&path, &lines[0]);
    assert!(!indexed_rowids(&path).contains(&line));
    assert_eq!(indexed_rowids(&path), qualifying_rowids(&path));
    let page = find(&work, "moved ").await;
    assert!(page.cards.is_empty(), "{:?}", keys(&page));
    assert_eq!(page.report.keyword_hits_read, 0);
    assert_eq!(keys(&find(&work, "otters ").await), vec!["m"], "control");
}

/// A Recipients line names people in its change; a line written while the
/// card's column was the person's alone names that column there. Neither
/// reaches the Compact index, raw or through a search.
#[tokio::test]
async fn private_names_and_private_columns_never_reach_the_compact_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = open_as(&dir, BoardFormat::Compact).await;
    let path = board_path(&dir);
    let sent = card(&work, "sent", "backlog", "a heading", "plain words").await;
    work.change_card(
        &sent,
        CardChange {
            to: Some(vec!["secretname".to_owned()]),
            ..CardChange::default()
        },
        Vec::new(),
        ChangeLine {
            author: orch(),
            body: hylla_work::PRIVATE_RECIPIENTS_WORDS.to_owned(),
            change: BoardChange::Recipients {
                added: vec!["secretname".to_owned()],
                removed: Vec::new(),
            },
            to: Vec::new(),
        },
        &columns(),
    )
    .await
    .expect("recipients");
    let hidden = card(&work, "hidden", "hideout", "another heading", "plain words").await;
    move_with_line(
        &work,
        &hidden,
        hylla_work::PRIVATE_MOVE_WORDS,
        BoardChange::Moved {
            from: "hideout".to_owned(),
            to: "done".to_owned(),
            position: None,
            revealed: true,
            concealed: false,
        },
    )
    .await;
    assert_eq!(change_lines(&work, &sent.id).await.len(), 1, "control");
    assert_eq!(change_lines(&work, &hidden.id).await.len(), 1, "control");
    for word in ["secretname", "hideout"] {
        assert_eq!(index_matches(&path, word), 0, "{word}");
        let page = find(&work, &format!("{word} ")).await;
        assert!(page.cards.is_empty(), "{word}: {:?}", keys(&page));
        assert_eq!(page.report.metadata_only_hits, 0, "{word}");
        assert_eq!(page.report.keyword_hits_read, 0, "{word}");
    }
    assert_eq!(indexed_rowids(&path), qualifying_rowids(&path));
}

/// The real store, with writes queued to land just before its next keyword
/// reads: a close between a search's pin and its index read. With `cap`, a
/// keyword read returns at most that many hits a page, as a store may.
pub(super) struct CloseBeforeSearch {
    inner: Arc<dyn Storage>,
    cap: Option<std::num::NonZeroU32>,
    writes: std::sync::Mutex<VecDeque<BoxFuture<'static, ()>>>,
    searches: AtomicUsize,
    /// How many walks of the entry hits were asked of the store.
    entry_walks: AtomicUsize,
    /// What the store does to the cursor each keyword read returns.
    cursors: CursorFault,
    /// The first cursor a keyword read returned.
    first_cursor: std::sync::Mutex<Option<Cursor>>,
    /// Whether a keyword read returned a cursor it had returned before.
    repeated: std::sync::atomic::AtomicBool,
    /// Whether the store scores a few rows alone and lists its words, as the
    /// real store does, so a paged search walks its hits.
    walks: bool,
    /// Whether `cap` pages only a read that asks for fewer hits than any.
    cap_bounded_only: bool,
}

/// What a store does to the cursor of each keyword read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CursorFault {
    /// Each read names the page after it.
    Honest,
    /// A read sent a cursor names that same cursor again: it never advances.
    RepeatsSent,
    /// A read past the second names the first cursor again: a cycle.
    RepeatsFirst,
}

/// Keyword reads past this many fail the search: a walk that pages forever
/// ends with an error, not a hang.
const READ_CAP: usize = 2_000;

impl CloseBeforeSearch {
    /// `inner`, its keyword reads paged at `cap` hits, with no write queued.
    pub(super) fn capped(inner: Arc<dyn Storage>, cap: std::num::NonZeroU32) -> Self {
        Self::paging(inner, Some(cap), CursorFault::Honest)
    }

    /// As [`Self::paging`], but `cap` pages only a read that asks for fewer
    /// hits than any: a read of every hit comes in one page.
    pub(super) fn paging_bounded(
        inner: Arc<dyn Storage>,
        cap: std::num::NonZeroU32,
        cursors: CursorFault,
    ) -> Self {
        Self {
            cap_bounded_only: true,
            ..Self::paging(inner, Some(cap), cursors)
        }
    }

    /// `inner`, its keyword reads paged at `cap` hits when given, each
    /// read's cursor as `cursors` says.
    pub(super) fn paging(
        inner: Arc<dyn Storage>,
        cap: Option<std::num::NonZeroU32>,
        cursors: CursorFault,
    ) -> Self {
        Self {
            inner,
            cap,
            writes: std::sync::Mutex::new(VecDeque::new()),
            searches: AtomicUsize::new(0),
            entry_walks: AtomicUsize::new(0),
            cursors,
            first_cursor: std::sync::Mutex::new(None),
            repeated: std::sync::atomic::AtomicBool::new(false),
            walks: true,
            cap_bounded_only: false,
        }
    }

    /// Whether a keyword read returned a cursor it had returned before.
    pub(super) fn repeated(&self) -> bool {
        self.repeated.load(Ordering::SeqCst)
    }

    async fn land_next_write(&self) {
        self.searches.fetch_add(1, Ordering::SeqCst);
        let write = self.writes.lock().expect("writes").pop_front();
        if let Some(write) = write {
            write.await;
        }
    }
}

#[async_trait]
impl Storage for CloseBeforeSearch {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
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
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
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
    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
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
    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        self.inner.work_card_facts_of(scope, cards, at).await
    }
    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, StorageError> {
        self.inner.work_card_orders_in(scope, columns, at).await
    }
    async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.inner.work_card_places(scope, at).await
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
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
    async fn search(&self, mut q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.land_next_write().await;
        if self.searches.load(Ordering::SeqCst) > READ_CAP {
            return Err(StorageError::WorkEmbeddingJobUnsupported);
        }
        if let Some(cap) = self.cap
            && !(self.cap_bounded_only && q.page_rows.is_none_or(|rows| rows == NonZeroU32::MAX))
        {
            q.page_rows = Some(q.page_rows.map_or(cap, |rows| rows.min(cap)));
        }
        let sent = q.after.clone();
        let mut page = self.inner.search(q).await?;
        let Some(next) = page.next_cursor.clone() else {
            return Ok(page);
        };
        let mut first = self.first_cursor.lock().expect("first cursor");
        let again = match (self.cursors, sent) {
            (CursorFault::RepeatsSent, Some(sent)) => Some(sent),
            (CursorFault::RepeatsFirst, Some(sent)) if first.as_ref() != Some(&sent) => {
                first.clone()
            }
            _ => None,
        };
        first.get_or_insert(next);
        if let Some(again) = again {
            self.repeated.store(true, Ordering::SeqCst);
            page.next_cursor = Some(again);
        }
        Ok(page)
    }
    async fn keyword_terms_at(
        &self,
        scope: &Scope,
        words: &[String],
        prefix: Option<&str>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        if !self.walks {
            return Err(StorageError::WorkBoardReadUnsupported);
        }
        self.inner.keyword_terms_at(scope, words, prefix, at).await
    }
    async fn keyword_terms_of(
        &self,
        scope: &Scope,
        words: &[String],
        rows: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        if !self.walks {
            return Err(StorageError::WorkBoardReadUnsupported);
        }
        self.inner.keyword_terms_of(scope, words, rows, at).await
    }
    async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        if !self.walks {
            return Err(StorageError::WorkBoardReadUnsupported);
        }
        self.inner.keyword_hits_of(q, rows).await
    }
    async fn keyword_prefix_ids(
        &self,
        scope: &Scope,
        prefix: &str,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        self.land_next_write().await;
        self.inner.keyword_prefix_ids(scope, prefix, at).await
    }
    async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offered: std::sync::Arc<std::collections::HashSet<NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<hylla_storage::WorkEntryWalk, StorageError> {
        self.entry_walks.fetch_add(1, Ordering::SeqCst);
        self.inner
            .work_entry_hits(scope, whole, prefix, at, offered, want, skip)
            .await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

/// A board of `format` with one card, a graph searching it through
/// [`CloseBeforeSearch`], and `closes` queued moves of that card, each a close
/// of a row the search can see, made through the plain graph.
async fn racing(
    dir: &tempfile::TempDir,
    format: BoardFormat,
    closes: usize,
) -> (WorkGraph, Arc<WorkGraph>, Arc<CloseBeforeSearch>, NodeId) {
    let plain = Arc::new(open_as(dir, format).await);
    let raced = card(&plain, "raced", "backlog", "raced heading", "pangolin").await;
    let store = Arc::new(CloseBeforeSearch {
        inner: Arc::clone(plain.storage()),
        cap: None,
        cursors: CursorFault::Honest,
        first_cursor: std::sync::Mutex::new(None),
        repeated: std::sync::atomic::AtomicBool::new(false),
        walks: false,
        cap_bounded_only: false,
        writes: std::sync::Mutex::new(VecDeque::new()),
        searches: AtomicUsize::new(0),
        entry_walks: AtomicUsize::new(0),
    });
    for n in 0..closes {
        let plain = Arc::clone(&plain);
        let id = raced.id.clone();
        let to = if n % 2 == 0 { "done" } else { "backlog" };
        store
            .writes
            .lock()
            .expect("writes")
            .push_back(Box::pin(async move {
                let now = plain.node(&id).await.expect("card");
                plain
                    .move_card(&now, orch(), to, &columns())
                    .await
                    .expect("move");
            }));
    }
    let searching = WorkGraph::from_storage(Arc::clone(&store) as Arc<dyn Storage>)
        .await
        .expect("searching graph");
    (searching, plain, store, raced.id)
}

/// Comments the Legacy index names for a word they hold only in a stored key,
/// with texts beyond ASCII, which the statement cannot rule out.
const KEPT_THEN_DROPPED: usize = 400;

/// On a Legacy board the index names every comment for `au`, by the stored
/// key `author`. The statement cannot rule out a text beyond ASCII, so the
/// store keeps all 400 hits, and the text check above it drops every one: the
/// page never fills, and no true hit ranks anywhere. Each further walk ranks
/// every hit anew, so the walks must stay few. A walk asks for at least eight
/// times the last one's hits: 51, then 408, which reaches the end, so two
/// walks. Asking each time only for what the page lacks would take eight.
#[tokio::test]
async fn hits_the_text_check_drops_cost_a_few_walks_not_one_a_page() {
    let dir = tempfile::tempdir().expect("dir");
    let (searching, plain, store, raced) = racing(&dir, BoardFormat::Legacy, 0).await;
    let on = plain.node(&raced).await.expect("card");
    for n in 0..KEPT_THEN_DROPPED {
        comment(
            &plain,
            &format!("k{n}"),
            &on,
            &format!("café plan {n}"),
            &[],
        )
        .await;
    }
    let at = searching.high_water().await.expect("pin");
    let offered = Arc::new(std::collections::HashSet::from([raced]));
    let found = searching
        .entries_found(&hylla_work::EntryWords::of("au"), at, &offered, 51)
        .await
        .expect("found");
    assert!(found.hits.is_empty(), "{:?}", found.hits);
    // Control: the store did keep them, so the walks below were needed.
    let kept = plain
        .storage()
        .work_entry_hits(
            &Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact")),
            &[],
            Some("au"),
            at,
            Arc::clone(&offered),
            u32::MAX,
            0,
        )
        .await
        .expect("walk");
    assert_eq!(kept.hits.len(), KEPT_THEN_DROPPED, "the store keeps each");
    let walks = store.entry_walks.load(Ordering::SeqCst);
    assert_eq!(
        walks, 2,
        "{walks} walks for {KEPT_THEN_DROPPED} hits kept and then dropped"
    );
}

/// A close after the pin sends the search back for a newer pin, and the reply
/// is the board at that pin. On Legacy, whose index keeps every version, the
/// read at the first pin stands.
#[tokio::test]
async fn a_close_after_the_pin_retries_and_answers_at_the_new_pin() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("tempdir");
        let (searching, plain, store, _) = racing(&dir, format, 1).await;
        let before = plain.high_water().await.expect("pin");
        let page = searching
            .search_board(&keyword("pangolin "), None)
            .await
            .unwrap_or_else(|error| panic!("{format}: {error:?}"));
        let after = plain.high_water().await.expect("pin");
        assert!(after > before, "control: the write landed");
        assert_eq!(keys(&page), vec!["raced"], "{format}");
        match format {
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => {
                assert_eq!(
                    store.searches.load(Ordering::SeqCst),
                    2,
                    "{format}: one retry"
                );
                assert_eq!(page.at, after, "{format}: answered at the newer pin");
                assert_eq!(page.cards[0].column.as_deref(), Some("done"), "{format}");
            }
            BoardFormat::Legacy => {
                assert_eq!(
                    store.searches.load(Ordering::SeqCst),
                    1,
                    "{format}: no retry"
                );
                assert_eq!(page.at, before, "{format}: answered at its own pin");
                assert_eq!(page.cards[0].column.as_deref(), Some("backlog"), "{format}");
            }
        }
    }
}

/// A board that changes under every try fails the search loudly, typed, after
/// the third, never with a stale or empty reply.
#[tokio::test]
async fn three_closes_after_three_pins_fail_the_search_loudly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (searching, _plain, store, _) = racing(&dir, BoardFormat::Compact, 4).await;
    let refused = searching
        .search_board(&keyword("pangolin "), None)
        .await
        .expect_err("outrun three times");
    assert!(
        matches!(
            refused,
            WorkError::Search(hylla_search::SearchError::Storage(
                StorageError::KeywordPinOutrun { .. }
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(store.searches.load(Ordering::SeqCst), 3, "three tries");
    // A close before the prefix read, which a word typed in part makes, is
    // outrun there and tried again in the same way.
    let typed = searching
        .search_board(&keyword("pango"), None)
        .await
        .expect("the last queued close, then a quiet board");
    assert_eq!(keys(&typed), vec!["raced"]);
    assert_eq!(
        store.searches.load(Ordering::SeqCst),
        6,
        "prefix read outrun, then prefix read and match"
    );
}
