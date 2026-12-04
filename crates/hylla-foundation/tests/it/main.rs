//! The crate's one integration test program: each file is a module, so the
//! crate builds and links one test binary.

mod support;

mod branch;
mod communities;
mod containers_ids;
mod content;
mod declared_bodies;
mod embedding;
mod errors;
mod gdd;
mod levels;
mod lsp;
mod pairing;
mod pieces;
mod re_exports;
mod reingest;
mod same_file_imports;
mod search;
mod summaries;
mod tsconfig;
mod unit_rules;
mod unresolved_imports;
