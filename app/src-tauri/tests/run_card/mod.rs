//! A run's card in a `work.db`, shared by the real-app spec that needs one and
//! by the lane seeder, so both write the same card through one copy.

/// The run and step `draft-refused.test.ts` opens (`RUN_STEP` there).
const DRAFT_RUN: &str = "realapp-draft-run";
const DRAFT_RUN_STEP: &str = "draft-refusal-step";

/// One run with one step's card, in `data_dir`'s `work.db`, written as a
/// run's projection writes it (`hylla_runtime::work_projection`): a card with
/// no board column, its column in its body. No surface makes one without
/// declaring and running a workflow, so it is seeded before the app starts.
/// Returns the card's key and node id, so a person can find it on the board.
pub async fn seed_run_card(data_dir: &std::path::Path) -> (String, String) {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    let path = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db");
    let author = || Author::new("orchestrator").expect("author");
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: DRAFT_RUN.to_owned(),
                author: author(),
                body: "draft-refusal".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("seed the run");
    let key = hylla_runtime::work_projection::card_key(DRAFT_RUN, DRAFT_RUN_STEP);
    let card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: key.clone(),
                author: author(),
                // A shipped column, so the run's card is drawn on the board.
                body: "running".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::StepOf, run.id.clone())],
        )
        .await
        .expect("seed the run's card");
    (key, card.id.to_string())
}
