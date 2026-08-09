> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# Hylla Go → Rust rewrite: lessons harvested (2026-07-07)

> Written at the close of the `polyglot-foundation` Go build, immediately after the
> first end-to-end demonstration of the killer feature (cross-paper concept
> connections). This is the experience report the Rust rewrite is built FROM,
> alongside `SPEC.md`. Where this doc and the SPEC disagree, this doc records why.

## 1. What was PROVEN working (keep the design)

Each item below ran for real — not just unit-tested — during the 2026-07-06/07
dogfood campaign (two real arXiv PDFs + this repo ingested into the live graph
store, enrichment + concepts + analogy end to end).

- **Hexagonal ports/adapters.** The StoragePort seam let the same pipeline run
  against the real graph store and observation-only test fakes, and now maps
  directly onto a Rust storage trait over the embedded libsql adapter. Never regretted.
- **Lossless doc ingestion** (SPEC §6.6.6): content-addressed BlobStore +
  pdfium page render + per-page extracted text in `Core.Content`. 136 real pages
  round-tripped; page text was good enough to ground high-quality LLM summaries.
- **Enforced bottom-up summaries** (child-completeness gate): the gate REFUSED
  both doc-root summaries while 4 page summaries were missing, then accepted them
  once filled. The invariant is real and catches real fleet drop-outs. Keep it.
- **Agent-driven enrichment tools** (`hylla_enrichment_context` /
  `hylla_submit_summary` / `hylla_submit_concepts`): the decisive unlock. MCP
  *sampling* is NOT available in Claude Code (fail-loud confirmed live), so the
  consumer-subscription path must be plain tool calls driven BY the agent, not
  sampling driven by the server. 136 haiku-written summaries + 27 sonnet-identified
  concepts landed through these tools.
- **Q2 one-global-concept-node-per-slug at corpus scope**: two artifacts writing
  the same slug collapse onto ONE physical node (real-storage integration test +
  live run). Idempotent upserts on the identity triple are the mechanism.
- **Cross-domain analogy edges minted with full provenance**: 3 `analogous-to`
  edges (INFERRED, `llm-pairwise-analogy@v0`, confidence recorded) connecting
  quantum-information ↔ differential-geometry concepts. The orbit-classification
  analogy (SLOCC classes = group-action orbits ↔ isospectral sets classified by
  spectral invariants) is a genuinely deep, non-surface connection.
- **Concurrency hardening that only real infra finds**: transaction retry (fresh
  txn per attempt) and idempotent upserts were both latent production bugs caught by
  real storage integration, not unit tests.
- **Real-infra-only test policy** (no behavioral mocks): the de-fake sweep +
  canned-data/observation-only fakes kept unit tests honest; every storage semantic
  lives in integration tests against the embedded libsql adapter (in-process, no
  Docker).
- **Vuln JOIN slice** (dep.Module manifest/lock drift): all three drift kinds +
  cross-branch isolation proven; the JOIN executed live over real fixture manifests.

## 2. What DIDN'T work / bugs harvested (fix in v2 by construction)

- **Silent default query limits are a landmine.** The Go-era storage adapter applied
  `first: 100` when Limit<=0. It bit us TWICE in one day: (1) the enrichment gate
  saw 10 phantom-unsummarized children on a 111-node artifact; (2) FE search scans
  only the first 100 of 7,230 nodes. **V2 rule: no silent caps anywhere — reads are
  cursor-drained by default; explicit `limit` is the only way to truncate, and
  truncation is reported in the result.**
- **NO SEARCH is the #1 product gap.** `hylla_query_nodes` filters by kind only;
  FE search is substring-over-id+summary. A natural-language query returns nothing;
  SPEC §5.9's own commitments (keyword search, imports facet, beating grep) were
  never built. **V2: search-first MCP surface — keyword/fulltext index AND vector
  index over summaries+content from day one.** Embeddings currently exist only
  transiently inside the pairwise judge; nothing is indexed.
- **Label-only embeddings + fixed cosine threshold is the degenerate baseline the
  design warned about (Q1).** With qwen3-embedding:8b over bare labels, all 182
  cross-domain cosines landed in 0.39–0.69, so the 0.80 default minted zero edges;
  0.60 was hand-calibrated post-hoc. False cognate observed: "monogamy constraint"
  ↔ "Monodromy eigenvalues" at 0.574 (lexical *mono-*, not analogy). **V2 judge =
  embeddings as PREFILTER + LLM pairwise verdict; concept nodes must carry real
  summaries (not just labels) as embed/judge input; thresholds are per-model
  config, never universal constants.**
- **MCP sampling cannot be assumed.** Claude Code does not advertise the
  capability. Any "consumer's model does the work" flow must be expressible as
  agent-driven tool calls (context-pull + submit). Sampling is unimplemented and
  is NOT a generation path (DL-193); the agent-driven path is the only path.
- **Dependency-leveled enrichment exists internally but not for agents.** The
  ready-queue scheduler (§1.1.17, dep-ordered, SCC collapse) is exactly the
  level-0..n bottom-up policy — but agents can't see it. **V2: expose a
  `enrichment_ready` tool serving dep-leveled batches, plus an eligibility policy
  (summarize decls/files/packages; anonymous blocks are ineligible trivia).**
- **FE at real scale.** Grid layout + full-path labels collapse into noise at 100
  nodes; last-segment truncation renders anonymous blocks as bare numbers.
  **V2 KG view: force-directed/clustered layout, decl-level default granularity
  with block folding, names not IDs, concept groups rendered as communities.**
  Also: the FE was only ever validated against empty/fixture states until real
  data hit it — dogfood the FE on real scale continuously.
- **PDF hierarchy is flat.** pdfium path yields doc → pages only; markdown gets
  the §6.9 section chain but PDFs don't. V2: heading/section detection between
  doc and page (or a Docling/MinerU-class sidecar).
- **Doc drift is real and costly.** ULTRACODE_STATUS/MCP_TOOLS lagged the code
  repeatedly (stale "not wired" claims, wrong tool surface, wrong fakeTxn residue
  claim). V2: generate tool docs from the registered tool table; status docs carry
  commit hashes.
- **macOS bind-mount devcontainers are hostile infra**: EDEADLK/EAGAIN(-35) hit
  git reflog/index writes, pnpm's state checks, and vite dep-optimization under
  load; a memory-heavy sidecar container got OOM-killed once. Mitigations that
  worked: tmpfs-staged FE builds, reflog-disabled commits, retry loops. (Moot for
  the current tree — storage is now embedded/in-process, no storage container.)

## 3. Graphify parity scorecard (v2 acceptance criteria)

> **Current implementation overlay (2026-07-26; supersedes this section for status, not
> design intent):** the read-side analytics named below are substantially implemented with
> artifact/branch/snapshot authority: graph stats, directed shortest path, bounded-result
> god nodes, concept-community membership, FTS search, cursor pagination, and graph
> navigation. Full parity is **not yet proven**. Production `hylla_search` is FTS/ranking
> only despite stale “hybrid” descriptions; query-vector generation and keyword/vector
> blending have no production caller. The token-budget helper is not wired to the MCP
> contract. Community output returns the concept slug instead of the already-persisted
> concept summary. Graph navigation has a depth limit but no raw-node/breadth work bound
> and can grow explosively on cyclic high-fanout graphs. The historical bake-off is not a
> current acceptance test because it compared different, stale corpora. Current parity
> requires capped fixes plus a tracked blind bake-off against the same source bytes and
> the fresh G12 corpus; useful-answer/noise-budget parity is the criterion, not identical
> extraction. Graphify 0.9.11 intentionally skips 27 arbitrary/fixture JSON files as
> data-noise control, whereas Hylla's broader lossless-ingest policy is a deliberate
> improvement only if the bake-off proves default results suppress carrier noise.

Hylla is AHEAD of graphify on: MCP write/ingest path, enforced hierarchical
summaries, cross-domain concept groups + analogy edges (graphify has nothing
cross-corpus), vuln drift JOIN, debriefs (bounded-BFS GraphGroup +
deterministic suggested_next), lossless PDF, edge provenance/confidence tiers,
live GDD edit (CLI).

Hylla is BEHIND graphify on the read-side analytics that make a code-KG usable
daily — ALL of these are v2 requirements:

| graphify | hylla v1 | v2 requirement |
|---|---|---|
| query_graph (keyword/concept search, bfs/dfs, token budget) | none | keyword+vector search tool with budget |
| shortest_path | none | path tool |
| god_nodes (global hotspots) | debrief-local fan-in only | global degree/centrality tool |
| get_community + summaries | concepts (semantic) but not listable/summarized as groups | concept-group listing w/ group summaries; optional topological communities |
| graph_stats | none | stats tool |

**Headline v2 acceptance test:** ingest+enrich this repo, then run a blind
side-by-side query bake-off (hylla v2 vs graphify) on real code-understanding
questions ("how does hylla entry work?" must return the right nodes).

## 4. Killer-feature quality: honest state + v2 protocol

Mechanism: PROVEN (pipeline end-to-end, real papers, real edges, full provenance).
Quality: PROMISING but thin — 3 edges, one hub concept, prompted-toward-abstraction
extraction, post-hoc threshold. V2 quality protocol: more/disparate corpora;
concept summaries; embeddings-prefilter + LLM-judge; blind human/agent evaluation
of minted vs rejected pairs; track precision at fixed candidate budgets.

## 5. Architecture notes for the Rust build

- Ports → traits 1:1; the embedded libsql adapter sits behind the storage trait.
  Forward-only versioning + identity-triple upserts carry over.
- Keep wire-name discipline from day one (`hylla_debrief_*`; `skill` reserved for
  harness layer). Alias gates worked; plan them for any rename.
- Agent-tool trio + enrichment_ready + search are the FIRST tools to build, not
  the last — they're what make every later stage (concepts, analogy, debriefs)
  drivable and testable by agents.
- Packaging: a Claude Code skill/plugin ("hylla-ingest") wrapping
  ingest → summary fleet → concepts → link → verify. The Go-era Workflow scripts
  are the reference implementation of that recipe (harness-side, so they port
  unchanged).
- Ollama endpoints (host.docker.internal from devcontainers) + per-model
  thresholds in config; never hardcode.

## 6. Rewrite decisions LOCKED by the dev (2026-07-07)

- **Full Rust rewrite — no Go anywhere.** This repo keeps its FULL git history:
  the Go branch merges via PR, then the tree is cleaned and the Rust build starts
  from `main` in this same repository.
- **Parser: bage is already rewritten in Rust** — `hylla-io/bage` `main` is the
  Rust crate (Go preserved on `go-legacy`); `HYLLA_NODE_CONTRACT.md` lives in that
  repo. hylla-rs consumes it directly; no FFI, no sidecar.
- **Storage: ONE adapter behind one Rust trait** (dev ruling 2026-07-10, prior
  graph-store backend dropped) — embedded **libsql** (0.9.30, SQLite/Turso lineage,
  in-process, no Docker) is the sole adapter behind the `Storage` trait now;
  no second adapter planned (dev ruling 2026-07-12: libsql only; prior slot-in-later idea dropped, repo never made
  available (see `docs/DEPENDENCIES.md`). NOTE: an embedded SQLite-lineage engine
  natively provides keyword (FTS5) + vector search, which likely closes the §3
  search gap at the storage layer — the v2 search tools should be designed as thin
  projections over storage capabilities exposed through the storage trait surface.
- **FE: Tauri v2 + React 19 + TypeScript, a hard fork of terax v0.8.5 in `app/`.** (SUPERSEDED 2026-07-12, `docs/PLATFORM_VISION.md:186`: the original ruling said SolidJS built from scratch; SolidJS was dropped.) A small
  hand-rolled, self-consistent design system; clean/simple/pretty; the graph view
  must be designed against the §2 FE lessons (decl-level granularity, folding,
  force/cluster layout, names not IDs).
- Summaries/concepts remain agent-driven via MCP tools; embeddings via
  OpenAI-compatible Ollama endpoints; sampling is unimplemented and not a generation path (DL-193).

Second round of rulings (post-evaluation, 2026-07-07 — see
`RUST_REWRITE_EVALUATION.md` for the analyses these settle):

- **GDD edit leg ships IN THE FIRST SLICE.** The dual-write coordinator
  (file-first two-phase commit via rust-bage Prepare/Commit/Rollback, drift
  taxonomy, WAL) is core product identity; the xxHash region-anchoring contract
  must be honored against rust-bage from day one.
- **Versioning: REAL time-travel.** v2 implements window-closing in the atomic
  apply() — history rows exist, `as_of_version` reads work as SPEC §3.1.2
  promised (v1 never wrote a history row; v2 makes the schema honest).
- **Node-ID stability: persistent slug registry** (stable-on-first-encounter,
  store-backed) + rename alias edges per SPEC §6.9 — agent-written summaries and
  concept edges are the accumulating asset and must survive structural drift.
- **PDF: pdfium with the native library bundled per-platform** (Tauri app + CLI).
  The lossless raw-blob + page-text + page-PNG contract carries over unchanged.

## 7. What ran, for the record (reproduction pointers)

- Artifacts in the graph store: `github.com/evanmschultz/hylla@polyglot-foundation`
  (7,230 structural nodes, unenriched), `arxiv.org/abs/quant-ph/0702225@main`
  (110 pages) and `arxiv.org/abs/1708.00887@main` (26 pages), both fully
  summarized (haiku fleet, 136 pages + 2 doc roots) with 27 corpus concepts,
  175 expresses edges and 3 analogous-to edges (qwen3-embedding:8b judge,
  threshold 0.60).
- Stack recipe: embedded libsql store (in-process, no Docker); `bin/hylla serve`
  over stdio (env in `.mcp.json`); FE via `ui/frontend/scripts/e2e-headless.sh`
  → http://localhost:34917 → Graphs → "Corpus concepts".
