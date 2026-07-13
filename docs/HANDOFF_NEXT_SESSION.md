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

**Dev's model (ratified, authoritative) — THREE distinct temporal concepts, do not conflate:**
- **version** = the literal RELEASE identity: semver (code), release/edition number (papers,
  books, other media). Converted to a monotonic `i64` so `< > = ge le` always work: semver
  `x.y.z` → `x*10^6 + y*10^4 + z` (approx — exact algo TBD/retrievable, was defined earlier).
  Git hashes convert to `i64` similarly via a RETRACEABLE, chronologically-ordered algo (same
  comparison ops). This is the canonical published-version axis.
- **snapshot** = a simple monotonic `i64` starting at 1 = Hylla INGESTION COUNT. Each ingest =
  the next snapshot int; each snapshot MAPS TO a version (a semver / git-hash / release num).
  Cheap sequential counter, but anchored to a real version.
- **GDD working versions** = snapshots with DECIMALS (e.g. `1.23`) during an uncommitted edit
  session. The moment a working state is emphatically connected to a git hash / release semver
  (i.e. COMMITTED), it is PROMOTED to the next-highest INTEGER snapshot. Uncommitted decimal
  states are NOT persisted as history — they are rewritten in place until promotion.

Node IDs are ALWAYS path-deterministic: path changes → NEW id; the OLD id's window closes + is
maintained ONLY IF that state reached an integer-promoted (committed) snapshot. Edges repoint
across committed snapshots. Hylla does NOT persist graph history for decimal working states that
never got promoted to a git-hash/semver commit.

**What the code does today (verified file:line):**
- `crates/hylla-model/src/version.rs` `Version(i64)`: docstring calls it a "monotonic,
  CALLER-SUPPLIED snapshot version number" — this type is actually the SNAPSHOT int, MISNAMED
  `Version` (conflates the dev's version-vs-snapshot). Forward-only per (artifact,branch) ✅, but
  the naming needs a delta (a `Snapshot` int + a separate `Version`/release axis).
- `crates/hylla-ingest/src/pipeline.rs`: ingest takes the snapshot int as a caller arg, rejects
  non-forward vs recorded `latest_version`. ✅ snapshot-monotonic part correct.
- **UNBUILT**: semver→i64 and git-hash→i64 conversion (`rg git_hash|git_commit|commit_id crates/`
  → ZERO); the version↔snapshot mapping; the whole release-version axis. Only the bare snapshot
  int exists.
- **DIVERGES**: `crates/hylla-mcp/src/tools/gdd.rs:533-544` `next_version = max(artifact_head,
  node_max)+1` — the GDD edit leg mints a new INTEGER snapshot window on EVERY `edit_region`.
  Correct model = a decimal working snapshot rewritten in place, promoted to the next integer
  only at commit (git-hash/semver connection). Per-edit integer minting is the bug.

**Consequence:** the entire G3/G5 contained-child re-ingest tar pit (4 fix→verify rounds, §3
below) rests on the wrong premise that each edit persists an integer snapshot. Under the correct
model, uncommitted GDD edits rewrite the working (decimal) graph in place → the "which stored node
does this re-parsed block map to across N persisted per-edit snapshots" problem largely
EVAPORATES; CAS keys on content/region_hash within the working state, not an ever-incrementing
`version_start`.

**NEXT-SESSION FIRST TASK (discuss w/ dev, then execute):** (a) build the version axis — semver→
i64 + git-hash→i64 (retraceable, chronological) converters + the snapshot↔version mapping; rename
code `Version(i64)` → `Snapshot` and add the real `Version`/release type. (b) GDD edit leg =
decimal working snapshots rewritten in place; promote to next integer snapshot ONLY on commit
(define what "commit" is: git commit hook? explicit version-commit MCP op?). (c) re-scope G3
contained-reingest + G5 CAS under the corrected model — much of rounds 2–4 complexity may be
DELETED, not fixed. SPEC §2.10/§6.7.x/§6.9 versioning text needs a delta making the
version-vs-snapshot-vs-decimal-working distinction explicit (model is right; the code/naming and
the GDD leg misread it).

**F2 sub-ruling (dev, folded in):** wrap-a-decl-in-new-scope (`a::m`→`a::b::m`) = path changed =
NEW id; old id CLOSES (maintained iff it reached a committed/integer-promoted snapshot). NO
implicit move/refresh.

## 2. Worktrees + branches — COMPLETE map (all committed; NONE merged; NONE pushed)

Bare orchestration repo = `~/Developer/hylla/hylla/` (no working tree). FIVE local branches, each
with its own worktree (all persist on disk — `git worktree list`). NO branch is merged to `main`
(consent-gated). `origin/main` exists; `main` is **ahead 34, unpushed** (push consent-gated, not
requested). Every lane tree is CLEAN (0 uncommitted) as of this handoff.

```toon
worktrees[6]{path,branch,head,purpose,state}:
  ~/Developer/hylla/hylla/,"(bare)","—","orchestration root — no working tree, run git ops from a worktree","n/a"
  ~/Developer/hylla/hylla/main/,main,"c0866cd (this doc bumps it)","integration target + ALL governance/docs/SPEC/HYLLA.md/DEPENDENCIES; where lanes merge","clean; ahead 34 of origin/main (unpushed)"
  ~/Developer/hylla/hylla/lane-core/,lane/core-remediation,"660cf68","Go-era remediation (U1 U2 U3 U5 E1 E2) + enrichment (E3 E5) + GDD edit leg (G1 G2 G4 G5 + G3 partial)","clean; wave-1 solid+green; wave-2 CHECKPOINTED, G3 contained-arm PROVISIONAL (§1/§3) + 2 committed #[ignore] corruption tripwires"
  ~/Developer/hylla/hylla/lane-persistence/,lane/persistence,"7987920","data-dir resolution (hylla-config) + hylla-settings crate (settings.db) + CLI rewire + Tauri persist seam + env-guard CI gate","COMPLETE, xtask ci green 92.33%"
  ~/Developer/hylla/hylla/lane-harness/,lane/harness,"9a78f30","hylla-harness crate: isolated headless external-harness runner (rundir, spawn, claude/codex/omp adapters, output parsers, lagom gate)","COMPLETE, xtask ci green 93.02%"
  ~/Developer/hylla/hylla/lane-fe-terax/,lane/fe-terax,"b2c3507","terax v0.8.5 vendored as FE base (app/) + src-tauri wired to hylla FeApi via path deps","build+typecheck+size green; cargo check src-tauri green"
```

Merge order when consent given: core → persistence → harness → fe-terax (see §5 for the dep-union
+ U7 app-shell integration TODOs). lane-core wave-2 = a `chore` checkpoint (660cf68): the 7 solid
units are durable; the G3 contained-arm + tripwires ride along, all superseded by the §1 redesign
— reset the branch to 014fc7e if redoing that work from scratch.

**INDEPENDENT VERACITY AUDIT STILL OWED (task #13, dev-required before any merge/handoff-as-done):**
orch must re-run each lane's `xtask ci` ITSELF + spot-read real bytes to confirm agent claims
match reality, BEFORE trusting the green states above. NOT done this session (stopped at §1).
Caveat already caught this way: the core-wave2 gate agent's "zero ignored tripwires" was a stale
parallel-phase read — the branch DOES carry 2 (§3). Trust nothing un-re-verified.

## 3. core-wave-2 checkpoint detail (committed 660cf68 — provisional, NOT merge-ready)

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
  fe-terax) — CONSENT-GATED. **Merge integration TODO (deps live on lane branches, NOT yet in
  main root Cargo.toml; all pinned in DEPENDENCIES.md):** persistence adds `dirs="6.0.0"`; harness
  adds `tokio-util="0.7.18"` + `url="2.5.8"` + `lagom-core` git-pin(tag v0.1.0); core adds
  `hylla-concept` as a hylla-search DEV-dep. Root `Cargo.toml` workspace.dependencies must union
  all of these at merge. Also fix the U7 app-shell break (app/src-tauri old shell refs deleted
  IngestRunId/IngestStatus) — resolves when fe-terax fork's `app/` supersedes it, but the fork's
  `hylla.rs` ingest_start wiring needs the sync signature too.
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
- **Ephemeral (do NOT rely on next session):** this session's scratchpad + task-output files
  (`/private/tmp/.../{scratchpad,tasks}`) hold the fable lane plans (persistence P1–P7, harness
  H1–H9 unit specs + all falsification detail). They are session-scoped and will be GONE. Anything
  load-bearing is already in committed code + `docs/GDD_GAP_INVENTORY.md` (G0) + this handoff; the
  detailed unit rationale is recoverable only from the git diffs + commit messages now.

## 7. Open decisions queued for dev

§1 version-axis + GDD redesign: exact semver→i64 algo (`x*10^6+y*10^4+z`?) + git-hash→i64
(retraceable/chronological) build-now-vs-stage; `Version(i64)`→`Snapshot` rename + real `Version`
release type; GDD decimal-working + integer-promote-at-commit; what "commit" is · OQ7 audit.db
retention default · OQ8 consumer-driven vs hylla-driven enrichment spawn · 4-lane merge consent ·
whether to push.
