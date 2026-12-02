//! The one integration test program of hylla-fe-api; each file here is a module of it.

mod content_runtime_reexport;
#[cfg(feature = "devserver")]
mod devserver_card_answer;
#[cfg(feature = "devserver")]
mod devserver_concept_seed;
#[cfg(feature = "devserver")]
mod devserver_gate;
#[cfg(feature = "devserver")]
mod devserver_refuses_serve;
#[cfg(feature = "devserver")]
mod devserver_routes_wired;
#[cfg(feature = "devserver")]
mod devserver_seed_fixture_dir;
#[cfg(feature = "devserver")]
mod devserver_shipped_workflows;
#[cfg(feature = "devserver")]
mod granularity_http;
#[cfg(feature = "work-board")]
mod lsp_handshake_declaration;
#[cfg(feature = "devserver")]
mod prompt_group_http;
#[cfg(feature = "devserver")]
mod search_wire_refusal;
