> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# D5 — graphify vs Hylla bake-off (LESSONS §3 scorecard)

> **Historical evidence only — not current parity proof (2026-07-26 correction).**
> This run compared a stale 302-node planning-doc Graphify graph with a different old
> 95,820-node Hylla dogfood database, so its unqualified winner/loser conclusions cannot
> establish current same-corpus parity. The three recorded defects were corrected:
> multi-word FTS uses OR phrases; MCP search accepts and threads pagination cursors; and
> default god-node ranking excludes structural/data carriers. The paired skiplist excludes
> `graphify-out`/`.hylla` generated-state noise, though the historical `.icns` extension
> itself is not skiplisted. Material current gaps remain: production search is not actually
> hybrid, the search token-budget helper is not wired to `hylla_search`/MCP, community
> summaries return slugs, graph navigation lacks a raw breadth/work bound, and there is no
> tracked executable current bake-off.
> Preserve the raw observations below as dated evidence. The acceptance replacement is a
> blind, machine-recorded Graphify-vs-Hylla run over the same source bytes and fresh G12
> corpus, with frozen questions/anchors/forbidden noise, exact tool parameters and budgets,
> raw JSON, version and corpus identities, and explicit truncation/latency/result counts.

Ran 2026-07-07 against:
- **graphify** (`mcp__graphify__*`) over `graphify-out/graph.json` in this repo — per `CLAUDE.md`,
  this is the **docs-era graph** (planning docs, personas, dependency digests), NOT the live Rust
  tree, and it is stale.
- **hylla** (`hylla serve` over stdio JSON-RPC, driven by a hand-rolled `.hylla/tmp/drive.py`
  script cribbing the handshake from `crates/hylla-cli/tests/lagom_compat.rs`) over
  `.hylla/dogfood.db` (libsql), artifact `hylla-repo@main`, populated in a prior dogfood unit (D1)
  by ingesting this repo. `hylla_graph_stats` (no scope filter): 95,820 nodes / 33,193 edges.

Both sides were asked the same 7 real code-understanding questions. Every claim below is backed by
an actual tool call and its literal output (quoted or paraphrased from the raw JSON).

## Q1 — "How does hylla entry work? What does the CLI serve command do?"

**graphify** (`query_graph`, bfs depth 3): returned 13 nodes, ALL of them planning-doc / config
nodes — `cli-config subsystem verdict`, `hylla-config crate: sole env/file reader...`,
`Typed Report trait per command`, `.mcp.json` env-var nodes (`HYLLA_DEBRIEFS_DIR`,
`HYLLA_EMBED_MODEL`, etc.), and `xtask/src/main.rs::have_cargo_subcommand()`. **Zero** actual
`hylla-cli` source nodes. This is architecture *commentary*, not the entry point.

**hylla** (`hylla_search query="serve"`): first page (20 of more, `truncated:true`) surfaced the
real things — `crates/hylla-cli/src/cmd/mod.rs::Commands::Serve` (enum variant, score 111.4),
`crates/hylla-cli/src/cmd/mod.rs::serve` (mod declaration), `crates/hylla-cli/src/cmd/serve.rs`
(the file, score 3.6), `crates/hylla-mcp/src/lib.rs::serve_stdio` (score 9.7), plus the two lagom
compat tests. **Hylla wins this one decisively** — it's grounded in the actual entry-point code;
graphify only has secondhand doc commentary about it.

## Q2 — "What implements the Storage trait?"

**graphify** (`query_graph`): 11 nodes, all `docs/RUST_REWRITE_EVALUATION.md` /
`CLAUDE.md`/`SPEC.md` planning nodes (`storage-model subsystem verdict`, `One storage trait, two
adapters day-one`, `Single atomic apply(ChangeSet) write primitive`...). No code, obviously — no
trait, no impls, no adapter crate names.

**hylla** (`hylla_search query="Storage trait apply ChangeSet"` — the natural-language phrasing):
**`{"items":[],"truncated":false,"next_cursor":null}`** — completely empty. Falling back to
single-word queries (`"Storage"`) surfaced only `use_declaration`/`ImportTarget` nodes
(`hylla_storage::Storage` imported in `app/src-tauri/src/lib.rs`, `hylla-checks/src/topology.rs`,
etc.) — never the trait *definition* itself, and a 2-word query `"trait Storage"` also returned
`items:[]`. **This is a real relevance gap**: multi-word free-text queries in `hylla_search`
return empty far too easily (looks like an AND-of-exact-tokens match against a narrow field set,
not fuzzy/ranked full-text), so an agent has to already know to search a single bare identifier to
get anywhere. `hylla_imports_find(import_name="hylla_storage::Storage")` (the dedicated reverse
import-lookup facet) DID work well and cleanly listed every file importing the trait (11 files,
all `code.File` nodes, score 1.0) — that's a hylla-only capability graphify has no equivalent of.
Net: **draws** — graphify gives zero code signal, hylla gives real-but-incomplete signal (imports
yes, definition site no) plus a search-relevance bug worth fixing.

## Q3 — "What are the god nodes / core abstractions?"

**graphify** (`god_nodes top_n=10`): clean and on-topic for a docs graph — `SPEC.md` (43 edges),
`CLAUDE.md` (31), `AGENTS.md` (21), `README.md` (19), agent personas, `docs/RUST_REWRITE_EVALUATION.md`.
Exactly what you'd want if the question is "what governs this project."

**hylla** (`hylla_god_nodes limit=10`, no scope filter): **all 10 results are noise** —
`graphify-out/graph.json` parsed as generic JSON AST nodes (`links` out_degree 5169, `nodes`
out_degree 3260), `graphify-out/cache/semantic/*.json` cache blobs (out_degree 632/592/549/414),
`app/src-tauri/icons/icon.icns` (out_degree 463 — a binary icon file!) and other
config/blob artifacts. **Zero real Rust abstractions**
(no `Storage` trait, no `HyllaServer`, no CLI `Commands` enum) make the top 10. Verified via
`hylla_graph_stats`: `code.pair` (generic JSON key-value nodes) is the single largest node kind at
17,762, and `registry.SlotAnchor` (a positional-locator shadow node minted per real node) is
63,054 — over 65% of the entire 95,820-node graph is these two non-architectural kinds. **Hylla
loses this category badly**: the ingest treats large tracked JSON blobs (graphify's own
`graph.json`/cache files, which ARE checked into git — confirmed:
`git check-ignore` on `graphify-out/graph.json` matched nothing, only `.graphify_python` /
`.graphify_root` / `.graphify_uncached.txt` are gitignored) and even a binary `.icns` file as
generic tree-sitter/JSON structural nodes with synthetic out-degree, and `hylla_god_nodes` has no
way to exclude by kind or path glob — so the "core abstractions" question is unanswerable through
this tool on this corpus without already knowing which crate to look in.

## Q4 — "How are concepts joined across artifacts?" (the killer feature)

**graphify** (`query_graph`): returned 4 nodes, all doc nodes describing the *design* of the
feature (`Agent-driven enrichment tool trio`, `Model tiering belief`, `LSP TextEdit/WorkspaceEdit`)
— again, describes the plan, not an instance of it firing.

**hylla** (`hylla_community`, no filter): returned 26 communities — but every single one is a
physics-paper concept (`entanglement`, `willmore-energy`, `clifford-torus-cmc-tori`,
`monodromy`...) with members drawn ONLY from `paper-quant-ph-0702225@main/fixtures/papers/*.pdf`
and `paper-1708.00887@main/fixtures/papers/*.pdf` — the two arXiv PDF fixtures. **Zero concepts
tie back to any Rust code node.** Cross-checked against `hylla_graph_stats`:
`concept.Concept: 26` total, `expresses` edges: 27 — i.e. every concept node in this corpus came
from the PDF-fixture enrichment pass, and the flagship cross-domain code⇄paper join has **never
actually been exercised on this repo's own Rust code** in this dogfood corpus. This isn't a bug in
`hylla_community` itself (it faithfully reports what's there), but it means Q4 can't be answered
as "code ⇄ paper analogy" today — there is no code-side concept data to join against. This is a
corpus/enrichment-coverage gap for the dogfood unit, not necessarily a code defect — flagging per
the ground rules rather than guessing at a root cause in `hylla-concept`/`hylla-enrich`.

## Q5 — Path from CLI serve to storage apply

**graphify** (`shortest_path source="hylla serve" target="storage apply"`): **no path found** —
honest null result (the two label-matched anchor nodes it picked, `hylla` and the storage-model
verdict doc-node, aren't connected in the doc graph either).

**hylla** (`hylla_shortest_path`): required exact node IDs (schema has no free-text/label
resolution — `from`/`to` must be exact ids as returned by `hylla_search`/`hylla_graph_nav`, unlike
graphify's fuzzy `source`/`target` label match). Between
`.../hylla-cli/src/cmd/mod.rs/serve` (the `serve` mod declaration) and
`hylla-repo@main/import:hylla_storage::Storage` (the import-target node): **`{"path":null}`** —
also an honest null (there's no direct `imports`/`contains` edge chain between a CLI mod
declaration and an import-target node three crates away in this schema; the graph only carries
`contains`/`imports`/`expresses` edge kinds per `hylla_graph_stats`, no `calls` edges despite
`hylla_debrief_list` advertising a `trace-calls` recipe — worth flagging that `calls` edges may not
be populated yet for Rust). **Draw on outcome (both honest nulls)**, but hylla's requirement for
exact-id `from`/`to` (no fuzzy label resolution) is real usability friction relative to graphify's
free-text `source`/`target`.

## Bonus — `hylla_graph_nav` (structural browse; no graphify equivalent)

`hylla_graph_nav(start=".../hylla-mcp/src/lib.rs", max_hops=2)` returned 70 nodes: the file, its
`HyllaServer` struct + both impl blocks, its `scope`/`storage` fields, the `ServeStdioError` enum
and both variants, every `mod` child (`tools`, `error`, `filter`, `registry`, `scope`, `tests`,
`view`), every `use_declaration`/`ImportTarget`, and every test function under `tests`. This is a
genuinely useful decl-level structural map of a file — a category graphify's docs graph has no
counterpart for. Caveat: the response is a flat `visited: [{id, kind}]` list with **no edge
data** — relationships between the listed nodes (e.g. which `impl_item` belongs to which
`struct_item`) are only recoverable by parsing the dotted ID strings, not from an explicit edge
list the way graphify's `query_graph` prints `NODE`/`EDGE` lines. Also confirmed via
`hylla_node_full` on two different node kinds (`code.File`, `code.function_item`): **`content` is
always `null`** — the tool returns id/kind/name/locator (file_path + byte/line range) but never
inlines source text, so an agent must always follow up with a separate file `Read` at the given
`locator` to see the actual code.

## Bug found: `hylla_search` pagination cursor is unusable

`hylla_search` responses report `"truncated":true,"next_cursor":"search-offset:20"` (e.g. querying
`"serve"` or `"Storage"`, 20-item pages), but the tool's `inputSchema` (dumped via `tools/list`)
has **no `cursor` parameter at all** — only `query`, `fields`, `imports`, `language`,
`artifact_id`, `branch`. Passing `cursor` as an extra argument anyway
(`{"query":"Storage","cursor":"search-offset:20"}`) silently returns the **identical first page**
— confirmed byte-for-byte against the request without the cursor. Per SPEC §1.1.22 ("NO SILENT
CAPS... any truncation is explicit and reported") the truncation IS honestly reported, but there is
currently no way to actually drain past page 1 through the MCP surface, which defeats the
"cursor-drained by default" reads promise in `CLAUDE.md`. **Suspected location:**
`crates/hylla-mcp/src/tools/search.rs` (tool param struct) and/or `crates/hylla-search/src/keyword.rs`
(the search adapter that produces `next_cursor`) — the wiring between the two looks incomplete.
Not patched (dogfood run, read-only per ground rules) — filing here as a product bug for a build
unit to fix.

## Scorecard

| Category | graphify | hylla | Winner |
|---|---|---|---|
| Free-text query relevance | Doc-only, no code signal, phrase-tolerant | Real code hits, but multi-word queries return empty (`items:[]`) too easily | graphify for coverage-of-topic on docs; hylla for code-grounding when the query happens to hit — net **draw, both flawed** |
| Path-finding | Fuzzy label match; honest null on doc-only graph | Exact-id only (no label resolution); honest null; no `calls` edges present despite `trace-calls` recipe | **graphify** (usability), outcome tie |
| God nodes | Correctly surfaces the doc constitution (SPEC/CLAUDE/AGENTS) | Dominated by non-architectural JSON-blob/binary-file noise; zero real Rust abstractions in top 10 | **graphify**, decisively |
| Community / concept groups | N/A (no concept extraction) | Works, but only over PDF fixtures — zero code concepts in this corpus, so cross-domain code⇄paper join is untested here | **hylla** (has the capability at all), but **unproven on code** |
| Graph stats | Clean summary (302 nodes / 643 edges / 14 communities) | Clean and far more granular (95,820 / 33,193, by-kind + by-confidence-tier breakdown) | **hylla**, more actionable detail |
| Structural browse (single node → neighborhood) | No equivalent tool | `hylla_graph_nav` gives a genuinely useful decl-level map, but no edge list in the response | **hylla**, unique capability |
| Reverse import lookup | No equivalent tool | `hylla_imports_find` — clean, exact, dedicated facet | **hylla**, unique capability |
| Token cost per useful result | Low — small graph (302 nodes), tight answers | High — full node IDs are long absolute-path strings repeated 3x per logical entity (code node + SlotAnchor + `#content:` variant all returned for the same match) | **graphify**, cheaper per useful bit |

## Bottom line

Hylla's code graph is real and far richer than graphify's stale docs graph for anything that
requires grounding in actual source (entry points, imports, decl-level structure) — graphify simply
has no code nodes to answer with. But three concrete product gaps surfaced, all reproducible above:
1. `hylla_search` multi-word queries return empty too readily (relevance bug).
2. `hylla_god_nodes`/ingest let non-source JSON/binary blobs dominate connectivity rankings, making
   "core abstractions" unanswerable without already knowing where to look.
3. `hylla_search`'s reported `next_cursor` cannot actually be consumed — no `cursor` param on the
   tool (pagination is effectively dead past page 1).
Additionally, result rows are heavily duplicated (real node + `registry.SlotAnchor` + `#content:`
variant, 3x per hit), inflating token cost for a caller that just wants "where is X."
