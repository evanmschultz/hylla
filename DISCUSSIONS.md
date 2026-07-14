# DISCUSSIONS.md — session prep findings (2026-07-12, pre-build STOP)

Investigate-first mandate executed (graphify STEP 0 + orch-level investigation; full workflow
fleet NOT dispatched — session limit + dev "finish prep, discuss first"). NO build work done.

## 1. Graphify STEP 0 — state

```toon
graphs[5]{wt,result}:
  main,"REBUILT 4250n/7882e/616c, health OK (0 dangling). #479 shrink −87 verified legit (old = mechanical heading-per-node SPEC 180n → concept-level 128n; HYLLA.md 15→33) → forced"
  lane-core,"REBUILT 2815n/6119e/397c (1 self-loop only)"
  lane-persistence,"REBUILT 718n/1248e, health OK"
  lane-harness,"REBUILT 709n/1382e, health OK"
  lane-fe-terax,"KEPT OLD 4282n — re-extract was THINNER on TS code (rendererPool.ts 68→32 etc.); 'changed=771' = manifest staleness not content change; force would LOSE info. Manifest re-saved so next --update diffs clean"
```

Honest caps: icon/screenshot images skipped everywhere; lane-harness 3 fixture txt + fe-terax
app/settings.html not re-extracted (byte-identical doc chunks cloned across lanes — verified
sha256-identical first). Lane graphs' Rust AST fine; fe-terax TS depth issue = old extractor
richer, flagged for a future full rebuild.

## 2. Branch state (verified from bytes, not handoff trust)

```toon
worktrees[5]{wt,head,state}:
  main,81691af,"CLEAN; ahead of origin (push consent-gated); handoff 81691af ON TOP of 00f60b8"
  lane-core,8ea4f44,"DIRTY: 17 modified + release.rs/git.rs/mapping.rs untracked (~2.1k LOC L1 work)"
  lane-persistence,7987920,"clean (ci green 92.33% last session, not re-run)"
  lane-harness,9a78f30,"clean (93.02%, not re-run)"
  lane-fe-terax,b2c3507,"clean (vendor+wire green; panes pending)"
```

## 3. lane-core L1 — KEY FINDING: dirty tree healthier than handoff feared

- **Handoff said** "round-2 env_clear fix IN FLIGHT, stopped; UNTRUSTWORTHY" for V1c.
  **Reality**: git.rs round-2 is COMPLETE on disk — full `env_clear()` + minimal re-seed
  (PATH/HOME/GIT_TERMINAL_PROMPT=0/LC_ALL=C/GIT_PAGER=cat) exactly per F2, with why-docs +
  passing test `inherited_git_redirect_env_does_not_retarget_repo`.
- **Compile**: per-crate `cargo check` — model/storage/storage-libsql/ingest OK; **hylla-gdd
  FAIL** (reingest.rs:418 calls reingest_contained_group w/ stale extra arg vs new sig :596 —
  the stopped V5 round-2 mid-edit).
- **Tests**: nextest on the 4 compiling crates = **262/262 PASS** (incl. full storage contract
  suite, mapping round-trips, git env-isolation, ordinal tests).
- traits.rs +73 = V1d surface (SnapshotVersion struct + record_snapshot_version/
  snapshot_versions on Storage trait, write-once + SnapshotVersionConflict) — matches F4/F12.
- **My recommendation: SALVAGE (a), not reset (b).** V1b+V1d+V1c look coherent + test-green;
  only V5 is mid-edit. Plan: finish V5's call-site edit as a scoped unit, then FRESH
  falsification (fable) on BOTH V1c and V5 — the unattributed second `refuted` verdict means
  neither is trusted until re-attacked. Commit V1b/V1d/V1c separately from V5 so green work
  stops sitting uncommitted.
- Caveat: 262/262 ≠ falsification-passed. Test-green is necessary, not sufficient.

## 4. Contradictions / staleness found (verified from bytes)

```toon
findings[8]{id,what,where,severity,proposed_fix}:
  C1,"ta-fe-* personas say SolidJS; ratified stack = React 19 terax fork (HYLLA.md §2)","main+all lanes .claude/agents/ta-fe-{builder,planning,qa-proof,qa-falsification}.md; harness agent descriptions mirror it",HIGH-process,"rewrite 4 personas (React 19+TS+Tailwind v4+shadcn+Zustand, xterm.js/CodeMirror6); orch doc edit, cheap, do before ANY fe dispatch"
  C2,"release.yml assumes ui/src-tauri + ui/frontend; actual = app/","main .github/workflows/release.yml:120-182 (self-flagged ASSUMPTION comment)",MED,"fix paths in GV3 CI-hygiene unit (wave-1 close) or now as doc-only commit"
  C3,"CLI ingest default snapshot STILL unix-timestamp","main crates/hylla-cli/src/cmd/ingest.rs:105-108 (SystemTime as_secs)",EXPECTED,"= V6 target; killed by ruling, code fix pending Track V — no action outside V6"
  C4,"hylla_debrief_* wire names in code+SPEC","hylla-mcp tools/debrief.rs, registry.rs, lib.rs",EXPECTED,"= Sk1 atomic sweep, wave-2; no half-rename now"
  C5,"Go-era SPEC residue (Wails/Astro-Solid/Capacitor/mobile/Tillsyn-as-app)","SPEC.md §~2108-2111 + §9 consumers list still names Wails/Swift consumers",MED,"cleanup pass, orch doc-only; bundle w/ general Go-residue audit (handoff §6)"
  C6,"main SPEC.md ≠ lane SPEC.md (85c946 vs 1e99c0)","4 lanes carry pre-ruling SPEC; R-A..R-K/Track S/Sk1 text only on main",EXPECTED,"resolves at 4-lane merge; lanes must NOT be treated as spec authority meanwhile"
  C7,"app/README claims Tauri+Solid template","lanes app/README.md (old Solid app/ still on non-fe lanes)",LOW,"dies when fe-terax fork replaces app/ at merge; no action"
  C8,"DEV.md empty file","all worktrees",LOW,"fill or delete at merge cleanup"
```

No logical contradiction found in Track V plan vs F1–F13 vs SPEC rulings (V-unit table, flag
rulings, and traits-in-tree all mutually consistent; F2 env_clear = exactly what git.rs does).

## 5. Path to MVP feature-complete (per plan docs; my read)

1. **Wave-1 close**: fix V5 call-site → L1 fresh falsification (V1c+V5 = fable RISKY) →
   commit → L2 (V2 GDD scaled states ∥ V6 CLI default) → L3 (V3 hylla_gdd_commit ∥ V4 typed
   predicates ∥ V7 reconcile) → lane-core recommit → `xtask ci` all-green → 4-lane merge
   (PRE-AUTHORIZED contingent on green) → Cargo.toml dep-union + app/ swap + U7 fix → GV3 →
   push main (authorized post-merge-green).
2. **Wave-2**: workflow-engine (hylla-workflow+fusion+audit.db 30d+§1.1.30 isolated spawn) ·
   fe-terax panes · weights (veracity/activation/rerank) · GDD G6–G14 · Track S S1–S4 ·
   Sk1 · crash-recovery units.
3. **Wave-3**: E4 embeddings-at-creation · E6→E8 concept phases.
4. **Wave-4**: e2e hardening (Playwright@scale, isolation smoke, fusion blind eval, AF1 fuzz).

MVP-complete definition question below (Q3) is the real gate on "feature complete".

## 6. Questions for dev (blocking direction needed)

```toon
questions[7]{id,q,my_lean}:
  Q1,"L1: salvage V1b/V1d/V1c + finish V5 vs full reset to 8ea4f44?","salvage — evidence §3; reset burns 2.1k LOC of test-green work"
  Q2,"Fresh falsification scope: V1c+V5 only, or all four L1 units?","V1c+V5 fable-tier; V1b/V1d passed round-1 + still green — proof-QA re-run only"
  Q3,"Is Track S (static substrate) IN MVP or first-post-MVP? You lean 'point of Hylla for code' — that makes it MVP; plan has it wave-2","in MVP wave-2 as planned; confirm"
  Q4,"OQ8 enrichment spawn wiring (consumer-driven MCP vs hylla-driven §1.1.30 rundir): decide at workflow-engine planning as scheduled?","yes — both paths exist by design; engine planning fixes who-spawns-when"
  Q5,"C1 persona fix + C2 release.yml paths: fix NOW as doc-only commits on main, or fold into wave units?","NOW — C1 poisons any fe dispatch; C2 is 5-line"
  Q6,"Real contact addresses for SECURITY.md/CODE_OF_CONDUCT.md ‹CONTACT-ADDRESS-TBD›?","needed before any public release; evan@hylla.io?"
  Q7,"Granularity/Track-S reprioritization ahead of other wave-2 lanes (handoff §7)?","keep wave-2 parallel as planned unless you want S1 pulled forward"
```

## 7. Standing constraints re-confirmed

Merge order core→persistence→harness→fe-terax; merge PRE-AUTHORIZED only on Track V recommit +
all-green integration ci (NOT met). Push = after merge green. No dispatch until this discussion
resolves Q1–Q3. Orchestrator-only git; no v2 naming; fail-loud; no wall-clock estimates.
