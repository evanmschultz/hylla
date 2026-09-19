//! Query set (`qid<TAB>text`) and TREC qrels (`qid iter docid rel`) parsing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::BenchError;

pub(crate) struct Query {
    pub id: String,
    pub text: String,
}

/// qid -> docid -> graded relevance.
pub(crate) type Qrels = HashMap<String, HashMap<String, i32>>;

pub(crate) fn parse_queries(path: &Path, text: &str) -> Result<Vec<Query>, BenchError> {
    let bad = |line: usize, reason: &str| BenchError::MalformedQueries {
        path: path.to_path_buf(),
        line,
        reason: reason.to_string(),
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let (id, q) = raw
            .split_once('\t')
            .ok_or_else(|| bad(line, "expected `qid<TAB>text`"))?;
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            return Err(bad(line, "qid is empty or contains whitespace"));
        }
        if q.trim().is_empty() {
            return Err(bad(line, "query text is empty"));
        }
        if !seen.insert(id.to_string()) {
            return Err(bad(line, "duplicate qid"));
        }
        out.push(Query {
            id: id.to_string(),
            text: q.to_string(),
        });
    }
    if out.is_empty() {
        return Err(bad(0, "no queries"));
    }
    Ok(out)
}

pub(crate) fn parse_qrels(path: &Path, text: &str) -> Result<Qrels, BenchError> {
    let bad = |line: usize, reason: &str| BenchError::MalformedQrels {
        path: path.to_path_buf(),
        line,
        reason: reason.to_string(),
    };
    let mut out: Qrels = HashMap::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let fields: Vec<&str> = raw.split_whitespace().collect();
        let [qid, _iter, doc, rel] = fields[..] else {
            return Err(bad(line, "expected 4 fields `qid iter docid rel`"));
        };
        let rel: i32 = rel
            .parse()
            .map_err(|_| bad(line, "relevance is not an integer"))?;
        if out
            .entry(qid.to_string())
            .or_default()
            .insert(doc.to_string(), rel)
            .is_some()
        {
            return Err(bad(line, "duplicate (qid, docid) judgment"));
        }
    }
    Ok(out)
}

/// Every judgment must name a declared query and a declared document, and every query
/// must have at least one relevant document — otherwise its nDCG and recall are undefined
/// and averaging them in would be a silent choice.
pub(crate) fn cross_check(
    queries: &[Query],
    qrels: &Qrels,
    doc_ids: &BTreeMap<String, Vec<u8>>,
) -> Result<(), BenchError> {
    let qids: HashSet<&str> = queries.iter().map(|q| q.id.as_str()).collect();
    for (qid, judged) in qrels {
        if !qids.contains(qid.as_str()) {
            return Err(BenchError::QrelsUnknownQuery(qid.clone()));
        }
        for doc in judged.keys() {
            if !doc_ids.contains_key(doc) {
                return Err(BenchError::QrelsUnknownDoc {
                    qid: qid.clone(),
                    doc: doc.clone(),
                });
            }
        }
    }
    for q in queries {
        let has_relevant = qrels.get(&q.id).is_some_and(|j| j.values().any(|&r| r > 0));
        if !has_relevant {
            return Err(BenchError::QueryWithoutRelevant(q.id.clone()));
        }
    }
    Ok(())
}
