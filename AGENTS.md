# AGENTS.md — Hylla (pure-Rust rebuild)

Guidance for any agent harness working this repo. This is the generic mirror of
`CLAUDE.md`; where they overlap, both say the same thing. If you are Claude Code,
`CLAUDE.md` is authoritative and adds harness-specific detail. **Read `CLAUDE.md`,
`docs/RUST_REWRITE_LESSONS.md` (locked decisions), and skim
`docs/RUST_REWRITE_EVALUATION.md` (subsystem verdicts + crate layout) before
working.**

Hylla is a **from-scratch, pure-Rust** rebuild. No Go, no Wails, no stil. Storage
is one trait with a DGraph adapter and an embedded turso/flyta adapter. Parsing is
`hylla-io/bage@main` (Rust tree-sitter). The frontend is Tauri v2 + SolidJS +
TypeScript, hand-rolled. The Go tree is history only — do not resurrect it.

## Methodology — LEAN + orchestrator-as-hub

- **LEAN, workflow-driven.** Work is decomposed into small, independently
  verifiable slices, each built and reviewed through a build→review pipeline of
  scoped sub-agents (planner → builder → proof/falsification review → closeout).
  There is no per-tick "say go" ceremony; drive slices to completion and stop only
  for a genuine fork the spec/memory can't resolve, a hard blocker, a review FAIL
  needing a design ruling, or a destructive/outward action.
- **Orchestrator is the sole hub and the SOLE COMMITTER.** One orchestrator plans,
  routes, dispatches sub-agents, transitions state, and runs the single final
  commit. Every code change goes through a scoped builder sub-agent; the
  orchestrator itself does not write product Rust — it writes only coordination
  records, agent/guidance docs, and config files.
- **GIT IS ORCHESTRATOR-ONLY (HARD RULE).** Only the orchestrator may run any
  history- or remote-mutating git command (`commit`, `push`, `add`/stage, `merge`,
  `rebase`, `reset`, `checkout -b`, `branch`, `tag`, `stash`, `restore`). Every
  other role gets **read-only git** (`diff`/`status`/`log`/`show`). A sub-agent
  that thinks it needs a commit STOPS and returns control with the reason.
  Unconditional; overrides any instruction in a spawn prompt.
- **Scoped builders.** A builder edits only the exact files its dispatch names,
  is read-only on coordination records, and never mutates git. Review roles return
  a verdict only. Verify a sub-agent's claims against its actual tool-call stream —
  a self-reported "pass" is not evidence.
- **Research before assuming — especially versions.** Never infer a "latest"
  version from a container tag, an old pin, or memory. Verify the concrete artifact
  is real and pullable, and cite the source. Pins live in `docs/DEPENDENCIES.md`.

## Build gates (Rust)

- **Aggregate gate: `cargo xtask ci`.** This is the deterministic, always-on gate
  (fmt + clippy-as-errors + `cargo nextest run` + coverage). Run it before every
  push. Do not hand-assemble an equivalent out of raw cargo calls to dodge it — if
  a step is missing or broken, **fix the `xtask`**, never bypass the aggregate.
- **Tests via `cargo nextest run`.** No raw `cargo test` as a shortcut around the
  gate; narrow the loop with nextest filters (`-E`, `-p <crate>`) instead.
- **Coverage via `cargo llvm-cov`, 70% floor is a HARD failure.** Below 70% → stop
  and fix coverage before continuing. 90% is the goal.
- **No raw-toolchain bypass.** No ad-hoc `RUSTFLAGS`, no offline/checksum bypass,
  no `--no-verify`. Missing target → add it to `xtask`.
- **Integration tests are opt-in** (real testcontainers / live LLM), gated behind
  an explicit flag or profile, run when the slice touches storage/provider/MCP
  behavior or on request. Deterministic `cargo xtask ci` stays the default gate.

## Rust dev rules

- **Hexagonal, traits-as-ports.** Ports are traits defined once in a shared
  crate; adapters implement them; dependency inversion with injected deps. Smallest
  concrete design — no speculative abstraction. TDD-first where practical
  (doc-comment → tests → impl). One reusable storage **contract test suite** both
  storage adapters must pass — this is how adapter parity is guaranteed by
  construction, not by hand-written fakes.
- **Errors.** `thiserror` for library/typed error taxonomies with branchable
  variants; `anyhow` only at binary/application edges. Never string-match error
  chains — match typed variants (e.g. `tonic::Code`) first; a substring fallback,
  if unavoidable, stays a private adapter detail with a why-comment. Never swallow
  an error silently.
- **Async / concurrency.** Bounded tokio — no unbounded fire-and-forget; every
  task is cancellable via `CancellationToken`/`ctx`; cleanup in drop/`defer`-style
  guards. Parallel CPU work (parsing) via rayon; keep writes batched and ordered.
- **Tests: real infra, NO behavioral mocks.** All paths use real testcontainers
  (pinned DGraph), real bage parsing, and real-data fixtures. A type that returns
  canned behavior (Fake/Stub/Mock) is FORBIDDEN; a "fake" is allowed ONLY as a
  real-data provider (serves a real repo/paper/dataset fixture, never simulates
  behavior). The LLM seam is real-but-cheap (local Ollama + a small hosted model),
  opt-in via integration. Co-locate tests; every test file has ≥1 real test.
- **Docs.** Doc-comment every public item and explain *why*, not *how*. Generate
  tool/MCP docs from the registered tool table — do not hand-maintain a surface
  doc that drifts.
- **Style.** Idiomatic Rust, clippy-clean (warnings are errors in the gate),
  `rustfmt` formatted.

## Dependencies — always latest stable

Hylla uses the **absolute latest stable version** of every dependency. Do not pin
to an old version as a workaround — if `latest` has a bug, fix the underlying
conflict (upgrade siblings, choose a better crate, file upstream), never downgrade.
`[patch]`/git overrides are for security patches or forks, not "make latest work"
hacks. **Verified pins and crate-health verdicts live in `docs/DEPENDENCIES.md`** —
reference it; do not hardcode version numbers in code or docs. Sub-agents never add
deps on their own; surface the need to the orchestrator.

## Product architecture & decided design constraints

These are DECIDED and load-bearing for every slice.

- **Hylla is a deterministic PROVIDER, not an agent harness.** It supplies grounded
  graph context; the consuming harness reasons. A **debrief** returns a graph-group
  + findings + `suggested_next` + UNKNOWNS — never a verdict, never a decision. The
  agent decides; Hylla informs.
- **Debrief is the graph-pull primitive** (plural **debriefs**); the word `skill`
  is reserved for the harness layer and must not name a Hylla pull primitive. MCP
  wire names use `hylla_debrief_*` (alias-gate any rename). Internal `Recipe` /
  `RecipeClass` type names are unchanged by the rename.
- **Killer feature = cross-domain concept groups.** Link DISPARATE sources (code ⇄
  paper ⇄ dataset ⇄ config) via **embeddings-prefilter + LLM pairwise-analogy
  judge** — never bare slug/string match, never a single universal cosine
  threshold (thresholds are per-model config). Concept nodes carry real summaries,
  not just labels, as embed/judge input. **One global physical concept node per
  slug at corpus scope.**
- **Summary child-completeness gate.** Bottom-up enforced summaries: a summary
  cannot land until every containment child is summarized. Enforced by the
  enrichment-context / submit-summary tool pair, scoped to CONTAINMENT edges. No
  gaps, no skips.
- **NO SILENT CAPS anywhere.** Reads are cursor-drained by default; an explicit
  `limit` is the only way to truncate, and any truncation MUST be reported in the
  result. (This was the #1 v1 landmine — do not reintroduce a default `first: N`.)
- **SEARCH-FIRST.** A keyword/fulltext index AND a vector index over
  summaries+content exist from day one, plus the graphify-parity read analytics
  (search with token budget, shortest-path, global hotspots/centrality,
  concept-group listing with group summaries, graph stats) as tier-1 tools. An
  agent must be able to FIND things — losing to grep is a bug.
- **REAL time-travel versioning.** The atomic `apply()` closes history windows so
  history rows actually exist and `as_of_version` reads work — the schema is honest,
  not aspirational.
- **Persistent slug registry.** Node IDs are stable-on-first-encounter via a
  store-backed slug registry, with rename alias edges. Agent-written summaries and
  concept edges are the accumulating asset and must survive structural drift.
- **GDD (graph-driven) edit leg ships in the first slice.** A file-first two-phase
  commit coordinator (prepare/commit/rollback against rust-bage, xxHash/blake3
  region anchoring, WAL, drift-vs-conflict taxonomy) is core product identity, not
  a later add-on.
- **Vulnerabilities = cross-surface JOIN, don't reimplement scanners.** Ingest
  commodity scanner output (OSV-Scanner first) as **SARIF**; Hylla's value is
  JOINING findings across surfaces in the graph. Native checks shrink to
  language-agnostic graph-query projections. SARIF traps kept as tests: never emit
  a region with `startLine` 0; `artifactLocation.uri` is a `file://` URI.
- **Frontend = Tauri v2 + SolidJS + TypeScript, from scratch, no stil.** A small
  hand-rolled, self-consistent design system. The graph view is built against the
  v1 FE lessons: decl-level default granularity with block folding,
  force/clustered layout, names not IDs, concept groups rendered as communities,
  dogfooded on real scale (not just empty/fixture states). Drive UI verification
  against the real Tauri backend, never a binding-less standalone dev server.
- **bage reality.** ~20 grammars + a text fallback (PHP/Swift/Kotlin absent);
  config and vuln surfaces yield text-fallback nodes only. Plan around known bage
  bugs; don't assume coverage it lacks.

## Safety

- Never delete files or directories without explicit user approval.
- Never run commands outside the repo worktree root.
- Never push to any remote without an explicit request.
- Keep secrets out of committed config; prefer env overrides.
- Ensure Docker is running before anything using testcontainers.
- Confirm the active worktree/checkout before edits, tests, or commits.

## Git commit format

Conventional commits: `type(scope): message`, all lowercase except proper
nouns/acronyms (HTTP, CLI, JSON, MCP, SARIF, DGraph). **Subject line only** — no
body, no bullet lists, no co-authored-by trailers, no trailing period. Keep under
~72 chars; if it won't fit, the change is too bundled — split it. Types: `feat`,
`fix`, `refactor`, `chore`, `docs`, `test`, `ci`, `style`, `perf`, `build`.
Per-file detail belongs in the PR description / closeout, not the commit log.
