//! The declared analogy policy: per-model thresholds and the prefilter budget.
//! It is one `settings.db` row the host reads; its shape and its checks live in
//! `hylla-config` beside the threshold table, so every host that writes the row
//! refuses exactly what a reader here would.

pub use hylla_config::{CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy};
