# Graphify vs Hylla head-to-head (FD-B2)

Same questions over this repo, answered by `graphify query` and by Hylla `hylla_search`
(keyword and vector), scored against a checked-in file key. Harness:
`crates/hylla-bench/src/headtohead.rs` (projection, scoring, table) and
`crates/hylla-bench/src/headtohead/exec.rs` (driving both systems); binary `hylla-h2h`.

## Method

- **Tree.** The graphify graph's own `built_at_commit` pins the tree. Hylla ingests a
  `git archive` of that exact commit into a fresh `--work-dir` (its data dir lives there,
  never the platform app data dir). The key is refused if it judges a file absent from
  `git ls-tree -r <commit>`.
- **Unit judged: the file.** Graphify prints nodes with `src=<file>`; Hylla returns
  path-derived ids `<artifact>@<branch>/<file>/<slug…>`. Both are projected to
  repo-relative files: graphify's `src`, Hylla's longest id segment-prefix that is a file of
  the tree. Ranked list = distinct files in first-occurrence order. Hits naming no tracked
  file (graphify type nodes with empty `src=`, untracked docs) are dropped from the ranking
  and counted per query as `unresolved` in `results.json`.
- **Graphify ranking** = the order `graphify query` prints `NODE` lines, at a declared
  `--budget` (tokens; graphify truncates the node list past it).
- **Hylla arms.** `hylla-keyword`: `hylla_search` with no `mode`, pages followed until
  `depth` ids or no cursor. `hylla-vector`: `mode: {k: depth}`. Both pin
  `version_pin: @LATEST`, `reinforce: false` (no activation feedback between queries).
  Ingest: `hylla ingest repo --mode embeddings`. The embedding route comes ONLY from the
  TOML passed as `--hylla-embed-config`; the harness supplies none.
- **Metrics.** trec_eval conventions from B1 (`crates/hylla-bench/src/metrics.rs`), at
  depth 10: recall@1, recall@5, recall@10, mrr@10, ndcg@10. One relevant file per query,
  grade 1.
- **Key.** `key/queries.tsv`, `key/qrels.txt`. `L*` = lexical (names the symbol).
  `S*` = semantic (describes behaviour, not the identifier).

## Verifying the key by hand

Every expected file holds the definition. At the pinned commit:

```
git grep -n -e "pub struct BoundedEmbedder" -e "pub struct NodeIdBuilder" \
  -e "pub fn resolve_content_embedding_runtime" -e "pub enum VectorRefusal" \
  -e "pub struct EnrichmentUnavailable" -e "fn fts5_phrase" -e "pub fn parse_semver" \
  -e "fn nfc" -e "pub(crate) fn score" -e "pub async fn shortest_path_bounded" \
  39972155f9f2af11d3dfa2fe1eff4252620bc7d2
git grep -n -e "fn signal_group" 39972155f9f2af11d3dfa2fe1eff4252620bc7d2 -- crates/hylla-harness/src/spawn.rs
git grep -n -e "env::var" 39972155f9f2af11d3dfa2fe1eff4252620bc7d2 -- xtask/src/env_guard.rs
```

| qid | expected file | definition |
|---|---|---|
| L01, S01 | crates/hylla-llm/src/bounded.rs | `pub struct BoundedEmbedder` :22 |
| L02, S02 | crates/hylla-model/src/ids.rs | `pub struct NodeIdBuilder` :44 |
| L03, S03 | crates/hylla-ingest/src/content_runtime.rs | `pub fn resolve_content_embedding_runtime` :305 |
| L04, S04 | crates/hylla-mcp/src/tools/search.rs | `pub enum VectorRefusal` :275 |
| L05, S05 | crates/hylla-cli/src/cmd/ingest.rs | `pub struct EnrichmentUnavailable` :196 |
| L06, S06 | crates/hylla-storage-libsql/src/search.rs | `fn fts5_phrase` :476 |
| L07, S07 | crates/hylla-model/src/release.rs | `pub fn parse_semver` :153 |
| L08, S08 | crates/hylla-harness/src/spawn.rs | `fn signal_group` :753 (`killpg(2)`) |
| S09 | crates/hylla-settings/src/trust.rs | `fn nfc` :798 |
| S10 | crates/hylla-bench/src/metrics.rs | `pub(crate) fn score` :45 |
| S11 | xtask/src/env_guard.rs | env-guard gate, module doc :1 |
| L09 | crates/hylla-search/src/analytics/shortest_path.rs | `pub async fn shortest_path_bounded` :107 |

## Reproduce

```
CARGO_TARGET_DIR=<dir> cargo build --locked -p hylla-cli --bin hylla -p hylla-bench --bin hylla-h2h
<dir>/debug/hylla-h2h --name <name> \
  --queries docs/evidence/benchmarks/graphify-h2h/key/queries.tsv \
  --qrels docs/evidence/benchmarks/graphify-h2h/key/qrels.txt \
  --repo <git repo holding the graph commit> --graph <graphify-out/graph.json> \
  --graphify-bin <graphify> --graphify-budget 2000 --depth 10 \
  --metrics recall@1,recall@5,recall@10,mrr@10,ndcg@10 \
  --run-dir docs/evidence/benchmarks/graphify-h2h/runs/<name> \
  --work-dir <lane>/.hylla/h2h-work/<name> \
  --step-timeout-secs 120 --ingest-timeout-secs 3600 \
  --hylla-bin <dir>/debug/hylla --hylla-embed-config <your embed declaration .toml> \
  --artifact-id hylla-io/hylla
```

Exit is non-zero when any arm is BLOCKED; the run directory and table are still written.

## Run 2026-09-19-39972155

`runs/2026-09-19-39972155/`: `manifest.json` (commit, graph sha256, graphify 0.9.55, hylla
bin sha256, key hashes, hardware), `raw/graphify/<qid>.stdout` (every raw answer),
`results.json` (projected rankings, unresolved counts, per-query scores), `table.md`.

| arm | status | recall@1 | recall@5 | recall@10 | mrr@10 | ndcg@10 |
|---|---|---|---|---|---|---|
| graphify | scored | 0.5000 | 0.6000 | 0.7000 | 0.5446 | 0.5810 |
| hylla-keyword | BLOCKED | — | — | — | — | — |
| hylla-vector | BLOCKED | — | — | — | — | — |

**Hylla arms BLOCKED: no embedding route declared.** No `--hylla-embed-config` was given
and none exists to give: the environment declares no `HYLLA_MODELS__EMBED_CONTENT__*`
variable and no `models.embed_content` TOML exists in the lane or `main/`. B1 declares
model ids for its manifest only (`crates/hylla-bench/src/declaration.rs` `models`); it
embeds nothing and so carries no route to reuse. Keyword search cannot run without the
ingest either: `hylla ingest repo --mode structural` refuses a tree with embeddable content.

**Graphify, measured.** 9 of 9 lexical queries ranked the file in the top 10 (8 at rank 1,
L08 at rank 6); 5 of 11 semantic queries did (S02 3, S03 4, S07 7, S08 1, S09 1), 6 missed
entirely (S01, S04, S05, S06, S10, S11). Graphify wins outright on exact identifiers: its
start-node match on a symbol name puts the defining file first. Its semantic misses are
reached by word overlap with unrelated labels (S10 returned `Benchmark`, `list`,
`RankedPair`, `recallExpansion()` — `raw/graphify/S10.stdout`). This is the baseline the
Hylla vector arm must beat on `S*` and match on `L*`; no Hylla number exists yet.

Caveat: the graph was built from `main/`'s working tree, which holds untracked files
(e.g. `docs/evidence/PB-TOOLS/`). Those nodes resolve to no tracked file and count as
unresolved, not as ranked misses.
