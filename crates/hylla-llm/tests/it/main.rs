//! The integration tests of `hylla-llm`, in one test program so the crate links once.
//!
//! Kept as their own programs in `tests/`:
//! - `token_counter_lazy.rs`: its one test needs a process where nothing built the vocabulary yet.

mod conversation;
mod live_check;
mod ollama_live;
mod openrouter_live;
mod template_body_from_heap;
