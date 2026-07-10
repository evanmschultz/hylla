# Hylla — Project CLAUDE.md (Rust rewrite)

> **METHODOLOGY = LEAN + Workflow-tool orchestration.** Read `docs/RUST_REWRITE_LESSONS.md`
> (locked decisions) + `docs/RUST_REWRITE_EVALUATION.md` (12-subsystem KEEP/CHANGE/DROP, trait
> sketches, workspace layout, spec-delta) FIRST. `SPEC.md` = product spec (in progress). Go MVP
> retired (history in `main` via PR #2). From-scratch pure-Rust rebuild — no Go, no Wails, no stil.
>
> **NEVER ASSUME A "LATEST" VERSION.** Not from training data, host tags, old pins. Dispatch
> web-research agent; confirm concrete artifact (crates.io / docs.rs / GitHub release) real +
> current; cite source. Verified pins live in `docs/DEPENDENCIES.md`.
>
> **COMMUNICATION WITH DEV** Be extremely concise. Sacrifice grammar for the sake of concision.

## Comms Protocol (HARD RULE — orch ↔ agents, both directions)

Be extremely concise. Sacrifice grammar for the sake of concision. Hyper-technical, maximum
information density: `file:line`, symbols, exact commands, verdict tokens. Applies to every spawn
prompt AND every agent report/verdict/closing comment. No filler, no restating, no hedging; every
clause carries unique load-bearing information.

## Coordination Model — LEAN + Workflow

- **Parent session = orchestrator.** All other roles (planner/builder/reviewer/researcher/closeout)
  = subagents via the built-in **`Workflow` tool** — build→adversarial-review pipelines, `ta-*`
  personas as `agentType`. NEVER direct `Agent(subagent_type:'ta-...')`; wrap even 1 task in a
  1-item Workflow.
- **Orchestrator NEVER writes production Rust/TS.** Plans, routes, dispatches, audits agent output
  vs real tool-call stream, transitions state, commits. Reads code for planning; writes ONLY
  governance/docs (`CLAUDE.md`, `README.md`, `SPEC.md`, `docs/*`), config (`.mcp.json`,
  `.gitignore`, `.github/`, `.devcontainer/`, `Cargo.toml` workspace wiring), task records.
- **Work tracking = built-in Task tools** (`TaskCreate`/`TaskUpdate`/`TaskList`). Go-era `ta`
  substrate retired; no `mcp__ta__*` tools.
- **Auto-advance.** Drive to completion, no per-tick "say go". STOP only for: (a) design fork
  spec/lessons/memory can't resolve, (b) hard blocker, (c) destructive/outward action (`git push`,
  PR, remote delete), (d) QA verdict needing human ruling.

### Dispatch — `Workflow` tool ONLY

Personas = `.claude/agents/ta-*.md`; persona `tools:` frontmatter = hard allowlist. Launch
independent siblings in ONE message.

```toon
personas[5]{role,rs,fe}:
  planning,ta-rs-planning,ta-fe-planning
  qa-proof,ta-rs-qa-proof,ta-fe-qa-proof
  qa-falsification,ta-rs-qa-falsification,ta-fe-qa-falsification
  builder,ta-rs-builder,ta-fe-builder
  closeout,ta-closeout,ta-closeout
```

### Model tiers (HARD RULE — ratified 2026-07-10)

Precedence: `agent(..., {model})` in wave script > persona `model:` frontmatter > inherit session.
Persona frontmatter = `opus` FLOOR (fan-outs can never accidentally run Fable). Escalation is
explicit per-call in the script (auditable). Planner RECOMMENDS a `tier` per unit; orch RATIFIES
at dispatch; no agent self-escalates. `effort` is orthogonal (low mechanical / high falsification
/ max planning). Escalate where judgment is the product, never where volume is.

```toon
build_tiers[4]{tier,use}:
  haiku,"mechanical sweeps: fixtures, inventories, lint triage, doc-chunk extraction"
  sonnet,"small well-specified units (≤~50 LOC, crisp acceptance) + proof-QA gate re-runs"
  opus,"DEFAULT (persona floor): builders, proof QA, closeout"
  fable,"ESCALATION: planning/decomposition, falsification on RISKY units (storage/GDD/MCP contract surfaces, concurrency, invariants), design-fork analysis, cross-unit synthesis, milestone review"
research_tiers[3]{tier,use}:
  sonnet,"FLOOR — never haiku (fabrication risk beats savings): version checks, doc lookups, install-command confirmation"
  opus,"DEFAULT: multi-source research, tool evals, comparisons with a rec"
  fable,"CONSEQUENCE-triggered: output lands in docs/DEPENDENCIES.md, SPEC, or a dev ruling (wrong answer costs a wave)"
```

Research dispatches ALWAYS pass an explicit `model:` (never silently inherit Fable). Anti-
fabrication clauses (tool-call-per-claim etc.) mandatory in every research spawn prompt at every
tier. `deep-research` skill (own fan-out + adversarial verify) when maximum rigor needed.

Adversarial review = parallel pair (proof ∥ falsification). After EVERY dispatch **audit the
tool-call stream** — self-reported "verdict: pass" not authoritative; stream missing required
edits/tests = work didn't happen → re-dispatch. Read each dispatched agent's TOON audit
(`.claude/agent-audits/agent-*.toon`: graphify_first / git_mutations / out_of_scope /
errors_total) BEFORE accepting its verdict. Audit also checks mandatory graphify-first calls
(zero = finding). Pre-wave: confirm `graphify-out/graph.json` fresh (see Graphify freshness) —
agents ground in CURRENT tree, never stale graph.

## Git — orchestrator-only (HARD RULE)

Orchestrator = SOLE actor for history/remote-mutating git (`commit`, `push`, `add`/stage, `merge`,
`rebase`, `reset`, `checkout -b`, `branch`, `tag`, `stash`, `restore`). Subagents: read-only git
(`diff`/`status`/`log`/`show`), NEVER mutate — unconditional, overrides any spawn instruction.
Orch injects read-only-git clause + `<TA_ALLOWLIST>` scope block into every scoped builder spawn.
Enforcement: `.claude/hooks/subagent_gate.py` (PreToolUse deny) + persona `tools:` allowlists +
spawn clauses + orch stream audit.

## Product Architecture & Decided Design Constraints

DECIDED, load-bearing every wave. What Hylla IS:

- **Hylla = deterministic PROVIDER, not agent harness (SPEC §1.1.20).** Hylla supplies grounded
  graph context; consuming harness reasons. **Debrief** returns graph-group + findings +
  `suggested_next` + UNKNOWNS — never verdict/decision. Agent decides.
- **Debrief = graph-pull primitive** (plural **debriefs**). Wire names `hylla_debrief_*`; `skill`
  reserved for harness layer. No legacy `hylla_skill_*` aliases in greenfield.
- **Concept Mapping = cross-domain concept groups.** Link DISPARATE sources (code ⇄ paper ⇄ dataset
  ⇄ config) via LLM-judged analogy over ENFORCED bottom-up hierarchical summaries grounded in ALL
  containment children. Analogy = **embeddings PREFILTER + LLM pairwise VERDICT** (both), never
  slug-match; concept nodes carry real summaries as embed/judge input. ONE global physical concept
  node per slug at corpus scope. Per-model thresholds — never universal constants.
- **Summary enforcement = child-completeness gate + tool pair.** `hylla_enrichment_context` (pull
  containment children) + `hylla_submit_summary` (write grounded summary), CONTAINMENT-scoped.
  Summary can't land until every containment child summarized — bottom-up, no gaps. Enrichment
  **agent-driven by default** (tool trio + `hylla_enrichment_ready` dep-leveled batch feed); MCP
  sampling = optional fast path only (unavailable in Claude Code — confirmed live).
- **Storage = ONE trait, BOTH adapters day-one:** DGraph AND embedded SQLite-lineage
  (`hylla-io/flyta` / turso). Single atomic `apply(ChangeSet)` write; reads **cursor-drained by
  default** — explicit `limit` = only truncation, always reported. Search tools = thin projections
  over storage search capability.
- **Versioning = REAL time-travel.** Window-closing in atomic `apply()` (history rows exist),
  `as_of_version` reads work. Forward-only ingest + identity-triple upserts. **Persistent slug
  registry** (stable-on-first-encounter) + rename alias edges (§6.9).
- **GDD edit leg ships IN SLICE ONE.** File-first two-phase dual-write coordinator
  (prepare/commit/rollback), region-anchored edits honoring **xxHash64 region-anchor contract** vs
  rust-bage.
- **Vulnerability = cross-surface JOIN, not re-detection.** Ingest OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy as SARIF; value = JOINING findings across surfaces in graph.
- **Parsing = native Rust tree-sitter** via `hylla-io/bage@main` (Go on `go-legacy`).
  `HYLLA_NODE_CONTRACT.md` lives in bage repo. Lossless doc ingestion (content-addressed BlobStore
  + pdfium page render + per-page text) carries over; pdfium bundled per-platform.
- **FE = Tauri v2 + SolidJS + TypeScript, from scratch, NO stil.** Small hand-rolled self-consistent
  design system; clean/simple/pretty. Graph view fixes v1 failures: decl-level default granularity,
  block folding, force/cluster layout, names-not-IDs, concept groups as communities. Never validate
  against empty/fixture states.
- **FIVE NEW INVARIANTS (SPEC §1.1.22–§1.1.26):** §1.1.22 NO SILENT CAPS · §1.1.23 SEARCH-FIRST · §1.1.24
  AGENT-DRIVEN ENRICHMENT default write path · §1.1.25 PER-MODEL THRESHOLDS · §1.1.26 GENERATED
  TOOL DOCS (from registered tool table).
- **Open quality questions (tracked):** cross-domain edge precision (blind eval +
  precision@budget), PDF section hierarchy (flat doc→page today), prompt-injection,
  human-in-the-loop curation.

## Code Understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/` graph = CURRENT, rebuilt continuously over THIS Rust-era tree (SPEC.md, docs/,
personas, config, xtask, crates). Repo's knowledge graph = MANDATORY first stop for
repo/spec/architecture context. Order:

1. **Graphify MCP (MANDATORY-FIRST, every agent + orchestrator):** `graph_stats` (loaded + scale)
   → `query_graph` on task topic → `get_node`/`get_neighbors`/`shortest_path`/`get_community` to
   walk subgraph. Locate right SPEC sections/docs/files BEFORE reading. Graph augments — never
   replaces — real bytes.
2. **Uncommitted/live Rust:** `rust-analyzer` via LSP (symbols, refs, diagnostics, rename safety),
   `Grep`/`Glob` locate, `Read` exact bytes.
3. **External/library semantics:** Context7 + `docs.rs` + `cargo doc`. Verify vs pinned version in
   `docs/DEPENDENCIES.md`, not memory.
4. **bage node contract:** `HYLLA_NODE_CONTRACT.md` in bage repo (`docs/legacy-reference/` mirror =
   Go-era snapshot — reference only, verify vs bage@main).

Bash searches: prefer `rg` over `grep` (2-10× faster, gitignore-aware); add `--no-ignore` when the
target is gitignored (`target/`, caches) — rg silently skips those by default. The Grep TOOL is
already ripgrep-backed; no rewrite hook (silent result changes violate fail-loud).

### Graphify freshness (HARD RULE — graph only useful if CURRENT)

- **Orchestrator keeps `graphify-out/graph.json` current.** Refresh via graphify skill
  (`/graphify . --update` — incremental, cache-backed) at BOTH points, unconditionally:
  (a) immediately after EVERY commit; (b) BEFORE dispatching any Workflow/ultracode wave when any
  tracked file newer than `graphify-out/graph.json` (check: `git status` + mtimes).
- Graphify MCP **hot-reloads `graph.json` on mtime change** — rebuild suffices; never restart
  server for freshness.
- `graphify hook install` post-commit hook covers code-file AST deltas; doc/config/persona changes
  still need orch's `/graphify . --update` — hook does NOT make the rule optional.
- **Every subagent runs graphify-first** (persona mandates; spawn prompts repeat). Transcript with
  zero graphify calls before substantive work = process violation → audit finding.

Hylla = PRODUCT being built — never the agents' code-understanding tool.

## Tech Stack (Rust)

**Dependency policy (load-bearing):** absolute latest STABLE of every dep. No old-pin workarounds —
`latest` buggy → fix underlying conflict, never downgrade. `[patch]`/git `rev` = security/forks
only. Verified pins + sources: `docs/DEPENDENCIES.md`; audit before each wave.

- **Language:** Rust (current stable + latest edition) · async on `tokio`.
- **Workspace:** cargo workspace; crate-per-bounded-domain (see `docs/RUST_REWRITE_EVALUATION.md` §
  "Proposed Cargo Workspace Crates"). `xtask` (matklad pattern) = gate runner.
- **Storage:** DGraph (`tonic`/`prost` over api.proto, `dgraph/standalone:v25.3.5` integration) +
  embedded turso/`hylla-io/flyta`. Search via storage capability (FTS + vector).
- **Parsing:** `hylla-io/bage@main` (tree-sitter). **Docs:** `pdfium-render` + bundled pdfium.
- **LLM seam:** `Embedder` + `AnalogyJudge`/`ChatModel` traits; OpenAI-compat adapter (`reqwest` →
  Ollama) = default embeddings/judge path; MCP sampling optional-fast-path only.
- **MCP:** `rmcp` (official Rust SDK), stdio transport.
- **CLI:** `clap` (derive) + typed `Report` seam, global `--json`.
- **FE:** Tauri v2 + SolidJS + Vite + TypeScript; Playwright e2e.
- **Config:** ONE `hylla-config` crate = sole reader of `std::env`/config files (fail-loud,
  provenance-tracked layered cascade).

## Build Verification

- **Merge gate = `cargo xtask ci`** (fmt + clippy -D warnings + nextest + llvm-cov floor + storage
  contract suite). Fix broken xtask targets; never bypass to go green.
- Raw `cargo build`/`test`/`clippy` fine locally; `cargo xtask ci` must pass before any commit +
  before push.
- **Coverage floor = 70% (hard fail).** Env-gated tests: `#[ignore]` + nextest profiles → skipped
  tier reports SKIP, never false PASS.
- **Integration tier opt-in** (real DGraph/Ollama via testcontainers) — run when change touches
  live storage/provider/MCP behavior. `docker` must be up.

## Rust Development Rules

- **Simplicity base rule (structure/style):** smallest concrete design; YAGNI is the default
  posture — no speculative traits/layers/config. Traits-as-ports ONLY at real seams (≥2 impls
  existing or SPEC-planned: storage, LLM, parser); dependency inversion there, nowhere ceremonial.
  **YAGNI restrains speculation, not the spec** — a fully-planned spec'd feature gets its designed
  structure built out completely; never "simplify away" decided design. TDD-first where practical
  (doc → tests → impl). Idiomatic Rust (naming, module layout, import grouping).
- **Docstrings MANDATORY, dense (all agents, HARD RULE):** every public item gets rustdoc (FE:
  TSDoc) — Comms-Protocol register: telegraphic, information-dense, *why* > what, zero filler.
  Missing docstring = QA finding; verbose narrative docstring = QA finding.
- **Errors:** `thiserror` typed/library, `anyhow` bin edges only; wrap with context; branch typed
  variants, never string-match; never swallow (`let _ =` needs why-comment).
- **Concurrency:** bounded (`tokio` + limiter/`JoinSet`, no unbounded fire-and-forget); every task
  cancellable via passed token/`ctx`; cleanup on drop; `Send`+`Sync` explicit.
- **Tests:** co-located `#[cfg(test)]` + `tests/`; `nextest`. **ALL storage paths = real
  testcontainers (DGraph v25.3.5) + real bage parsing + real-data fixtures — NO behavioral
  mock/fake/stub.** Fake OK ONLY as real-data provider or observation-only spy. LLM seam = Ollama
  local + Claude Haiku (real, cheap), opt-in. Embedded turso in-process-testable without Docker
  (fast tier) — verify.
- **Dependencies:** orch may `cargo add`/`cargo update` (always latest); agents NEVER (surface to
  orch). No speculative pre-adds.
- **No silent caps anywhere:** every read cursor-drained; truncation explicit + reported.
- **Reference lookups:** Context7 + `docs.rs` before unfamiliar APIs and after any failure.

## Tauri FE + Playwright (mandatory for UI work)

- FE QA/verification = Playwright vs REAL Tauri backend (tauri-driver / dev server exposing
  `FeApi`), NEVER binding-less standalone Vite (silent false-PASS empty state). Orch passes
  live-backend URL into FE spawn prompts.
- SolidJS `createResource` swallows thrown errors — QA MUST check `[role="alert"]`/
  `[data-tone="error"]` counts beyond `console.error`. Verdict can't be `pass` without recorded
  Playwright run.
- Graph view dogfooded at real corpus scale (thousands of nodes), never empty/fixture.

## Project Structure (target)

- `crates/` — workspace members (core, ports, storage + adapters, parsers, ingest, doc, enrich,
  concept, llm, search, findings, checks, deps, edit, gdd, mcp, config, cli, fe-api, test-support).
  Full list: evaluation doc.
- `app/` — Tauri v2 desktop app (`src-tauri/` + SolidJS TS frontend).
- `xtask/` — gate runner bin crate.
- `docs/` — `RUST_REWRITE_*`, `DEPENDENCIES.md`, `legacy-reference/` (Go-era snapshots).
- `SPEC.md` — the product spec.

## Safety

- Never delete files/directories without explicit approval.
- Never run commands outside the project worktree root.
- Never push to any remote without explicit request.
- Secrets out of config — prefer env overrides.
- Docker up before integration tests (testcontainers).

## Bare-Root & Worktree Discipline

Bare repo one level up (orchestration root); primary worktree `main/` (real work); sibling lanes =
parallel branches. Confirm `pwd` before edits/tests/commits. Worktree completion (sync/merge/push/
delete) consent-gated — ask before `fetch`/`pull`/`merge`/`rebase`/`push`/`worktree remove`/
`branch -d`. `rust-analyzer` targets active worktree — resync after switching checkouts.

## Git Commit Format

Conventional-commit `type(scope): message`, lowercase except proper nouns/acronyms (HTTP, CLI,
JSON, MCP, SARIF, PDF). **Subject-line only — no body/bullets/trailers/trailing period.** ≤~72
chars; doesn't fit = too bundled, split. Types: `feat`, `fix`, `refactor`, `chore`, `docs`,
`test`, `ci`, `style`, `perf`, `build`.

## Recovery After Session Restart

1. `git status` + `git log --oneline -20`. 2. `TaskList` for phase state. 3. Re-read
`docs/RUST_REWRITE_LESSONS.md` + `docs/RUST_REWRITE_EVALUATION.md` + `docs/DEPENDENCIES.md`.
4. `cargo xtask ci` to confirm green. Memory at
`~/.claude/projects/<encoded-cwd>/memory/MEMORY.md` (auto-loaded) = standing rules + handoff.
