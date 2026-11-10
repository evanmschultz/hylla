//! What a person sees of each text role, `app/tests/real-app/type-look.test.ts`,
//! measured off screenshots of the REAL desktop window: each role's glyph and
//! line heights at two base sizes, bold no taller than normal, the board's own
//! texts at the role they name, and the labelled pictures of the bold steps.
//!
//! WHY an app of its own: the spec changes the window's base size, weight and
//! bold step, and opens the Settings window. Beside the file specs in one app
//! it would move their text and their drag targets under them.
//!
//! The board is seeded here, in the app's own `work.db` before it starts, with
//! the cards the spec names (`CARDS` there): one asking a question, so it
//! needs the person; one holding nothing; one whose text is Markdown with bold.
//!
//! Opt-in: it opens a window. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored`, it must run, so a missing binary
//! fails it as NOT RUN, and the spec's own SKIP fails it too.

mod real_app;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_work::{Author, DeclaredColumns, NewCard, NewQuestion, WorkGraph, WorkLimits};

const SPEC: &str = "tests/real-app/type-look.test.ts";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// The spec's `CARDS`, on the board in `data_dir`.
async fn seed(data_dir: &std::path::Path) {
    let cascade = cascade();
    let path = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db");
    let limits = WorkLimits::resolve(&cascade).expect("work limits");
    let columns = DeclaredColumns::new(["backlog"]).expect("columns");
    let author = || Author::new("orchestrator").expect("author");
    let card = |key: &str, title: &str, body: &str| NewCard {
        key: key.into(),
        author: author(),
        title: title.into(),
        column: "backlog".into(),
        body: body.into(),
        to: Vec::new(),
    };
    let asks = work
        .create_card(
            card(
                "type-ask",
                "Have a look: this asks you",
                "A card that needs your answer.",
            ),
            &columns,
        )
        .await
        .expect("seed the asking card");
    work.ask(
        &asks.id,
        NewQuestion {
            key: "type-ask-q".into(),
            author: author(),
            title: "Which bold reads best?".into(),
            body: "Pick 400, 500 or 600.".into(),
            refs: Vec::new(),
            to: Vec::new(),
            terminal: None,
        },
        &limits,
        &[],
    )
    .await
    .expect("ask on it");
    work.create_card(
        card("type-quiet", "Holds nothing for you", "A quiet card."),
        &columns,
    )
    .await
    .expect("seed the quiet card");
    work.create_card(
        card(
            "type-md",
            "How bold reads",
            "## Steps\n\nSay **this** now, then the rest at the normal weight.\n\n\
             - one **bold** word\n- plain words",
        ),
        &columns,
    )
    .await
    .expect("seed the Markdown card");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_type_look_spec_passes_against_the_real_desktop() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_type_look_spec_passes_against_the_real_desktop");
    let test = "real_app_type_look_spec_passes_against_the_real_desktop";
    // Before anything is seeded, so a missing binary is NOT RUN, not a seed.
    real_app::wdio_bin(test);
    let data = tempfile::tempdir().expect("data dir");
    seed(data.path()).await;
    // The pictures are made every run, so the test that makes them runs and
    // is checked; they land beside the screenshots when those are asked for.
    let pictures = match std::env::var(real_app::SHOT_DIR_ENV) {
        Ok(dir) => std::path::PathBuf::from(dir).join("type-look-pictures"),
        Err(_) => data.path().join("pictures"),
    };
    real_app::run_specs_on(
        test,
        &[SPEC],
        data.path(),
        &[("HYLLA_REALAPP_PICTURES", pictures.as_path())],
    )
    .await;
}
