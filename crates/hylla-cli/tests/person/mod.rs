//! The person answers in the app: another process on the same data root,
//! writing to `work.db` as the person. No board tool writes as them, so a
//! test of the person's answer opens `work.db` the way the desktop does.

use std::path::Path;

use serde_json::json;

/// Writes the person's `body` as the answer to `question_id` and returns the
/// answer's node id.
pub fn answer(data_dir: &Path, question_id: &str, body: &str) -> String {
    let data_dir = camino::Utf8Path::from_path(data_dir).expect("utf8 data dir");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let mut cascade = hylla_config::Cascade::new();
            hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
            cascade.push(
                hylla_config::Layer::defaults(&format!("data_dir = {:?}\n", data_dir.as_str()))
                    .expect("data dir layer"),
            );
            let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
            let work = hylla_work::WorkGraph::open_at(&dirs.work_db().path, &cascade)
                .await
                .expect("work.db");
            let id: hylla_model::NodeId =
                serde_json::from_value(json!(question_id)).expect("a node id");
            let question = work.node(&id).await.expect("the question");
            let person = hylla_work::Author::new(hylla_work::DEVELOPER).expect("the person");
            work.answer(&question, person, body)
                .await
                .expect("the person's answer")
                .id
                .to_string()
        })
}
