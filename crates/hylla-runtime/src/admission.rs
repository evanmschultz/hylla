//! Admission: will Hylla accept this declaration, and with what authority.
//!
//! Owns the pre-run gate — declared lagom policy loaded via `lagom_config::load` (NEVER raw
//! `toml`, which fail-opens a sealed allowlist), trust check, and refusal when a declared
//! guarantee is unenforceable on the target adapter. Enforces the declaration; states none.
