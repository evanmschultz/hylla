//! Ranking metrics over one query's ranked list, trec_eval conventions: linear gain
//! (gain = relevance grade), log2(rank + 1) discount, relevant means grade > 0.

use std::collections::HashMap;

use crate::BenchError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Ndcg,
    Recall,
    Mrr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Metric {
    pub name: String,
    pub kind: Kind,
    pub cutoff: usize,
}

/// `name@k`; the cutoff is always explicit so a reader never has to guess the depth a
/// published number was measured at.
pub(crate) fn parse(spec: &str) -> Result<Metric, BenchError> {
    let unknown = || BenchError::UnknownMetric(spec.to_string());
    let (name, k) = spec.split_once('@').ok_or_else(unknown)?;
    let kind = match name {
        "ndcg" => Kind::Ndcg,
        "recall" => Kind::Recall,
        "mrr" => Kind::Mrr,
        _ => return Err(unknown()),
    };
    let cutoff: usize = k.parse().map_err(|_| unknown())?;
    if cutoff == 0 {
        return Err(unknown());
    }
    Ok(Metric {
        name: spec.to_string(),
        kind,
        cutoff,
    })
}

/// `ranked` is doc ids in rank order; `judged` must contain at least one grade > 0.
pub(crate) fn score(metric: &Metric, ranked: &[&str], judged: &HashMap<String, i32>) -> f64 {
    let top = &ranked[..ranked.len().min(metric.cutoff)];
    let grade = |d: &str| judged.get(d).copied().unwrap_or(0);
    match metric.kind {
        Kind::Ndcg => {
            let dcg: f64 = top
                .iter()
                .enumerate()
                .map(|(i, d)| gain(grade(d)) / discount(i))
                .sum();
            let mut ideal: Vec<i32> = judged.values().copied().filter(|&g| g > 0).collect();
            ideal.sort_unstable_by(|a, b| b.cmp(a));
            let idcg: f64 = ideal
                .iter()
                .take(metric.cutoff)
                .enumerate()
                .map(|(i, &g)| gain(g) / discount(i))
                .sum();
            dcg / idcg
        }
        Kind::Recall => {
            let relevant = judged.values().filter(|&&g| g > 0).count();
            let found = top.iter().filter(|d| grade(d) > 0).count();
            found as f64 / relevant as f64
        }
        Kind::Mrr => top
            .iter()
            .position(|d| grade(d) > 0)
            .map_or(0.0, |i| 1.0 / (i as f64 + 1.0)),
    }
}

fn gain(grade: i32) -> f64 {
    f64::from(grade.max(0))
}

/// 0-based position i sits at rank i + 1, discounted by log2(rank + 1).
fn discount(i: usize) -> f64 {
    (i as f64 + 2.0).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(pairs: &[(&str, i32)]) -> HashMap<String, i32> {
        pairs.iter().map(|&(d, g)| (d.to_string(), g)).collect()
    }

    /// Worked by hand: ranking [x(3), y(0), z(2)], judgments x3 z2 w1.
    /// DCG@3 = 3/1 + 0 + 2/2 = 4; IDCG@3 = 3/1 + 2/log2(3) + 1/2 = 3.5 + 1.2618595071429148.
    #[test]
    fn metrics_match_hand_computed_values() {
        let j = judged(&[("x", 3), ("z", 2), ("w", 1), ("y", 0)]);
        let ranked = ["x", "y", "z"];
        let ndcg = score(&parse("ndcg@3").unwrap(), &ranked, &j);
        assert!((ndcg - 4.0 / 4.761_859_507_142_915).abs() < 1e-12, "{ndcg}");
        let recall = score(&parse("recall@2").unwrap(), &ranked, &j);
        assert!((recall - 1.0 / 3.0).abs() < 1e-12, "{recall}");
        let mrr = score(&parse("mrr@1").unwrap(), &["y", "x"], &j);
        assert_eq!(mrr, 0.0);
        let mrr = score(&parse("mrr@2").unwrap(), &["y", "x"], &j);
        assert_eq!(mrr, 0.5);
    }

    #[test]
    fn metric_spec_requires_known_name_and_positive_cutoff() {
        for bad in ["ndcg", "ndcg@0", "map@10", "recall@x"] {
            assert!(
                matches!(parse(bad), Err(BenchError::UnknownMetric(_))),
                "{bad}"
            );
        }
    }
}
