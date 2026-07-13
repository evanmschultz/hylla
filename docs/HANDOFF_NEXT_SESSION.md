# HANDOFF — next session (rewritten 2026-07-13, Wave-1 close)

> THE resume doc. Forward-looking. Method: Workflow-tool orchestration, adversarial QA pairs,
> orchestrator-only git, graphify-first, isolated-agent + tool-call-audit rulings (all HARD
> RULES — HYLLA.md). Versioning/GDD rulings R-A..R-K ratified 2026-07-12/13; §1 = execution
> scope.

## 0. Read-first (in order)

1. `HYLLA.md` — constitution (canonical; CLAUDE.md/AGENTS.md = pointer stubs).
2. **This §1 — ratified versioning/GDD rulings, execution scope (discussion DONE).**
3. `docs/MVP_EXECUTION_PLAN.md` (lanes + waves + Tracks Q/G/V) · `docs/DEFERRED.md` (postponed
   + OQ1–8 + RM14–16) · `docs/GDD_GAP_INVENTORY.md` (G1–G14) · `docs/PLATFORM_VISION.md`
   (ratified rulings incl. R-A..R-K block) · `SPEC.md` §3.1.2.x/§6.7.6.x (amended 2026-07-13) +
   §14 + §1.1.27–31.

## 1. Versioning/GDD redesign — RATIFIED (dev, 2026-07-12/13); EXECUTE NOW

- **R-A snapshot/version split**: rename code `Version(i64)` → `Snapshot`; NEW `Version` =
  release identity i64: semver bit-pack `major<<42|minor<<21|patch` (fail-loud overflow,
  prerelease label-only); git-hash → first-parent commit ordinal per (artifact,branch), raw
  hash kept as provenance, fail-loud shallow clone; persisted snapshot↔version mapping table.
- **R-B GDD**: working states = scaled i64 snapshots (`N*SCALE+seq`, SCALE~10^6); committed =
  integer×SCALE; working rows UPDATEd in place (no per-edit history rows); CAS/ABA keys on
  advancing working seq + region_hash; promotion = `hylla_gdd_commit` MCP tool (MVP: git commit
  THROUGH Hylla, hash→ordinal recorded, pre-session rows close at (N+1)×SCALE, working residue
  deleted, ONE atomic apply); abandon = delete working rows + git restore; external-commit
  detection = roadmap; ingest reconcile = stranded working rows → fail-loud report + auto-clean
  before apply; path change = new id + close old, closed id persists iff it reached a committed
  snapshot.
- **R-C interim (Phase A until G6/G9)**: edit leg stays live-graph; contained-arm ambiguity =
  typed fail-loud error; PROBE4 (container-spans-whole-range closes live child,
  `crates/hylla-gdd/tests/reingest_falsification.rs`, tracked, 2 `#[ignore]`) = real bug, fix
  NOW; PROBE5 un-ignored per F2. `gdd.rs:533-544` per-edit integer mint = superseded BUG.
- **R-D query**: `as_of_version` → typed comparison predicates (snapshot =/&lt;=/&gt;=/&lt;/&gt;; version
  ranges; git-hash-range → ordinal range); `as_of` survives as sugar; named scenario =
  time-travel deps context.
- **R-E branches**: `ArtifactRef{artifact_id,branch}` mandatory non-empty; ONE db, branch
  filterable (never artifact-copy-per-branch); lagom policies pin branch + snapshot/version
  bounds as fixed tool args; graph/GDD tools expose filter params uniformly (G14).
- **R-F/R-G**: lagom = context minimality AND authority gating (reads included); hylla-spawned
  profiles deny built-in Read/Edit/Write + raw git; GDD MCP = only file surface,
  `hylla_gdd_commit` = only commit surface; install-hooks pre-commit guard = roadmap;
  dirty-git-tree ingest = typed reject + explicit `allow_dirty`.
- **R-H crash recovery**: GDD = WAL + stale-seq detect → resume/abandon; ingest = atomic apply
  + run journal → wipe+redo; enrichment = per-node durable completion, ready feed re-emits ONLY
  incomplete on restart + crash-recovery test locks it.
- **R-I roadmap** (DEFERRED.md RM14–16): fuller semver-ordering algo (community input invited)
  · back-in-time ingest of older versions · external-commit detection/reconcile. **R-J**: CLI
  Unix-timestamp default snapshot KILLED (ingest-count semantics).
- **EXECUTION (Track V, MVP_EXECUTION_PLAN.md)**: V1 converters + mapping table + rename →
  V2 GDD scaled-snapshot leg → V3 `hylla_gdd_commit` → V4 predicates → V5 R-C interim fixes →
  V6 CLI default → V7 ingest reconcile + dirty-tree guard; re-scope G3/G5 (DELETE rounds-2-4
  complexity where evaporated); SPEC deltas already landed 2026-07-13.

## 2. Worktrees + branches — COMPLETE map (all committed; NONE merged; NONE pushed)

Bare orchestration repo = `~/Developer/hylla/hylla/` (no working tree). FIVE local branches,
each with its own worktree (`git worktree list`). NO branch merged to `main` (consent-gated).
`main` is **ahead 35+, unpushed** (push consent-gated, not requested). Every lane tree CLEAN.

```toon
worktrees[6]{path,branch,head,purpose,state}:
  ~/Developer/hylla/hylla/,"(bare)","—","orchestration root — no working tree, run git ops from a worktree","n/a"
  ~/Developer/hylla/hylla/main/,main,"3d687ec+ (doc commits bump it)","integration target + ALL governance/docs/SPEC/HYLLA.md/DEPENDENCIES; where lanes merge","clean; ahead 35+ of origin/main (unpushed)"
  ~/Developer/hylla/hylla/lane-core/,lane/core-remediation,"660cf68","Go-era remediation (U1 U2 U3 U5 E1 E2) + enrichment (E3 E5) + GDD edit leg (G1 G2 G4 G5 + G3 partial); Track V lands here next","clean; wave-1 solid+green (orch-verified 93.08%); wave-2 CHECKPOINTED, G3 contained-arm PROVISIONAL pending R-C interim fixes (§1/§3)"
  ~/Developer/hylla/hylla/lane-persistence/,lane/persistence,"7987920","data-dir resolution (hylla-config) + hylla-settings crate (settings.db) + CLI rewire + Tauri persist seam + env-guard CI gate","COMPLETE, xtask ci green 92.33% (orch-verified)"
  ~/Developer/hylla/hylla/lane-harness/,lane/harness,"9a78f30","hylla-harness crate: isolated headless external-harness runner (rundir, spawn, claude/codex/omp adapters, output parsers, lagom gate)","COMPLETE, xtask ci green 93.02% (orch-verified)"
  ~/Developer/hylla/hylla/lane-fe-terax/,lane/fe-terax,"b2c3507","terax v0.8.5 vendored as FE base (app/) + src-tauri wired to hylla FeApi via path deps","build+typecheck+size green; cargo check src-tauri green (orch-verified)"
```

Merge order when consent given: core → persistence → harness → fe-terax (§5 dep-union + U7
integration TODOs). lane-core wave-2 = a `chore` checkpoint (660cf68): the 7 solid units are
durable; G3 contained-arm proceeds per R-C interim (typed fail-loud + PROBE4 fix + PROBE5
un-ignore); full re-scope lands at G6/G9 per R-B; 014fc7e = pre-checkpoint reset point if a
from-scratch redo is ever chosen.

**Veracity audit (task #13) DONE 2026-07-13:** orch re-ran all lane `xtask ci` itself — green
92.33/93.02/93.08 + fe-terax check clean; graphify rebuilt all worktrees. 4-lane merge + push
remain CONSENT-GATED.

## 3. core-wave-2 checkpoint detail (committed 660cf68 — provisional, NOT merge-ready)

Solid + verified (adversarial pairs, real bage+libsql, no mocks): **U7** (fe-api sync ingest;
NOTE app/src-tauri old-shell still refs deleted IngestRunId/IngestStatus — masked by
workspace-exclude, dies at terax-fork swap → fix at merge), **E3** (ready-frontier widened to
{contains,imports}), **E5** (paper chunk nodes, config params), **G1** (whole-file legs), **G2**
(WAL session lifecycle), **G4** (anchor-parity lock suite), **G5** (graph-leg CAS — CAS keys
re-scoped to working seq per R-B at V2), and G3's enclosing/Shifted/version arms.

**The tar pit → now scoped:** `crates/hylla-gdd/tests/reingest_falsification.rs` (tracked)
holds 2 `#[ignore]` failing tripwires. Per R-C: (F1)=PROBE4 fix NOW (real bug — silent
window-close of a live child); (F2)=PROBE5 un-ignore per path-change ruling; contained-arm
ambiguity → typed fail-loud error NOW; remaining re-scope at G6/G9 under R-B.

## 4. Rulings ratified (in SPEC/HYLLA.md/docs — do not re-litigate)

Terax React-19 hard-fork (SolidJS dropped) · tillsyn merges as harness layer (§1.1.20 amended)
· settings.db relational · fusion both-paths · workflow = hybrid DAG + rquickjs hooks ·
weighted graph layers 1+3 MVP (§1.1.27, §14.4) · edge_family/relation_kind (§2.10,
''-sentinel) · **§1.1.30 every hylla-spawned agent isolated** · **§1.1.31/§14.5 full tool-call
audit → audit.db** · R1–R9 resolved · Q1–Q6 quality (Q1/Q2 done wave-0) · GV1–GV2 governance
done wave-0 (34f404e); **GV3 CI hygiene NOT started, stays wave-1 per plan** (git-verified
2026-07-13 — earlier "GV1–GV3 done" claim was wrong) · **versioning/GDD rulings R-A..R-J
ratified 2026-07-12/13 (§1)**.

## 5. Wave plan from here

- **Wave-1 close:** Track V execution (§1) on lane-core → core-wave2 recommit clean (incl R-C
  interim fixes) → consolidated 4-lane merge to main (order: core→persistence→harness→
  fe-terax) — CONSENT-GATED. **Merge integration TODO (deps live on lane branches, NOT yet in
  main root Cargo.toml; all pinned in DEPENDENCIES.md):** persistence adds `dirs="6.0.0"`;
  harness adds `tokio-util="0.7.18"` + `url="2.5.8"` + `lagom-core` git-pin(tag v0.1.0); core
  adds `hylla-concept` as a hylla-search DEV-dep. Root `Cargo.toml` workspace.dependencies must
  union all of these at merge. Also fix the U7 app-shell break (app/src-tauri old shell refs
  deleted IngestRunId/IngestStatus) — resolves when fe-terax fork's `app/` supersedes it, but
  the fork's `hylla.rs` ingest_start wiring needs the sync signature too. Then GV3 CI hygiene.
- **Wave-2:** fe-terax panes (graph/search/artifact/kanban/settings) · workflow-engine lane
  (hylla-workflow + fusion + audit.db + hylla-internal-agent isolated-spawn wiring per §1.1.30)
  · weights lane (veracity+activation+rerank) · G-units G6–G14 · crash-recovery units (R-H) ·
  persistence P-unit integration.
- **Wave-3:** E4 embeddings-at-creation · E6→E7→E8 concept phases.
- **Wave-4:** full e2e hardening — Playwright @ corpus scale, harness isolation smoke, fusion
  blind eval, GDD-tools-only enforcement e2e (incl. raw-git deny + pinned branch/snapshot args),
  AF1–AF6 (fuzz SARIF/PDF, cargo-bloat CI, etc).

## 6. Env / process notes

- Homebrew rust shadows rustup → `xtask ci` "llvm-tools-preview not found";
  `PATH="$HOME/.cargo/bin:$PATH"`. · Bare-root persona registry needs `.claude/agents` symlink
  (exists). · Subagent StructuredOutput stub failures — check for "test"/"a" placeholder
  values, re-dispatch. · Builders left fmt-dirty twice → fmt-before-done clause standard;
  consider a PostToolUse fmt hook (DEFERRED AF6).
- 35+ unpushed commits on main + 4 unmerged lane branches; push consent-gated, dev has not
  asked.
- **Ephemeral:** prior sessions' scratchpad/task files are GONE (fable lane plans P1–P7, H1–H9
  unit specs). Anything load-bearing is in committed code + `docs/GDD_GAP_INVENTORY.md` + this
  handoff; detailed unit rationale recoverable only from git diffs + commit messages.

## 7. Open decisions queued for dev

OQ8 consumer-driven vs hylla-driven enrichment spawn (reconcile at workflow-engine planning).
RESOLVED 2026-07-13: OQ7 = 30d default (settable, forever allowed) · Track V dispatch = GO ·
4-lane merge PRE-AUTHORIZED contingent on Track V recommit + all-green integration `xtask ci`
(order core→persistence→harness→fe-terax) · push main to origin AFTER that merge is green.
