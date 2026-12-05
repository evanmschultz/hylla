//! The integration tests of `hylla-ingest`, one module per file, linked as one program.
//!
//! No file here needs its own process, so every test file is a module.

mod common;

mod ask_in_batches;
mod builder_code;
mod builder_doc;
mod embedding_pipeline;
mod embedding_rule_provenance;
mod evict_inventory_doc_route;
mod lane_worktree;
mod lockfile_reingest;
mod ni_path_ids_root_relative;
mod no_document_message_while_a_macro_expands;
mod pipeline;
mod prompt_taxonomy_covers_minted_kinds;
mod refutation_bubble_sqlite;
mod reingest_parity;
mod self_ingest_declaration;
#[cfg(feature = "settings-translation")]
mod settings_translation;
mod split_callers;
mod split_ingest;
mod unit_rules_cover_every_parser_kind;
