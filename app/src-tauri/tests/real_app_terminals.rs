//! The terminal sessions spec, `app/tests/real-app/terminals.test.ts`, run
//! against the REAL desktop app and its own terminal service: the Settings
//! list, naming with a real AppKit Return, reset from Settings and the
//! palette, and closing a terminal with its tab.
//!
//! WHY an app of its own: the spec focuses the terminal, opens and reloads the
//! Settings window and presses AppKit keys. Run beside the file specs in one
//! app, vitest's parallel spec files broke each other's focus and drags.
//!
//! Opt-in: it opens a window. `#[ignore]`d, so a default run reports it
//! SKIPPED; asked for with `--run-ignored`, it must run, so a missing binary
//! fails it as NOT RUN, and the spec's own SKIP fails it too.

mod real_app;

#[cfg(target_os = "macos")]
#[path = "terminal_process_tree/mod.rs"]
mod terminal_process_tree;

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_tab_x_kills_its_process_tree_but_cancel_and_quit_keep_it() {
    terminal_process_tree::check().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a window: run with --run-ignored and HYLLA_REALAPP_BIN"]
async fn real_app_terminals_spec_passes_against_the_real_desktop() {
    let _workspace =
        real_app::WorkspaceGuard::begin("real_app_terminals_spec_passes_against_the_real_desktop");
    real_app::run_specs(
        "real_app_terminals_spec_passes_against_the_real_desktop",
        &["tests/real-app/terminals.test.ts"],
    )
    .await;
}
