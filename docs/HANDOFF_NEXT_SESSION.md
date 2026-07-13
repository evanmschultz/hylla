# HANDOFF — next session (rewritten 2026-07-12 EOD, mid-Wave-1)

> THE resume doc. Forward-looking. Method: Workflow-tool orchestration, adversarial QA pairs,
> orchestrator-only git, graphify-first, isolated-agent + tool-call-audit rulings (all HARD
> RULES — HYLLA.md). Session stopped deliberately at an architectural finding (see §1).

## 0. Read-first (in order)

1. `HYLLA.md` — constitution (now canonical; CLAUDE.md/AGENTS.md = pointer stubs).
2. **This §1 — the versioning/GDD-edit mismatch (BLOCKING design item, dev-flagged).**
3. `docs/MVP_EXECUTION_PLAN.md` (lanes + waves + Track Q/G) · `docs/DEFERRED.md` (everything
   postponed + OQ1–8) · `docs/GDD_GAP_INVENTORY.md` (G1–G12) · `docs/PLATFORM_VISION.md`
   (ratified rulings) · `SPEC.md` §14 (platform layer) + §1.1.27–31 (new invariants).

## 1. BLOCKING architectural finding — versioning ≠ per-edit (dev ruling 2026-07-12, NOT yet executed)

**Dev's model (ratified, authoritative):** Hylla graph node IDs are ALWAYS path-deterministic.
Path changes → NEW id; the OLD id's window is closed + maintained **ONLY IF that state reached a
git/version COMMIT**. Time-traversal is by version-number OR git-hash. As a node's code updates
across COMMITS: old version window closes, new opens, edges repoint. **Within a single
uncommitted GDD edit session, a node created/changed before git/version commit is just REWRITTEN
in place — Hylla does NOT persist graph versions that never reached a commit.**

**What the code does today (verified file:line):**
- `crates/hylla-model/src/version.rs`: `Version` = "monotonic, CALLER-SUPPLIED snapshot version
  number"; forward-only per (artifact,branch). ✅ MATCHES the model — version = a commit/snapshot.
- `crates/hylla-ingest/src/pipeline.rs`: ingest takes `version` as a caller arg, rejects
  non-forward vs recorded `latest_version`. ✅ MATCHES.
- `crates/hylla-mcp/src/tools/gdd.rs:533-544` `next_version = max(artifact_head, node_max)+1`:
  the GDD edit leg AUTO-MINTS A NEW VERSION WINDOW ON EVERY `edit_region`/whole-file leg. ❌
  DIVERGES — treats each uncommitted edit as a persisted snapshot.
- `rg git_hash|git_commit|commit_id crates/` → ZERO. Git-hash-anchored versioning (a defining
  feature per dev) is UNBUILT; only the caller-supplied integer `Version` exists.

**Consequence:** the entire G3/G5 contained-child re-ingest tar pit (4 fix→verify rounds, §3
below) was built on the wrong premise that each edit persists a version. Under the correct model,
uncommitted GDD edits rewrite the working graph in place → the "which stored node does this
re-parsed block map to across N persisted per-edit versions" problem largely EVAPORATES, and CAS
drift-detection keys on content/region_hash within the working state, not on an ever-incrementing
per-edit `version_start`.

**NEXT-SESSION FIRST TASK (discuss w/ dev, then execute):** redesign the GDD edit leg to
rewrite-in-place until a commit boundary; version windows close only at git/version commit.
Decide: (a) what a "commit" is for the working GDD store (git commit hook? explicit
version-commit MCP op?); (b) git-hash anchoring — build now or stage (roadmap)? (c) re-scope G3
contained-reingest + G5 CAS under the corrected model — much of rounds 2–4 complexity may be
DELETED, not fixed. SPEC §6.7.x + §2.10 versioning text may need a delta making the
commit-boundary-vs-per-edit distinction explicit (model is right; the GDD leg misread it).

**F2 sub-ruling (dev, folded in):** wrap-a-decl-in-new-scope (`a::m`→`a::b::m`) = path changed =
NEW id; old id CLOSES (maintained iff it reached a commit). NO implicit move/refresh.

## 2. Lane state — 3 lanes + core-wave-1 COMMITTED & gate-green; core-wave-2 UNCOMMITTED

All lanes are sibling git worktrees off bare root; branches NOT merged to `main` (merge =
consent-gated, NOT yet requested). `main` HEAD = `5508489` (governance rulings).

```toon
lanes[5]{lane,branch,state,head,ci}:
  fe-terax,lane/fe-terax,"terax v0.8.5 vendored + hylla-wired","b2c3507","pnpm build+typecheck+size green; cargo check src-tauri green"
  persistence,lane/persistence,"COMPLETE 5 commits","7987920","xtask ci green 92.33%"
  harness,lane/harness,"COMPLETE, 5 falsifier findings+Clone residual fixed","9a78f30","xtask ci green 93.02%"
  core-wave1,lane/core-remediation,"U1 U2 U3 U5 E1 E2 COMMITTED","014fc7e","xtask ci green 92.64%"
  core-wave2,lane/core-remediation,"U7 E3 E5 G1 G2 G4 G5 + G3(partial) UNCOMMITTED","(uncommitted on 014fc7e)","xtask ci green ~93.6% BUT 2 ignored corruption tripwires — see §3"
```

**INDEPENDENT VERACITY AUDIT STILL OWED (task #13, dev-required before any merge/handoff-as-done):**
orch must re-run each lane's `xtask ci` ITSELF + spot-read real bytes to confirm agent claims
match reality, BEFORE trusting the green reports above. NOT done this session (stopped at §1).
Known caveat already found this way: the core-wave2 gate agent's "zero ignored tripwires" was a
stale parallel-phase read — the worktree DOES carry 2 (§3). Trust nothing un-re-verified.

## 3. core-wave-2 uncommitted detail

Solid + verified (adversarial pairs, real bage+libsql, no mocks): **U7** (fe-api sync ingest;
NOTE app/src-tauri old-shell still refs deleted IngestRunId/IngestStatus — masked by
workspace-exclude, dies at terax-fork swap → fix at merge), **E3** (ready-frontier widened to
{contains,imports}), **E5** (paper chunk nodes, config params), **G1** (whole-file legs), **G2**
(WAL session lifecycle), **G4** (anchor-parity lock suite), **G5** (graph-leg CAS — but see §1:
CAS-on-version premise is wrong under corrected model), and G3's enclosing/Shifted/version arms.

**NOT solid — the tar pit:** `crates/hylla-gdd/tests/reingest_falsification.rs` (untracked) holds
**2 `#[ignore]` failing tripwires** proving remaining SILENT-CORRUPTION paths in contained-child
identity resolution: (F1) a container coinciding with the whole edited range → asymmetric
exclusion → a LIVE child silently window-closed = data loss; (F2) resolved by dev ruling §1 (path
change = new id, close old). Per §1, do NOT patch these round-5 — they are artifacts of the wrong
per-edit-versioning premise; re-scope under the corrected model. reingest.rs contained-arm should
become conservative fail-loud (ambiguity → typed error, never silent) until the redesign lands.

## 4. Rulings ratified this session (in SPEC/HYLLA.md/docs — do not re-litigate)

Terax React-19 hard-fork (SolidJS dropped) · tillsyn merges as harness layer (§1.1.20 amended) ·
settings.db relational · fusion both-paths · workflow = hybrid DAG + rquickjs hooks · weighted
graph layers 1+3 MVP (§1.1.27, §14.4) · edge_family/relation_kind (§2.10, ''-sentinel) ·
**§1.1.30 every hylla-spawned agent isolated (own tmp dir+settings+lagom MCP; GDD-MCP-only, no
real cwd)** · **§1.1.31/§14.5 full tool-call audit → audit.db, settable retention** · R1–R9
resolved · Q1–Q6 quality/refactor (Q1/Q2 done wave-0) · GV1–GV3 governance (HYLLA.md inversion +
community files + CI hygiene) done wave-0.

## 5. Wave plan from here (post-§1 redesign)

- **Wave-1 close:** §1 GDD-versioning redesign discussion+exec → core-wave2 recommit clean →
  veracity audit (task#13) → consolidated 4-lane merge to main (order: core→persistence→harness→
  fe-terax; resolve workspace Cargo.toml dep overlaps + the U7 app-shell fix at merge) — CONSENT-GATED.
- **Wave-2:** fe-terax panes (graph/search/artifact/kanban/settings) · workflow-engine lane
  (hylla-workflow + fusion + audit.db + hylla-internal-agent isolated-spawn wiring per §1.1.30) ·
  weights lane (veracity+activation+rerank) · G-units G6–G12 · persistence P-unit integration.
- **Wave-3:** E4 embeddings-at-creation · E6→E7→E8 concept phases.
- **Wave-4:** full e2e hardening — Playwright @ corpus scale, harness isolation smoke, fusion
  blind eval, GDD-tools-only enforcement e2e, AF1–AF6 (fuzz SARIF/PDF, cargo-bloat CI, etc).

## 6. Env / process notes

- Homebrew rust shadows rustup → `xtask ci` "llvm-tools-preview not found"; `PATH="$HOME/.cargo/
  bin:$PATH"`. · Bare-root persona registry needs `.claude/agents` symlink (created this session).
  · Subagent StructuredOutput stub failures (≥2 this session) — check for "test"/"a" placeholder
  values, re-dispatch. · Builders left fmt-dirty twice → fmt-before-done clause now standard;
  consider a PostToolUse fmt hook (DEFERRED AF6). · Graphify NOT rebuilt since commit 5508489 —
  REBUILD FIRST next session (freshness rule + veracity audit).
- ~30 unpushed commits across main + 4 lane branches; push consent-gated, dev has not asked.

## 7. Open decisions queued for dev

§1 GDD-versioning redesign (commit-boundary definition; git-hash build-now-vs-stage) · OQ7
audit.db retention default · OQ8 consumer-driven vs hylla-driven enrichment spawn reconciliation ·
4-lane merge consent · whether to push.
