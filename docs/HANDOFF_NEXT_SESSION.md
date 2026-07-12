# HANDOFF — next session (written 2026-07-10)

> THE resume doc. Forward-looking only. Read with `docs/MVP_BUILD_PLAN.md` (rulings header).
> Method: Workflow-tool orchestration, adversarial QA pairs, orchestrator-only git,
> graphify-first grounding (now HARD RULE, see CLAUDE.md).

## 0. Standing state

- **Internal MVP-milestone build shipped and proven** (2026-07-08): `main` pushed, GitHub CI
  green; local `cargo xtask ci` 613/613 tests, 89.2% coverage; killer feature demonstrated
  end-to-end (`docs/ANALOGY_OPENAI_RUN.md`). **Product is PRE-MVP, building toward `v0.1.0`** —
  no successor/"v2" framing anywhere (dev ruling 2026-07-10 + SPEC line 15). Unchanged this
  session — this session was governance + env.
- This session (2026-07-10): full governance overhaul UNCOMMITTED; Fable rollout plan agreed;
  big disk cleanup; Docker Desktop app lost to an interrupted cask upgrade (data intact — see §3).

## 1. UNCOMMITTED TREE — commit first

Suggested split (subject-only conventional commits):
- `chore(agents): graphify-first + comms protocol + tauri-era persona rewrite` — 9 rewritten
  `.claude/agents/ta-*.md`, 4 deleted fe axis twins, CLAUDE.md rewrite+compression.
- `chore(hooks): agent audit TOON hook + subagent git gate` — `.claude/hooks/agent_audit.py`
  (patched: SubagentStop persist-only — inline additionalContext DERAILED subagent final reports,
  3/3 observed; graphify verdict scoped ta-* only), `.claude/hooks/subagent_gate.py` (25/25 test
  suite), PreToolUse wiring in `.claude/settings.json`.
- `build: dev-profile debuginfo trim` — root `Cargo.toml` (`debug = "line-tables-only"` +
  `[profile.dev.package."*"] debug = false` + opt-in `[profile.debugging]`), same appended to
  `app/src-tauri/Cargo.toml`.
- `chore: compress-docs skill` — `.claude/skills/compress-docs/` (+ copy at `../.claude/skills/`).
- devcontainer deletion (hylla; tillsyn is its own repo) — fold into a `chore` commit.
- `graphify-out/` rebuild (3938 nodes / 8700 edges / 232 communities, full corpus incl.
  crates+app; auto-labeled).
AFTER commit: `/graphify . --update` (persona deletions + new docs), per freshness rule.

## 2. Fable rollout — agreed, NOT executed

Tier matrix RATIFIED + ENCODED 2026-07-10 (items 1 + 5 DONE); execute remaining 2,3,4,6,7,8:
1. ~~Model tiering~~ **DONE** — build + research tier matrices in CLAUDE.md §Model tiers (TOON
   format), `tier` field added to both planning personas' output specs. Research floor = sonnet
   (never haiku), fable = consequence-triggered; research dispatches always pass explicit `model:`.
2. **Per-stage `effort`** in wave scripts (low mechanical / high falsification+planning). RATIFIED.
3. **Schema-forced verdicts** — `agent(..., {schema})` for QA pass|fail + per-criterion evidence.
   RATIFIED.
4. **Saved wave workflow** `.claude/workflows/build-wave.md`: pipeline(units) → builder →
   proof∥falsification (schema verdicts) → closeout, graphify-freshness pre-check + TOON-audit
   read built in, **+ terminal audit-and-reflection phase** (what slowed/failed/improved → feed
   back into governance docs) — dev-requested addition. RATIFIED.
5. ~~TOON audit read~~ **DONE** — mandatory pre-verdict TOON-audit read encoded in CLAUDE.md
   §Dispatch.
6. **Nightly routine, 7:00 AM America/Los_Angeles** (via `/schedule`): `/graphify . --update` +
   `cargo xtask ci` health + deps-freshness audit (latest-stable policy) + `cargo sweep
   --recursive --time 7 ~/Developer/hylla` + `cargo llvm-cov clean --workspace`. Prereq:
   `cargo install cargo-sweep` (0.8.0, unmaintained-but-functional; verify at install). RATIFIED.
7. **Milestone `/code-review ultra` gate** pre-push-to-main, SIZE-GATED: proposal = only when push
   touches >~400 prod LOC OR >8 files OR any storage/GDD/MCP contract surface; doc-only/trivial
   skips. Dev wants it — CONFIRM thresholds.
8. **Memory-file prune** — 8 superseded Go-era handoff files in
   `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/` still recall-eligible;
   dev consented delete; needs dev-run rm (`rm -rf`/bulk rm deny-listed for agents). Index
   MEMORY.md already compressed −59%.

## 3. Open rulings / blocked

- **Task #1 (tracker): Ollama → OpenRouter LLM test tier.** BLOCKED on dev ruling: OpenAI-compat
  system design (base-URL/auth config shape, per-model thresholds for remote model names,
  embeddings provider, CI cost gating). DO NOT IMPLEMENT first. Context: all local Ollama models
  deleted 2026-07-10; `ollama_live.rs` / `analogy_llm.rs` tier reports SKIP. Reference input:
  Go-era user config (provider cascade w/ OpenRouter embeddings prewired, e.g.
  `qwen/qwen3-embedding-8b`) — in git history (`docs/legacy-reference/`, deleted 2026-07-10).
- **Docker Desktop app missing via INTERRUPTED CASK UPGRADE** (evidence:
  `/opt/homebrew/Caskroom/docker-desktop/4.77.0,228796.upgrading`; app bundle gone, CLI gone).
  DATA INTACT: `~/Library/Containers/com.docker.docker` (103G — all containers/images/volumes)
  was NEVER deleted. Fix: `brew reinstall --cask docker-desktop`, launch, verify containers back,
  THEN reclaim space properly from inside Docker (`docker system df` → selective prune + VM disk
  shrink). NEVER delete the data dir.
- **`~/.claude/hooks/pre_tooluse_block_subagent_git.sh`** — orphaned global git-blocker (wired
  nowhere; superseded by project `subagent_gate.py`). Recommend delete; needs dev rm.
- **`build.build-dir`** (stable 1.91; shared hashed build dir across worktrees) — adopt once
  rust-analyzer support lands; watch rust-analyzer#20150.

## 3.5 Optional dev-QoL (dev-ratified, do when convenient)

- **`hylla` on PATH as the Rust binary** (Go-era `~/go/bin/hylla` purged 2026-07-10; `which hylla`
  currently empty): `ln -s ~/Developer/hylla/hylla/main/target/release/hylla ~/.local/bin/hylla`.
  Survives debug cleans; breaks only if `target/release` is cleaned → rebuild
  `cargo build --release` (also required by `.mcp.json`'s hylla MCP entry).
- `wails` + `mage` stay in `~/go/bin` — dev ruling: do NOT touch (other projects may use).

## 4. Environment deltas this session (context only)

- Global: rtk 0.43.0 rewired (`rtk hook claude` PreToolUse); `~/.claude/CLAUDE.md` trimmed to
  graphify + `@RTK.md`; Go-era gopls-refresh hook + `Bash(mage:*)` allow removed; `typescript-lsp`
  plugin enabled — **binary still missing**: `npm i -g typescript-language-server typescript`.
- Project hooks live: `agent_audit.py` (TOON audits → `.claude/agent-audits/`),
  `subagent_gate.py` (subagents read-only git, fail-closed, allow-list).
- Disk: hylla `target/{debug,llvm-cov-target,doc}` + `app/src-tauri/target` cleaned; KEPT
  `target/release` (hylla MCP binary per `.mcp.json`). First build post-clean recompiles world —
  verify new dev profile keeps target/ small. sibling-repo targets (bage/lagom) cleaned by dev. Ollama + old HF/omlx
  model caches cleaned by dev.
- `compress-docs` skill installed (project + bare root); rollback = git (no `.original` backups);
  non-git targets need explicit no-undo OK.
