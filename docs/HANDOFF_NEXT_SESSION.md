# Hylla MVP — endgame handoff (living doc; finalize statuses at gate-green)

> Written 2026-07-07 mid-endgame, updated as waves land. This is the post-compaction
> resume point: read this + `docs/MVP_BUILD_PLAN.md` (rulings header + appended rulings)
> before doing anything.

## Dev-ruled sequence (2026-07-07, verbatim intent — do not reorder)

1. **Finish MVP on `main` first** (endgame workflow → wave 8): all QA green, e2e dogfood
   proven, `cargo xtask ci` green locally, **`gh run watch` green on GitHub**, pushed.
2. **Add Hylla to the dev's system** (register the built `hylla serve` in `.mcp.json` /
   user scope) and run the real-usage tests BEFORE any flyta work — we need a clear,
   solid, metric-confirmed baseline of raw-libsql Hylla.
3. **flyta exchange happens on a NEW BRANCH, only after main is fully finished.**
   flyta = **libsql backend STRICTLY, never the Turso engine** (standing ruling).
4. **No release until the metric verdict is in**: flyta-hybrid vs raw-libsql Hylla,
   decided by measured comparison, not vibes.
5. **During the flyta check**: log every flyta issue found, using BOTH the graphify MCP
   AND the hylla MCP over the flyta codebase. This doubles as the hylla-vs-graphify
   parity/advantage check on real codebases (the LESSONS §3 scorecard): if hylla is not
   at least at parity AND showing advantages, that becomes work — find ways to make it
   better before release.

## State at last update (refresh before trusting)

- Waves 1–5 + remediation: green through adversarial QA (see MVP_BUILD_PLAN + git log).
  All 19 crates built; libsql adapter passes the full storage contract suite.
- Endgame workflow (`hylla-mvp-endgame`) in flight: F1 DuplicateNodeId (FE-lane blocker),
  F2 dgraph container stderr-readiness, F3–F5 dgraph client→apply→contract, F6 CLI finish,
  F7 cleanup + budgeted-BFS shortest_path hardening, W7.2 tauri shell, W7.3–7.5 FE views
  (Playwright via `pnpm test:e2e` against devserver `127.0.0.1:4952` — pinned).
- Lagom projections (packaging/lagom/, three sealed roles + double-initialize compat
  test) landed green. lagom wiring: `lagom serve --config <role>.toml -- hylla serve`.
- flyta v0.2.0 verdict: STAY for MVP (fails as_of_version time-travel + whole-ChangeSet
  atomicity; no find_edges; offset-only pagination). Hybrid tracks A (analytics) /
  B (search fusion) / C (storage, gated on upstream fixes) recorded in MVP_BUILD_PLAN.
  Eval digests: `docs/flyta-eval/*.md`. Q&A with flyta team answered (contract-suite
  consumption, ChangeSet semantics, cursor contract, i64-verbatim version shim, SCC
  leveling lift with attribution).

## Wave-8 checklist (the "last stuff" after compaction)

- [ ] Endgame workflow returns → audit results, fix-round anything red.
- [ ] `cargo xtask ci` full-workspace green (watch the 70% coverage floor; if
      integration-heavy crates drag it, fix xtask per-crate floors — never bypass).
- [ ] Killer-feature dogfood: `hylla` binary ingests THIS repo + `fixtures/papers/*.pdf`
      (quant-ph-0702225 + 1708.00887); agent-driven enrichment fleet over MCP
      (enrichment_ready → submit_summary bottom-up; gate must refuse-then-accept);
      submit_concepts; analogy prefilter+judge via Ollama (qwen3-embedding:8b, per-model
      thresholds from config); verify cross-domain analogous-to edges with provenance.
- [ ] GDD dogfood: region-anchored edit via hylla_graph_edit (prepare/commit file-first,
      graph write-back, Shifted/Conflict behaviors) on a real repo file.
- [ ] FE at real corpus scale: graph view over the whole ingested repo (thousands of
      nodes) — decl-level default, folding, names-not-IDs, concept communities. Leave a
      seeded devserver running for the dev (`cargo run -p hylla-fe-api --bin devserver --
      --seed-fixture`; UI `pnpm dev` in app/ → localhost:1420).
- [ ] Graphify bake-off (U8.2): side-by-side on real code-understanding queries; hylla
      must meet/beat the read-side scorecard (query/path/god-nodes/community/stats).
- [ ] Ship hygiene: retarget `.mcp.json` hylla entry to the built binary (target/release
      or `cargo run -p hylla-cli`), regenerated tool docs committed, QA minors folded.
- [ ] Push; `gh run watch` green; THEN write/finalize this handoff + dev adds hylla to
      their system config.
- [ ] Only after all of the above: create the flyta branch and run the exchange per the
      ruled sequence above.

## Standing constraints (unchanged)

Push to main authorized for this MVP run. Orchestrator-only: git, Cargo.toml, deps.
Workflow-tool orchestration with adversarial QA pairs; audit tool streams; no behavioral
mocks; no silent caps; latest-stable deps only; conventional single-line commits.
Session-limit deaths: resume workflows from cache after reset (proven pattern).
