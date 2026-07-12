# HANDOFF — next session (written 2026-07-12)

> THE resume doc. Forward-looking only. Method: Workflow-tool orchestration, adversarial QA
> pairs, orchestrator-only git, graphify-first (all HARD RULES — CLAUDE.md).

## 0. Read-first set (in order)

1. `CLAUDE.md` — constitution (updated 2026-07-12: libsql-only, ready-NOW feed).
2. `docs/REMEDIATION_AND_ENRICHMENT_PLAN.md` — **THE work plan**: tracks A (Go-era remediation
   U1–U9), B (enrichment gaps E1–E8), N (N1 libsql rename), C (GDD pre-MVP, G0 first) + open
   rulings R1–R9. **Discussion-gated: dev must say GO before any unit dispatches.**
3. `docs/ENRICHMENT_PARALLELISM.md` — canonical dev ruling 2026-07-12 (per-node unblocking,
   embeddings-at-creation, paper chunks, concept phases, per-node-type prompt templates +
   injection fence).
4. `docs/MVP_BUILD_PLAN.md` (rulings header) + `docs/DEPENDENCIES.md` (verified pins) +
   `docs/RUST_REWRITE_LESSONS.md`.

## 1. Standing state (2026-07-12 EOD)

- Tree CLEAN, `main` local at `docs: libsql-only storage naming repo-wide...`; **~10 commits
  UNPUSHED** (push = consent-gated, dev has not asked).
- `cargo xtask ci` GREEN (574 tests, 6 env-gated SKIPs, coverage >70 floor).
- graphify current: 3642 nodes / 7633 edges / 352 communities (hot-reloads on mtime).
- DGraph + testcontainers: PURGED repo-wide (committed 2026-07-10/12).
- turso/flyta: PURGED from all prose; flyta files deleted (correspondence, eval, dep-digest).
  Sole surviving 'turso' = literal crate name `hylla-storage-turso` (rename = unit N1, ratified,
  NOT executed) + external turso-crate rows in DEPENDENCIES comparison table.
- Zizmor fixture = verbatim zizmor 1.26.1 capture of current ci.yml (7 findings); hylla-findings
  + hylla-checks tests aligned, green.
- `hylla-gdd/src/drift.rs` deleted (dev-approved; coordinator owns conflict classification).
- SPEC updated: §1.1.22–§1.1.26 invariants added; §6.3.2 embeddings-at-creation; §6.3.3 prompt
  contract (fence + per-type templates); §6.6.7 paper chunks; §4.11.1 concept phases; §7.1
  per-node ready-NOW strengthened; edge model = edge_family + relation_kind (family-conditional
  Edge.Validate per §2.10).

## 2. Ratified rulings NOT yet executed (work units, discussion-gated)

- **U7 = option (b)**: fe-api ingest sync-return, delete fake-async run-map/SSE machinery.
- **U5**: registry↔router bidirectional parity; spec-check 5 ghost GDD wire names (SPEC-planned →
  mark `planned`, else delete); add `hylla_graph_edit`. **GDD must be FULLY working pre-MVP** —
  G0 inventory unit scopes that.
- **N1**: rename `hylla-storage-turso`→`hylla-storage-libsql` (+`TursoStorage`→`LibsqlStorage`,
  `TursoError`→`LibsqlError`); full site list in plan Track N (dir + 12 manifests + ~55 code
  sites; root Cargo.toml is glob — no member edit).
- **E1**: per-node-type prompt template system (dev ruling — NO generic prompt; code per block
  kind, papers per level, concepts per phase; fence + register; fail-loud on missing type).

## 3. Open rulings / blocked (dev must decide — R1–R9 detail in plan §Open rulings)

- **R1 / Task #1 (BIGGEST LEVER): LLM provider** (OpenRouter vs Ollama default; openai_compat has
  ZERO auth support). Blocks E4 (embeddings-at-creation) + E8 (cross-artifact). Reference input:
  Go-era user config in git history (`docs/legacy-reference/`, deleted 2026-07-10).
- R2 code-embed input · R3 embedding dim/table shape · R4 chunk params ownership · R5 ready-
  frontier edge kinds · R6 concept-summary durable home · R7 cross-artifact cadence/host ·
  R8 fence tokens (rec: ⟪HYLLA_DATA⟫ verbatim) · R9 defer §7.2 worker pool (rec: defer).
- Fable rollout remnants (2026-07-10 handoff): nightly routine via /schedule (item 6), milestone
  /code-review ultra size-gate thresholds confirm (item 7), memory-file prune of superseded
  Go-era handoffs (item 8, dev-run rm).

## 4. Environment gotchas

- **Homebrew `rust` formula shadows rustup** when present (`/opt/homebrew/bin` first in PATH) →
  `cargo xtask ci` fails "llvm-tools-preview not found". Check `which rustc` for `(Homebrew)`;
  workaround `PATH="$HOME/.cargo/bin:$PATH"`. Dev uninstalled it 2026-07-12 (again) — it returns
  as a brew dep; durable fix = PATH reorder in ~/.zshrc (dev's call). Memory file exists.
- graphify update flow: `detect_incremental` reports `deleted=0` even after file deletions
  (manifest quirk) — pass deleted paths MANUALLY as `prune_sources` to `build_merge`. Shrink
  guard (#479) trips on doc re-extraction consolidation — verify delta = replaced files, then
  `force=True`.
- `typescript-language-server` binary still missing globally (`npm i -g typescript-language-server
  typescript`) — typescript-lsp plugin enabled but dead until installed.

## 5. Wave order on GO (from plan)

Pre-wave: rulings R1–R9. Wave R1: N1 ∥ U1 ∥ U2 ∥ U3(fable-fals) ∥ U5(fable-fals) ∥ E1 ∥ E2 ∥ G0.
Wave R2: U7 ∥ U4 ∥ E3 ∥ E5 ∥ U9 + G-units. Wave R3: U8 ∥ E4. Wave R4: E6→E7→E8.
Every wave: `cargo xtask ci` + graphify refresh + TOON audits + adversarial pairs.
