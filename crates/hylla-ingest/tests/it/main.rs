//! The integration tests of `hylla-ingest`, one module per file, linked as one program.
//!
//! No file here needs its own process, so every test file is a module.

mod common;

mod builder_code;
mod builder_doc;
mod declared_bodies_ask_in_batches;
mod embedding_pipeline;
mod embedding_rule_provenance;
mod evict_inventory_doc_route;
mod implements_ask_in_batches;
mod imports_ask_in_batches;
mod ni_path_ids_root_relative;
mod pipeline;
mod prompt_taxonomy_covers_minted_kinds;
mod re_exports_ask_in_batches;
mod refutation_bubble_sqlite;
mod reingest_parity;
mod self_ingest_declaration;
#[cfg(feature = "settings-translation")]
mod settings_translation;
mod split_ingest;
mod unit_rules_cover_every_parser_kind;
mod xfile_fixtures;
mod xfile_ingest;
mod xfile_references;
mod xfile_resolve;
