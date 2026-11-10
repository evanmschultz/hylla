//! The shipped definitions every Hylla host folds in, least specific, under
//! its own layers: one list, so the command line, the desktop app and the
//! front-end devserver can never load different sets. Each one's resolver
//! compiles no fallback, so a host missing one fails the first call that
//! reads it.

use crate::{
    Cascade, ConfigError, EMBED_BATCH_DEFAULTS_TOML, EMBED_FLOW_DEFAULTS_TOML,
    EXPLORER_DEFAULTS_TOML, INGEST_WAIT_DEFAULTS_TOML, Layer, NOTIFY_DEFAULTS_TOML,
    PDF_GATE_DEFAULTS_TOML, SPLIT_DEFAULTS_TOML, STORAGE_WRITE_DEFAULTS_TOML,
    WEIGHTS_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
};

/// Resource bounds for preparing saved board items for meaning search.
pub const BOARD_WRITE_EMBEDDINGS_DEFAULTS_TOML: &str = "[board.write_embeddings]\nconcurrency = 4\ntimeout_ms = 30000\nbatch_items = 64\nretry_interval_ms = 1000\n";

/// Every shipped definition a host loads. Their keys are disjoint, so the
/// order between them decides nothing.
pub const SHIPPED_DEFAULTS_TOML: &[&str] = &[
    WEIGHTS_DEFAULTS_TOML,
    EMBED_BATCH_DEFAULTS_TOML,
    EMBED_FLOW_DEFAULTS_TOML,
    WORKFLOW_RUN_DEFAULTS_TOML,
    STORAGE_WRITE_DEFAULTS_TOML,
    SPLIT_DEFAULTS_TOML,
    WORK_LIMITS_DEFAULTS_TOML,
    PDF_GATE_DEFAULTS_TOML,
    NOTIFY_DEFAULTS_TOML,
    INGEST_WAIT_DEFAULTS_TOML,
    EXPLORER_DEFAULTS_TOML,
    BOARD_WRITE_EMBEDDINGS_DEFAULTS_TOML,
];

/// Pushes every shipped definition onto `cascade`, each as its own layer.
///
/// # Errors
/// A shipped definition that does not parse.
pub fn push_shipped_defaults(cascade: &mut Cascade) -> Result<(), ConfigError> {
    for toml in SHIPPED_DEFAULTS_TOML {
        cascade.push(Layer::defaults(toml)?);
    }
    Ok(())
}

/// Every shipped definition as one TOML document, for a host whose cascade
/// takes a single defaults string.
#[must_use]
pub fn shipped_defaults_document() -> String {
    SHIPPED_DEFAULTS_TOML.join("\n")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Every key of every shipped definition, with the definition it is in.
    fn every_key() -> Vec<(usize, String)> {
        SHIPPED_DEFAULTS_TOML
            .iter()
            .enumerate()
            .flat_map(|(i, toml)| {
                Layer::defaults(toml)
                    .expect("a shipped definition parses")
                    .keys()
                    .map(|k| (i, k.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// No key is in two definitions, so folding them into one document
    /// neither clashes nor lets one override another.
    #[test]
    fn the_shipped_definitions_declare_disjoint_keys() {
        let mut seen = BTreeSet::new();
        for (_, key) in every_key() {
            assert!(seen.insert(key.clone()), "{key} is shipped twice");
        }
    }

    /// The layer list and the one document resolve every shipped key.
    #[test]
    fn both_forms_resolve_every_shipped_key() {
        let mut layers = Cascade::new();
        push_shipped_defaults(&mut layers).expect("layers");
        let mut document = Cascade::new();
        document.push(Layer::defaults(&shipped_defaults_document()).expect("document"));
        for (_, key) in every_key() {
            layers.resolve_raw(&key).expect("in the layers");
            document.resolve_raw(&key).expect("in the document");
        }
    }
}
