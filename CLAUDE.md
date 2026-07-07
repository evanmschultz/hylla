# Hylla — Project CLAUDE.md (Rust rewrite)

> **METHODOLOGY = LEAN + Workflow-tool orchestration.** Read `docs/RUST_REWRITE_LESSONS.md`
> (locked decisions + experience report) and `docs/RUST_REWRITE_EVALUATION.md` (12-subsystem
> KEEP/CHANGE/DROP + Rust trait sketches + cargo workspace layout + spec-delta) FIRST. `SPEC.md`
> is the product spec (v2 in progress). The Go MVP is retired; its history is preserved in `main`
> via PR #2. This is a **from-scratch pure-Rust rebuild** — there is no Go, no Wails, no stil.
>
> **ALWAYS RESEARCH WITH AN AGENT BEFORE ASSUMING A "LATEST" VERSION.** Never infer "latest"
> from training data, a host tag, or an old pin. Dispatch a web-research agent, confirm the
> concrete artifact (crates.io / docs.rs / GitHub release) is real and current, cite the source.
> "I think it's vX" is never acceptable. Verified pins live in `docs/DEPENDENCIES.md`.

## Coordination Model — LEAN + Workflow

- **The parent session is the orchestrator.** Every other role (planner, builder, reviewer,
  researcher, closeout) is a subagent dispatched through the built-in **`Workflow` tool** —
  build→adversarial-review pipelines with `ta-*` personas as `agentType` inside the script.
  NEVER a direct `Agent(subagent_type:'ta-...')` call; wrap even a single task in a 1-item Workflow.
- **The orchestrator NEVER writes production Rust/TS.** It plans, routes, dispatches, reviews
  agent output against the real tool-call stream, transitions task state, and runs the commit.
  It reads code for planning; it writes only: governance/docs (`CLAUDE.md`, `AGENTS.md`, `README.md`,
  `SPEC.md`, `docs/*`), config (`.mcp.json`, `.gitignore`, `.github/`, `.devcontainer/`,
  `Cargo.toml` workspace wiring), and task records.
- **Work tracking = built-in Task tools** (`TaskCreate`/`TaskUpdate`/`TaskList`). The `ta`
  cascade substrate and its measured-atomicity-droplet ceremony are RETIRED with the Go era.
- **Auto-advance.** Drive to completion; do not ask per-tick "say go". STOP only for: (a) a genuine
  design fork the spec/lessons/memory can't resolve, (b) a hard blocker (missing dep, failing gate
  you can't fix), (c) a destructive/outward action (`git push`, PR, remote delete), (d) a QA verdict
  that needs a human ruling.

### Dispatch — `Workflow` tool ONLY

Per-role model + Rust-era personas (`.claude/agents/ta-*.md`; the persona `tools:` frontmatter is
the hard allowlist). Launch independent siblings in ONE message for concurrency.

| Role | Persona | Model |
|---|---|---|
| Planning | `ta-rs-planning` / `ta-fe-planning` | opus |
| Review (proof) | `ta-rs-qa-proof` / `ta-fe-qa-proof` | sonnet |
| Review (falsification) | `ta-rs-qa-falsification` / `ta-fe-qa-falsification` | sonnet |
| Builder | `ta-rs-builder` / `ta-fe-builder` | sonnet |
| Closeout | `ta-closeout` | opus |

Adversarial review is a parallel pair (proof ∥ falsification). After EVERY dispatch, **audit the
tool-call stream** — self-reported "verdict: pass" is not authoritative; if the stream doesn't show
the required edits/tests, the work didn't happen → re-dispatch.

## Git — orchestrator-only (HARD RULE)

The orchestrator is the SOLE actor that may run any history/remote-mutating git command (`commit`,
`push`, `add`/stage, `merge`, `rebase`, `reset`, `checkout -b`, `branch`, `tag`, `stash`, `restore`).
NO subagent of any role may EVER mutate git or the remote — subagents get read-only git
(`diff`/`status`/`log`/`show`). Unconditional; overrides any spawn instruction. Orch injects the
read-only-git clause + a `<TA_ALLOWLIST>` scope block into every scoped builder spawn; the
`.claude/hooks/ta_action_gate.py` PreToolUse hook enforces the file/bash allowlist at the tool layer.

## Product Architecture & Decided Design Constraints

DECIDED and load-bearing for every wave. These describe the product Hylla IS.

- **Hylla = deterministic PROVIDER, not an agent harness (SPEC §1.1.20).** Two tiers: Hylla supplies
  grounded graph context; the consuming agent harness reasons. A **debrief** returns a graph-group +
  findings + `suggested_next` + UNKNOWNS — never a verdict, never a decision. The agent decides.
- **Debrief is the graph-pull primitive** (plural **debriefs**). Wire names are `hylla_debrief_*`;
  `skill` is reserved for the harness layer. No legacy `hylla_skill_*` aliases in the greenfield build.
- **Killer feature = cross-domain concept groups.** Link DISPARATE sources (code ⇄ paper ⇄ dataset ⇄
  config) via LLM-judged analogy over ENFORCED bottom-up hierarchical summaries grounded in ALL
  containment children. Analogy = **embeddings PREFILTER + LLM pairwise VERDICT** (both), not
  slug-match; concept nodes carry real summaries (not labels) as embed/judge input. ONE global
  physical concept node per slug at corpus scope. Per-model thresholds — never universal constants.
- **Summary enforcement = child-completeness gate + MCP tool pair.** `hylla_enrichment_context`
  (pull containment children) + `hylla_submit_summary` (write the grounded summary), CONTAINMENT-scoped.
  A summary cannot land until every containment child is summarized — bottom-up, no gaps. Enrichment
  is **agent-driven by default** (tool trio + a new `hylla_enrichment_ready` dep-leveled batch feed);
  MCP sampling is an optional fast path only (unavailable in Claude Code — confirmed live).
- **Storage = ONE trait, BOTH adapters day-one:** DGraph AND an embedded SQLite-lineage engine
  (`hylla-io/flyta` / turso). Single atomic `apply(ChangeSet)` write primitive; reads are
  **cursor-drained by default** — explicit `limit` is the ONLY truncation and truncation is always
  reported. Search tools are thin projections over the storage search capability.
- **Versioning = REAL time-travel.** Window-closing in the atomic `apply()` (history rows actually
  exist), `as_of_version` reads work. Forward-only ingest + identity-triple upserts. **Persistent slug
  registry** (stable-on-first-encounter) + rename alias edges (§6.9).
- **GDD edit leg ships IN SLICE ONE.** File-first two-phase dual-write coordinator (prepare/commit/
  rollback), region-anchored edits honoring the **xxHash64 region-anchor contract** against rust-bage.
- **Vulnerability = cross-surface JOIN, not re-detection.** Ingest OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy output as SARIF; Hylla's value is JOINING findings across surfaces in the graph.
- **Parsing = native Rust tree-sitter** via `hylla-io/bage@main` (Rust crate; Go on `go-legacy`).
  `HYLLA_NODE_CONTRACT.md` lives in the bage repo. Lossless doc ingestion (content-addressed
  BlobStore + pdfium page render + per-page text) carries over; pdfium bundled per-platform.
- **FE = Tauri v2 + SolidJS + TypeScript, from scratch, NO stil.** A small hand-rolled, self-consistent
  design system; clean/simple/pretty. Graph view fixes the v1 failures: decl-level default granularity,
  block folding, force/cluster layout, names-not-IDs, concept groups as communities. Never validate
  against empty/fixture states.
- **FIVE NEW INVARIANTS (SPEC v2):** §1.1.22 NO SILENT CAPS · §1.1.23 SEARCH-FIRST · §1.1.24
  AGENT-DRIVEN ENRICHMENT is the default write path · §1.1.25 PER-MODEL THRESHOLDS · §1.1.26
  GENERATED TOOL DOCS (from the registered tool table).
- **Open quality questions (tracked):** cross-domain edge precision (blind eval + precision@budget),
  PDF section hierarchy (flat doc→page today), prompt-injection, human-in-the-loop curation.

## Code Understanding

The Rust tree is greenfield and NOT graphified — the `graphify-out/` graph (if present) is Go-era and
stale. Understand code with, in order:

1. **Uncommitted / live Rust:** `rust-analyzer` via LSP (symbols, refs, diagnostics, rename safety),
   `Grep`/`Glob` to locate, `Read` for exact bytes.
2. **External / library semantics:** Context7 + `docs.rs` + `cargo doc`. Verify APIs against the
   pinned version in `docs/DEPENDENCIES.md`, not memory.
3. **bage node contract:** read `HYLLA_NODE_CONTRACT.md` in the bage repo (mirror in
   `docs/legacy-reference/` is the Go-era snapshot — treat as reference, verify against bage@main).

Hylla is the PRODUCT being built — never the agents' code-understanding tool.

## Tech Stack (Rust)

**Dependency policy (load-bearing):** absolute latest STABLE versions of every dependency. No pinning
to old versions as a workaround — if `latest` has a bug, fix the underlying conflict, never downgrade.
`[patch]`/git `rev` pins are for security patches or forks, NOT "make latest work" hacks. Verified pins
+ their sources live in `docs/DEPENDENCIES.md`; audit before each wave.

- **Language:** Rust (current stable toolchain + latest edition) · async on `tokio`.
- **Workspace:** cargo workspace; crate-per-bounded-domain (see `docs/RUST_REWRITE_EVALUATION.md` §
  "Proposed Cargo Workspace Crates"). `xtask` (matklad pattern) is the gate runner.
- **Storage:** DGraph (`tonic`/`prost` over api.proto, `dgraph/standalone:v25.3.5` for integration)
  + embedded turso/`hylla-io/flyta`. Search via the storage capability (FTS + vector).
- **Parsing:** `hylla-io/bage@main` (tree-sitter). **Docs:** `pdfium-render` + bundled pdfium.
- **LLM seam:** `Embedder` + `AnalogyJudge`/`ChatModel` traits; OpenAI-compat adapter (`reqwest` →
  Ollama) is the default embeddings/judge path; MCP sampling optional-fast-path only.
- **MCP:** `rmcp` (official Rust SDK), stdio transport.
- **CLI:** `clap` (derive) + a typed `Report` seam with a global `--json`.
- **FE:** Tauri v2 + SolidJS + Vite + TypeScript; Playwright for e2e.
- **Config:** ONE `hylla-config` crate is the sole reader of `std::env` / config files (fail-loud,
  provenance-tracked layered cascade).

## Build Verification

- **Merge gate = `cargo xtask ci`** (fmt + clippy -D warnings + nextest + llvm-cov coverage floor +
  the storage contract-test suite). Fix a broken xtask target; never bypass it to go green.
- Raw `cargo build`/`test`/`clippy` are fine for local iteration; `cargo xtask ci` is the aggregate
  gate that must pass before any commit lands and before push.
- **Coverage floor = 70% (hard failure).** Env-gated tests use `#[ignore]` + nextest profiles so a
  skipped tier reports SKIP, never a false PASS.
- **Integration tier is opt-in** (real DGraph/Ollama via testcontainers) — run when a change touches
  live storage/provider/MCP behavior. `docker` must be up.

## Rust Development Rules

- **Structure/style:** hexagonal, ports = traits, dependency inversion; smallest concrete design (no
  speculative abstraction); TDD-first where practical (doc → tests → impl). Rustdoc on every public
  item explaining *why*. Idiomatic Rust (naming, module layout, `std`/third-party/local grouping).
- **Errors:** `thiserror` for typed/library errors, `anyhow` only at bin edges; wrap with context;
  branch on typed variants, never string-match; never swallow (`let _ =` with a why-comment).
- **Concurrency:** bounded (`tokio` tasks with a limiter / `JoinSet`, no unbounded fire-and-forget);
  every task cancellable via the passed cancellation token/`ctx`; cleanup on drop; `Send`+`Sync`
  boundaries explicit.
- **Tests:** co-located `#[cfg(test)]` + `tests/` integration; `nextest`. **ALL storage paths use
  real testcontainers (DGraph v25.3.5) + real bage parsing + real-data fixtures — NO behavioral
  mock/fake/stub doubles.** A fake is permitted ONLY as a real-data provider (real repo/paper/dataset
  fixture) or observation-only spy. LLM seam = Ollama local + Claude Haiku (real, cheap), opt-in.
  Embedded turso should be in-process-testable without Docker (fast tier) — verify.
- **Dependencies:** orch may run `cargo add`/`cargo update` (always latest); agents NEVER add/update
  deps (surface the need to the orch). Don't pre-add deps speculatively.
- **No silent caps anywhere:** every read is cursor-drained; any truncation is explicit + reported.
- **Reference lookups:** Context7 + `docs.rs` before coding an unfamiliar API and after any failure.

## Tauri FE + Playwright (mandatory for UI work)

- FE QA/verification runs Playwright against the REAL Tauri backend (tauri-driver / dev server exposing
  the `FeApi`), NEVER a binding-less standalone Vite server (silent false-PASS empty state). Orch
  passes the live-backend URL into FE agent spawn prompts.
- SolidJS `createResource` swallows thrown errors — QA MUST check `[role="alert"]`/`[data-tone="error"]`
  element counts beyond `console.error`. Verdict cannot be `pass` without a Playwright run recorded.
- Graph view must be dogfooded at real corpus scale (thousands of nodes), never empty/fixture states.

## Project Structure (target)

- `crates/` — the cargo workspace members (core, ports, storage + adapters, parsers, ingest, doc,
  enrich, concept, llm, search, findings, checks, deps, edit, gdd, mcp, config, cli, fe-api,
  test-support). See the evaluation for the full list + responsibilities.
- `app/` — the Tauri v2 desktop app (`src-tauri/` + the SolidJS TS frontend).
- `xtask/` — the gate runner bin crate.
- `docs/` — `RUST_REWRITE_*`, `DEPENDENCIES.md`, `legacy-reference/` (Go-era design snapshots).
- `SPEC.md` — the product spec (v2).

## Safety

- Never delete files/directories without explicit approval.
- Never run commands outside the project's worktree root.
- Never push to any remote without explicit request.
- Keep secrets out of config — prefer env overrides.
- Ensure Docker is running before integration tests (testcontainers).

## Bare-Root & Worktree Discipline

Bare repo one level up (orchestration root); primary worktree `main/` (real work); sibling lanes for
parallel branches. Always confirm `pwd` before edits/tests/commits. Worktree completion (sync/merge/
push/delete) is consent-gated — ask before any `fetch`/`pull`/`merge`/`rebase`/`push`/`worktree remove`/
`branch -d`. `rust-analyzer` targets the active worktree — resync after switching checkouts.

## Git Commit Format

Conventional-commit `type(scope): message`, all lowercase except proper nouns/acronyms (HTTP, CLI,
JSON, MCP, SARIF, PDF). **Subject-line only — no body, no bullet lists, no trailers, no trailing
period.** Keep under ~72 chars; if it won't fit, the change is too bundled (split it). Types: `feat`,
`fix`, `refactor`, `chore`, `docs`, `test`, `ci`, `style`, `perf`, `build`.

## Recovery After Session Restart

1. `git status` + `git log --oneline -20`. 2. `TaskList` for the phase state. 3. Re-read
`docs/RUST_REWRITE_LESSONS.md` + `docs/RUST_REWRITE_EVALUATION.md` + `docs/DEPENDENCIES.md`.
4. `cargo xtask ci` to confirm the tree is green. Memory at
`~/.claude/projects/<encoded-cwd>/memory/MEMORY.md` (auto-loaded) carries standing rules + handoff.
