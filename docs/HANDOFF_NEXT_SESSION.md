# HANDOFF — next session (rewritten 2026-07-13 EOD, mid-Track-V)

> THE resume doc. Method (HYLLA.md HARD RULES): Workflow-tool orchestration, adversarial QA
> pairs, orchestrator-only git, graphify-first, isolated-agent + audit rulings.

## 0. MANDATE FOR NEXT SESSION — INVESTIGATE FIRST, THEN TALK TO DEV (do NOT blind-resume build)

Dev directive (2026-07-13): **before touching any build**, dispatch WORKFLOW AGENTS to
investigate the full collection below + EVERY branch, build an accurate vision of where the
project actually is, THEN discuss with the dev — gaps, the path to MVP feature-completeness,
open questions — and get direction. Session ended mid-Track-V with unverified work on disk;
trust nothing un-re-verified.

**STEP 0 (dev-mandated, do FIRST before anything else): rebuild graphify for ALL branches** —
run `/graphify . --update` (or full rebuild) in EACH of the 5 worktrees (main, lane-core,
lane-persistence, lane-harness, lane-fe-terax) so every branch's `graphify-out/graph.json` is
current before the investigation reads it. lane-core especially — its tree changed since the
last graph. Only then proceed to the parallel investigation below.

Investigate (parallel readers, real bytes, graphify-first, anti-fabrication clauses):
1. **All 5 branches** (`git worktree list`): main + lane-core + lane-persistence + lane-harness
   + lane-fe-terax — actual HEAD, cleanliness, what each contains, `cargo xtask ci` state.
2. **lane-core's DIRTY tree** (§3) — reconstruct what L1 work is present, which units are
   verified vs not, decide salvage-vs-reset.
3. **Track V plan** (`docs/MVP_EXECUTION_PLAN.md` Track V V1–V7) + the ratified rulings
   (R-A..R-K in SPEC §3.1.2.x/§6.7.6.x, HYLLA.md §1) + the flag rulings captured in §5 here
   (the scratchpad file that held them is EPHEMERAL and GONE).
4. **Docs-need-updating list (§6)** — several known-stale/incomplete items.
5. **Memory** (`~/.claude/projects/<enc>/memory/MEMORY.md`) — standing rules + this session's new
   entries (version/snapshot model, lagom-ownership, static-substrate+skill-rename).

Deliverable of that investigation = a synthesis to the dev + a decision on how to proceed. NOT
an immediate build dispatch.

## 1. What happened this session (all committed on `main`, clean)

- **Versioning/GDD rulings R-A..R-K ratified + written into SPEC/HYLLA.md/plan/DEFERRED/
  GDD_GAP_INVENTORY/PLATFORM_VISION/handoff/memory** (three-tier temporal model: Snapshot =
  ingest-count i64 scaled `N*SCALE+seq`; Version = release identity i64 semver-bitpack /
  git-first-parent-ordinal; `hylla_gdd_commit` promotion; typed comparison predicates; branch =
  ArtifactRef filterable + lagom pinning; universal crash recovery; roadmap adds; CLI
  timestamp-default killed). Commits `979924f`, `eaf824a`, `ab9e9df`, `475a2b0`, `19fdf3d`.
- **debrief → skill RENAME ratified** (back to standard language; reverses "no legacy
  hylla_skill_*"). Sweep = plan unit **Sk1** (crate hylla-debrief→hylla-skill, wire
  hylla_debrief_*→hylla_skill_*, Recipe→skill def, docs+code ATOMIC). NOT done — until Sk1,
  hylla_debrief_* remains in code + SPEC. Commit `3492eff`.
- **Track S added** (static-analysis substrate, REQUIRED per SPEC §6.7.8/§6.2, UNBUILT):
  declaration-level nodes + system-created edges EXIST today (bage outline → node per
  declaration; polyglot; edges built by code, NEVER LLM); MISSING = tier-2 resource-site nodes
  (Allocation/ResourceAcquisition/ResourceRelease/Spawn/lock) that make "opened, never released"
  graph-navigable. S1 bage tier-2 contract → S2 ingest emission → S3 §6.12 checks → S4
  drill-down deps. bage is OURS (hylla-io/bage) — extend its node contract. Commit `3492eff`.
- **Roadmap RM18 / SPEC §12.23**: LLM-adversarial static-analysis sandbox — COMMUNITY-driven,
  not built slowly in-house; community advises the granularity catalog (advisory, not control).
  RM17/§12.22: agent version-detection at ingest (first post-MVP). Commits `19fdf3d`, `3492eff`.
- **"security"-as-product framing PURGED** from product/vision docs (→ hardening / authority /
  vuln / attack-surface). KEPT standard community-health files SECURITY.md + CONTRIBUTING.md as
  convention (do NOT strip). Commit `00f60b8`.
- **Fabricated `@hylla.io` contacts** (GV2 wave-0 boilerplate, never real) → honest
  `‹CONTACT-ADDRESS-TBD›` placeholders in SECURITY.md + CODE_OF_CONDUCT.md + plan GV2 line.
  **Dev must set real routable addresses before any public release.** Commit `00f60b8`.
- **Decisions ratified**: OQ7 audit.db retention = 30d default (settable, forever allowed) ·
  Track V dispatch GO · 4-lane merge PRE-AUTHORIZED contingent on Track V recommit + all-green
  integration `xtask ci` · push main to origin AFTER that merge is green. (`eaf824a`)
- **Veracity audit (task #13) DONE**: orch re-ran all lanes green (92.33/93.02/93.08 +
  fe-terax check). Graphify rebuilt all worktrees.

## 2. Worktrees + branches (`git worktree list`)

```toon
worktrees[6]{path,branch,head,state}:
  ~/Developer/hylla/hylla/,"(bare)","—","orchestration root, no working tree"
  ~/Developer/hylla/hylla/main/,main,"00f60b8","CLEAN; ahead of origin/main (unpushed, consent-gated); all this session's doc/ruling commits"
  ~/Developer/hylla/hylla/lane-core/,lane/core-remediation,"8ea4f44","DIRTY — 19 modified + 3 untracked (release.rs/git.rs/mapping.rs); HEAD=V1a (committed, verified); tree = UNVERIFIED L1 work (§3)"
  ~/Developer/hylla/hylla/lane-persistence/,lane/persistence,"7987920","COMPLETE, clean, xtask ci green 92.33% (orch-verified)"
  ~/Developer/hylla/hylla/lane-harness/,lane/harness,"9a78f30","COMPLETE, clean, xtask ci green 93.02% (orch-verified)"
  ~/Developer/hylla/hylla/lane-fe-terax/,lane/fe-terax,"b2c3507","terax vendor+wire green (orch-verified); panes pending"
```

Merge order when consent green: core→persistence→harness→fe-terax. Merge is PRE-AUTHORIZED
**contingent on lane-core Track V finishing + all-green integration `xtask ci`** — which is NOT
met (L1 unverified). Merge TODOs: root Cargo.toml dep-union (dirs 6.0.0, tokio-util 0.7.18, url
2.5.8, lagom-core git-tag v0.1.0, hylla-concept dev-dep of hylla-search); swap old Solid `app/`
for fe-terax fork; U7 app-shell fix (old shell refs deleted IngestRunId/IngestStatus + the
removed `Version` symbol — now `Snapshot`).

## 3. Track V state — HONEST (V1a solid; L1 UNVERIFIED + UNCOMMITTED)

Track V = versioning redesign on lane-core, dependency-leveled. Sequence: V1a → L1(V1b∥V1c∥V1d∥V5)
→ L2(V2∥V6) → L3(V3∥V4∥V7) → recommit → merge.

- **V1a COMMITTED + VERIFIED (`8ea4f44`)**: Version→Snapshot rename + scaled constructors;
  passed proof + fable falsification (incl. 3M-encoding injectivity sweep, boundary/overflow
  hardening). This is the last KNOWN-GREEN state on lane-core.
- **L1 = BUILT but UNVERIFIED, sitting UNCOMMITTED in the dirty tree:**
  - **V1b** (release.rs — semver bitpack Version) — passed proof + falsification round-1. Likely
    salvageable.
  - **V1d** (mapping.rs — snapshot↔version table + contract lock) — passed proof + falsification
    round-1. Likely salvageable.
  - **V1c** (git.rs — git first-parent ordinal) — **FAILED falsification repeatedly**: round-1
    original repo-redirect env leak → fixed → falsifier found GIT_CONFIG_* injection (dirty tree
    reads clean, poisons V7 guard); a round-2 env_clear fix was IN FLIGHT and I STOPPED it. One
    unit's round-2 re-attack came back `refuted` AGAIN (could be V1c or V5 — I did NOT confirm
    which before writing this). UNTRUSTWORTHY.
  - **V5** (reingest.rs — PROBE4/PROBE5 contained-arm fixes) — **FAILED falsification
    repeatedly**: discriminator defeated by same-name-wrap / changed-edit-target variants (probes
    RB2/RB3). Round-2 fix was in flight, stopped. UNTRUSTWORTHY.
  - The dirty tree contains round-1 fixes + PARTIAL round-2 edits, none re-verified.
- **What I do NOT know**: which of V1c/V5 produced the second `refuted`; the exact residual
  vector on it; whether the stopped round-2 left a coherent or partial edit for that unit.
- **RECOMMENDED (dev to confirm after investigation)**: either (a) salvage V1b+V1d (clean),
  reset V1c+V5 approach and redo under fresh QA, or (b) `git checkout -- . && git clean -fd` on
  lane-core back to `8ea4f44` and redo all of L1 from the plan. V1c (git subprocess env
  isolation) and V5 (chain-match discriminator) are the genuinely hard units — treat as
  fable-falsification RISKY, expect multiple rounds.

## 4. Flag rulings for Track V (SCRATCHPAD IS GONE — captured here, durable)

F1 SCALE = `1_000_000` (pub const in hylla-model; working seq 1..SCALE fail-loud; committed band
N ≤ i64::MAX/SCALE). F2 git = std::process::Command subprocess, **env_clear + minimal re-add**
(PATH/HOME/GIT_TERMINAL_PROMPT=0/LC_ALL=C/GIT_PAGER=cat — closes the whole inherited-GIT_* class,
the round-2 approach), bounded timeout, typed stderr; NO git crate dep. F3 ordinal converter home
= hylla-ingest/src/git.rs (NOT hylla-config). F4 mapping table
`snapshot_versions(artifact_id,branch,snapshot PK; version INTEGER NULL, label TEXT NULL, git_hash
TEXT NULL)`, re-record same key = typed reject. F5 Phase A working-band on live rows (no G6
shadow): first edit CLOSES committed row at working(N,1) + inserts ONE working row;
hylla_gdd_commit re-stamps to (N+1)*SCALE; abandon/ingest-reconcile deletes working rows +
RE-OPENS pre-session windows. F6 `Storage::promote_working` = ratified third write entrypoint
(HYLLA.md amended; ChangeSet stays only GENERAL write unit). F7 hylla_gdd_commit repo_root =
explicit lagom-pinnable TOOL PARAM. F8 NO migration of existing dev dbs (re-ingest; pre-MVP).
F9 CLI `--version`→`--release-version`/`--release-label`. F10 concept CONCEPT_VERSION/
ANALOGY_VERSION → Snapshot::committed(1). F11 allow_dirty ingest writes NO mapping row. F12
version/git-hash-range→snapshot-bounds resolution at MCP layer (storage stays snapshot-domain).
F13 PROBE5 discriminator = full-chain equality when container set fully tracked; subsequence only
for genuine partial ingest.

## 5. Wave plan from here (post-Track-V)

- **Wave-1 close:** finish/redo L1 → L2(V2∥V6) → L3(V3∥V4∥V7) → lane-core recommit clean →
  4-lane merge (pre-authorized on green) → push (authorized after merge green).
- **Wave-2:** fe-terax panes · workflow-engine (hylla-workflow + fusion + audit.db 30d retention
  + §1.1.30 isolated-spawn) · weights (veracity+activation+rerank) · GDD G6–G14 · **Track S**
  (static substrate) · **Sk1** (debrief→skill sweep) · crash-recovery units (R-H).
- **Wave-3:** E4 embeddings-at-creation · E6→E7→E8 concept phases.
- **Wave-4:** e2e hardening (Playwright @ scale, harness isolation smoke, fusion blind eval,
  GDD-tools-only + raw-git-deny e2e, AF1 fuzz).

## 6. DOCS NEED UPDATING (dev-flagged — carry into the investigation + dev discussion)

- **Sk1 not executed**: SPEC (§6.13/§7) + code still say `debrief`/`hylla_debrief_*`; rename
  pending as one atomic sweep.
- **Track S unbuilt**: the static substrate (tier-2 nodes) that is the point of Hylla-for-code is
  spec'd (§6.2/§6.7.8) but not in code; confirm MVP-vs-post-MVP timing with dev.
- **Stale Go-era SPEC section** `SPEC.md §~2108–2111` (Wails, Astro/Solid, Capacitor, mobile
  chrome, Tillsyn-as-separate-app) — never purged in the rewrite; needs cleanup pass.
- **Fabricated contacts** → `‹CONTACT-ADDRESS-TBD›` placeholders (SECURITY.md, CODE_OF_CONDUCT.md,
  plan GV2); dev must set real addresses.
- **`docs/RUST_REWRITE_EVALUATION.md`** = archival Go-era eval (quotes old symbol names incl. an
  Analyzer `Security` method + "debrief"); left as historical record — do NOT reword its quotes.
- General freshness: re-audit all docs for other Go-era residue after the above.

## 7. Open questions for dev (raise during the discussion)

OQ8 (consumer-driven vs hylla-driven enrichment spawn — reconcile at workflow-engine planning) ·
Track S / static-substrate timing (MVP vs first post-MVP — dev leans "point of Hylla for code") ·
L1 salvage-vs-reset decision · real contact addresses · whether granularity work reprioritizes
ahead of other wave-2 lanes · confirm merge/push once L1 green.

## 8. Env / process notes

- Homebrew rust shadows rustup → `xtask ci` "llvm-tools-preview not found"; `PATH="$HOME/.cargo/
  bin:$PATH"`. · Bare-root persona registry needs `.claude/agents` symlink (exists). · RTK proxy
  masks tokens in shell grep output (showed "ility" for "secur", elides repeated tokens) — verify
  exact bytes via Read/Python, not rg output. · Subagent StructuredOutput stub failures — check
  for placeholder values, re-dispatch. · Ephemeral (GONE next session): this session's scratchpad
  (track_v_plan.json, track_v_rulings.md — rulings captured in §4) + task-output files. Durable =
  committed code + docs + git log + memory + the workflow journals under
  `~/.claude/projects/<enc>/subagents/workflows/`.
- Unpushed: main is ahead of origin; 4 lane branches unmerged. Push consent = after merge green.
