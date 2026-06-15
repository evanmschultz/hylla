# Hylla Ultracode — CURRENT STATE + RESUME HANDOFF (2026-06-15)

> **READ THIS FIRST to resume.** This file is the CURRENT TRUTH and SUPERSEDES the
> build-plan in `ULTRACODE_HANDOFF.md` and the cascade-methodology in `CLAUDE.md`.
> We pivoted from the heavy ta-cascade methodology to **LEAN mode** (dev decision
> 2026-06-15): build by coherent slice, gate on mage + integration + one adversarial
> review, use ta as a read-only ledger, NOT the full plan-QA-twin/droplet ceremony.
> Committed in-repo so it survives compaction AND container rebuild.

## How we work now (LEAN + parallel, "do it right AND fast")

- **Orchestrate via the Workflow tool.** Each wave = N disjoint slices, each a
  `build -> adversarial-review` pipeline using `ta-go-builder` / `ta-fe-builder`
  (build) + `ta-*-build-qa-falsification` (review). opus for architecture/tricky cores,
  sonnet for normal slices.
- **Real QA = execution:** `mage checkPkg ./<pkg>` (unit+70% floor), `mage integration`
  (testcontainers DGraph, no mocks), `mage check`+`mage build` at milestones, plus ONE
  adversarial code review per slice. Then RUN it (live dogfood).
- **Orchestrator is sole committer + git/dep owner.** Builders can't git or `go get`
  (hook-enforced). Orch pre-adds deps before a wave, commits per slice, pushes, watches CI.
- **HARD RULES (also in memory):**
  - Verify ground truth with `mage`, NOT IDE diagnostics (they go stale mid-flight). [[verify-ground-truth-not-ide]]
  - Parallel slices must be import-disjoint; editing `internal/ports` runs ALONE. [[parallel-wave-safety]]
  - `ta_action_gate` hook only blocks Bash (git/raw-go/gofmt); `<TA_ALLOWLIST>` is theater — scope via prompt + audit. [[ta-action-gate-reality]]
  - AUDIT every dispatch's tool_use stream (did the work happen + only in scope). [[always-audit-agent-tool-calls]]
  - `gh run watch --exit-status` after EVERY push; red = stop-and-fix. [[always-watch-ci-on-push]]
  - NEVER `ta index rebuild` (wipes cascade); use `.ta/reindex-cascade.py`. [[never-ta-index-rebuild]]
  - Clean `ui/frontend/dist` `* 2.*` mount-junk before `mage check`.
  - Don't `go mod tidy` mid-wave (prunes in-use deps); tidy at clean milestones.

## How to drive a wave (the Workflow pattern to COPY — this is the ultracode loop)

Each wave is ONE `Workflow` whose script runs `pipeline(SLICES, build, review)`:
- **build** stage: `agent(prompt, {schema, agentType:'ta-go-builder'|'ta-fe-builder', model:'opus'|'sonnet'})`
  — opus for architecture/tricky-cores, sonnet for normal slices.
- **review** stage: `agent(prompt, {schema, agentType:'ta-go-build-qa-falsification'|'ta-fe-build-qa-falsification', model:'sonnet'})`
  — adversarial: re-runs the gate + attacks the diff.
- Each BUILD prompt = STANDING rules (git=orch-only, MAGE ONLY, hexagonal, fail-loud,
  `EDIT ONLY <pkg>`) + the slice task with EXACT contracts (read the real ports/adapters via
  Read/LSP/`go doc`; NO hallucinated symbols) + "paste REAL mage output". Schema forces
  `{files_changed, gate_output, green, stopped_on}` (build) / `{verdict, gate_reconfirmed, findings}` (review).
- Then ORCH (you): AUDIT each tool_use stream → run `mage check`/`fmt-check` YOURSELF (the IDE
  diagnostics lie mid-flight) → spin a tiny fixer wave for real findings → commit per slice →
  push → `gh run watch --exit-status` green.
- WORKING EXAMPLES to reuse: the saved scripts at
  `<session>/workflows/scripts/hylla-wave*.js` (re-invoke via `Workflow {scriptPath, args}`).
  Gotchas baked into the lessons: Workflow `args` arrives as a JSON STRING (parse it);
  builders can't `go get` (orch pre-adds all wave deps first); compose only import-disjoint
  slices per [[parallel-wave-safety]].

## DONE — committed on `origin/polyglot-foundation`, all CI-green (verify: `gh run list`)

Backend MVP spine, with a LIVE dogfood proven (real `hylla ingest` of a real package ->
274 nodes in real DGraph -> queried back via `hylla serve` MCP):

- **Ingest** (`internal/ingest`): repo walk -> bage ParserPort -> hierarchical `code.*`
  nodes + `doc.*` (markdown/§6.9 slug-chain) + containment edges -> StoragePort/DGraph.
- **Enrichment** (`internal/enrich` + `internal/enrich/{sampling,fantasy,composite}`):
  token-free via MCP `sampling/createMessage` (consumer's model, NO api key); bottom-up
  dep-ordered ready-queue scheduler, SCC-collapse; fantasy-direct fallback. Wired into the
  `hylla_ingest` MCP tool (summaries + provenance persisted).
- **MCP server** (`internal/mcp`, `cmd/hylla serve`): tools `hylla_query_nodes`,
  `hylla_read_node`, `hylla_read_artifact`, `hylla_neighbors` (edge traversal),
  `hylla_ingest` (ingest+enrich), `hylla_skill_run`/`hylla_skill_list` — **staged rename to
  `hylla_debrief_*` per design doc sec 9; breaking change, gate behind alias.** All scope-gated.
- **Storage** (`internal/ports` + `internal/adapters/storage/dgraph`): Node/Edge model,
  QueryNodes/QueryEdges/ReadNode/etc., DGraph adapter, `FakeStorage` — **in-memory real-data
  fixture; permissible ONLY as a data provider, not a behavior stub; flag for de-fake pass.**
- **CLI** (`cmd/hylla`, fang+laslig): `ingest`, `serve`, `version`, `edit` (GDD — Wave 7).
- **GDD coordinator** (`internal/gdd`): bage.Editor 2-phase dual-write, drift detection,
  KindOf error taxonomy, git-only MVP.
- **Checks** (`internal/check`): §6.12 pipeline + SARIF output, wires the Go analyzer.
- **Analyzer** (`internal/lang`): per-language Analyzer contract + AnalysisInput + Go analyzer.
- **Skills** (`internal/skill`): §6.13 deterministic recipe engine (Class A/B, no LLM
  judgment per §1.1.20), exposed over MCP.
- **FE** (`ui/frontend`): graphs viewer on LIVE data (nodes + edges via the Wails
  `GraphForArtifact` binding); drop_021 mock seam preserved as fallback.
- **Config** (`internal/config`): toml + env cascade. Deps: bage v0.4.0, mcp-sdk v1.6.1,
  fantasy v0.9.0 (fork via `replace`), fang/laslig/go-toml/x-sync.

## Wave 7 — LANDED + CI-green (3f26109)

- **`internal/concept`**: cross-file concept-group extraction engine (concept.* nodes +
  relates-edges, §6.9 canonical stable slugs via an injected SlugRegistry seam, INFERRED
  tier). Unit-tested with a FAKE LLM extractor (100% cov) — **KNOWN VIOLATION of no-mocks rule;
  replace with real Ollama/Haiku opt-in test per design-doc sec 9 de-fake pass.** NOT yet wired into `hylla_ingest`
  — its LIVE test comes after wiring (LEFT-TO-DO item 1). Known NIT: engine does not dedup
  two extracted labels that slugify identically (storage forward-only surfaces it).
- **`hylla edit`** (GDD CLI): LIVE-PROVEN end-to-end — `hylla ingest` a fixture -> `hylla edit
  --file F --line N --new-text T --artifact A` mutates the file on disk via the bage
  coordinator (2-phase + WAL) AND re-ingests so the graph matches; verified the file changed
  + node count consistent. Out-of-bounds `--line` now FAILS LOUD (fixed: was silently
  clamping to EOF). So the GDD git-only edit round-trip (graph<->file, no drift) is real.

## Post-Wave-7 hardening — LANDED + CI-green (5becd10)

- **dgraph upgraded to v25.3.5** (verified-latest stable via WEB RESEARCH, not assumed). The
  `standalone` image has a flaky startup under load, so the integration harness uses a SHARED
  container per package (`TestMain` + gRPC readiness probe), serialized tests (no `t.Parallel`),
  and a 5-min container timeout. dgo/v250 is compatible (no client bump).
- **PRODUCTION FIX (real bug caught by integration-in-CI):** the dgraph adapter now RETRIES
  aborted transactions — `mutateWithAbortRetry` (client.go): `errors.Is(err, dgo.ErrAborted)` +
  a FRESH txn per attempt (CommitNow txns are single-use) — at all 4 mutate sites
  (WriteNode / UpsertArtifact / WriteEdge / cascadeDelete). Hylla writes concurrently (§1.1.17),
  so concurrent mutations WILL abort and must retry; this was missing.
- **CI now runs REAL DGraph integration tests** — the `integration` job in `.github/workflows/ci.yml`
  (testcontainers on GitHub runners), PATH-GATED via the `changes` job's `go_code` output (runs on
  Go/build changes; docs-only pushes skip it). Verified GREEN on GitHub runners. So green CI now
  proves the real round-trips, not just unit checks.
- LESSONS (in memory): research a "latest" version with an agent, never assume from a stale host
  container; ALWAYS check CI per-job conclusions (`gh run view --json jobs`), not just
  `gh run watch --exit-status` (it returned 0 once while the integration job had FAILED).

## Wave 8-9 — LANDED + CI-green (789f618, integration incl.)

5 disjoint build->review slices, all committed + pushed, CI green incl. REAL DGraph integration:
- **S1** concept-group extraction wired into `hylla_ingest` (after enrichment; in-memory
  deterministic SlugRegistry; identical-slug dedup fix). **S3** parser adapter now populates
  `Doc`/`Imports`/`ContainerType` from the bage CST (LATENT BUG fix — graph nodes were losing
  doc+imports, checks were dead). **S2** live FE search route + Settings form mount. **S4**
  Class-A §6.12 checks now RUN over MCP (parser-backed `Scope.Files` + `lang.NewGoAnalyzer`;
  `serve.go` wires `WithParser` so `hylla_ingest`+skills are live over MCP). **S5** two real Go
  checks: `blank-import` (Vet), `missing-decl-doc` (Lint).
- That closes original LEFT-TO-DO items 1, 2, 4, 5 + two latent production bugs.

## Investigation-layer design session (2026-06-15) — see `docs/investigation-layer-design-2026-06-15.md`

Big design discussion (4 research agents). HEADLINE: the dev's "auto vs fluid" two-tier vision
IS already the spec (§1.1.20 — Hylla = deterministic provider, NOT an agent harness). Key
conclusions persisted in that doc + memory ([[hylla-deterministic-provider-not-harness]],
[[hylla-vuln-join-differentiator]], [[bage-polyglot-reality]]): polyglot is NOT automatic
(20 grammars; PHP/Swift/Kotlin absent; config/vuln surfaces yield ZERO structured nodes →
need adapter walkers); vuln value = the cross-surface JOIN (ingest commodity scanners as SARIF,
don't reimplement).

**Name DECIDED:** the graph-pull MCP primitive is a **debrief** (plural: **debriefs**); `skill`
is reserved for the agent-harness layer. The staged rename (internal pkg → MCP wire names
`hylla_skill_*` → `hylla_debrief_*` → config path → SPEC/docs; internal `Recipe`/`RecipeClass`
type names UNCHANGED) is documented in design doc sec 5/9. **Still-open forks:** vuln strategy,
polyglot priority, `suggested_next` ownership, MCP wire-name breakage tolerance.

**Key concept-layer decisions (Q1/Q2):**
- **Q1 — concept identity mechanism:** LLM-judged analogy (Ollama/Haiku opt-in) NOT slug-match;
  embeddings deferred. Cross-domain concept groups linking DISPARATE sources are the priority-1
  killer feature (Q1 is the hardest/most valuable; slug-match is a degenerate baseline only).
- **Q2 — global concept node:** ONE physical concept node per slug at CORPUS scope (supersedes
  SPEC sec 4.10/1.1.18 which implied per-artifact concept nodes); enforced bottom-up hierarchical
  summaries grounded in ALL containment children (child-completeness gate).
- Priority #1 for investigation-layer work: cross-domain concept groups across disparate sources.

## Killer-feature waves — MECHANISM LANDED + CI-green (640060b)

Cross-domain concept groups, built bottom-up, all committed + CI-green (incl. REAL DGraph integration):
- **Wave A (287f81d)** — hierarchical-summary ENFORCEMENT: `internal/enrich` child-completeness gate
  (`containmentComplete`) + dispatcher seam — a parent refuses to summarize unless every CONTAINMENT
  child has a non-empty summary; `fantasy.buildPrompt` now grounds in every child (no silent drop).
- **B1 (a89607c)** — Q2 global concept node: `concept.CorpusRef`/`CorpusVersion`; concept NODES write
  to the corpus scope, `expresses` EDGES stay per-artifact. **Required a real dgraph adapter fix:**
  `WriteNode`/`WriteEdge` were INSERTs (no `uid`), so re-writes duplicated rows — now idempotent
  UPSERTs on the identity triple/key (mirrors `UpsertArtifact`'s `uid(v)` pattern, inside
  `mutateWithAbortRetry`). The real-DGraph integration test proves two papers → ONE corpus node.
  (Latent prod bug caught by real integration — like the abort-retry one.)
- **B2 (640060b)** — `LinkCorpus` + LLM-judged analogy: `concept.LinkCorpus` generates cross-DOMAIN
  candidate pairs, an `AnalogyJudge` seam (real model) decides "same deep idea?", mints deduped
  `analogous-to` edges (INFERRED, `llm-pairwise-analogy@v0`, corpus scope); new MCP tool
  `hylla_link_corpus`. Pure edge-minting table-tested; the LLM judge's real-model test = Wave C.

## LLM layer reworked + fantasy DROPPED — LANDED + CI-green (06829eb)

The whole LLM seam is now Hylla-owned (decisions documented in design-doc §11, SPEC §6.3.1, README, CLAUDE.md/AGENTS.md):
- **`internal/ports/chatmodel.go` (675ac1b)** — Hylla owns `ports.ChatModel { Generate(ctx,prompt)(string,error) }`
  + `ports.Embedder { Embed(ctx,inputs)([][]float64,error) }`. `internal/adapters/llm/openaicompat` =
  a STDLIB-only OpenAI-compatible client (gen + embeddings; works with any /v1 endpoint — Ollama/OpenAI/vLLM).
- **fantasy DROPPED (c18aea8 + 06829eb)** — `internal/enrich/sampling.Provider` now implements `ports.ChatModel`
  directly (MCP-sampling, token-free, ~120 LOC shed); `enrich/fantasy.Adapter`, `mcp` concept_extractor +
  link_corpus judge all on `ports.ChatModel`; `charm.land/fantasy` require + the fork `replace` removed from
  go.mod (`go mod tidy` + `-dropreplace`). Zero external LLM SDK. CI green incl. real integration.
- **Multimodal seam reserved:** `NodeContext.PageImages` (nil today) lets page images flow to a multimodal
  consumer model over MCP later with NO `ports.ChatModel` change.

## Campaign 2026-06-15 (cont.) — LANDED + CI-green (through dd4457e)

The whole "do it ALL" tail below the LLM rework, built wave-by-wave (build→falsification-review via Workflow), each committed + pushed + CI-green incl. REAL DGraph integration:

- **Lossless multimodal doc loader (DL-1 581eff1, DL-2 0f1918c):** `ports.BlobStore` (content-addressed `.hylla/blobs`, sharded sha256, write-once) + `internal/adapters/blob/fs` + `ports.DocLoader` + **go-pdfium** (WASM/wazero, v1.19.4) adapter rendering each page to PNG + text. Ingest routes `.pdf` → DocLoader → `doc.Doc` (RawBlob) + `doc.Page` (PageImage/PageIndex/Text) + contains edges. `NodeCore.RawBlob` universal anchor; `doc.Doc` Validate requires non-nil RawBlob. Real-PDF integration-proven. (markitdown/Docling sidecar for scientific-PDF quality = noted future, NOT built.)
- **Embeddings analogy judge (531b38e):** `EmbeddingsAnalogyJudge` over `ports.Embedder` (cosine), env-selectable in `hylla_link_corpus` (`HYLLA_EMBED_*` / `OLLAMA_*` / sampling fallback, fail-loud on partial config).
- **Neighborhood scope + suggested_next (797ae75):** `debrief.ScopeRequest`/`Gather`, `GraphGroup`/`Suggestion`/`SuggestReason` (HighFanIn/Unenriched/CrossArtifactConcept/UnconfirmedEdge), bounded BFS `neighborhoodScopeQuery`, deterministic `SuggestNext` — tier-1 "connected investigation group".
- **Vuln JOIN (6643757):** `dep.Module` node family (`DepNodeExt`: Name/Version/Surface/Ecosystem) + go.mod/go.sum ingest builder (manifest + lock surfaces) + `ports.DriftChecker.DepDrift` JOIN per (artifact, **branch**) → DriftVersionMismatch/MissingLock/OrphanLock + `hylla_vuln_drift` MCP tool. Real-DGraph integration proves the JOIN + cross-branch isolation. (SARIF scanner ingest + config/CI/Docker surfaces = roadmap.)
- **skill→debrief rename (7ed15ba):** pkg `internal/debrief`, `DebriefResult`, wire `hylla_debrief_run`/`hylla_debrief_list` + `WithDebriefs` — `hylla_skill_*`/`WithSkills` kept as **deprecated aliases** (same handlers, alias gate in `internal/mcp/server.go`). `Recipe`/`RecipeClass`/`RecipeSet` UNCHANGED. Tier-2 harness "skill" term preserved.
- **De-fake sweep D1–D3 (d7400af, a75fc9f, 6138d41, 9b88931):** ALL 12 forbidden behavioral mocks stripped to canned-data/observation or replaced with REAL types/testcontainers per [[no-mocks-real-testcontainers-only]]. Highlights: real `concept.NewMemSlugRegistry` (promoted from a test fake); `FakeAlgorithmRegistry` deleted → real `algoregistry.Registry`; `FakeStorage` QueryEdges-filter + ListArtifacts-derivation stripped to preset+observation (storage semantics moved to real-DGraph integration tests); `FakeEnrichmentPort` EnrichFunc+input-derived-summary → constant + preset Delay timing fixture; behavioral `graphStore`/`fakeScope`/`groupScope`/`fakeTxn`(node)/`fakeParser`/pagination-fake all de-faked. Only allowed residue: observation-only `fakeTxn` in dgraph edge_test.go. Caught + fixed an integration-only build break (`neighborhoodRecipe` redecl) that unit `mage check` missed — **lesson: run `mage integration` locally before pushing de-fake/test-moving waves.**
- **FE completeness (a742092, 1eb2486, e447f09, 1f18a3e, e89dd97):** interactive graph nav (artifact pick → graph → click → expand neighbors → node detail → concepts) with the artifact-switch reset bug fixed; **DriftPanel** surfacing the vuln JOIN; **doc page-image** display (lossless render via `App.NodePageImage` + optional `BlobStore`); **enrichment-status pill** + **graph-node dimming** of unenriched nodes (`enrichmentStatus` on graph DTO). Bindings: `DriftForArtifact`, `NodePageImage`, `NodeDetail.EnrichmentStatus`. `pnpm build` green; `mage check` ui 90.5%.
- **Docs reconciled (dd4457e):** README/SPEC/investigation-doc finalize the debrief naming (alias gate noted) + document the shipped vuln JOIN + FE viewer state; harness-"skill" + Recipe types preserved.

### Known gaps surfaced this campaign (honest — for the next session / dogfood)
- **Debrief recipe tools NOT production-wired:** `hylla_debrief_run`/`list` register only via `WithDebriefs`, which `cmd/hylla/serve.go` does NOT call (no recipe-loading source yet). Tool defs + alias gate exist; production registration + a `.hylla/debriefs/` recipe loader are the remaining wiring. (`[debriefs]` config section is spec'd; `internal/config` implements a subset.)
- **Cross-artifact concept edges in the FE:** `ConceptsForArtifact` is single-artifact (both-endpoints filter); showing concept↔concept analogy ACROSS artifacts needs an unscoped query (new StoragePort method = ports ripple) — deferred, design-dependent on the global-concept-node model.
- **FE ingestion-live binding** (IngestProgressBar unwired), **search artifact-scope** (hard-wired seed), **vitest deps** (jsdom/vite-plugin-solid), **stale generated wailsjs bindings** — all noted, low-risk.
- **Live-Wails Playwright** (localhost:34917 IPC) is the JOINT-SESSION verification — not runnable headless here.

## REMAINING tail to MVP-feature-complete (post-LLM-rework)
1. **Lossless multimodal doc loader** (the big build) — `ports.BlobStore` (content-addressed `.hylla/blobs`) +
   `ports.DocLoader` + PDF/EPUB adapter: **go-pdfium** page render (NEW dep) + **MinerU/Docling sidecar**
   (Python/Docker, dev-run) extraction + `doc.Doc→doc.Page→doc.Image` nodes + walker `.pdf`/`.epub`.
   Design fully spec'd: SPEC §6.6.6, design-doc §11.2. (Flagged to dev: new dep + sidecar infra.)
2. **Embeddings analogy judge** rebuilt on `ports.Embedder` + wired into `hylla_link_corpus` (config-selectable,
   uses the dev's Ollama embeddings model). (The earlier openai-go embeddings judge was reverted; rebuild on the
   stdlib client's `Embedder`.)
3. Earlier tail: neighborhood scope + `suggested_next`; vuln JOIN nodes (dep/config/CI/Docker + drift checks);
   polyglot config-surface adapters + PHP/Swift/Kotlin grammars + CSS/TS fixes; the staged `skill→debrief` rename;
   de-fake the legacy in-memory fakes (per [[no-mocks-real-testcontainers-only]]).

## Wave C — REMAINING: the real Ollama/Haiku proof on disparate papers (the "WORKING" demonstration)

The mechanism is done; Wave C is the executable proof + the dev-run demonstration:
- New `//go:build integration` tests exercising the REAL Enrich + ExtractConcepts + LinkCorpus path
  via fantasy `openaicompat`(Ollama) + `anthropic`(Haiku, model id `claude-haiku-4-5-20251001`),
  env-guarded (`OLLAMA_BASE_URL` / `ANTHROPIC_API_KEY`) → skip cleanly when absent.
- Real (inline) markdown for two DISPARATE papers → ingest → enrich → concepts → `hylla_link_corpus`
  → assert an `analogous-to` edge connects their differently-named shared concept.
- **BLOCKER for Wave C:** the fantasy `openaicompat`/`anthropic` provider deps (openai-go,
  anthropic-sdk-go) are NOT in go.sum. `go get` of them BUMPS the dev's pinned `charm.land/fantasy`
  require v0.9.0→v0.31.0 (replace→fork unchanged, build stays green, but it touches the dev's pin).
  **DEV DECISION NEEDED:** accept the require bump (functionally a no-op under the replace) vs a
  surgical dep add. Reverted for now; tree is at the dev's exact pin.
- The actual cross-paper-link DEMONSTRATION runs on a machine with a model (Ollama local / Haiku key)
  — a dev/dogfood action.

## LEFT TO DO (the tail — updated 2026-06-15)

1. ✅ DONE (S1) — concept-extraction wired into `hylla_ingest`.
2. ✅ DONE (S4) — Class-A skills run over MCP (parser + analyzers wired).
3. **Incremental re-ingest** (drop_041): hash-compare per file + `DeleteNodesByFilePath`
   StoragePort method (ports-owner, runs alone). internal/ingest + ports + dgraph.
4. ✅ PARTIAL (S5) — check pack started (blank-import, missing-decl-doc). MORE checks +
   the beyond-code/vuln checks are now folded into the design-doc deltas below.
5. ✅ MOSTLY DONE (S2) — search route + settings mount live; **host-only remainder**: run
   live-Wails Playwright at 3 breakpoints (no `wails` binary in container) + wire concept
   nodes into the viewer + build ingestion/dashboard routes.
6. **Polyglot analyzers + surfaces** — superseded by the design-doc deltas (per-surface
   adapter walkers; PHP/Swift/Kotlin grammars; CSS false-positive + TS arrow-const fixes).
7. **Quality battle-test** (DEV phase): dogfood enrichment + concept QUALITY on real repos.
8. Deferred: drop_040 release-wiring (desktop bundle, zig cc) — off critical path.
9. **Rewire stale CI LLM jobs** (`llm-provider-live`/`llm-mcp-live`, currently inert `if: false`).

### Investigation-layer build deltas (post-design, priority order — see design doc §6)
A. Neighborhood scope-key + deterministic `suggested_next` projection (compose `hylla_neighbors`
   into recipes) → makes tier-1 a "connected investigation group".
B. Dep/config/CI/Docker nodes (§6.7 Pass-1) + DECLARES/RESOLVES_TO/DECLARES_TOOL edges +
   per-surface adapters (GH-Actions, Dockerfile, Makefile, lockfiles).
C. Ingest commodity scanners (OSV-Scanner/govulncheck/zizmor/hadolint/Trivy) as SARIF sources.
D. Cross-surface drift checks (reinstalled-CVE, tool-version drift, unpinned-action+secret) as Class-A recipes.
E. The `skill` → `debrief` staged rename (name decided; design doc sec 9 migration plan) —
   STAGED, never blind `rg`; internal `Recipe`/`RecipeClass` type names UNCHANGED; MCP wire
   names `hylla_skill_*` → `hylla_debrief_*`; gate behind alias to avoid breaking consumers.
F. Enforcement tool pair: `hylla_enrichment_context` + `hylla_submit_summary` scoped to
   CONTAINMENT edges (child-completeness gate for bottom-up hierarchical summaries).

## Honest completion estimate

- Backend feature MECHANISMS: ~92% built (lossless doc loader, embeddings judge, neighborhood/suggested_next, vuln JOIN all landed this campaign).
- End-to-end wiring: ~85% (FE now surfaces graph nav + drift + page-image + enrichment state; remaining: debrief-recipe production wiring, cross-artifact concept FE, ingestion-live FE).
- Self-tested: STRONG — unit + REAL-DGraph integration green on every commit; NO behavioral mocks remain (full de-fake sweep done).
- Dev quality battle-test (real-data dogfood, concept QUALITY on disparate papers): the next phase — best done JOINTLY with the dev on a machine with a model (Ollama/Haiku) + the live Wails FE.
Single number for "MVP feature-complete + self-tested": **~88-90%**. Remainder = the known gaps above (debrief production wiring, cross-artifact FE, polyglot surfaces, SARIF) + the joint live-data e2e + the open-ended quality phase.

## RESUME PROTOCOL (fresh/compacted session)

1. `git -C polyglot-foundation status` (clean?) + `git log --oneline -15` + `gh run list
   --branch polyglot-foundation --limit 3` (HEAD green?).
2. Read this file + the memory index (`MEMORY.md`) — esp the lean-mode + parallel-safety +
   verify-ground-truth notes.
3. Confirm `mage check` + `mage fmt-check` green locally (clean dist junk first).
4. Live dogfood is reproducible: `docker run -d --name hylla-dgraph -p 8080:8080 -p 9080:9080
   dgraph/standalone:v25.3.5`; wait healthy; `./bin/hylla ingest <path> --artifact X --branch main`;
   then drive `./bin/hylla serve` over MCP stdio (initialize protocol 2025-06-18 ->
   tools/list -> tools/call). Connect Claude Code: `claude mcp add hylla -- $(pwd)/bin/hylla serve`.
5. Pick the next LEFT-TO-DO item; compose an import-disjoint wave; pre-add deps; build->
   review->verify->commit->push->watch CI.
