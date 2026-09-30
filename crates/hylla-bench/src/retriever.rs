//! Retrievers a declaration may name. The grep baseline is the floor every later
//! retriever is compared against: no index, no model, nothing to tune. `trec-run`
//! scores a ranked list some other process produced, so the retriever under test and
//! the scorer stay separate programs and the scorer is the same for every system.
//! `hylla-fusion` runs Hylla's composable query under declared weights and hands its
//! ranked lists to that same scorer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::fusion::{Fusion, FusionReport};
use crate::judgments::Query;
use crate::{BenchError, ModelId, RetrieverDecl, sha256_hex};

/// One ranked hit; `rank` is 1-based as in the TREC run format.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hit {
    pub doc: String,
    pub rank: usize,
    pub score: f64,
}

pub(crate) enum Retriever {
    Grep,
    Run(HashMap<String, Vec<Hit>>),
    Fusion(Box<Fusion>),
}

pub(crate) const GREP: &str = "grep";
pub(crate) const TREC_RUN: &str = "trec-run";
pub(crate) const HYLLA_FUSION: &str = "hylla-fusion";

impl Retriever {
    /// `run` is the declared run file already resolved against the declaration's
    /// directory; its bytes must hash to `run_sha256`, since scoring a different
    /// run than the one declared measures something else. `route` is the fusion
    /// retriever's embedding route file, resolved the same way.
    pub(crate) fn from_decl(
        decl: &RetrieverDecl,
        run: Option<&Path>,
        route: Option<&Path>,
    ) -> Result<Self, BenchError> {
        match (&decl.fusion, decl.kind.as_str()) {
            (Some(fusion), HYLLA_FUSION) => {
                if run.is_some() || decl.run_sha256.is_some() {
                    return Err(BenchError::RunFileNotAllowed(decl.kind.clone()));
                }
                return Ok(Self::Fusion(Box::new(Fusion::from_decl(fusion, route)?)));
            }
            (None, HYLLA_FUSION) => return Err(BenchError::FusionRequired),
            (Some(_), other) => return Err(BenchError::FusionNotAllowed(other.to_string())),
            (None, _) => {}
        }
        match (decl.kind.as_str(), run, decl.run_sha256.as_deref()) {
            (GREP, None, None) => Ok(Self::Grep),
            (GREP, _, _) => Err(BenchError::RunFileNotAllowed(decl.kind.clone())),
            (TREC_RUN, Some(path), Some(declared)) => {
                let bytes = std::fs::read(path).map_err(|source| BenchError::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
                let actual = sha256_hex(&bytes);
                if !actual.eq_ignore_ascii_case(declared) {
                    return Err(BenchError::RunHashMismatch {
                        path: path.to_path_buf(),
                        declared: declared.to_string(),
                        actual,
                    });
                }
                let text = String::from_utf8(bytes).map_err(|e| BenchError::Io {
                    path: path.to_path_buf(),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
                })?;
                Ok(Self::Run(parse_run(path, &text)?))
            }
            (TREC_RUN, _, _) => Err(BenchError::RunFileRequired),
            (other, _, _) => Err(BenchError::UnknownRetriever(other.to_string())),
        }
    }

    /// A run naming a query or document outside the declaration was produced
    /// against some other benchmark.
    pub(crate) fn check(
        &self,
        queries: &[Query],
        docs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<(), BenchError> {
        let run = match self {
            Self::Grep | Self::Fusion(_) => return Ok(()),
            Self::Run(run) => run,
        };
        let qids: HashSet<&str> = queries.iter().map(|q| q.id.as_str()).collect();
        for (qid, hits) in run {
            if !qids.contains(qid.as_str()) {
                return Err(BenchError::RunUnknownQuery(qid.clone()));
            }
            if let Some(h) = hits.iter().find(|h| !docs.contains_key(&h.doc)) {
                return Err(BenchError::RunUnknownDoc {
                    qid: qid.clone(),
                    doc: h.doc.clone(),
                });
            }
        }
        Ok(())
    }

    /// What only the whole declaration can refute: the fusion retriever's models,
    /// embedding dimension and `k` against the run's depth.
    pub(crate) fn check_declaration(
        &self,
        models: &[ModelId],
        embedding_dimension: Option<u32>,
        depth: usize,
    ) -> Result<(), BenchError> {
        match self {
            Self::Fusion(fusion) => fusion.check_declaration(models, embedding_dimension, depth),
            Self::Grep | Self::Run(_) => Ok(()),
        }
    }

    /// Runs a retriever that must see the whole query set at once, turning it into
    /// the ranked lists the scorer reads, plus what it did to get them. Every other
    /// retriever is already a ranked list.
    pub(crate) fn prepare(
        self,
        queries: &[Query],
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Result<(Self, Option<FusionReport>), BenchError> {
        match self {
            Self::Fusion(fusion) => {
                let (run, report) = fusion.run(queries, docs, depth)?;
                Ok((Self::Run(run), Some(report)))
            }
            other => Ok((other, None)),
        }
    }

    pub(crate) fn retrieve(
        &self,
        query: &Query,
        docs: &BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Vec<Hit> {
        match self {
            Self::Grep => grep(&query.text, docs, depth),
            // A query the run omits retrieved nothing; it still counts in the mean.
            Self::Run(run) => run
                .get(&query.id)
                .map(|hits| hits.iter().take(depth).cloned().collect())
                .unwrap_or_default(),
            Self::Fusion(_) => unreachable!("prepare turns a fusion retriever into a run"),
        }
    }
}

/// `qid Q0 docid rank score tag`, ranks 1..n in order per query, each doc once per
/// query: anything else is a malformed run, never silently re-sorted.
pub(crate) fn parse_run(path: &Path, text: &str) -> Result<HashMap<String, Vec<Hit>>, BenchError> {
    let bad = |line: usize, reason: &str| BenchError::MalformedRun {
        path: PathBuf::from(path),
        line,
        reason: reason.to_string(),
    };
    let mut out: HashMap<String, Vec<Hit>> = HashMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let fields: Vec<&str> = raw.split_whitespace().collect();
        let [qid, _q0, doc, rank, score, _tag] = fields[..] else {
            return Err(bad(line, "expected 6 fields `qid Q0 docid rank score tag`"));
        };
        let rank: usize = rank
            .parse()
            .map_err(|_| bad(line, "rank is not a positive integer"))?;
        let score: f64 = score
            .parse()
            .map_err(|_| bad(line, "score is not a number"))?;
        if !score.is_finite() {
            return Err(bad(line, "score is not finite"));
        }
        let hits = out.entry(qid.to_string()).or_default();
        if rank != hits.len() + 1 {
            return Err(bad(
                line,
                "ranks must run 1, 2, 3, ... in file order per query",
            ));
        }
        if !seen.insert((qid.to_string(), doc.to_string())) {
            return Err(bad(line, "document ranked twice for one query"));
        }
        hits.push(Hit {
            doc: doc.to_string(),
            rank,
            score,
        });
    }
    Ok(out)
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
            // Occurrence counts are far below 2^53, so the conversion is exact.
            score: score as f64,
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
                    score: 2.0
                },
                Hit {
                    doc: "b".into(),
                    rank: 2,
                    score: 2.0
                },
            ]
        );
        assert_eq!(grep("foo", &docs, 1).len(), 1);
    }

    #[test]
    fn run_file_keeps_file_order_and_refuses_gaps_and_repeats() {
        let p = Path::new("run.trec");
        let run = parse_run(p, "q1 Q0 b 1 0.9 t\nq1 Q0 a 2 0.5 t\nq2 Q0 a 1 0.1 t\n").unwrap();
        assert_eq!(
            run["q1"].iter().map(|h| h.doc.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        for bad in [
            "q1 Q0 a 2 0.5 t\n",
            "q1 Q0 a 1 0.5 t\nq1 Q0 a 2 0.4 t\n",
            "q1 Q0 a 1 NaN t\n",
            "q1 Q0 a 1 0.5\n",
        ] {
            assert!(
                matches!(parse_run(p, bad), Err(BenchError::MalformedRun { .. })),
                "{bad:?}"
            );
        }
    }
}
