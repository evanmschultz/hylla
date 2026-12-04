//! The answer to a question a card raised about itself keeps the words the
//! question showed as it landed, so a later read of the question needs no
//! history of the card. Real SQLite, through the public surface only.

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
};
use hylla_work::{
    Author, BoardChange, CardChange, ChangeLine, DeclaredColumns, NewCard, NewWorkNode, Reader,
    Sight, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

use crate::scoped_reads::rows_read;

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

async fn open(dir: &tempfile::TempDir) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    WorkGraph::open_at(&path, &cascade())
        .await
        .expect("open work graph")
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: who("orch"),
            title: "Original choice".to_owned(),
            column: "todo".to_owned(),
            body: "Original body".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["todo", "doing"]).expect("declared columns"),
    )
    .await
    .expect("card")
}

async fn edit(work: &WorkGraph, card: &WorkNode, title: &str, body: &str) -> WorkNode {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    hylla_work::Board::new(work, &settings)
        .edit(
            card,
            &who("orch"),
            Some(title.into()),
            Some(body.into()),
            &limits(),
        )
        .await
        .expect("edit")
}

/// The answer row's stored text, as an older build would read it.
async fn stored(work: &WorkGraph, id: &hylla_model::NodeId) -> serde_json::Value {
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let row = work.storage().get_node(&scope, id).await.expect("row");
    serde_json::from_str(row.core.content.as_deref().expect("payload")).expect("json")
}

/// The question's words for the person, by a plain read and by a prepared
/// one, each with the payload rows it read beyond the view it was given.
async fn words_and_rows(
    work: &WorkGraph,
    question: &WorkNode,
    card: &hylla_model::NodeId,
) -> Vec<((Option<String>, String), u64)> {
    let head = work.head().await.expect("head");
    let (plain, plain_rows) = rows_read(
        work,
        head.card_question_words(&Sight::person(), question, card),
    )
    .await;
    let mut prepared = head.clone();
    let (ready, prepare_rows) = rows_read(
        work,
        prepared.prepare_card_question_words(&Sight::person(), std::slice::from_ref(card)),
    )
    .await;
    ready.expect("prepare");
    let shown = prepared
        .card_question_words(&Sight::person(), question, card)
        .await
        .expect("prepared words");
    vec![
        (plain.expect("plain words"), plain_rows),
        (shown, prepare_rows),
    ]
}

/// Asked, edited, answered, edited again: the question keeps the words it
/// showed when the answer landed, from the answer's own row, with no read of
/// the card's history, and keeps them once the file is opened again.
#[tokio::test]
async fn an_answered_question_reads_its_kept_words_and_no_history() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "kept-words").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let before_answer = edit(&work, &original, "Changed choice", "").await;
    let answer = work
        .answer(&question, who("orch"), "yes")
        .await
        .expect("answer");
    edit(&work, &before_answer, "A later choice", "Later body").await;

    let asked = (
        Some("Changed choice".to_owned()),
        "Changed choice".to_owned(),
    );
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(words, asked, "read {step}: the words as the answer landed");
        assert_eq!(rows, 0, "read {step}: no history of the card is read");
    }
    assert_eq!(
        stored(&work, &answer.id).await["question_words"],
        serde_json::json!({
            "title": "Changed choice",
            "body": "Changed choice",
            "column": "todo",
        }),
        "the answer row keeps the words, the column and no private mark"
    );

    drop(work);
    let work = open(&dir).await;
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(words, asked, "re-opened, read {step}");
        assert_eq!(rows, 0, "re-opened, read {step}: no history read");
    }
}

/// An answer written before answers kept the words (the row an older build
/// writes) still shows the words from just before it, through the card's
/// history.
#[tokio::test]
async fn an_answer_without_kept_words_reads_the_cards_history() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "old-answer").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let answer = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: "old-answer".into(),
                author: who("orch"),
                body: "yes".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question.id.clone())],
        )
        .await
        .expect("old answer");
    assert!(
        stored(&work, &answer.id)
            .await
            .get("question_words")
            .is_none(),
        "the old shape keeps no words"
    );
    edit(&work, &original, "A later choice", "Later body").await;

    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (
                Some("Original choice".to_owned()),
                "Original body".to_owned()
            ),
            "read {step}: the words just before the answer"
        );
        assert!(rows > 0, "read {step}: the card's history is read");
    }
}

/// An open question follows its card's words as they are now, and reads
/// nothing to do so.
#[tokio::test]
async fn an_open_question_follows_its_cards_words() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "open-words").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let edited = edit(&work, &original, "Changed choice", "Changed body").await;
    for (step, (words, rows)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (Some("Changed choice".to_owned()), "Changed body".to_owned()),
            "read {step}"
        );
        assert_eq!(rows, 0, "read {step}");
    }
    edit(&work, &edited, "Later choice", "Later body").await;
    for (step, (words, _)) in words_and_rows(&work, &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            words,
            (Some("Later choice".to_owned()), "Later body".to_owned()),
            "read {step}: still the card's words now"
        );
    }
}

/// The question's words as `sight` reads them, by a plain read and by a
/// prepared one.
async fn words_for(
    work: &WorkGraph,
    sight: &Sight,
    question: &WorkNode,
    card: &NodeId,
) -> [(Option<String>, String); 2] {
    let head = work.head().await.expect("head");
    let plain = head
        .card_question_words(sight, question, card)
        .await
        .expect("plain words");
    let mut prepared = head.clone();
    prepared
        .prepare_card_question_words(sight, std::slice::from_ref(card))
        .await
        .expect("prepare");
    let shown = prepared
        .card_question_words(sight, question, card)
        .await
        .expect("prepared words");
    [plain, shown]
}

fn agent_seeing_all_but(private: &[&str]) -> Sight {
    Sight::new(
        Reader::Agent,
        private
            .iter()
            .map(|c| (*c).to_owned())
            .collect::<BTreeSet<_>>(),
    )
}

/// Writes a title and text edit of `card` as the board does: with the
/// private words as its line when `private`, which marks the text as the
/// person's alone, and with plain words otherwise.
async fn edit_marked(
    work: &WorkGraph,
    card: &NodeId,
    title: &str,
    body: &str,
    private: bool,
) -> WorkNode {
    let now = work.node(card).await.expect("card now");
    work.change_card(
        &now,
        CardChange {
            title: Some(title.to_owned()),
            body: Some(body.to_owned()),
            ..CardChange::default()
        },
        Vec::new(),
        ChangeLine {
            author: who("developer"),
            body: if private {
                hylla_work::PRIVATE_TITLE_AND_TEXT_WORDS.to_owned()
            } else {
                "Renamed and edited the text.".to_owned()
            },
            change: BoardChange::Edited {
                title: true,
                body: true,
            },
            to: Vec::new(),
        },
        &DeclaredColumns::new(["todo", "doing"]).expect("declared columns"),
    )
    .await
    .expect("edit")
}

/// Answered after the person's own edit, then edited in the open: the person
/// reads the words the answer kept, and an agent, which may not read the
/// person's words, reads the card's words now. Through the plain answer.
#[tokio::test]
async fn an_agent_never_reads_kept_words_marked_as_the_persons() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "marked-words").await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    edit_marked(
        &work,
        &original.id,
        "Person's choice",
        "Person's body",
        true,
    )
    .await;
    let answer = work
        .answer(&question, who("developer"), "yes")
        .await
        .expect("answer");
    assert_eq!(
        stored(&work, &answer.id).await["question_words"],
        serde_json::json!({
            "title": "Person's choice",
            "body": "Person's body",
            "column": "todo",
            "private": true,
        }),
        "the answer keeps the words with their mark"
    );
    edit_marked(&work, &original.id, "Shared choice", "Shared body", false).await;

    let kept = (
        Some("Person's choice".to_owned()),
        "Person's body".to_owned(),
    );
    let now = (Some("Shared choice".to_owned()), "Shared body".to_owned());
    for (reader, sight, want) in [
        ("person", Sight::person(), &kept),
        ("agent", agent_seeing_all_but(&[]), &now),
    ] {
        for (step, words) in words_for(&work, &sight, &question, &original.id)
            .await
            .into_iter()
            .enumerate()
        {
            assert_eq!(&words, want, "{reader}, read {step}");
        }
    }
}

/// Answered while the card stood in a column a reader may not see, then
/// moved where it sees it: that reader reads the card's words now, never the
/// kept ones, which named the hidden column.
#[tokio::test]
async fn a_reader_that_cannot_see_the_kept_column_reads_the_cards_words_now() {
    let dir = tempfile::tempdir().expect("dir");
    let work = open(&dir).await;
    let original = card(&work, "hidden-column").await;
    let columns = DeclaredColumns::new(["todo", "doing"]).expect("declared columns");
    let moved = work
        .move_card(&original, who("developer"), "doing", &columns)
        .await
        .expect("into doing");
    let question = work
        .ask_about_card(&moved, who("orch"), &limits(), None)
        .await
        .expect("ask");
    let answer = work
        .answer(&question, who("developer"), "yes")
        .await
        .expect("answer");
    assert_eq!(
        stored(&work, &answer.id).await["question_words"]["column"],
        "doing",
        "the answer keeps the column the card stood in"
    );
    let now = work.node(&original.id).await.expect("card");
    work.move_card(&now, who("developer"), "todo", &columns)
        .await
        .expect("back to todo");
    edit_marked(&work, &original.id, "Later choice", "Later body", false).await;

    let kept = (
        Some("Original choice".to_owned()),
        "Original body".to_owned(),
    );
    let later = (Some("Later choice".to_owned()), "Later body".to_owned());
    for (reader, sight, want) in [
        ("person", Sight::person(), &kept),
        ("agent seeing doing", agent_seeing_all_but(&[]), &kept),
        (
            "agent not seeing doing",
            agent_seeing_all_but(&["doing"]),
            &later,
        ),
    ] {
        for (step, words) in words_for(&work, &sight, &question, &original.id)
            .await
            .into_iter()
            .enumerate()
        {
            assert_eq!(&words, want, "{reader}, read {step}");
        }
    }
}

/// Where in an answer's reads another writer's edit of the card lands.
#[derive(Clone, Copy)]
enum EditWhen {
    /// After the answer has read the card, before its next high-water read:
    /// between the card's words and anything read after them.
    AfterCardRead,
    /// Right after each pinned read of the card, one edit per read.
    AfterPinnedRead,
}

/// The real store, with another writer's edits of one card landing at a
/// chosen point inside the reads of one answer, so the race is met every run.
struct EditBetween {
    inner: Arc<dyn Storage>,
    card: NodeId,
    when: EditWhen,
    card_read: AtomicBool,
    edits: Mutex<Vec<BoxFuture<'static, ()>>>,
}

impl EditBetween {
    fn new(inner: Arc<dyn Storage>, card: NodeId, when: EditWhen) -> Self {
        Self {
            inner,
            card,
            when,
            card_read: AtomicBool::new(false),
            edits: Mutex::new(Vec::new()),
        }
    }

    /// Lands `write` at the next point this store's `when` names.
    fn then(&self, write: BoxFuture<'static, ()>) {
        self.edits.lock().expect("edits").insert(0, write);
    }

    async fn land_next(&self) {
        let next = self.edits.lock().expect("edits").pop();
        if let Some(write) = next {
            write.await;
        }
    }
}

#[async_trait]
impl Storage for EditBetween {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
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

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        if *id == self.card {
            self.card_read.store(true, Ordering::SeqCst);
        }
        self.inner.get_node(scope, id).await
    }

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        let row = self.inner.get_node_at(scope, id, at).await;
        if *id == self.card && matches!(self.when, EditWhen::AfterPinnedRead) {
            self.land_next().await;
        }
        row
    }

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.inner.work_recipient_removals(scope, card, at).await
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
        self.inner.work_card_facts_of(scope, cards, at).await
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_pending_request_ids(scope, at)
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.node_versions_by_ids_at(scope, ids, at)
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

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        if matches!(self.when, EditWhen::AfterCardRead) && self.card_read.load(Ordering::SeqCst) {
            self.land_next().await;
        }
        self.inner.high_water(scope).await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

/// A card whose words are the person's alone, asked about, and a second
/// handle on the same file whose answers meet another writer's edits where
/// `when` says. Returns the plain handle, the card, the question, the
/// wrapped store and the answering handle.
async fn racing(
    dir: &tempfile::TempDir,
    key: &str,
    when: EditWhen,
) -> (
    Arc<WorkGraph>,
    WorkNode,
    WorkNode,
    Arc<EditBetween>,
    WorkGraph,
) {
    let work = Arc::new(open(dir).await);
    let original = card(&work, key).await;
    let question = work
        .ask_about_card(&original, who("orch"), &limits(), None)
        .await
        .expect("ask");
    edit_marked(
        &work,
        &original.id,
        "Person's choice",
        "Person's body",
        true,
    )
    .await;
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let sqlite = hylla_work::open_sqlite_at(&path, &cascade())
        .await
        .expect("open work storage");
    let policy = sqlite.write_contention();
    let store = Arc::new(EditBetween::new(
        Arc::new(sqlite),
        original.id.clone(),
        when,
    ));
    let answering = WorkGraph::from_storage(Arc::clone(&store) as Arc<dyn Storage>)
        .await
        .expect("answering graph")
        .with_lock_policy(policy);
    (work, original, question, store, answering)
}

/// An open edit of `card` by another writer, landed when the store says.
fn open_edit(
    work: &Arc<WorkGraph>,
    card: &NodeId,
    title: &str,
    body: &str,
) -> BoxFuture<'static, ()> {
    let (work, card, title, body) = (
        Arc::clone(work),
        card.clone(),
        title.to_owned(),
        body.to_owned(),
    );
    Box::pin(async move {
        edit_marked(&work, &card, &title, &body, false).await;
    })
}

/// Another writer replaces the person's words with open ones between the
/// answer's read of the card and its later reads. The words the answer
/// keeps carry the mark of the very card version they came from, so an
/// agent reads open words, never the person's.
#[tokio::test]
async fn an_edit_between_the_answers_reads_never_keeps_the_persons_words_unmarked() {
    let dir = tempfile::tempdir().expect("dir");
    let (work, original, question, store, answering) =
        racing(&dir, "edit-after-read", EditWhen::AfterCardRead).await;
    store.then(open_edit(
        &work,
        &original.id,
        "Shared choice",
        "Shared body",
    ));
    let answer = answering
        .answer(&question, who("developer"), "yes")
        .await
        .expect("answer");
    assert!(
        store.edits.lock().expect("edits").is_empty(),
        "the edit landed inside the answer"
    );
    assert_eq!(
        stored(&work, &answer.id).await["question_words"],
        serde_json::json!({
            "title": "Shared choice",
            "body": "Shared body",
            "column": "todo",
        }),
        "the words and their mark come from one version of the card"
    );
    edit_marked(&work, &original.id, "Later choice", "Later body", false).await;
    for (step, words) in words_for(&work, &agent_seeing_all_but(&[]), &question, &original.id)
        .await
        .into_iter()
        .enumerate()
    {
        assert_ne!(words.1, "Person's body", "agent read {step}");
    }
}

/// The card changes right after the answer read its words: the answer reads
/// them once more at a new pin and keeps the card's words as it stands, with
/// their own mark. A card that changes again refuses the answer as drift, and
/// nothing lands.
#[tokio::test]
async fn an_answer_reads_a_changed_card_once_more_then_refuses() {
    for (case, edits, lands) in [("changed once", 1, true), ("changed twice", 2, false)] {
        let dir = tempfile::tempdir().expect("dir");
        let (work, original, question, store, answering) =
            racing(&dir, "edit-after-pin", EditWhen::AfterPinnedRead).await;
        for n in 0..edits {
            store.then(open_edit(
                &work,
                &original.id,
                &format!("Shared choice {n}"),
                &format!("Shared body {n}"),
            ));
        }
        let answered = answering.answer(&question, who("developer"), "yes").await;
        assert!(
            store.edits.lock().expect("edits").is_empty(),
            "{case}: every edit landed inside the answer"
        );
        if lands {
            let answer = answered.unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(
                stored(&work, &answer.id).await["question_words"],
                serde_json::json!({
                    "title": "Shared choice 0",
                    "body": "Shared body 0",
                    "column": "todo",
                }),
                "{case}: the words of the card as the answer landed, unmarked"
            );
        } else {
            assert!(
                matches!(answered, Err(WorkError::Drift { ref id, .. }) if *id == original.id),
                "{case}: {answered:?}"
            );
            let head = work.head().await.expect("head");
            assert!(
                head.sources_into(&question.id, WorkEdgeKind::Answers)
                    .is_empty(),
                "{case}: no answer landed"
            );
        }
    }
}
