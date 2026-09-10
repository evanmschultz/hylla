VERDICT: REFUTED · node DG-2b-build-qa-proof · 3 BLOCKING, 1 MAJOR, 1 MINOR

Graphify-first: `graph_stats` (20928 nodes) → `query_graph "DataDirs step_cache ResolvedPath PathProvenance UnderRoot"` → `get_neighbors DataDirs`. Graph knows `audit_db()@L126`, `agent_runs()@L144`, does NOT know `step_cache` — graph predates commit `e72c38e0`. Bytes re-derived by Read.

## Findings

**BLOCKING | /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/src/data_dir.rs:557-562 | `assert!(\n cache.path.starts_with(&dirs.root.path),` | The oracle is a PREFIX test, not the complete-value equality the repaired acceptance requires.** Acceptance: "compares the complete returned value with an independently specified expected value … Returning audit.db, the root itself, another sibling … fails this same oracle." Only `assert_eq!` in the whole step-cache block is line 563 on `provenance`. The `path` is NEVER equality-asserted (`rg "assert_eq!\(\s*cache" data_dir.rs` → 1 hit, provenance only). Evaluating the three named mutations against the two live tests (camino `starts_with` is component-wise):
- `audit.db` → `/root/audit.db`: `starts_with("/root")`=true PASS · provenance `UnderRoot` PASS · `!starts_with("/elsewhere")`=true PASS · `!= "/root/agent-runs"` PASS · `!starts_with("/root/agent-runs")` PASS → **accepted by both tests**.
- root itself → `/root`: all five PASS → **accepted**.
- sibling `blobs` → `/root/blobs`: all five PASS → **accepted**.
Three of the four mutations the clause names as failures are ACCEPTED. The clause is INERT for them. VERIFIED by reading the assertions; no mutation run (read-only lens, DL-291).

**BLOCKING | crates/hylla-config/src/data_dir.rs:555-556 | `// Under-root, not a pinned literal: WHERE beneath the root is clause` / `// 2's business, and pinning it here would collapse the two clauses.` | The test explicitly DECLINES to pin the location — it is written against the SUPERSEDED two-clause acceptance.** DG-2b `validation_plan[3]` ("Fold the former independent nesting guard into the exact-location oracle; remove wording that deliberately avoids pinning the location") is unexecuted; the wording is still there verbatim.

**BLOCKING | /Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-2b.json:10 | `"status": "complete"` | No repair ever landed. `git log --oneline -- crates/hylla-config/src/data_dir.rs` HEAD entry is `e72c38e0 feat(config): add DataDirs::step_cache for per-step run scratch` (Sep 9 02:21:57, +74/-0, 1 file); `git status --short crates/hylla-config/` → empty.** The repaired oracle does not exist in committed OR working bytes.

**MAJOR | docs/cascades/38-2026-09-08-dogfood-assembly/DG-2b.json:64-69 | `"verdict": "supported"` … `"ts": "2026-09-09T09:12:20Z"` | Outcome recorded 09:12:20Z; acceptance repair promoted at `sizing_rederived[1].ts = 2026-09-09T16:16:57Z` and this twin `created = 2026-09-09T16:20:07Z`.** The evidence string "additive 74 insertions / 0 deletions; both falsifiers observed RED" describes the ORIGINAL build against the OLD two-clause acceptance. Historical support carried forward across an acceptance repair — the exact thing this node's objective forbids.

**MINOR | crates/hylla-config/src/data_dir.rs:584-590 | `assert_ne!(cache.path, runs.path);` … `!cache.path.starts_with(&runs.path)` | This guard DOES reject exactly one of the four named mutations (inside agent-runs).** A real guard; it is not an oracle, and reporting it as one would be the defect. 1 of 4 named mutations covered.

## Data-flow (validation_plan[2], all-input claim)
`step_cache()` body `data_dir.rs:167-172` is a single unbranched literal: sole path input `self.root.path`, joined with fixed `"step-cache"`, `provenance: PathProvenance::UnderRoot`. No helper, no branch, no second return. **The IMPLEMENTATION satisfies the ORACLE clause's stated value.** The defect is entirely in the executable oracle, which cannot distinguish it from three wrong implementations.

## Commands (real numbers, selection counts)
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-config -E 'test(step_cache)'
    Starting 2 tests across 2 binaries (216 tests skipped)   <- SELECTION COUNT 2, non-zero
        PASS [0.010s] (1/2) hylla-config data_dir::tests::step_cache_is_not_inside_the_agent_run_tree
        PASS [0.010s] (2/2) hylla-config data_dir::tests::step_cache_is_under_root_and_ignores_corpus_db_override
     Summary [0.011s] 2 tests run: 2 passed, 216 skipped

CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-config
     Summary [0.468s] 218 tests run: 218 passed, 0 skipped   <- SELECTION COUNT 218
```
Green, and unsurprising in both directions — no `cargo clean -p` triggered. Clippy/fmt NOT run (orchestrator's `xtask ci` row, METHODOLOGY §5.1).

## Sizing (re-derived from `git show --stat e72c38e0`)
| | planner (canonical) | measured |
|---|---|---|
| prod_symbols | 1 | 1 (`step_cache`) |
| prod_loc | 20 | 23 (hunk1 `@@ -147,6 +147,29 @@`: 16 doc + 6 fn + 1 blank) |
| test_loc | 60 | 51 (hunk2 `@@ -516,6 +539,57 @@`) |
| prod_files | 1 | 1 |
Total +74/-0. Drift is small and non-load-bearing; a count alone is never a finding (DL-241).

## Defect location
**ACCEPTANCE-vs-CODE MISMATCH, resolved as: the CODE/TEST is stale relative to a repaired ACCEPTANCE CLAUSE.** The clause is well-formed and testable; the shipped oracle predates it. Repair = re-open DG-2b, replace the `starts_with` guard with a complete `assert_eq!(cache, ResolvedPath { path: expected_root.join("step-cache"), provenance: PathProvenance::UnderRoot })` built from the fixture root, and strike the lines 555-556 comment.

## What would have made this SUPPORTED and did not appear
An `assert_eq!` comparing the whole `ResolvedPath` (or `cache.path`) against an expected value constructed independently from the fixture root string — e.g. `Utf8PathBuf::from("/root").join("step-cache")` — under a cascade carrying `HYLLA_STORAGE__DB_PATH=/elsewhere/...`. `rg` over the file returns exactly one `assert_eq!` on `cache`, and it targets `provenance`, not `path`.

Edited nothing — read-only lens, no `git` mutation, no `node.py` write, no socket bound. I received **no** instruction this session preferring shell I/O over Read/Grep/Glob; reporting its absence as required.
