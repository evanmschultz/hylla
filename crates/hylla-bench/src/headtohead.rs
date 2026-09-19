//! Graphify vs Hylla head-to-head over one checked-in question key.
//!
//! The two systems answer in different node granularities — graphify prints symbol and
//! doc-section nodes carrying `src=<file>`, Hylla returns path-derived node ids — so every
//! answer is PROJECTED to the repo-relative file that holds it, and the key judges files.
//! A file is the finest unit both outputs name and a reader can check by hand.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::BenchError;
use crate::judgments::{self, Qrels, Query};
use crate::metrics::{self, Metric};

pub mod exec;

pub(crate) struct Key {
    pub queries: Vec<Query>,
    pub qrels: Qrels,
}

impl Key {
    /// Every judged file must exist in `is_file`'s tree: a key naming a file the systems
    /// were never shown scores a miss no system could avoid.
    pub(crate) fn parse(
        queries_path: &Path,
        queries_text: &str,
        qrels_path: &Path,
        qrels_text: &str,
        is_file: impl Fn(&str) -> bool,
    ) -> Result<Self, BenchError> {
        let queries = judgments::parse_queries(queries_path, queries_text)?;
        let qrels = judgments::parse_qrels(qrels_path, qrels_text)?;
        judgments::cross_check(&queries, &qrels, is_file)?;
        Ok(Self { queries, qrels })
    }
}

/// One system's answer to one query, projected to files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Projected {
    /// Distinct files in first-occurrence order.
    pub files: Vec<String>,
    /// Raw hits the system returned.
    pub hits: usize,
    /// Hits that named no file of the tree; reported so the projection never hides them.
    pub unresolved: usize,
}

pub(crate) fn project(hits: &[Option<String>]) -> Projected {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut unresolved = 0;
    for hit in hits {
        match hit {
            Some(f) => {
                if seen.insert(f.as_str()) {
                    files.push(f.clone());
                }
            }
            None => unresolved += 1,
        }
    }
    Projected {
        files,
        hits: hits.len(),
        unresolved,
    }
}

/// Graphify's `query` prints one `NODE <label> [src=<file> loc=… community=…]` line per
/// node, in the order it presents them; that order is its ranking. A node with an empty
/// `src=` (a type or concept with no home file) or a `src` outside the tree resolves to no
/// file.
pub(crate) fn graphify_hits(stdout: &str, is_file: impl Fn(&str) -> bool) -> Vec<Option<String>> {
    stdout
        .lines()
        .filter(|l| l.starts_with("NODE "))
        .map(|line| {
            // rfind: the label is free text and may itself contain brackets.
            let attrs = &line[line.rfind(" [src=")? + " [src=".len()..];
            let end = [" loc=", " community=", "]"]
                .iter()
                .filter_map(|m| attrs.find(m))
                .min()
                .unwrap_or(attrs.len());
            let src = &attrs[..end];
            is_file(src).then(|| src.to_string())
        })
        .collect()
}

/// A Hylla node id is `<artifact_id>@<branch>/<file path>/<slug…>`, and the file path may
/// carry the ingested tree's absolute root. The file is the LONGEST segment prefix of the
/// remainder that is a file of the tree: slugs never extend a file path into another
/// file, so the longest match is the holder.
pub(crate) fn hylla_hit_file(
    id: &str,
    artifact_prefix: &str,
    tree_root: &str,
    is_file: impl Fn(&str) -> bool,
) -> Option<String> {
    let rest = id.strip_prefix(artifact_prefix)?;
    let root = tree_root.trim_matches('/');
    let rest = rest.trim_start_matches('/');
    let rest = if root.is_empty() {
        rest
    } else {
        rest.strip_prefix(root)
            .and_then(|r| r.strip_prefix('/'))
            .unwrap_or(rest)
    };
    let segments: Vec<&str> = rest.split('/').collect();
    (1..=segments.len())
        .rev()
        .map(|n| segments[..n].join("/"))
        .find(|candidate| is_file(candidate))
}

pub(crate) fn parse_metrics(specs: &[String], depth: usize) -> Result<Vec<Metric>, BenchError> {
    if depth == 0 {
        return Err(BenchError::ZeroDepth);
    }
    if specs.is_empty() {
        return Err(BenchError::NoMetrics);
    }
    let parsed = specs
        .iter()
        .map(|m| metrics::parse(m))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(m) = parsed.iter().find(|m| m.cutoff > depth) {
        return Err(BenchError::CutoffBeyondDepth {
            metric: m.name.clone(),
            cutoff: m.cutoff,
            depth,
        });
    }
    Ok(parsed)
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ArmScores {
    pub mean: BTreeMap<String, f64>,
    pub per_query: BTreeMap<String, BTreeMap<String, f64>>,
    /// 1-based rank of the first relevant file, `None` when none is ranked.
    pub first_relevant: BTreeMap<String, Option<usize>>,
}

/// Scores every key query; a query the arm did not answer is an error, never a silent zero
/// or a smaller denominator.
pub(crate) fn score_arm(
    key: &Key,
    answers: &BTreeMap<String, Projected>,
    metric_specs: &[Metric],
) -> Result<ArmScores, String> {
    let mut sums: BTreeMap<String, f64> = BTreeMap::new();
    let mut per_query = BTreeMap::new();
    let mut first_relevant = BTreeMap::new();
    for q in &key.queries {
        let answer = answers
            .get(&q.id)
            .ok_or_else(|| format!("no answer recorded for query {}", q.id))?;
        let ranked: Vec<&str> = answer.files.iter().map(String::as_str).collect();
        let judged = &key.qrels[&q.id];
        let scores: BTreeMap<String, f64> = metric_specs
            .iter()
            .map(|m| (m.name.clone(), metrics::score(m, &ranked, judged)))
            .collect();
        for (k, v) in &scores {
            *sums.entry(k.clone()).or_default() += v;
        }
        per_query.insert(q.id.clone(), scores);
        let first = ranked
            .iter()
            .position(|d| judged.get(*d).is_some_and(|&g| g > 0))
            .map(|i| i + 1);
        first_relevant.insert(q.id.clone(), first);
    }
    let n = key.queries.len() as f64;
    Ok(ArmScores {
        mean: sums.into_iter().map(|(k, s)| (k, s / n)).collect(),
        per_query,
        first_relevant,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum ArmOutcome {
    Scored {
        scores: ArmScores,
        answers: BTreeMap<String, Projected>,
    },
    /// The arm could not run; the reason is the real error, verbatim.
    Blocked { reason: String },
}

/// Markdown: one mean row per arm, then one row per query giving each arm's first
/// relevant rank, then every blocked arm's reason.
pub(crate) fn render_table(
    key: &Key,
    metric_specs: &[Metric],
    arms: &[(String, ArmOutcome)],
) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = write!(out, "| arm | status |");
    for m in metric_specs {
        let _ = write!(out, " {} |", m.name);
    }
    let _ = write!(out, "\n|---|---|");
    for _ in metric_specs {
        out.push_str("---|");
    }
    out.push('\n');
    for (name, outcome) in arms {
        match outcome {
            ArmOutcome::Scored { scores, .. } => {
                let _ = write!(out, "| {name} | scored |");
                for m in metric_specs {
                    let _ = write!(out, " {:.4} |", scores.mean[&m.name]);
                }
            }
            ArmOutcome::Blocked { .. } => {
                let _ = write!(out, "| {name} | BLOCKED |");
                for _ in metric_specs {
                    out.push_str(" — |");
                }
            }
        }
        out.push('\n');
    }

    out.push_str(
        "\nFirst relevant file rank per query (— = not ranked within depth):\n\n| qid | query |",
    );
    for (name, _) in arms {
        let _ = write!(out, " {name} |");
    }
    out.push_str("\n|---|---|");
    for _ in arms {
        out.push_str("---|");
    }
    out.push('\n');
    for q in &key.queries {
        let _ = write!(out, "| {} | {} |", q.id, q.text.replace('|', "\\|"));
        for (_, outcome) in arms {
            let cell = match outcome {
                ArmOutcome::Scored { scores, .. } => match scores.first_relevant[&q.id] {
                    Some(r) => r.to_string(),
                    None => "—".to_string(),
                },
                ArmOutcome::Blocked { .. } => "blocked".to_string(),
            };
            let _ = write!(out, " {cell} |");
        }
        out.push('\n');
    }

    for (name, outcome) in arms {
        if let ArmOutcome::Blocked { reason } = outcome {
            let _ = write!(out, "\nBLOCKED {name}: {reason}\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const FILES: [&str; 4] = ["src/a.rs", "src/b.rs", "docs/c.md", "src/deep/d.rs"];

    fn is_file(p: &str) -> bool {
        FILES.contains(&p)
    }

    fn key() -> Key {
        Key::parse(
            &PathBuf::from("q.tsv"),
            "q1\twhere is a\nq2\twhere is d\n",
            &PathBuf::from("qrels"),
            "q1 0 src/a.rs 1\nq2 0 src/deep/d.rs 1\nq2 0 docs/c.md 1\n",
            is_file,
        )
        .expect("tiny key is valid")
    }

    #[test]
    fn graphify_nodes_project_to_distinct_files_in_print_order() {
        let stdout = "Graph: g.json | Start: ['x']\n\
            NODE a() [src=src/a.rs loc=L1 community=a]\n\
            NODE Vec [src= loc= community=a]\n\
            NODE a2 [weird] label [src=src/a.rs loc=L9 community=a]\n\
            NODE gone [src=src/removed.rs loc=L1 community=a]\n\
            NODE c [src=docs/c.md loc=L3 community=c]\n\
            EDGE a() --calls--> c\n";
        let hits = graphify_hits(stdout, is_file);
        assert_eq!(
            hits,
            vec![
                Some("src/a.rs".to_string()),
                None,
                Some("src/a.rs".to_string()),
                None,
                Some("docs/c.md".to_string()),
            ]
        );
        assert_eq!(
            project(&hits),
            Projected {
                files: vec!["src/a.rs".into(), "docs/c.md".into()],
                hits: 5,
                unresolved: 2,
            }
        );
    }

    #[test]
    fn hylla_ids_resolve_to_the_longest_file_prefix_with_or_without_the_tree_root() {
        let prefix = "repo@main/";
        assert_eq!(
            hylla_hit_file("repo@main/src/deep/d.rs/fn_x/0", prefix, "/tmp/t", is_file),
            Some("src/deep/d.rs".to_string())
        );
        assert_eq!(
            hylla_hit_file("repo@main//tmp/t/src/b.rs/B", prefix, "/tmp/t", is_file),
            Some("src/b.rs".to_string())
        );
        assert_eq!(
            hylla_hit_file("other@main/src/b.rs", prefix, "/tmp/t", is_file),
            None
        );
        assert_eq!(
            hylla_hit_file("repo@main/src/nowhere.rs/x", prefix, "/tmp/t", is_file),
            None
        );
    }

    /// Hand-computed. q1 ranks [b, a]: recall@1 0, mrr@2 1/2, first relevant 2.
    /// q2 ranks [d, a, c], two relevant: recall@1 1/2, mrr@2 1, first relevant 1.
    /// Means: recall@1 1/4, mrr@2 3/4.
    #[test]
    fn scorer_matches_hand_computed_values_on_the_tiny_key() {
        let key = key();
        let metric_specs = parse_metrics(&["recall@1".into(), "mrr@2".into()], 3).unwrap();
        let answers = BTreeMap::from([
            (
                "q1".to_string(),
                project(&[Some("src/b.rs".into()), None, Some("src/a.rs".into())]),
            ),
            (
                "q2".to_string(),
                project(&[
                    Some("src/deep/d.rs".into()),
                    Some("src/a.rs".into()),
                    Some("docs/c.md".into()),
                ]),
            ),
        ]);
        let s = score_arm(&key, &answers, &metric_specs).unwrap();
        assert_eq!(s.per_query["q1"]["recall@1"], 0.0);
        assert_eq!(s.per_query["q1"]["mrr@2"], 0.5);
        assert_eq!(s.per_query["q2"]["recall@1"], 0.5);
        assert_eq!(s.per_query["q2"]["mrr@2"], 1.0);
        assert_eq!(s.mean["recall@1"], 0.25);
        assert_eq!(s.mean["mrr@2"], 0.75);
        assert_eq!(s.first_relevant["q1"], Some(2));
        assert_eq!(s.first_relevant["q2"], Some(1));

        let table = render_table(
            &key,
            &metric_specs,
            &[
                (
                    "graphify".into(),
                    ArmOutcome::Scored {
                        scores: s,
                        answers: answers.clone(),
                    },
                ),
                (
                    "hylla-vector".into(),
                    ArmOutcome::Blocked {
                        reason: "no route".into(),
                    },
                ),
            ],
        );
        assert!(
            table.contains("| graphify | scored | 0.2500 | 0.7500 |"),
            "{table}"
        );
        assert!(
            table.contains("| hylla-vector | BLOCKED | — | — |"),
            "{table}"
        );
        assert!(
            table.contains("| q1 | where is a | 2 | blocked |"),
            "{table}"
        );
        assert!(table.contains("BLOCKED hylla-vector: no route"), "{table}");
    }

    #[test]
    fn an_unanswered_query_is_an_error_not_a_zero() {
        let key = key();
        let metric_specs = parse_metrics(&["recall@1".into()], 1).unwrap();
        let answers = BTreeMap::from([("q1".to_string(), project(&[]))]);
        let err = score_arm(&key, &answers, &metric_specs).unwrap_err();
        assert!(err.contains("q2"), "{err}");
    }

    #[test]
    fn a_key_judging_a_file_outside_the_tree_is_refused() {
        let err = Key::parse(
            &PathBuf::from("q.tsv"),
            "q1\twhere\n",
            &PathBuf::from("qrels"),
            "q1 0 src/missing.rs 1\n",
            is_file,
        )
        .err()
        .expect("unknown file refused");
        assert!(matches!(err, BenchError::QrelsUnknownDoc { .. }), "{err:?}");
    }
}
