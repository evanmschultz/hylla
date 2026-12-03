//! The crate's integration tests in one program, so they build and link once. The shared
//! helpers are declared here, once. `app_serve`, `background_exit` and `background_launch`
//! stay programs of their own: their tests run their own program again by test name.
//! `fs_protected_cmd` stays a program of its own too: it asserts that no protected set is
//! installed, then installs a process-wide one, so no other test may share its process.

#[path = "../background/mod.rs"]
mod background;
mod common;
#[path = "../real_app/mod.rs"]
mod real_app;
#[cfg(target_os = "macos")]
mod terminal_process_tree;

mod app_gate;
#[cfg(target_os = "macos")]
mod background_policy;
#[cfg(unix)]
mod cli_command;
mod comment_fault_feature;
mod desktop_settings_refusal;
mod fs_protected;
mod fs_search;
mod git_operations;
mod hg_group_tauri;
mod log_refusal;
mod real_app_asset_frames;
mod real_app_board;
#[cfg(target_os = "macos")]
mod real_app_board_control;
#[cfg(target_os = "macos")]
mod real_app_board_search_setup;
mod real_app_board_specs;
#[cfg(target_os = "macos")]
mod real_app_card_drop;
#[cfg(target_os = "macos")]
mod real_app_card_drop_entropy;
#[cfg(target_os = "macos")]
mod real_app_card_text;
#[cfg(target_os = "macos")]
mod real_app_every_quit_asks;
#[cfg(target_os = "macos")]
mod real_app_exit_failure_visual;
mod real_app_files;
mod real_app_ipc;
mod real_app_parked_frames;
#[cfg(target_os = "macos")]
mod real_app_phone_smoke;
mod real_app_private_webkit_call;
#[cfg(target_os = "macos")]
mod real_app_saved_board_refresh;
mod real_app_settings_request;
#[cfg(target_os = "macos")]
mod real_app_terminal_drop;
#[cfg(target_os = "macos")]
mod real_app_terminal_paste;
mod real_app_terminals;
mod real_app_type_look;
#[cfg(target_os = "macos")]
mod real_app_update_keeps_shells;
mod remote_server;
mod setup_refusal;
mod shipped_commands;
#[cfg(unix)]
mod startup_migration;
mod startup_state_refusal;
mod test_app_copies;
mod test_process_refusal;
