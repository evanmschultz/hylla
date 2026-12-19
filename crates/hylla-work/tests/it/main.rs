//! Every integration test of the crate, as one test program: one build and one link.
//!
//! Two files stay their own test programs in `tests/`: `selection_writes` and
//! `queue_move_cost`. Each measures the bytes its whole process writes, so no other
//! test may share its process, which a plain `cargo test` of this program would do.

#[path = "../support/big_board.rs"]
mod big_board;
#[path = "../support/board_embed_rig.rs"]
mod board_embed_rig;
#[path = "../support/board_search_model.rs"]
mod board_search_model;
#[path = "../support/scoped_reads.rs"]
mod scoped_reads;
#[path = "../support/seeded_board.rs"]
mod seeded_board;

mod agents_running;
mod answer_settle_reads;
mod archive_and_parent;
mod archive_purge;
mod assignments;
mod attachments;
mod author_ids;
mod board_control;
mod board_embed_closed_vectors;
mod board_embed_driver;
mod board_embed_driver_model;
mod board_embed_driver_permission;
mod board_embed_driver_races;
mod board_embed_failed;
mod board_embed_queue;
mod board_embed_size_after_drain;
mod board_embedding_settings_freshness;
mod board_format_marker;
mod board_link_guard;
mod board_search;
mod board_search_comment_cost;
mod board_search_compact;
mod board_search_concurrent_edit;
mod board_search_declared;
mod board_search_held_lock;
mod board_search_narrow;
mod board_search_narrow_meaning;
mod board_search_word_cost;
mod board_size_budget;
mod card_duties;
mod card_facts_reads;
mod card_graph;
mod card_places_reads;
mod concurrent_create;
mod concurrent_link_branch;
mod concurrent_move;
mod delete_card;
mod drafts;
mod embedding_sweep_warning;
mod ended_holder;
mod entry_search;
mod finish_decided_reads;
mod first_versions;
mod head;
mod history_cost;
mod index_write_cost;
mod item_links;
mod lean_writes;
mod link_sight_reads;
mod markup_copy;
mod names_held;
mod names_offered;
mod newer_file_untouched;
mod notice_cost;
mod notices;
mod orchestrator_card;
mod pinned_links;
mod question_words_kept;
mod queue;
mod queue_holes;
mod reader_never_blocks_writer;
mod receipt_delete;
mod receipt_write;
mod receipts;
mod recovery_oracle;
mod reparent;
mod reveal_receipts;
mod reveal_receipts_formats;
mod settings_request;
mod sight;
mod sight_heads;
mod template_fixture;
mod terminal_question_reads;
mod terminal_questions;
mod user_reads;
mod work_graph_store;
mod write_contention_declared;
mod write_cost_growth;
