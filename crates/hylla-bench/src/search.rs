//! Pure pieces of the Hylla vector-search driver (`hylla-bench-search`): mapping graph
//! hits back to benchmark documents, latency percentiles, and ANN overlap. Kept apart
//! from the driver so each is locked by a unit test without a corpus or a network.

use std::collections::HashSet;

/// How node hits become document hits. A benchmark document is one ingested file, and
/// ingest emits the file node plus nodes inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pool {
    /// Only file nodes count: one vector per document, the setup a published
    /// whole-document embedding score was measured under.
    File,
    /// Any node inside a file counts for that file, at its best-ranked node.
    Max,
}

impl std::str::FromStr for Pool {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "file" => Ok(Self::File),
            "max" => Ok(Self::Max),
            other => Err(format!("unknown pool {other:?}; expected file or max")),
        }
    }
}

/// One node-level hit as the search returned it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NodeHit {
    pub node_id: String,
    pub kind: String,
    pub score: f32,
}

/// The benchmark document a node belongs to, or `None` when the pool excludes it.
/// `prefix` is `<artifact_id>@<branch>/`; the corpus is flat, so the file name is the
/// first path segment after it and a file node's id has no segment after that. The id,
/// not `kind`, decides: a vector hit carries no kind.
pub fn doc_for(hit: &NodeHit, prefix: &str, pool: Pool) -> Option<String> {
    let rest = hit.node_id.strip_prefix(prefix)?;
    match pool {
        Pool::File => (!rest.contains('/')).then(|| rest.to_string()),
        Pool::Max => rest.split('/').next().map(str::to_string),
    }
}

/// Ranked documents from ranked node hits, each document once at its first (best)
/// node, cut at `depth`.
pub fn pool_docs(hits: &[NodeHit], prefix: &str, pool: Pool, depth: usize) -> Vec<(String, f32)> {
    let mut seen = HashSet::new();
    hits.iter()
        .filter_map(|h| doc_for(h, prefix, pool).map(|d| (d, h.score)))
        .filter(|(d, _)| seen.insert(d.clone()))
        .take(depth)
        .collect()
}

/// Nearest-rank percentile (`p` in 0..=100) of an ascending, non-empty slice: always an
/// observed sample, never an interpolated one.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    assert!(!sorted.is_empty(), "percentile of no samples");
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// Latency summary over samples in microseconds.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LatencySummary {
    pub n: usize,
    pub min_us: f64,
    pub p50_us: f64,
    pub p95_us: f64,
    pub p99_us: f64,
    pub max_us: f64,
    pub mean_us: f64,
}

pub fn summarize(samples_us: &[f64]) -> LatencySummary {
    let mut s = samples_us.to_vec();
    s.sort_by(f64::total_cmp);
    LatencySummary {
        n: s.len(),
        min_us: s[0],
        p50_us: percentile(&s, 50.0),
        p95_us: percentile(&s, 95.0),
        p99_us: percentile(&s, 99.0),
        max_us: s[s.len() - 1],
        mean_us: s.iter().sum::<f64>() / s.len() as f64,
    }
}

/// `|approx ∩ exact| / |exact|` over node ids — libsql's own "k-recall@k" for its ANN
/// index, measured against the exact scan's answer rather than relevance judgments.
pub fn overlap(approx: &[NodeHit], exact: &[NodeHit]) -> f64 {
    if exact.is_empty() {
        return 1.0;
    }
    let truth: HashSet<&str> = exact.iter().map(|h| h.node_id.as_str()).collect();
    let found = approx
        .iter()
        .filter(|h| truth.contains(h.node_id.as_str()))
        .count();
    found as f64 / truth.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, kind: &str, score: f32) -> NodeHit {
        NodeHit {
            node_id: id.into(),
            kind: kind.into(),
            score,
        }
    }

    const P: &str = "bench/x@main/";

    #[test]
    fn pooling_maps_nodes_to_files_once_at_best_rank() {
        // Kinds are empty, as vector hits return them.
        let hits = [
            hit("bench/x@main/a.txt/anonymous", "", 0.9),
            hit("bench/x@main/b.txt", "", 0.8),
            hit("bench/x@main/a.txt", "", 0.7),
            hit("other@main/c.txt", "", 0.6),
            hit("bench/x@main/b.txt/anonymous-2", "", 0.5),
        ];
        assert_eq!(
            pool_docs(&hits, P, Pool::File, 10),
            vec![("b.txt".into(), 0.8), ("a.txt".into(), 0.7)]
        );
        assert_eq!(
            pool_docs(&hits, P, Pool::Max, 10),
            vec![("a.txt".into(), 0.9), ("b.txt".into(), 0.8)]
        );
        assert_eq!(pool_docs(&hits, P, Pool::Max, 1).len(), 1);
    }

    #[test]
    fn percentiles_are_nearest_rank_observed_samples() {
        let s: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(percentile(&s, 50.0), 10.0);
        assert_eq!(percentile(&s, 95.0), 19.0);
        assert_eq!(percentile(&s, 100.0), 20.0);
        assert_eq!(percentile(&s, 0.0), 1.0);
        let sum = summarize(&[3.0, 1.0, 2.0]);
        assert_eq!(
            (sum.min_us, sum.p50_us, sum.max_us, sum.mean_us),
            (1.0, 2.0, 3.0, 2.0)
        );
    }

    #[test]
    fn overlap_counts_exact_neighbours_found() {
        let exact = [hit("a", "k", 0.0), hit("b", "k", 0.0)];
        let approx = [hit("b", "k", 0.0), hit("z", "k", 0.0)];
        assert_eq!(overlap(&approx, &exact), 0.5);
        assert_eq!(overlap(&exact, &exact), 1.0);
    }
}
