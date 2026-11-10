//! The real-app tier's file and attachment specs, run against the REAL desktop
//! app: `app/tests/real-app/explorer.test.ts`, `attachments.test.ts` and
//! `markup.test.ts`. They hold the front end's boundary fakes (`FakeDisk`,
//! `FakeAttachments`, `FakeMarkupDesktop`) to the real commands, call for
//! call, and drive a mouse drag through AppKit.
//!
//! WHY a Rust test runs vitest: the fakes are only honest while something
//! compares them with the app, and a comparison no gate runs compares nothing.
//! This crate's nextest run is what the gate runs, and here the app starts in
//! the background on a throwaway home and data dir and is stopped after
//! (`real_app::run_specs`).
//!
//! Opt-in: it opens a window. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored`, it must run, so a missing binary
//! fails it as NOT RUN. The specs' own SKIP counts as a failure here: a spec
//! that did not run proved nothing.

mod real_app;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_files_local_pdf_draws_in_the_embedded_desktop() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_files_local_pdf_draws_in_the_embedded_desktop");
    real_app::run_specs(
        "real_app_files_local_pdf_draws_in_the_embedded_desktop",
        &["tests/real-app/local-pdf.test.ts"],
    )
    .await;
}

/// The specs this test runs, relative to `app/`. A spec that takes the app's
/// focus or windows, or changes its text size, gets an app of its own
/// (`real_app_terminals`, `real_app_type_look`).
const SPECS: [&str; 3] = [
    "tests/real-app/explorer.test.ts",
    "tests/real-app/attachments.test.ts",
    "tests/real-app/markup.test.ts",
];

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_files_specs_pass_against_the_real_desktop() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_files_specs_pass_against_the_real_desktop");
    // The specs are told the app's data folder: a dropped file the desktop
    // holds is copied into its `drops` folder there, and the attachment specs
    // hold the fake's held-copy branch to the real one.
    let data = tempfile::tempdir().expect("data dir");
    real_app::run_specs_on(
        "real_app_files_specs_pass_against_the_real_desktop",
        &SPECS,
        data.path(),
        &[("HYLLA_REALAPP_DATA", data.path())],
    )
    .await;
}
