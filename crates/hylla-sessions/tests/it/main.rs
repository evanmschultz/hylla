//! The integration tests of `hylla-sessions`, one test program. Each module
//! keeps the `#![cfg]` its file starts with.

mod agent_ended;
mod agent_launch;
mod r#break;
mod common;
mod daemon;
mod handover;
mod hardening;
mod hunt;
mod ingest_ask;
mod listing;
mod own_program;
mod places;
mod rebreak;
mod responsibility;
mod restore;
mod serve_hook;
mod stuck_client;
mod watch;
