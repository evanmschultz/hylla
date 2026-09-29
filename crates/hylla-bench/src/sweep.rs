//! A weight sweep: one `hylla-fusion` declaration, one ingest, every point of a
//! declared weight grid ranked and scored by the same scorer a single run uses.
//!
//! The corpus is ingested and the queries embedded ONCE, so every point ranks the
//! same graph and the same query vectors, and a hosted embedding route is paid once.
//! Two full run directories are written — the declaration's own weights and the best
//! point — and `sweep.json` holds every point's means.
//!
//! **A best point chosen on the same queries it is scored on is optimistic.** The
//! two-fold check picks a point on half the queries and scores it on the other half,
//! beside the declaration's own weights on that same half, so a reader can see how
//! much of the gain survives queries the choice never saw.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fusion::{FusionReport, Weights};
use crate::retriever::Retriever;
use crate::{
    BenchError, GitRecord, Hardware, InputRecord, Provenance, RetrieverDecl, load, pretty, score,
    sha256_hex, write_run_dir,
};

pub const SWEEP_FILE: &str = "sweep.json";
pub const DECLARED_DIR: &str = "declared";
pub const BEST_DIR: &str = "best";

/// The weights to try: every combination of the listed values.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    pub keyword_weight: Vec<f64>,
    pub vector_weight: Vec<f64>,
    pub graph_weight: Vec<f64>,
    pub graph_hop_decay: Vec<f64>,
}

/// One point's mean metrics over every query.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointResult {
    pub weights: Weights,
    pub mean: BTreeMap<String, f64>,
}

/// A point chosen on one half of the queries and scored on the other.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoldResult {
    /// The queries the point was chosen on.
    pub chosen_on: Vec<String>,
    pub chosen: Weights,
    /// The chosen point's mean on the queries it was chosen on.
    pub chosen_mean: f64,
    /// The chosen point's mean on the other half.
    pub held_out_mean: f64,
    /// The declaration's own weights' mean on that same other half.
    pub declared_held_out_mean: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SweepRecord {
    pub declaration: InputRecord,
    pub grid: InputRecord,
    /// The metric `best` and the folds maximise.
    pub select: String,
    pub started_at: String,
    pub hardware: Hardware,
    pub git: GitRecord,
    /// The ingest and route every point ranked over. Per-query reports are in the two
    /// run directories.
    pub fusion: FusionReport,
    /// Every point, in grid order.
    pub points: Vec<PointResult>,
    /// Points left out because every part the declaration asks for weighs zero there:
    /// such a query asks for no order, and Hylla refuses it.
    pub skipped_zero_weight: usize,
    pub declared: PointResult,
    /// Highest mean `select`; the earliest in grid order on a tie.
    pub best: PointResult,
    /// One fold per half; a sweep refuses fewer than two queries, so neither half is
    /// empty.
    pub folds: Vec<FoldResult>,
}

fn invalid(reason: impl Into<String>) -> BenchError {
    BenchError::Sweep {
        reason: reason.into(),
    }
}

/// Sweeps `grid` over the `hylla-fusion` benchmark `declaration` into the fresh
/// directory `out`. `select` is one of the declaration's metrics.
pub fn sweep(
    declaration: &Path,
    grid: &Path,
    select: &str,
    out: &Path,
    repo: &Path,
) -> Result<SweepRecord, BenchError> {
    let (loaded, retriever) = load(declaration)?;
    let Retriever::Fusion(fusion) = retriever else {
        return Err(invalid(format!(
            "retriever kind {:?} has no weights to sweep",
            loaded.retriever_decl.kind
        )));
    };
    if !loaded.metrics.iter().any(|m| m == select) {
        return Err(invalid(format!(
            "select {select:?} is not one of the declared metrics {:?}",
            loaded.metrics
        )));
    }
    let grid_path = std::fs::canonicalize(grid).map_err(|source| BenchError::Io {
        path: grid.to_path_buf(),
        source,
    })?;
    let grid_bytes = std::fs::read(&grid_path).map_err(|source| BenchError::Io {
        path: grid_path.clone(),
        source,
    })?;
    let grid_record = InputRecord {
        path: grid_path.clone(),
        sha256: sha256_hex(&grid_bytes),
    };
    let parsed: Grid = serde_json::from_slice(&grid_bytes)
        .map_err(|e| invalid(format!("grid {}: {e}", grid_path.display())))?;
    if loaded.queries.len() < 2 {
        return Err(invalid(format!(
            "a sweep needs at least two queries, so the two-fold check has a half to hold \
             out; the declaration has {}",
            loaded.queries.len()
        )));
    }
    let asks_vector = fusion.decl().vector.is_some();
    let asks_graph = fusion.decl().graph.is_some();
    let (points, skipped_zero_weight) = expand(&parsed, asks_vector, asks_graph)?;
    if out.exists() {
        return Err(BenchError::RunDirExists(out.to_path_buf()));
    }
    let provenance = Provenance::now(repo)?;
    let declared_weights = fusion.decl().weights();

    let runtime = crate::fusion::runtime()?;
    let (per_point, declared_run, best_index, best_run, fusion_report) =
        runtime.block_on(async {
            let mut corpus = fusion.ingest(&loaded.docs).await?;
            let vectors = corpus.embed(&loaded.queries).await?;
            let mut per_point = Vec::with_capacity(points.len());
            for weights in &points {
                let (hits, _) = corpus
                    .rank(&loaded.queries, &vectors, weights, loaded.depth)
                    .await?;
                let (_, report) = score(&loaded, "", |q| {
                    hits.get(&q.id).cloned().unwrap_or_default()
                });
                per_point.push(report.per_query);
            }
            let best_index = best(&per_point, select, None)
                .ok_or_else(|| invalid("the grid holds no point with a weighted part"))?;
            let declared_run = corpus
                .rank(&loaded.queries, &vectors, &declared_weights, loaded.depth)
                .await?;
            let best_run = corpus
                .rank(&loaded.queries, &vectors, &points[best_index], loaded.depth)
                .await?;
            let fusion_report = corpus.report(BTreeMap::new(), None);
            Ok::<_, BenchError>((per_point, declared_run, best_index, best_run, fusion_report))
        })?;

    let kind = loaded.retriever_decl.kind.clone();
    let write = |dir: &str,
                 run: &(
        std::collections::HashMap<String, Vec<crate::retriever::Hit>>,
        BTreeMap<String, crate::fusion::QueryReport>,
    ),
                 weights: Weights,
                 grid: Option<InputRecord>|
     -> Result<BTreeMap<String, BTreeMap<String, f64>>, BenchError> {
        let (trec, report) = score(&loaded, &kind, |q| {
            run.0.get(&q.id).cloned().unwrap_or_default()
        });
        let mut retriever_decl: RetrieverDecl = loaded.retriever_decl.clone();
        retriever_decl.fusion = Some(fusion.decl().with_weights(weights));
        let mut fusion_run = fusion_report.clone();
        fusion_run.queries = run.1.clone();
        fusion_run.grid = grid;
        let provenance = Provenance {
            started_at: provenance.started_at.clone(),
            hardware: provenance.hardware.clone(),
            git: provenance.git.clone(),
        };
        let manifest = loaded.manifest(retriever_decl, Some(fusion_run), provenance);
        write_run_dir(&out.join(dir), &manifest, &trec, &report)?;
        Ok(report.per_query)
    };
    std::fs::create_dir_all(out).map_err(|source| BenchError::Write {
        path: out.to_path_buf(),
        source,
    })?;
    let declared_per_query = write(DECLARED_DIR, &declared_run, declared_weights, None)?;
    write(
        BEST_DIR,
        &best_run,
        points[best_index],
        Some(grid_record.clone()),
    )?;

    let qids: Vec<String> = loaded.queries.iter().map(|q| q.id.clone()).collect();
    let folds = two_folds(&qids, &points, &per_point, &declared_per_query, select);

    let result =
        |weights: Weights, per_query: &BTreeMap<String, BTreeMap<String, f64>>| PointResult {
            weights,
            mean: loaded
                .metrics
                .iter()
                .map(|m| (m.clone(), mean(per_query, m, None)))
                .collect(),
        };
    let record = SweepRecord {
        declaration: loaded.declaration.clone(),
        grid: grid_record,
        select: select.to_owned(),
        started_at: provenance.started_at.clone(),
        hardware: provenance.hardware.clone(),
        git: provenance.git.clone(),
        fusion: fusion_report,
        points: points
            .iter()
            .zip(&per_point)
            .map(|(w, q)| result(*w, q))
            .collect(),
        skipped_zero_weight,
        declared: result(declared_weights, &declared_per_query),
        best: result(points[best_index], &per_point[best_index]),
        folds,
    };
    let path: PathBuf = out.join(SWEEP_FILE);
    std::fs::write(&path, pretty(&record)).map_err(|source| BenchError::Write { path, source })?;
    Ok(record)
}

/// Every combination, in grid order. A part the declaration does not ask for must
/// hold only `0`: any other value would repeat points that rank identically.
fn expand(
    grid: &Grid,
    asks_vector: bool,
    asks_graph: bool,
) -> Result<(Vec<Weights>, usize), BenchError> {
    for (name, values) in [
        ("keyword_weight", &grid.keyword_weight),
        ("vector_weight", &grid.vector_weight),
        ("graph_weight", &grid.graph_weight),
        ("graph_hop_decay", &grid.graph_hop_decay),
    ] {
        if values.is_empty() {
            return Err(invalid(format!("grid {name} lists no values")));
        }
        if let Some(v) = values.iter().find(|v| !(0.0..=1.0).contains(*v)) {
            return Err(invalid(format!("grid {name} = {v} is outside 0.0..=1.0")));
        }
    }
    for (name, asked, values) in [
        ("vector_weight", asks_vector, &grid.vector_weight),
        ("graph_weight", asks_graph, &grid.graph_weight),
        ("graph_hop_decay", asks_graph, &grid.graph_hop_decay),
    ] {
        if !asked && values.as_slice() != [0.0] {
            return Err(invalid(format!(
                "grid varies {name}, but the declaration asks for no part it weighs; list only 0"
            )));
        }
    }
    let mut points = Vec::new();
    let mut skipped = 0;
    for &keyword_weight in &grid.keyword_weight {
        for &vector_weight in &grid.vector_weight {
            for &graph_weight in &grid.graph_weight {
                for &graph_hop_decay in &grid.graph_hop_decay {
                    let weighted = keyword_weight > 0.0
                        || (asks_vector && vector_weight > 0.0)
                        || (asks_graph && graph_weight > 0.0);
                    if !weighted {
                        skipped += 1;
                        continue;
                    }
                    points.push(Weights {
                        keyword_weight,
                        vector_weight,
                        graph_weight,
                        graph_hop_decay,
                    });
                }
            }
        }
    }
    if points.is_empty() {
        return Err(invalid(format!(
            "the grid holds no point with a weighted part: all {skipped} weigh nothing the \
             declaration asks for"
        )));
    }
    Ok((points, skipped))
}

/// The two-fold check: a point chosen on each half of `qids` (alternate positions),
/// scored on the OTHER half beside the declaration's own weights on that same half.
fn two_folds(
    qids: &[String],
    points: &[Weights],
    per_point: &[BTreeMap<String, BTreeMap<String, f64>>],
    declared_per_query: &BTreeMap<String, BTreeMap<String, f64>>,
    select: &str,
) -> Vec<FoldResult> {
    let halves: [Vec<String>; 2] = [
        qids.iter().step_by(2).cloned().collect(),
        qids.iter().skip(1).step_by(2).cloned().collect(),
    ];
    let mut folds = Vec::new();
    for (on, other) in [(&halves[0], &halves[1]), (&halves[1], &halves[0])] {
        let Some(chosen) = best(per_point, select, Some(on)) else {
            continue;
        };
        folds.push(FoldResult {
            chosen_on: on.clone(),
            chosen: points[chosen],
            chosen_mean: mean(&per_point[chosen], select, Some(on)),
            held_out_mean: mean(&per_point[chosen], select, Some(other)),
            declared_held_out_mean: mean(declared_per_query, select, Some(other)),
        });
    }
    folds
}

/// Mean of `metric` over `only` (every query when `None`).
fn mean(
    per_query: &BTreeMap<String, BTreeMap<String, f64>>,
    metric: &str,
    only: Option<&Vec<String>>,
) -> f64 {
    let values: Vec<f64> = per_query
        .iter()
        .filter(|(q, _)| only.is_none_or(|o| o.contains(q)))
        .map(|(_, m)| m[metric])
        .collect();
    values.iter().sum::<f64>() / values.len() as f64
}

/// Index of the highest mean `metric`; the earliest on a tie.
fn best(
    per_point: &[BTreeMap<String, BTreeMap<String, f64>>],
    metric: &str,
    only: Option<&Vec<String>>,
) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, per_query) in per_point.iter().enumerate() {
        let m = mean(per_query, metric, only);
        if best.is_none_or(|(_, b)| m > b) {
            best = Some((i, m));
        }
    }
    best.map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(k: &[f64], v: &[f64], g: &[f64], d: &[f64]) -> Grid {
        Grid {
            keyword_weight: k.to_vec(),
            vector_weight: v.to_vec(),
            graph_weight: g.to_vec(),
            graph_hop_decay: d.to_vec(),
        }
    }

    #[test]
    fn expansion_is_the_full_product_minus_unweighted_points() {
        let (points, skipped) = expand(
            &grid(&[0.0, 1.0], &[0.0, 0.5], &[0.0, 1.0], &[0.5]),
            true,
            true,
        )
        .unwrap();
        assert_eq!(points.len() + skipped, 8);
        assert_eq!(skipped, 1, "only (0, 0, 0) weighs nothing");
        assert!(
            !points.iter().any(|p| p.keyword_weight == 0.0
                && p.vector_weight == 0.0
                && p.graph_weight == 0.0)
        );
    }

    #[test]
    fn a_part_the_declaration_does_not_ask_for_may_only_hold_zero() {
        let err = expand(&grid(&[1.0], &[0.0, 0.5], &[0.0], &[0.0]), false, false).unwrap_err();
        assert!(matches!(err, BenchError::Sweep { .. }), "{err:?}");
        let (points, _) = expand(&grid(&[1.0], &[0.0], &[0.0], &[0.0]), false, false).unwrap();
        assert_eq!(points.len(), 1);
    }

    #[test]
    fn a_grid_value_outside_the_unit_range_or_an_empty_axis_is_refused() {
        for bad in [
            grid(&[1.5], &[0.0], &[0.0], &[0.0]),
            grid(&[], &[0.0], &[0.0], &[0.0]),
        ] {
            assert!(matches!(
                expand(&bad, true, true),
                Err(BenchError::Sweep { .. })
            ));
        }
    }

    #[test]
    fn a_grid_whose_every_point_weighs_nothing_is_refused() {
        let err = expand(&grid(&[0.0], &[0.0], &[0.0], &[0.25, 0.5]), true, true).unwrap_err();
        assert!(
            matches!(&err, BenchError::Sweep { reason } if reason.contains("all 2 weigh nothing")),
            "{err:?}"
        );
    }

    /// Each fold's point is the best on its own half and is then scored on the half it
    /// never saw; the declaration's weights are scored on that same unseen half.
    #[test]
    fn each_fold_scores_its_point_on_the_half_it_was_not_chosen_on() {
        let per_query = |scores: [f64; 4]| -> BTreeMap<String, BTreeMap<String, f64>> {
            ["q1", "q2", "q3", "q4"]
                .iter()
                .zip(scores)
                .map(|(q, s)| (q.to_string(), BTreeMap::from([("m".to_string(), s)])))
                .collect()
        };
        let qids: Vec<String> = ["q1", "q2", "q3", "q4"].map(String::from).to_vec();
        // Halves by position: [q1, q3] and [q2, q4].
        let point = |k: f64| Weights {
            keyword_weight: k,
            vector_weight: 0.0,
            graph_weight: 0.0,
            graph_hop_decay: 0.0,
        };
        let points = [point(0.25), point(0.5), point(0.75)];
        let per_point = [
            per_query([1.0, 0.1, 0.8, 0.3]),
            per_query([0.2, 0.9, 0.4, 0.7]),
            per_query([0.0, 0.0, 0.0, 0.0]),
        ];
        let declared = per_query([0.6, 0.5, 0.2, 0.1]);

        let folds = two_folds(&qids, &points, &per_point, &declared, "m");
        assert_eq!(folds.len(), 2);

        // (chosen on, chosen point, its mean there, its held-out mean, declared held-out)
        let expected = [
            (["q1", "q3"], points[0], 0.9, 0.2, 0.3),
            (["q2", "q4"], points[1], 0.8, 0.3, 0.4),
        ];
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
        for (fold, (on, chosen, mean_on, held_out, declared_held_out)) in folds.iter().zip(expected)
        {
            assert_eq!(fold.chosen_on, on);
            assert_eq!(fold.chosen, chosen);
            assert!(close(fold.chosen_mean, mean_on), "{fold:?}");
            assert!(close(fold.held_out_mean, held_out), "{fold:?}");
            assert!(
                close(fold.declared_held_out_mean, declared_held_out),
                "{fold:?}"
            );
        }
    }

    #[test]
    fn best_takes_the_highest_mean_and_the_earliest_on_a_tie() {
        let point = |a: f64, b: f64| {
            BTreeMap::from([
                ("q1".to_string(), BTreeMap::from([("m".to_string(), a)])),
                ("q2".to_string(), BTreeMap::from([("m".to_string(), b)])),
            ])
        };
        let per_point = vec![point(0.5, 0.5), point(1.0, 0.0), point(0.0, 1.0)];
        assert_eq!(best(&per_point, "m", None), Some(0), "all tie at 0.5");
        let q2 = vec!["q2".to_string()];
        assert_eq!(best(&per_point, "m", Some(&q2)), Some(2));
        assert_eq!(mean(&per_point[1], "m", Some(&q2)), 0.0);
    }
}
