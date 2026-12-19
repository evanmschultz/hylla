//! The crate's integration tests as one test program: cargo links one binary, not one per file.
//! Each module holds one area's tests.

mod board_embed_support;
mod initialize_support;

mod apply_cas_mixed_band;
mod apply_cas_multi_close;
mod apply_cas_sweep;
mod board_embed_claim_no_lock;
mod board_embed_defer;
mod board_embed_failed;
mod board_embed_fence;
mod board_embed_guard;
mod board_embed_page;
mod board_embed_publish;
mod board_embed_queue;
mod board_embed_state;
mod board_format;
mod board_text_index;
mod compact_receipts;
mod contract;
mod corpus_file_open;
mod create_group;
mod embedding_window_overlap;
mod entry_search;
mod initialize_content_concurrency;
mod lean_writes;
mod lost_error_code_race;
mod node_content_nul_round_trip;
mod node_name_nul_round_trip;
mod open_takes_no_lock;
mod probe_control_evict_retires_embedding;
mod probe_deleted_node_vector_leak;
mod promote_sweep_scope;
mod sweep_cardinality;
mod sweep_wiring_coverage;
mod test_rows_control;
mod three_pairs_schema;
mod work_changes_since;
mod work_embedding_job_admission;
mod work_embedding_publication;
mod work_embedding_recovery;
mod working_edge_lifecycle;
mod write_format_guard;
