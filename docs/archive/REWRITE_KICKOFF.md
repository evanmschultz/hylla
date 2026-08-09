> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# HYLLA RUST REWRITE — SESSION KICKOFF (paste or reference this to start)

You are resuming the Hylla project at the start of the FULL RUST REWRITE.
The Go MVP merged via PR #2 (2026-07-07); this `main` worktree is the rewrite home.
The prior session's complete context is in three committed docs — READ IN ORDER:

1. `docs/RUST_REWRITE_LESSONS.md` — experience report + ALL LOCKED DECISIONS (two rounds)
2. `docs/RUST_REWRITE_EVALUATION.md` — 12-subsystem KEEP/CHANGE/DROP + Rust trait sketches + open questions
3. `SPEC.md` — v1 spec (the spec-delta section of the evaluation maps what survives)

## STEP 0 — restore session state (new container = fresh ~/.claude)
- Restore memory: `mkdir -p ~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla-main/ && cp -r .claude-transfer/memory ~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla-main/` (also copy to the polyglot-keyed path if /memory doesn't auto-load). Then `rm -rf .claude-transfer`.
- Dev runs `gh auth login` (regular terminal) if gh is logged out.
- Stack check: storage = embedded libsql (in-process, no server/Docker); Mac Ollama at host.docker.internal:11434 (qwen3-embedding:8b); `bin/hylla serve` works via `.mcp.json` (already retargeted to main paths, uncommitted).

## LOCKED DECISIONS (do not relitigate — full text in LESSONS §6)
Full Rust, no Go · rust-bage = `hylla-io/bage@main` · storage trait with ONE adapter (dev ruling 2026-07-10, prior graph-DB backend dropped): embedded libsql (Graph+Keyword+Vector+GraphRAG, in-process, no Docker — search tools = thin projections over it) · Tauri + SolidJS + TS FE from scratch, NO stil, Claude designs it (clean/simple/pretty; fix the graph-view failures: decl-level default, block folding, force/cluster layout, names not IDs) · same repo from main · GDD edit leg IN slice one (xxHash region-anchor contract vs rust-bage) · REAL time-travel versioning (window-closing apply, as_of_version reads) · persistent slug registry + rename alias edges · pdfium bundled per-platform · enrichment/concepts stay agent-driven (MCP tool trio + enrichment_ready); embeddings via Ollama openai-compat; sampling optional-fast-path only.

## PROPOSED DEFAULTS (dev may veto; else proceed)
Single `hylla_search` tool w/ mode param · search indexes owned by storage trait · analogy = embeddings prefilter + agent-driven pairwise judge (link_candidates/submit_links) · batch submit_summary w/ per-item results · anon blocks ineligible, content folds into parent context · domain taxonomy config-seeded + agent-proposed extensions · scanners = SARIF ingest + shell-out wrappers (drop native analyzers) · merge gate = `cargo xtask ci` only · dev-loop macOS-host-first, devcontainer for CI-parity.
RESOLVED: embedded libsql is in-process for `cargo test` (no Docker) — fast tier runs the real adapter.

## TASK SEQUENCE
1. (consent given?) Retire old branch: `git worktree remove ../polyglot-foundation && git branch -d polyglot-foundation && git push origin --delete polyglot-foundation` — ASK FIRST if not yet approved.
2. Repo cleanup commit — PROPOSE the delete list for approval before touching anything (Go tree, legacy root MDs, stale docs), include: retargeted `.mcp.json`, `.devcontainer/devcontainer.json` workspaceFolder→main + ADD a persistence mount for ~/.claude (tonight's lesson: memory/auth die on container switch), CI rewrite for Rust. NOTE: CLAUDE.md/AGENTS.md need full rewrite for the Rust era — CLAUDE.md edits go via ta MCP (`CLAUDE.<slug>` records) if ta is wired, and the ta-go-*/ta-fe-* personas need rust-era replacements.
3. Draft SPEC v2 from the evaluation's spec-delta + locked decisions; dev reviews.
4. Scaffold the cargo workspace per the evaluation's trait sketches (core ports crate; storage trait + embedded libsql adapter; ingest; enrich; concept; mcp; cli; xtask). bage as git dependency initially.
5. Tauri FE design brief (Claude authors the design system + graph-view spec) → then build waves.
Method: LEAN + Workflow-tool build→adversarial-review waves; orchestrator = sole committer; mage rules become cargo-xtask rules; ALWAYS verify "latest" versions with a research agent before pinning.
