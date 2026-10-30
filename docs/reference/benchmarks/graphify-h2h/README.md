# Graphify vs Hylla head-to-head (FD-B2)

Same questions over this repo, answered by `graphify query` and by Hylla `hylla_search`
(keyword and vector), scored against a checked-in file key. Harness:
`crates/hylla-bench/src/headtohead.rs` (projection, scoring, table) and
`crates/hylla-bench/src/headtohead/exec.rs` (driving both systems); binary `hylla-h2h`.

The key is here. The recorded runs (`runs/`, with their `raw/` captures) and the old
`hylla-embed.toml` are in `docs/evidence/benchmarks/graphify-h2h/` at commit 54510fe6e.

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
- **Depth = distinct FILES after projection, for every arm.** Several Hylla nodes share a
  file, so a node count would hand Hylla fewer ranked files than graphify.
  `hylla-keyword`: `hylla_search` with no `mode`, cursor pages followed until `depth`
  distinct files or the cursor ends (a non-advancing cursor is an error).
  `hylla-vector`: `mode: {k}` starting at `k = depth`, `k` doubled and re-asked until the
  answer holds `depth` distinct files or the index returns fewer than `k` (exhausted). Both
  keep the first `depth` files. Exhaustion short of depth and any grown `k` are printed as
  `NOTE` lines in `table.md`, and each query's `raw/<arm>/<qid>.json` holds the fill record
  (`requests`, final `k`, `exhausted`) beside every raw page. Graphify queries printing
  fewer than `depth` files under the budget get the same `NOTE`. Both Hylla arms pin
  `version_pin: @LATEST`, `reinforce: false` (no activation feedback between queries).
  Harness logic: `fill_keyword` / `fill_vector` in `headtohead.rs`, unit-tested on a
  fixture where three nodes share one file.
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
  --queries docs/reference/benchmarks/graphify-h2h/key/queries.tsv \
  --qrels docs/reference/benchmarks/graphify-h2h/key/qrels.txt \
  --repo <git repo holding the graph commit> --graph <graphify-out/graph.json> \
  --graphify-bin <graphify> --graphify-budget 2000 --depth 10 \
  --metrics recall@1,recall@5,recall@10,mrr@10,ndcg@10 \
  --run-dir docs/reference/benchmarks/graphify-h2h/runs/<name> \
  --work-dir <lane>/.hylla/h2h-work/<name> \
  --step-timeout-secs 120 --ingest-timeout-secs 3600 \
  --hylla-bin <dir>/debug/hylla --hylla-embed-config <your embed declaration .toml> \
  --artifact-id hylla-io/hylla
```

Exit is non-zero when any arm is BLOCKED; the run directory and table are still written.

## Run 2026-09-19-c4b3091f

Tree = graph `built_at_commit` `c4b3091f06d30e2a70bb014a559263e854154174` (includes the
empty-name / reject-before-spend ingest fix). Same route file, same Reproduce block
(`--repo` = the `cas-wt-fd-b2run` lane, `--graph main/graphify-out/graph.json`). Work/data dir
`hylla-fd-b2-data/2026-09-19-c4b3091f` under the declared build scratch root. PATH held `rust-analyzer`,
`gopls`, `pyright-langserver`, `typescript-language-server`, and TypeScript 7 `tsc`.

| arm | status | recall@1 | recall@5 | recall@10 | mrr@10 | ndcg@10 |
|---|---|---|---|---|---|---|
| graphify | scored | 0.5000 | 0.6000 | 0.7000 | 0.5421 | 0.5788 |
| hylla-keyword | BLOCKED | — | — | — | — | — |
| hylla-vector | BLOCKED | — | — | — | — | — |

**Hylla arms BLOCKED by a NEW, earlier refusal: the TypeScript/JavaScript language server.**
Ingest now refuses before any embedding spend (`raw/hylla/ingest.stderr`): `ingest refused:
language server(s) not ready` — for each of `javascript`, `tsx`, `typescript`, the declared
server `typescript-language-server` did not complete `initialize` (declared
`initialize_timeout_ms = 30000`): `Could not find a valid TypeScript installation. Please
ensure that the "typescript" dependency is installed in the workspace or that a valid
`tsserver.path` is specified.` typescript-language-server resolves tsserver from
`initializationOptions.tsserver.path`, then the workspace's `node_modules/typescript/lib`,
then a fallback path, then its bundled copy (Context7
`/typescript-language-server/typescript-language-server`, `src/lsp-server.ts`
`findTypescriptVersion`); the `git archive` tree has no `node_modules`, and none of the other
sources resolved. The refusal is the product behaving as declared (fail loud when a server is
absent). The earlier empty-name apply failure is no longer the first stop; whether it is gone
end to end is unmeasured until TS/JS ingest runs. Unblocking is the TS7 unit (registry entry
moves off `typescript-language-server`), not this harness.

**Graphify, measured a third time, drifted slightly** because the graph was rebuilt at a
newer commit: S03 moved 4 → 5 (mrr@10 0.5446 → 0.5421, ndcg@10 0.5810 → 0.5788); S10's
file now appears at rank 16, outside depth. Lexical 9/9 in top 10 (8 at rank 1, L08 at 6);
semantic 5/11 (S02 3, S03 5, S07 7, S08 1, S09 1). Graphify still wins outright on exact
identifiers and still misses 6 of 11 behaviour-described queries.

## Run 2026-09-19-8b3fb8ce

Tree = graph `built_at_commit` `8b3fb8ceeafb9c0708530d15f55041324eefc575`; every key
definition re-verified there with the `git grep` above (same files, same lines). Route:
`hylla-embed.toml` (see above) — `openrouter/openai/text-embedding-3-small`, 1536
dims, `fallback_policy = "reject"`, key variable NAME `OPENROUTER_API_KEY`, exact vector
search. Work/data dir `/private/tmp/hylla-fd-b2-data/2026-09-19-8b3fb8ce` (never the app
data dir). Command: the Reproduce block with `--repo main/`, `--graph
main/graphify-out/graph.json`, `--hylla-embed-config
docs/evidence/benchmarks/graphify-h2h/hylla-embed.toml` (that file is in git history at commit
54510fe6e).

| arm | status | recall@1 | recall@5 | recall@10 | mrr@10 | ndcg@10 |
|---|---|---|---|---|---|---|
| graphify | scored | 0.5000 | 0.6000 | 0.7000 | 0.5446 | 0.5810 |
| hylla-keyword | BLOCKED | — | — | — | — | — |
| hylla-vector | BLOCKED | — | — | — | — | — |

**Hylla arms BLOCKED by an ingest defect, not by the harness or the route.** The route
worked: `hylla ingest repo --mode embeddings` embedded the whole tree through OpenRouter
(62 sub-requests under the 200000-token batch budget, `raw/hylla/ingest.stderr`), then
failed at apply with ZERO writes:
`apply ingest checkpoint candidate: changeset failed validation, no writes performed:
changeset node invalid: node name must not be empty` (`raw/hylla/ingest.stdout`). The check
is `NodeCore::validate` (`crates/hylla-model/src/node.rs:516`); the error does not name the
offending node or file, so the producer is not identified. `rg` finds no empty Markdown
ATX heading in the tree. The same stderr also reports 208 inputs over the model's
8191-token cap at preflight (up to 281467 tokens) under `fallback_policy = "reject"`, and
ingest still proceeded to apply rather than failing there. Both are ingest findings for the
orchestrator; the head-to-head cannot score Hylla until a whole-repo embedding ingest
publishes.

**Graphify, measured again, identical to the prior run.** Lexical: 9/9 in top 10 (8 at
rank 1, L08 at 6). Semantic: 5/11 (S02 3, S03 4, S07 7, S08 1, S09 1); S01, S04, S05, S06,
S10, S11 missed. Graphify printed fewer than 10 files under `--budget 2000` for L02 (9),
L05 (1), L06 (4), L09 (9) — all four already rank the answer first, so the short lists cost
nothing here. **Where graphify wins honestly: exact identifiers.** Its start-node match on
a symbol name puts the defining file at rank 1 for 8 of 9 lexical queries; that is the bar
the Hylla keyword arm must match. Its weakness is behaviour-described queries (6 of 11
missed), which is the axis the Hylla vector arm exists for — still unmeasured.

## Run 2026-09-19-39972155

`runs/2026-09-19-39972155/` (under the evidence path above, at commit 54510fe6e): `manifest.json` (commit, graph sha256, graphify 0.9.55, hylla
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
