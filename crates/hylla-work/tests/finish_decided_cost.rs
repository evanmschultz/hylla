//! Finishing recorded settings decisions runs after every decision and answer
//! and at every start, so it reads only the requests it finishes: no row of a
//! card it does not touch. Real SQLite for both files, through the public
//! surface only, rows counted by the real adapter's reader.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{SettingsChangeSet, SettingsDb, SettingsDecision};
use hylla_work::settings_request::finish_decided;
use hylla_work::{
    AskedChange, Author, NewCard, NewQuestion, NewWorkNode, SettingsApproval, WorkEdgeKind,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

struct World {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

async fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let cascade = cascade();
    let settings = SettingsDb::open(
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path"),
    )
    .await
    .expect("open settings");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work graph")
        .with_board_settings(&settings)
        .await
        .expect("board settings");
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    World {
        _dir: dir,
        work,
        settings,
        limits,
    }
}

fn who(name: &str) -> Author {
    Author::new(name).expect("author")
}

impl World {
    fn rows(&self) -> u64 {
        self.work
            .reader_payload_row_count()
            .expect("real adapter observer")
    }

    /// The column that asks the person, and one that neither asks nor is
    /// where decided work goes, for cards no decision touches.
    async fn columns(&self) -> (String, String) {
        let columns = hylla_work::board_columns(&self.settings)
            .await
            .expect("columns");
        let done = hylla_work::settings_request::decided_column(&self.settings)
            .await
            .expect("decided column");
        let waiting = columns
            .list()
            .iter()
            .find(|c| c.needs_human)
            .expect("a column asks the person")
            .name
            .clone();
        let elsewhere = columns
            .list()
            .iter()
            .find(|c| c.name != waiting && c.name != done)
            .expect("a third column")
            .name
            .clone();
        (waiting, elsewhere)
    }

    async fn card(&self, key: &str, column: &str) -> WorkNode {
        let declared = hylla_work::board_columns(&self.settings)
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: who("orch"),
                    title: format!("Card {key}"),
                    column: column.to_owned(),
                    body: format!("text of {key}"),
                    to: Vec::new(),
                },
                &declared,
            )
            .await
            .expect("card")
    }

    /// `n` cards in `column`, each with a thread no decision touches.
    async fn unrelated(&self, n: usize, column: &str) {
        for index in 0..n {
            let other = self.card(&format!("other-{index}"), column).await;
            for entry in 0..2 {
                self.work
                    .create(
                        NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: format!("other-thread-{index}-{entry}"),
                            author: who(&format!("writer-{index}")),
                            body: "Another card's thread. ".repeat(32),
                            to: Vec::new(),
                        },
                        &[(WorkEdgeKind::On, other.id.clone())],
                    )
                    .await
                    .expect("other thread entry");
            }
        }
    }

    /// A settings request on a card of its own in the column that asks the
    /// person, and the change it asks.
    async fn ask(&self, key: &str, waiting: &str) -> (WorkNode, SettingsChangeSet) {
        let copy = self.settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set(&format!("probe.{key}"), &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        let card = self.card(&format!("card-{key}"), waiting).await;
        let question = self
            .work
            .ask_settings(
                &card.id,
                NewQuestion {
                    key: key.to_owned(),
                    author: who("orch"),
                    title: "Approve changing Probe?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes: changes.clone(),
                },
                &self.limits,
            )
            .await
            .expect("ask");
        (question, changes)
    }
}

/// Rows read by a finish with nothing decided, then by one finishing a single
/// recorded decision, beside `unrelated` other cards with threads.
async fn finish_rows(unrelated: usize) -> (u64, u64) {
    let w = world().await;
    let (waiting, elsewhere) = w.columns().await;
    w.unrelated(unrelated, &elsewhere).await;
    let (question, changes) = w.ask("asked", &waiting).await;
    assert!(
        matches!(
            question.settings_approval,
            Some(SettingsApproval::Request { .. })
        ),
        "a settings request: {question:?}"
    );

    // Pending and undecided: settings.db alone says there is nothing to do.
    let before = w.rows();
    let none = finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .expect("nothing to finish");
    assert!(none.answered.is_empty(), "{none:?}");
    assert_eq!(none.queue_push_failed, None);
    let idle = w.rows() - before;

    w.settings
        .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, &changes)
        .await
        .expect("record only, as a stopped process left it");
    let before = w.rows();
    let finished = finish_decided(&w.work, &w.settings, &who("developer"))
        .await
        .expect("finish");
    assert_eq!(finished.answered, vec![question.id.clone()]);
    assert_eq!(finished.queue_push_failed, None);
    (idle, w.rows() - before)
}

/// With nothing decided a finish reads no work row at all; finishing one
/// decision reads the same rows beside 0, 16 or 64 other cards.
#[tokio::test]
async fn finishing_decisions_reads_no_row_of_an_unrelated_card() {
    let mut measured = Vec::new();
    for unrelated in [0, 16, 64] {
        let (idle, one) = finish_rows(unrelated).await;
        measured.push((unrelated, idle, one));
    }
    let (_, _, alone) = measured[0];
    for &(unrelated, idle, one) in &measured {
        assert_eq!(
            idle, 0,
            "beside {unrelated} other cards a finish with nothing decided read {idle} rows: \
             {measured:?}"
        );
        assert_eq!(
            one, alone,
            "beside {unrelated} other cards finishing one decision read {one} rows; \
             beside none it read {alone}: {measured:?}"
        );
    }
}
