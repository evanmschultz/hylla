//! Retrievers a declaration may name. The grep baseline is the floor every later
//! retriever is compared against: no index, no model, nothing to tune.

use std::collections::BTreeMap;

use crate::BenchError;

/// One ranked hit; `rank` is 1-based as in the TREC run format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub doc: String,
    pub rank: usize,
    pub score: u64,
}

pub(crate) enum Retriever {
    Grep,
}

impl Retriever {
    pub(crate) fn from_kind(kind: &str) -> Result<Self, BenchError> {
        match kind {
            "grep" => Ok(Self::Grep),
            other => Err(BenchError::UnknownRetriever(other.to_string())),
        }
    }

    pub(crate) fn retrieve(
        &self,
        query: &str,
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Vec<Hit> {
        match self {
            Self::Grep => grep(query, docs, depth),
        }
    }
}

/// ASCII case folding on both sides keeps query and document folding identical; Unicode
/// folding on only one side would miss matches the other side cannot produce.
fn grep(query: &str, docs: &BTreeMap<String, Vec<u8>>, depth: usize) -> Vec<Hit> {
    let terms: Vec<Vec<u8>> = query
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| !t.is_empty())
        .map(|t| t.as_bytes().to_ascii_lowercase())
        .collect();
    let mut scored: Vec<(&String, u64)> = docs
        .iter()
        .map(|(id, bytes)| {
            let hay = bytes.to_ascii_lowercase();
            (id, terms.iter().map(|t| occurrences(&hay, t)).sum())
        })
        .filter(|(_, s)| *s > 0)
        .collect();
    // Doc id breaks ties so the run file is identical across repeated runs.
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    scored
        .into_iter()
        .take(depth)
        .enumerate()
        .map(|(i, (doc, score))| Hit {
            doc: doc.clone(),
            rank: i + 1,
            score,
        })
        .collect()
}

fn occurrences(hay: &[u8], needle: &[u8]) -> u64 {
    let mut n = 0;
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            n += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grep_counts_non_overlapping_case_folded_occurrences() {
        assert_eq!(occurrences(b"aaaa", b"aa"), 2);
        let docs = BTreeMap::from([
            ("b".to_string(), b"Foo foo".to_vec()),
            ("a".to_string(), b"FOO bar FOO".to_vec()),
            ("c".to_string(), b"none".to_vec()),
        ]);
        let hits = grep("foo", &docs, 10);
        assert_eq!(
            hits,
            vec![
                Hit {
                    doc: "a".into(),
                    rank: 1,
                    score: 2
                },
                Hit {
                    doc: "b".into(),
                    rank: 2,
                    score: 2
                },
            ]
        );
        assert_eq!(grep("foo", &docs, 1).len(), 1);
    }
}
