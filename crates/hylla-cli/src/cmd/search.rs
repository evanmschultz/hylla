//! `hylla search`: keyword retrieval over the corpus from a shell, without
//! standing up an MCP client. `--mode mixed` runs keyword and meaning side by
//! side instead, through the core's [`hylla_search::mixed_page`]: one ranked
//! top-`--limit` page at the latest snapshot, each hit naming the half that
//! found it, marked `limited` when the meaning half could not run.
//!
//! The read rules below are keyword mode's.
//!
//! THREE read rules this surface owes, all of them the project's standing ones:
//!
//! 1. **No temporal argument means OPEN WINDOWS.** Absence of a pin IS the
//!    request for latest, so there is no extra flag for it — omitting
//!    `--snapshot` sends `SearchQuery.snapshot = None`, which storage answers
//!    from the open window alone.
//! 2. **Reads are cursor-DRAINED by default.** The adapter pages internally;
//!    this surface follows its `next_cursor` to exhaustion, so a limit-less
//!    `hylla search` is never cut by a page size nobody asked for.
//! 3. **An explicit `--limit` is TRUNCATION, and truncation is REPORTED.** The
//!    cut lands AFTER the rank blend, on the full drained set, so the rows kept
//!    are the top-ranked ones rather than whichever page they arrived on, and
//!    `truncated` is true exactly when rows were dropped.
//!
//! The blend is the shared one (veracity · activation · UCB):
//! this is a serving path, and a serving path that skipped it could neither
//! demote a retracted node nor rank by usage.
//!
//! It READS activations and never records one. `hylla_search`'s reinforce exists
//! because usage means "an agent was served this node"; an operator eyeballing a
//! corpus from a shell is not that, and counting it would move the ranking the
//! audit tier reads.

use anyhow::Context;
use hylla_model::{ArtifactRef, Scope, SearchHit, SearchQuery, Snapshot, SnapshotPredicate};
use hylla_storage::Storage;
use serde::Serialize;

use crate::cmd::common;

/// How `hylla search` matches the query, as the board's search names its modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum SearchModeArg {
    /// Keyword retrieval, drained.
    #[default]
    Keyword,
    /// Keyword and meaning side by side, fused into one ranked page.
    Mixed,
}

/// `hylla search` arguments.
#[derive(Debug, clap::Args)]
pub struct SearchArgs {
    /// Free-text query. A qualified reference (`pkg::Foo`) narrows to its last
    /// segment before hitting the keyword index.
    pub query: String,
    /// Restrict to one artifact. Requires `--branch`: branch is an identity
    /// key, never a wildcard.
    #[arg(long, requires = "branch")]
    pub artifact_id: Option<String>,
    /// The artifact's branch. Requires `--artifact-id`.
    #[arg(long, requires = "artifact_id")]
    pub branch: Option<String>,
    /// Strict structural-kind filter (exact match, e.g. `code.Function`). Without it, a
    /// search leaves out the background kinds (lock file and package nodes); name their kind
    /// to find them.
    #[arg(long)]
    pub kind: Option<String>,
    /// Import-site facet: a dedicated reverse lookup of import sites naming
    /// this module, not free text.
    #[arg(long)]
    pub imports: Option<String>,
    /// Point-in-time pin: return the rows whose window CONTAINS this snapshot,
    /// including closed history. OMIT IT for latest — absence of temporal
    /// information IS the request for open windows.
    #[arg(long)]
    pub snapshot: Option<i64>,
    /// Truncate to this many ranked hits and REPORT the truncation. Omit to
    /// drain every hit.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    pub limit: Option<u64>,
    /// `keyword` (the default) or `mixed`: keyword and meaning side by side,
    /// one ranked page at the latest snapshot. Mixed needs `--limit`, the
    /// number of hits, and `--artifact-id` with `--branch`; it takes no
    /// `--snapshot`, `--kind` or `--imports`.
    #[arg(long, value_enum, default_value_t = SearchModeArg::Keyword)]
    pub mode: SearchModeArg,
}

/// One hit, flattened for `--json`.
#[derive(Debug, Serialize, PartialEq)]
pub struct SearchHitEntry {
    /// The matched node's id.
    pub id: String,
    /// Structural kind of the matched node.
    pub kind: String,
    /// Human-readable display name.
    pub name: String,
    /// Ingested language, if the node has one.
    pub language: Option<String>,
    /// Blended relevance score; adapter-defined scale, higher is more relevant.
    pub score: f32,
    /// `Some(true)` = the exploration stage placed this hit here; it is served
    /// because the ranker is exploring, not because it scored. Absent otherwise,
    /// mirroring [`hylla_model::SearchHit::explored`] on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explored: Option<bool>,
    /// Mixed mode: which half found this hit, one reason via `keyword`, one
    /// via `vector`, or one of each. Absent in keyword mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<hylla_search::MatchReason>,
}

/// `hylla search`'s typed result.
#[derive(Debug, Serialize)]
pub struct SearchCliReport {
    /// Ranked hits, best first.
    pub hits: Vec<SearchHitEntry>,
    /// How many hits the drain found before `--limit` cut anything.
    pub total_drained: usize,
    /// True iff an explicit `--limit` dropped ranked hits. NEVER silent.
    pub truncated: bool,
    /// The snapshot pin the read ran at; `null` means open windows only.
    pub snapshot: Option<i64>,
    /// Mixed mode: set when the meaning half could not run, so the hits are
    /// keyword hits; says why and, where the store counts it, how many nodes
    /// have no vector yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited: Option<hylla_search::Limited>,
}

/// Runs a search against the corpus `env` and its rows declare, ranked by the
/// declared `weights`.
pub async fn run(env: &common::HostEnv, args: SearchArgs) -> anyhow::Result<SearchCliReport> {
    let (storage, cascade, width) = common::open_corpus_with_cascade(env).await?;
    let weights = common::resolve_weights(&cascade)?;
    match args.mode {
        SearchModeArg::Keyword => execute(&storage, &weights, args).await,
        SearchModeArg::Mixed => {
            let runtime = match &width {
                Some(dim) => hylla_ingest::resolve_content_embedding_runtime(&cascade, dim)
                    .map_err(|error| {
                        format!(
                            "this host's content-embedding declaration cannot be resolved: {}",
                            error.explain()
                        )
                    }),
                None => Err("this host has no content-embedding declaration".to_owned()),
            };
            let route = hylla_search::ModelRoute::new(
                runtime
                    .as_ref()
                    .map(|runtime| {
                        move |text: String| {
                            let embedder = runtime.embedder();
                            async move { embedder.embed(&[text.as_str()]).await }
                        }
                    })
                    .map_err(Clone::clone),
            );
            let mode = match hylla_config::resolve_vector_search(&cascade)
                .context("resolve the search.vector declaration")?
                .mode
            {
                hylla_config::VectorSearchDeclaration::Exact => {
                    hylla_model::VectorSearchMode::Exact
                }
                hylla_config::VectorSearchDeclaration::Approximate { candidates, .. } => {
                    hylla_model::VectorSearchMode::Approximate { candidates }
                }
            };
            execute_mixed(&storage, &weights, &route, mode, args).await
        }
    }
}

/// Runs a mixed search against an already-open store (the testable core):
/// one ranked page of at most `--limit` hits in one artifact, at its latest
/// snapshot.
async fn execute_mixed<E: hylla_search::QueryEmbedder + Sync + ?Sized>(
    storage: &dyn Storage,
    weights: &hylla_config::WeightsConfig,
    embedder: &E,
    mode: hylla_model::VectorSearchMode,
    args: SearchArgs,
) -> anyhow::Result<SearchCliReport> {
    let k = args
        .limit
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .and_then(std::num::NonZeroU32::new)
        .context("--mode mixed needs --limit, the number of hits: it ranks one page")?;
    if args.snapshot.is_some() || args.kind.is_some() || args.imports.is_some() {
        anyhow::bail!(
            "--mode mixed reads the latest snapshot with no filter: drop --snapshot, --kind and --imports"
        );
    }
    let (Some(artifact_id), Some(branch)) = (args.artifact_id, args.branch) else {
        anyhow::bail!(
            "--mode mixed needs --artifact-id and --branch: it ranks within one artifact"
        );
    };
    let artifact = ArtifactRef::new(artifact_id, branch).context("--artifact-id/--branch")?;
    match storage.get_artifact(&artifact).await {
        Ok(meta) if meta.structural_only => {
            anyhow::bail!(
                "`{artifact}` was ingested structural-only: it has no embeddings, so vector search cannot answer. Use keyword search, or ingest it again with embeddings. For keyword search, use --mode keyword."
            )
        }
        Ok(_) | Err(hylla_storage::StorageError::ArtifactNotFound(_)) => {}
        Err(error) => return Err(error).context("read artifact metadata for mixed search"),
    }
    let scope = Scope::Artifact(artifact);
    let now = Snapshot::new(
        storage
            .latest_open_snapshot(&scope)
            .await
            .context("latest snapshot for mixed search")?,
    );
    let answer = hylla_search::mixed_page(
        storage,
        embedder,
        hylla_search::MixedRequest {
            scope,
            query: SearchQuery {
                query: args.query,
                ..Default::default()
            },
            k,
            mode,
            now,
        },
        &blend_weights(weights),
        |_| true,
    )
    .await
    .context("mixed search")?;
    let hits: Vec<SearchHitEntry> = answer
        .page
        .items
        .into_iter()
        .map(|ranked| SearchHitEntry {
            id: ranked.hit.id.to_string(),
            kind: ranked.hit.kind.to_string(),
            name: ranked.hit.name.to_string(),
            language: ranked.hit.language.map(|l| l.to_string()),
            score: ranked.hit.score,
            explored: ranked.hit.explored,
            reasons: ranked.reasons,
        })
        .collect();
    Ok(SearchCliReport {
        total_drained: hits.len(),
        hits,
        truncated: answer.page.truncated,
        snapshot: None,
        limited: answer.limited,
    })
}

/// Drives the search against an already-open store (the testable core).
async fn execute(
    storage: &dyn Storage,
    weights: &hylla_config::WeightsConfig,
    args: SearchArgs,
) -> anyhow::Result<SearchCliReport> {
    let scope = match (args.artifact_id, args.branch) {
        // clap's `requires` makes the half-pairs unreachable from argv; the
        // match still handles them so a programmatic caller cannot widen the
        // read by supplying one half.
        (Some(artifact_id), Some(branch)) => Some(Scope::Artifact(
            ArtifactRef::new(artifact_id, branch).context("--artifact-id/--branch")?,
        )),
        _ => None,
    };
    // ABSENT pin = open windows. Not a defaulted HEAD constant applied here:
    // `None` travels to storage, which answers it from `snapshot_end IS NULL`.
    let snapshot = args
        .snapshot
        .map(|n| SnapshotPredicate::At(Snapshot::new(n)));
    let base = SearchQuery {
        query: args.query,
        fields: Vec::new(),
        imports: args.imports.map(Into::into),
        language: None,
        kind: args.kind.map(Into::into),
        scope: scope.clone(),
        snapshot,
        after: None,
        // Every page re-runs the whole match, so a wide page keeps the drain linear.
        page_rows: std::num::NonZeroU32::new(4096),
    };

    let drained = drain(storage, base).await?;
    let total_drained = drained.len();

    // Recency origin for the activation decay: the PIN when one was named, and
    // the scope's head only when none was. A temporal read measured from live
    // HEAD would decay its own rows by distance from a snapshot the caller did
    // not ask about — the same resolution `FeApi::search`/`hylla_search` use.
    let now = match (args.snapshot, scope) {
        (Some(n), _) => Snapshot::new(n),
        (None, Some(scope)) => Snapshot::new(
            storage
                .latest_open_snapshot(&scope)
                .await
                .context("latest snapshot for the activation decay origin")?,
        ),
        (None, None) => Snapshot::new(
            storage
                .graph_head(None)
                .await
                .context("graph_head for the activation decay origin")?
                .max_snapshot,
        ),
    };
    // Cut AFTER the blend: a limit applied per page would keep whichever rows
    // arrived first, not the best-ranked ones.
    let limit = args
        .limit
        .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
        .unwrap_or(usize::MAX);
    let ranked = blend(storage, drained, limit, weights, now).await?;
    let truncated = ranked.len() > limit;
    let hits = ranked
        .into_iter()
        .take(limit)
        .map(|hit| SearchHitEntry {
            id: hit.id.to_string(),
            kind: hit.kind.to_string(),
            name: hit.name.to_string(),
            language: hit.language.map(|l| l.to_string()),
            score: hit.score,
            explored: hit.explored,
            reasons: Vec::new(),
        })
        .collect();

    Ok(SearchCliReport {
        hits,
        total_drained,
        truncated,
        snapshot: args.snapshot,
        limited: None,
    })
}

/// Follows the adapter's own `next_cursor` to exhaustion.
///
/// The loop terminates on the adapter's contract: a truncated page carries a
/// cursor strictly past the rows it returned, and the final page carries none.
/// A page that reports a cursor while returning nothing would otherwise spin,
/// so it ends the drain.
async fn drain(storage: &dyn Storage, base: SearchQuery) -> anyhow::Result<Vec<SearchHit>> {
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let mut query = base.clone();
        query.after = after;
        let page = hylla_search::search(storage, query)
            .await
            .context("keyword search")?;
        let returned = page.items.len();
        out.extend(page.items);
        match page.next_cursor {
            Some(cursor) if returned > 0 => after = Some(cursor),
            _ => return Ok(out),
        }
    }
}

/// Runs the shared ranking pipeline over the WHOLE drained set.
///
/// `hylla_search::search_weighted` ranks one adapter page; a drained read must
/// rank across pages or its ordering would be per-page. Same stages, wider
/// input — and `served` is what the caller's limit will actually show, so the
/// exploration tail sits at the bottom of the served window rather than at the
/// bottom of everything drained.
async fn blend(
    storage: &dyn Storage,
    hits: Vec<SearchHit>,
    served: usize,
    weights: &hylla_config::WeightsConfig,
    now: Snapshot,
) -> anyhow::Result<Vec<SearchHit>> {
    if hits.is_empty() {
        return Ok(hits);
    }
    let ids: Vec<hylla_model::NodeId> = hits.iter().map(|hit| hit.id.clone()).collect();
    let activations = storage
        .activations(&ids)
        .await
        .context("read activations for the rank blend")?;
    let total_retrievals = storage
        .total_retrievals()
        .await
        .context("read the corpus-wide UCB trial count for the rank blend")?;
    let weights = blend_weights(weights);
    let staged = hylla_search::Normalized::from_relevance(
        hits,
        weights.relevance_half_saturation,
        weights.base_scale,
    );
    let blended = hylla_search::blend(staged, &activations, &weights, now);
    Ok(hylla_search::explore(
        blended,
        served,
        &activations,
        total_retrievals,
        &weights,
    ))
}

/// The declared weights as the rank blend reads them.
fn blend_weights(weights: &hylla_config::WeightsConfig) -> hylla_search::BlendWeights {
    hylla_search::BlendWeights {
        veracity_weight: weights.veracity_weight.value,
        activation_weight: weights.activation_weight.value,
        ucb_c: weights.ucb_c.value,
        decay_half_life_snapshots: weights.decay_half_life_snapshots.value,
        decay_floor: weights.decay_floor.value,
        base_scale: weights.base_scale.value,
        relevance_half_saturation: weights.relevance_half_saturation.value,
        explore_tail_fraction: weights.explore_tail_fraction.value,
        retrieve_depth: weights.retrieve_depth.value,
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ChangeSet, Node, NodeCore, NodeIdBuilder, SnapshotWindow};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::cmd::{Cli, Commands};
    use clap::Parser;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/search-cli-fixture", "main").expect("artifact")
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        storage
    }

    /// The shipped defaults alone — the values a real run uses when the operator
    /// declared nothing. No env layer: a `HYLLA_`-prefixed variable in the
    /// runner's environment would otherwise retune the blend under the test.
    fn weights() -> hylla_config::WeightsConfig {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML)
                .expect("shipped defaults parse"),
        );
        hylla_config::resolve_weights_config(&cascade).expect("resolve weights")
    }

    fn node(segment: &str, name: &str, start: Snapshot) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(start),
            enrichment: None,
        }
    }

    async fn write(storage: &SqliteStorage, nodes: Vec<Node>) {
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("apply");
    }

    fn args(query: &str) -> SearchArgs {
        SearchArgs {
            query: query.to_owned(),
            artifact_id: None,
            branch: None,
            kind: None,
            imports: None,
            snapshot: None,
            limit: None,
            mode: SearchModeArg::Keyword,
        }
    }

    /// THE TEMPORAL ORACLE. One identity rewritten at a later snapshot closes
    /// the earlier window. With NO temporal argument the search returns the OPEN
    /// window only — and the positive control pins `--snapshot` at the earlier
    /// band and gets the closed row back, so the absence above is the open-window
    /// rule working rather than the old row having been deleted.
    #[tokio::test]
    async fn a_query_with_no_temporal_argument_returns_only_open_windows() {
        let storage = store().await;
        let first = Snapshot::committed(1).expect("committed 1");
        let second = Snapshot::committed(2).expect("committed 2");
        write(&storage, vec![node("target", "snaptok alphaone", first)]).await;
        write(&storage, vec![node("target", "snaptok bravotwo", second)]).await;

        let names = |snapshot: Option<i64>| {
            let storage = &storage;
            async move {
                let mut a = args("snaptok");
                a.snapshot = snapshot;
                let report = execute(storage, &weights(), a).await.expect("search");
                let mut got: Vec<String> = report.hits.into_iter().map(|h| h.name).collect();
                got.sort();
                got
            }
        };

        assert_eq!(
            names(None).await,
            vec!["snaptok bravotwo"],
            "absence of temporal information IS the request for open windows"
        );
        assert_eq!(
            names(Some(first.value())).await,
            vec!["snaptok alphaone"],
            "positive control: the closed window is still there, and a pin reaches it"
        );
    }

    /// THE DECAY-ORIGIN ORACLE. A pinned read measures activation recency from
    /// the PIN, never from live HEAD. The node is served at snapshot 1 and HEAD
    /// is then carried to 100 by an unrelated write, so the two origins are 99
    /// bands apart and the same row cannot score the same under both: pinned at
    /// 1 its usage is distance-0 fresh, while at HEAD it has decayed. Resolve
    /// `now` from HEAD unconditionally and the two scores collapse to equal.
    #[tokio::test]
    async fn a_pinned_read_decays_from_the_pin_not_from_live_head() {
        let storage = store().await;
        let pin = Snapshot::committed(1).expect("committed 1");
        let head = Snapshot::committed(100).expect("committed 100");
        let served = node("served", "decaytok served", pin);
        let served_id = served.core.id.clone();
        write(&storage, vec![served]).await;
        // Carries graph_head to 100 without matching the query, so the two reads
        // see the identical hit set and differ only in decay origin.
        write(&storage, vec![node("later", "unrelated filler", head)]).await;
        storage
            .record_activation(std::slice::from_ref(&served_id), pin)
            .await
            .expect("record_activation");

        let mut pinned_args = args("decaytok");
        pinned_args.snapshot = Some(pin.value());
        let pinned = execute(&storage, &weights(), pinned_args)
            .await
            .expect("pinned");
        let head_read = execute(&storage, &weights(), args("decaytok"))
            .await
            .expect("head");

        assert_eq!(pinned.hits.len(), 1, "control: the pinned read found it");
        assert_eq!(head_read.hits.len(), 1, "control: so did the HEAD read");
        assert_eq!(pinned.hits[0].id, head_read.hits[0].id, "same row, twice");
        assert!(
            pinned.hits[0].score > head_read.hits[0].score,
            "a pin must decay from the pin: pinned {:?} vs head {:?}",
            pinned.hits[0],
            head_read.hits[0]
        );
    }

    /// More matches than a production page distinguish a complete drain from
    /// a first-page-only result. Explicit limits must report only real cuts.
    #[tokio::test]
    async fn an_explicit_limit_truncates_and_reports_while_the_default_drains() {
        let storage = store().await;
        let start = Snapshot::committed(1).expect("committed 1");
        let nodes: Vec<Node> = (0..4099)
            .rev()
            .map(|i| {
                node(
                    &format!("group{}item{:05}", i % 7, (i * 17) % 4099),
                    &format!("drainword item{i}"),
                    start,
                )
            })
            .collect();
        let expected: std::collections::BTreeSet<_> =
            nodes.iter().map(|node| node.core.id.to_string()).collect();
        assert_eq!(expected.len(), 4099, "fixture identities are unique");
        write(&storage, nodes).await;

        let drained = execute(&storage, &weights(), args("drainword"))
            .await
            .expect("drain");
        assert_eq!(
            drained.hits.len(),
            4099,
            "a limit-less read is cursor-drained past the adapter's page size"
        );
        let actual: std::collections::BTreeSet<_> =
            drained.hits.iter().map(|hit| hit.id.clone()).collect();
        assert_eq!(
            actual, expected,
            "every seeded identity is returned exactly once"
        );
        assert_eq!(drained.total_drained, 4099);
        assert!(
            !drained.truncated,
            "nothing was dropped, so nothing to report"
        );

        let mut limited = args("drainword");
        limited.limit = Some(5);
        let cut = execute(&storage, &weights(), limited)
            .await
            .expect("limited");
        assert_eq!(cut.hits.len(), 5);
        assert_eq!(cut.total_drained, 4099, "the drain still saw every hit");
        assert!(
            cut.truncated,
            "an explicit limit that dropped hits MUST report the truncation"
        );

        // A limit at or above the hit count drops nothing, so it must NOT
        // report a truncation — the flag tracks the cut, not the flag's
        // presence.
        let mut exact = args("drainword");
        exact.limit = Some(4099);
        let whole = execute(&storage, &weights(), exact).await.expect("exact");
        assert_eq!(whole.hits.len(), 4099);
        assert!(!whole.truncated);
    }

    /// THE EXPLORATION ORACLE. An exploration pick is served because the ranker
    /// is EXPLORING, not because it scored, and a caller that cannot tell the
    /// two apart is being capped in the other direction — a row present for a
    /// reason it cannot see. Twelve nodes, eleven warmed hot, `--limit 8`: the
    /// coldest is lifted into the served window past better-scored rows, and the
    /// report must SAY so. The human line owes it too, in `report.rs`.
    #[tokio::test]
    async fn an_exploration_pick_is_marked_on_the_report_and_on_the_human_line() {
        let storage = store().await;
        let start = Snapshot::committed(1).expect("committed 1");
        let nodes: Vec<Node> = (0..12)
            .map(|i| node(&format!("b{i}"), &format!("exploreword item{i}"), start))
            .collect();
        let coldest = nodes[11].core.id.clone();
        let warm: Vec<hylla_model::NodeId> =
            nodes[..11].iter().map(|n| n.core.id.clone()).collect();
        write(&storage, nodes).await;
        for _ in 0..60 {
            storage
                .record_activation(&warm, start)
                .await
                .expect("record_activation");
        }

        let mut limited = args("exploreword");
        limited.limit = Some(8);
        let report = execute(&storage, &weights(), limited)
            .await
            .expect("search");

        assert_eq!(
            report.hits.len(),
            8,
            "control: the caller's limit is served"
        );
        let lifted: Vec<&SearchHitEntry> = report
            .hits
            .iter()
            .filter(|hit| hit.explored == Some(true))
            .collect();
        assert_eq!(
            lifted.len(),
            1,
            "exactly the lifted row carries the mark: {:?}",
            report.hits
        );
        assert_eq!(lifted[0].id, coldest.to_string());
    }

    /// THE BLEND ORACLE. `veracity_weight` is 1.0 in the shipped defaults, so
    /// `g = veracity` gates the whole blended score: a retracted node collapses
    /// to exactly 0.0 and stable-sorts below the clean one. The raw adapter score
    /// this surface would report WITHOUT the blend is strictly positive, so the
    /// assertion discriminates — drop the `blend` call and the retracted node
    /// keeps a non-zero score.
    #[tokio::test]
    async fn a_retracted_node_is_suppressed_by_the_rank_blend() {
        let storage = store().await;
        let start = Snapshot::committed(1).expect("committed 1");
        let mut clean = node("clean", "blendtok clean", start);
        clean.core.veracity = Some(1.0);
        let mut retracted = node("retracted", "blendtok retracted", start);
        retracted.core.veracity = Some(0.0);
        write(&storage, vec![clean, retracted]).await;

        let report = execute(&storage, &weights(), args("blendtok"))
            .await
            .expect("search");
        assert_eq!(report.hits.len(), 2, "control: both rows matched");
        assert_eq!(
            report.hits[1].name, "blendtok retracted",
            "the retracted node must rank last: {:?}",
            report.hits
        );
        assert_eq!(
            report.hits[1].score, 0.0,
            "veracity 0 gates the WHOLE blended score to zero"
        );
        assert!(
            report.hits[0].score > 0.0,
            "and the clean node keeps a positive score: {:?}",
            report.hits
        );
    }

    /// The artifact scope reaches storage: a hit in another artifact is excluded
    /// rather than reordered.
    #[tokio::test]
    async fn an_artifact_scope_excludes_another_artifacts_hit() {
        let storage = store().await;
        let start = Snapshot::committed(1).expect("committed 1");
        write(&storage, vec![node("mine", "scopetok mine", start)]).await;
        let other = ArtifactRef::new("github.com/hylla-io/other", "main").expect("other");
        let mut foreign = node("theirs", "scopetok theirs", start);
        foreign.core.id = NodeIdBuilder::new(&other).segment("theirs").build();
        foreign.core.scope = Scope::Artifact(other.clone());
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(other),
                evict_file_paths: Vec::new(),
                nodes: vec![foreign],
                edges: Vec::new(),
            })
            .await
            .expect("apply foreign");

        let unscoped = execute(&storage, &weights(), args("scopetok"))
            .await
            .expect("unscoped");
        assert_eq!(
            unscoped.hits.len(),
            2,
            "control: both artifacts are present"
        );

        let mut scoped = args("scopetok");
        scoped.artifact_id = Some(artifact().artifact_id.to_string());
        scoped.branch = Some(artifact().branch.to_string());
        let report = execute(&storage, &weights(), scoped).await.expect("scoped");
        assert_eq!(report.hits.len(), 1);
        assert_eq!(report.hits[0].name, "scopetok mine");
    }

    /// Through the REAL command tree, and `--branch` alone is a clap refusal:
    /// half an identity key would silently widen the read to every branch.
    #[test]
    fn parses_search_through_the_real_command_tree() {
        let cli = Cli::parse_from([
            "hylla",
            "--json",
            "search",
            "apply",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--kind",
            "code.Function",
            "--snapshot",
            "7",
            "--limit",
            "3",
        ]);
        assert!(cli.json);
        match cli.command {
            Commands::Search(args) => {
                assert_eq!(args.query, "apply");
                assert_eq!(args.artifact_id.as_deref(), Some("github.com/me/foo"));
                assert_eq!(args.branch.as_deref(), Some("main"));
                assert_eq!(args.kind.as_deref(), Some("code.Function"));
                assert_eq!(args.snapshot, Some(7));
                assert_eq!(args.limit, Some(3));
            }
            other => panic!("expected Search, got {other:?}"),
        }

        // No temporal flag is the LATEST request: there is nothing to type.
        match Cli::parse_from(["hylla", "search", "apply"]).command {
            Commands::Search(args) => assert_eq!(args.snapshot, None),
            other => panic!("expected Search, got {other:?}"),
        }

        for argv in [
            vec!["hylla", "search", "q", "--branch", "main"],
            vec!["hylla", "search", "q", "--artifact-id", "a"],
        ] {
            let err = Cli::try_parse_from(argv).expect_err("half a scope must be refused");
            assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        }
    }

    /// `--mode mixed` parses through the real command tree; keyword is the
    /// default.
    #[test]
    fn parses_the_mixed_mode_and_defaults_to_keyword() {
        let mode = |argv: &[&str]| match Cli::parse_from(argv).command {
            Commands::Search(args) => args.mode,
            other => panic!("expected Search, got {other:?}"),
        };
        assert_eq!(mode(&["hylla", "search", "q"]), SearchModeArg::Keyword);
        assert_eq!(
            mode(&["hylla", "search", "q", "--mode", "mixed"]),
            SearchModeArg::Mixed
        );
        assert!(Cli::try_parse_from(["hylla", "search", "q", "--mode", "vector"]).is_err());
    }

    /// A route with no model: the meaning half cannot run.
    type NoCall = fn(String) -> std::future::Ready<Result<Vec<Vec<f32>>, String>>;

    fn no_route() -> hylla_search::ModelRoute<NoCall> {
        hylla_search::ModelRoute::new(Err("no content-embedding declaration".to_owned()))
    }

    fn mixed_args(query: &str) -> SearchArgs {
        SearchArgs {
            artifact_id: Some(artifact().artifact_id.to_string()),
            branch: Some(artifact().branch.to_string()),
            limit: Some(5),
            mode: SearchModeArg::Mixed,
            ..args(query)
        }
    }

    /// A mixed search whose meaning half cannot run answers with the keyword
    /// hits, marked limited with the kind of the cause, on the report and its
    /// JSON: a store with vectors and no route, and a store with no vectors.
    #[tokio::test]
    async fn a_mixed_search_that_cannot_run_its_meaning_half_answers_keyword_hits_marked_limited() {
        let with_vectors = SqliteStorage::open_in_memory().await.expect("open");
        with_vectors
            .configure_embedding_dim(std::num::NonZeroU32::new(4).unwrap())
            .expect("vector width");
        with_vectors.ensure_schema().await.expect("ensure_schema");
        with_vectors
            .ensure_search_schema()
            .await
            .expect("ensure_search_schema");
        let start = Snapshot::committed(1).expect("committed 1");
        for (case, storage, kind) in [
            (
                "no route",
                with_vectors,
                hylla_search::LimitedKind::DeclarationBroken,
            ),
            (
                "no vectors",
                store().await,
                hylla_search::LimitedKind::NoVectors,
            ),
        ] {
            write(&storage, vec![node("mixed", "mixedtok one", start)]).await;
            let report = execute_mixed(
                &storage,
                &weights(),
                &no_route(),
                hylla_model::VectorSearchMode::Exact,
                mixed_args("mixedtok"),
            )
            .await
            .unwrap_or_else(|err| panic!("{case}: never refused: {err:#}"));
            let names: Vec<&str> = report.hits.iter().map(|hit| hit.name.as_str()).collect();
            assert_eq!(names, vec!["mixedtok one"], "{case}");
            assert!(
                report.hits[0]
                    .reasons
                    .iter()
                    .all(|reason| reason.via == hylla_search::MatchVia::Keyword),
                "{case}: {:?}",
                report.hits
            );
            let limited = report.limited.as_ref().expect("limited");
            assert_eq!(limited.kind, kind, "{case}");
            let json = serde_json::to_value(&report).expect("json");
            assert_eq!(json["limited"]["kind"], kind.as_str(), "{case}: {json}");
        }
    }

    /// Mixed mode refuses what it cannot carry, saying what to change: no
    /// `--limit`, no artifact, a pin or a filter.
    #[tokio::test]
    async fn the_mixed_mode_refuses_what_it_cannot_carry() {
        let storage = store().await;
        type Case = (&'static str, fn(&mut SearchArgs), &'static str);
        let cases: [Case; 4] = [
            ("no limit", |a| a.limit = None, "--limit"),
            (
                "no artifact",
                |a| {
                    a.artifact_id = None;
                    a.branch = None;
                },
                "--artifact-id",
            ),
            ("a pin", |a| a.snapshot = Some(1), "--snapshot"),
            (
                "a kind",
                |a| a.kind = Some("code.Function".into()),
                "--kind",
            ),
        ];
        for (case, mutate, needle) in cases {
            let mut args = mixed_args("q");
            mutate(&mut args);
            let err = execute_mixed(
                &storage,
                &weights(),
                &no_route(),
                hylla_model::VectorSearchMode::Exact,
                args,
            )
            .await
            .expect_err(case);
            assert!(format!("{err:#}").contains(needle), "{case}: {err:#}");
        }
    }

    /// A zero `--limit` is a degenerate cap, refused rather than answered with
    /// an empty result set.
    #[test]
    fn a_zero_limit_is_rejected() {
        let err = Cli::try_parse_from(["hylla", "search", "q", "--limit", "0"])
            .expect_err("zero must be refused");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
        assert!(Cli::try_parse_from(["hylla", "search", "q", "--limit", "1"]).is_ok());
    }
}
