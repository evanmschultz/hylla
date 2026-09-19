//! The benchmark declaration: everything a run consumes, named by the user, nothing defaulted.

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::{BenchError, FileHash, ModelId, RetrieverDecl};

/// `deny_unknown_fields`: a misspelt key would otherwise be dropped and the run would
/// silently measure something other than what the user wrote.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Declaration {
    pub name: String,
    pub corpus: CorpusDecl,
    pub queries: PathBuf,
    pub qrels: PathBuf,
    pub retriever: RetrieverDecl,
    pub depth: usize,
    pub metrics: Vec<String>,
    pub models: Vec<ModelId>,
    #[serde(default)]
    pub embedding_dimension: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CorpusDecl {
    pub root: PathBuf,
    pub files: Vec<FileHash>,
}

/// Relative declaration paths resolve against the declaration's own directory, so a
/// committed declaration means the same thing from any cwd.
pub(crate) fn resolve(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// A corpus path is a doc id in the TREC run: it must stay under the root and carry no
/// whitespace, which the run and qrels formats use as their field separator.
pub(crate) fn check_corpus_path(path: &str) -> Result<(), BenchError> {
    let escapes = Path::new(path)
        .components()
        .any(|c| !matches!(c, Component::Normal(_)));
    if path.is_empty() || escapes {
        return Err(BenchError::CorpusPathEscapes(path.to_string()));
    }
    if path.chars().any(char::is_whitespace) {
        return Err(BenchError::TrecUnsafeId(path.to_string()));
    }
    Ok(())
}
