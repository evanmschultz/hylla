//! The integration tests of `hylla-cli` as one test program, so they build and link once.
//! A test that needs a program of its own stays a separate file in `tests/`. The shared
//! helpers stay in `tests/` too, where those separate programs reach them.
//!
//! Files that stay their own program, and why:
//! - `hg_orch_only_predeser`: it re-runs its own executable with `--exact`.
//! - `policy_mint_board`: the gate runs it as `--test policy_mint_board`, and a gate-map rule keys on its path.
//! - `serve_board_ask`: it re-runs itself with `--exact` on a target test.
//! - `serve_fixture_guard`: it re-runs its own executable with `--exact`.
//! - `lagom_compat`: it swaps the process-wide panic hook, which must not reach other tests.

#[path = "../support/card_run.rs"]
mod card_run;
#[path = "../common/mod.rs"]
mod common;
#[path = "../person/mod.rs"]
mod person;
#[path = "../serve_embed/mod.rs"]
mod serve_embed;
#[path = "../settings_approval/mod.rs"]
mod settings_approval;
#[path = "../settings_rows/mod.rs"]
mod settings_rows;
#[path = "../witness/mod.rs"]
mod witness;

mod archive_purge;
#[cfg(target_os = "macos")]
mod board_agents;
mod board_connection_minted;
mod board_name_remove;
mod bootstrap_root_admission;
mod card_answer;
mod composite_unreferenced_row;
mod corpus_journal_mode;
mod fixture_command;
mod fresh_install_e2e;
mod fresh_install_ingest;
mod hg_admin_registry_router_parity;
mod ingest_config_embedding_units;
mod ingest_gate_three_hosts;
mod ingest_lsp_session_bounds;
mod ingest_mcp_measure;
mod ingest_missing_server;
mod ingest_parse_refuse_three_hosts;
mod ingest_requires_server;
mod ingest_row_measure;
mod ingest_seeds_declarations;
mod ingest_skip_list_row;
mod ingest_split_oversized;
mod ingest_text_embedding_units;
mod ingest_ts_readiness;
mod ingest_typescript_tsc_lsp;
mod kept_edit_warnings;
#[cfg(unix)]
mod launch;
#[cfg(unix)]
mod launch_screen;
mod lsp_gate_lifts_e2e;
mod one_node_agents;
mod policy_mint_orchestrator;
mod scripted_agent_drain;
mod search_after_cli_ingest;
mod search_drains;
mod serve_admin_families_roundtrip;
mod serve_admin_prompt_roundtrip;
mod serve_audit_wired;
mod serve_board_batch;
mod serve_board_card;
mod serve_board_channel;
mod serve_board_loop;
mod serve_board_move_archive;
mod serve_board_narrow_read;
mod serve_board_needs_you;
mod serve_board_queue;
mod serve_board_search;
mod serve_broken_embedding_declaration;
mod serve_call_audit;
mod serve_card_links;
mod serve_card_markup;
mod serve_card_patch;
mod serve_card_reach;
mod serve_card_tools;
mod serve_concept_tools;
mod serve_concurrent_open;
mod serve_corpus_width_disagrees;
mod serve_embedding_features_refuse;
mod serve_embedding_warning;
mod serve_gdd_wal_default;
mod serve_gdd_wal_shared;
mod serve_ingest_blob_root;
mod serve_ingest_missing_server;
mod serve_log_hold;
mod serve_prompt_profile_pin;
mod serve_second_provider;
mod serve_server_info;
mod serve_settings_approval;
mod serve_settings_effects;
mod serve_settings_wired;
mod serve_shipped_workflows;
mod serve_start_measure;
mod serve_starts_without_embeddings;
mod serve_stdout_purity;
mod serve_surface_kinds;
mod serve_workflow_run;
mod settings_cli;
mod settings_import_toml;
mod shipped_projections_gate;
mod upstream_tools_probe;
mod workflow_run_command;
mod workflow_run_executes;
mod workflow_run_projects;
mod workflow_spawn_card_pin;
mod workflow_start;
