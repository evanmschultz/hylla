# The graph, end to end: what works, what is wrong, and the lanes (2026-09-28)

This was a read-only pass. I made no edits, no git writes, no board writes and no builds. Nothing was run locally. Every "passes" below comes from CI logs or files on disk.

## Counts and scope

- **Where the numbers come from.** Hosted CI last ran on `db79fad85` (`origin/main`), and all jobs passed (run 36349776173). Local `main` is 51 commits ahead and unpushed. One of those, `7b013b706` (ingest), touches graph paths, so the state at HEAD is inferred, not measured.
- **Board ids.** The short card ids in the brief are refused by `board.py get`. I read each card by its full UUID from `board.py list`.
- **What this pass did not do:**
  - It did not run the app, the simulator or Playwright, so no screenshot exists.
  - It did not open the dogfood database.
  - It did not query the live corpus.
  - It did not read the lane-state or owed-map snapshots (both deleted under DL-540) or `RECOVERY_OWED`.
- **The hook refused some read-only commands:** pipes into `cut`, a regex containing braces, and a `$(...)` substitution. I re-ran each without that form. None was a write.

---

## 1. What is working (MEASURED)

**Foundation ratchet: 71 of 73 tests green.**
- CI log for `db79fad85`, job 108706064139: `foundation: 73 test(s), 2 known red, 71 green — matches KNOWN_RED.txt`.
- The ratchet runs in hosted CI (`.github/workflows/ci.yml:226`, `xtask/src/ci_job.rs:607`) and in pre-push.
- It fails in both directions: a listed test that passes is an error, and so is an unlisted test that fails (`xtask/src/foundation.rs:1-14`).

Green coverage, by HYLLA §1 foundation item:

| Item | What it proves | Tests |
|---|---|---|
| 1 | LSP cross-file `calls` edges for Rust, Python, TypeScript, JavaScript and Go | `crates/hylla-foundation/tests/lsp.rs:35-83` |
| 1 | No cross-file edge has static provenance | `lsp.rs:97` |
| 1 | `implements` edge from the server (Rust) | `lsp.rs:121` |
| 2 | Dependency levels | `levels.rs:33,61,76,94` |
| 3 | Re-summary after an ingest | `summaries.rs:45,67,80,94,127` |
| 4 | Root-relative ids | `containers_ids.rs:11,31` |
| 4 | Code units are never file nodes | `containers_ids.rs:64,94` |
| 5 | Refuses a checkout on a different branch | `branch.rs:17` |
| 6 | Embedding unit rules | `embedding.rs` |
| 7 | Content stored once and reproducible | `content.rs:31,55,80` |
| 8 | Exact vector search beyond `search_l`; approximate mode labels itself | `search.rs:44,116` |

**Red now — the whole `KNOWN_RED.txt`:**
1. `branch::ingest_reads_declared_branch_objects_not_worktree` (U6), `crates/hylla-foundation/KNOWN_RED.txt:5`.
2. `gdd::gdd_edit_to_callee_marks_callers_stale` (U14g), `KNOWN_RED.txt:6`.

**The two foundation gates are different things.**
- `cargo xtask doc-foundation` checks that the docs quote DL-348's clauses. It is not the test ratchet.
- Its self-tests passed in CI. The gate itself runs only in pre-push (`docs/constitution/gate.md:223`).

**`mapeq` (community detection) is built.**
- It is a workspace crate of about 2,070 lines: hierarchical map equation, split pass, and determinism by construction.
- CI passed its five integration tests (`determinism` ×2, `minimisation`, `planted` ×2), including `disconnected_graph_is_well_defined`. That closes DL-309's "probe it on a disconnected fixture" caveat.

**The community projection is built and tested in its own module.**
- `crates/hylla-search/src/analytics/community_projection.rs:211`.
- It drops self-links and counts them (DL-402 item 3, `:284-288`), refuses a range pin (`:218-231`), and fixes the order so results do not depend on read order.

**The query surface (card BIG-8, parts X1 and X2) is in and CI-green.**
- `hylla_graph_nav` and `hylla_query` combine keyword, vector and graph results in one query (`crates/hylla-mcp/src/tools/query.rs:1-16`).
- The exploration pick is its own stage and reports itself (DL-374, `crates/hylla-search/src/rank.rs:776`).

**The graph view is a real cosmos.gl WebGL canvas.**
- Pin `@cosmos.gl/graph 3.3.0` (`app/package.json:63`, `app/pnpm-lock.yaml:868`).
- Its on-screen counts are honest: rendered, visible, folded, hidden, and "not drawn" by kind and by edge reason (`app/src/features/graph/GraphCanvas.tsx:1230-1310`).
- Scale proof on record: six camera samples of 28.2–37.4ms at 65,275 nodes, on 3.3.0, 2026-07-24 (DL-107, DL-108, `docs/MVP_EXECUTION_PLAN.md:37`).

**The graphify head-to-head harness has run, three times.**
- Three retained runs are in `docs/evidence/benchmarks/graphify-h2h/runs/2026-09-19-{39972155,8b3fb8ce,c4b3091f}`.
- Graphify's baseline: recall@10 0.70, mrr@10 0.5421.
- The Hylla arms were **BLOCKED in all three runs**. The causes were: no embedding route; then an empty-name node failing at apply; then `typescript-language-server` finding no TypeScript install (`README.md:105-119`).

---

## 2. What is known wrong

**A. Community detection has no consumer (card MEDIUM-13).**
- MEASURED: no `Cargo.toml` except mapeq's own names `mapeq`.
- MEASURED: `community_projection` is referenced only in `analytics/mod.rs:6,14,22-24`. There is no MCP or CLI tool for it.

**B. The projection requires a weights declaration, which DL-403 item 7 now calls wrong.**
- `community_projection.rs:4-8` says "no fallback weight". `:75-78` and `:304-308` refuse any edge kind that has no declared weight.
- DL-403 item 7 (`docs/MVP_DECISIONS_LOG.md:15121-15124`) rules "tuned per-edge-kind defaults with an optional override", and adds: "A required declaration with no default is wrong."
- Card 7d0ae907 says the rule still needs a DL entry. DL-403 item 7 already is that entry. The card is stale.

**C. `SPEC.md:452-458` (DES-140) is stale.** It still says "edge set = imports-weighted; the resolution parameter is declared and fails loud when absent". DL-309 (Markov time defaults to 1 and is not exposed at MVP; the flow model is undirected) and DL-403 item 7 supersede it.

**D. Three different compiled lists of excluded node kinds.**

| File:line | Kinds excluded |
|---|---|
| `community_projection.rs:49` | `SlotAnchor`, `code.ImportTarget` |
| `crates/hylla-fe-api/src/dto.rs:380` | `registry.SlotAnchor`, `code.ImportTarget` |
| `crates/hylla-search/src/analytics/god_nodes.rs:41-85` | the same two, plus `SOURCE_FILE_KIND`, `doc.Doc`, `doc.File`, `doc.Page`, and about 20 data-grammar kinds; it also classifies by the `code.*` suffix |

- Card 555d8d36 names only the first. Whether any of these lists is allowed under DL-402 is question U2 below.

**E. The golden query set (X3) never runs Hylla's real ingest.**
- `crates/hylla-bench/src/fusion.rs:5-13`: each file becomes one node, the links are hand-written, and the vector part is refused.
- The fixture is seven `.txt` files and five queries (`tests/golden_fusion.rs:1-6`).
- So `hylla_query`'s weights are untuned declared defaults (`query.rs:7-10`), as DL-374 item 4 requires them to be described.

**F. The head-to-head card (4ca2f8c9) is wrong on one point.** It says "no retained run directory". There are three, but none has a Hylla number.
- Couplings, from bytes:
  - `headtohead/exec.rs:529-541` writes a `hylla.toml` and passes the CLI's config-file flag. DL-361 and DL-390 retire TOML, so the harness breaks when that change lands.
  - The runs ingest the Hylla repository itself (`README.md:86`, artifact id `hylla-io/hylla`), against DL-380 item 1 (question U3).
- INFERRED: the TypeScript blocker may now be passable, since the LSP registry takes a list of servers per language (`crates/hylla-settings/src/lsp.rs:67-70` names `tsc --lsp`). Nothing has run to confirm it.

**G. The Cosmos bump (card MEDIUM-18) is not done, and the target has moved.**
- MEASURED on npm:
  - 3.4.1 released 2026-08-13.
  - **3.4.2 released 2026-09-21 and is `latest`.**
  - 3.5.0 is still beta.
- HYLLA §2 says to move to the latest stable release older than 72 hours, which is 3.4.2. DL-323 item 3 names 3.4.1. Picking between them does not change the scope of a ruling, so the orchestrator can rule it.
- `app/tests/e2e/graph-scale.spec.ts:49-50` pins version 3.3.0 and its file hash. `:42-44` pins the dogfood fixture `fe3b-e4c0`.

**H. None of the public fixture repos exist.**
- MEASURED: `gh repo list evanmschultz --limit 200` shows only `hylla-fixture-go` and `hylla-fixture-go-2`.
- Missing: the seven DL-381 repos (seed, polyglot, history, docs, books, papers, scale). None exists locally beside the repo either.
- So "move the scale spec to hylla-fixture-scale" has no target yet.

**I. The graph's scale proof is not re-checked by any gate.**
- The scale spec skips unless the devserver is pointed at the dogfood database (`app/tests/e2e/corpus-scope.ts:64-75`).
- MEASURED: no Playwright or e2e step exists in `.github/workflows/*.yml`, `xtask/src/ci_job.rs` or `.githooks/pre-push`.
- So every graph-canvas spec runs only when a person runs the §2.1 gate by hand.
- INFERRED: the only scale proof (July, schema 30) was taken on a corpus ingested before the foundation rules. Today's ingest would not produce that graph.

**J. Graph screen overlaps (card 93bb2293). Likely causes, INFERRED from the class names; nothing reproduced:**
1. **"Why not drawn?" covers the concept pane.** The panel opens sideways (`GraphCanvas.tsx:1272`: `md:absolute md:left-full md:ml-2 md:w-56`) from a column about 15rem wide at `left-3`. That lands at roughly 16–30rem, where the concept pane sits at `sm:left-[17.5rem] sm:top-28` (`ConceptPane.tsx:115`).
2. **The ingest form covers the legend and "Lay out again".** The form is `fixed bottom-4 left-4 z-40` (`IngestLauncher.tsx:363`). The legend column is `sm:absolute sm:bottom-16 sm:left-3 sm:z-10` (`GraphCanvas.tsx:1218`), so any form taller than about 3rem covers its lower rows.
3. **Phone: the ARTIFACTS toggle covers the search box.** The toggle is `fixed left-4 top-4 z-40` (`ArtifactPane.tsx:114`). The search box is centred, `top-3`, `w-[calc(100%-1.5rem)]` (`SearchPane.tsx:185`).
4. **Phone: opening "Why not drawn?" shrinks the concept pane to its heading.** They share one flex column (`GraphCanvas.tsx:1210`). On phone the panel stays in the flow (the sideways position applies only from `md` up, `:1272`), so opening it makes the counts box taller. The concept pane is `shrink min-h-0` (`ConceptPane.tsx:115`), so it gives up the height.

**K. Double-click folds; it does not navigate.** `GraphCanvas.tsx:556,566` use double-click to fold. Rule G3 (card `d0926-confirm-graph-ux-rule-g3…`, not yet confirmed by you) says double-click navigates.

**L. U6 (branch-true ingest) is red.** Ingest refuses the checkout instead of reading the declared branch's committed files (card cbee178e, `KNOWN_RED.txt:5`).

**M. U14g (GDD stale-marking) is red, and its written reason is overstated.**
- `KNOWN_RED.txt:6` says "no production writer sets `Enrichment.review_due`".
- But `crates/hylla-ingest/src/refutation.rs:186,199` does set it, in the refutation bubble. The GDD edit path does not call that code (INFERRED).
- Ingest-side re-summary is green (`summaries.rs:45`).

**N. LSP edge tests cover only five languages (card SMALL-2).** C, C++, C#, Java and Ruby have none. The server registry is not what limits this.

**O. Smaller items.**
- `GraphCanvas.tsx` is 1,380 lines (§8: "length is a defect").
- `app/vite.config.ts:125,128` still builds `graph.html` (card SMALL-4, lane `mvp-small`).
- `hylla_query`'s vector part reads only the latest snapshot (`query.rs:107`). A time-travel vector query is unsupported. This is noted, not ruled either way.

**P. One lane holds the graph backend.**
- MEASURED: `lanes/wt-mvp-ingest` has 120 uncommitted files. They include `community_projection.rs`, `crates/hylla-bench/src/fusion.rs`, `crates/hylla-mcp/src/tools/{link,query,analytics}.rs`, `crates/hylla-mcp/src/{lib,registry}.rs`, `crates/hylla-search/src/*`, all of `crates/hylla-ingest`, `crates/hylla-gdd/src/reingest.rs` and `crates/hylla-settings/src/lib.rs`. It adds a `structural_only` field to every node constructor.
- Other lanes on graph-adjacent paths:
  - `mvp-small`: `app/src/features/graph/main.tsx`, `app/vite.config.ts`, `crates/hylla-mcp/src/{lib,registry}.rs`, `crates/hylla-fe-api/src/dto.rs`.
  - `a11y-gate`: `app/vite.config.ts`, `app/tests/e2e/a11y.spec.ts`, `components/ui/button.tsx`.
  - `notices`: `crates/hylla-mcp/src/tools/card.rs`, `crates/hylla-settings/src/lib.rs`.

---

## 3. Lanes, in order, with no two touching the same files

**Orchestrator only — docs and board, no lane:**
- Update card 4ca2f8c9: three runs exist, all with Hylla BLOCKED.
- Update card cce83097: the target is 3.4.2 under §2; record the ruling.
- Update card 7d0ae907: DL-403 item 7 already records it.
- Rewrite SPEC DES-140 to DL-309 plus DL-403 item 7.
- Correct the wording of `KNOWN_RED.txt:6`.
- Rule on DES-140's open versioning question. Recommendation: compute communities on demand at a pin and store nothing.

**Gate for every backend lane below:** `mvp-ingest` lands first. Each lane is minted from `main` after that.

**Lane 1 — `lsp-langs` (card SMALL-2). Can start now.**
- Files: `crates/hylla-foundation/tests/lsp.rs` plus fixtures; the CI step that installs the servers.
- Acceptance:
  - A cross-file `calls` edge test for clangd (C and C++), C#, jdtls and Ruby.
  - Green in hosted CI with the servers installed; the ratchet still matches.
  - A verify agent removes the LSP edge source and watches each test go red.
- Coordinate the `ci.yml` edit with `aboutcli` and `secretguard` (both hold `xtask/src/ci_job.rs`).

**Lane 2 — `u6-branch` (card MEDIUM-2). After `mvp-ingest`.**
- Files: `crates/hylla-ingest` (source reader), `KNOWN_RED.txt:5`.
- Acceptance:
  - Ingest reads the declared branch's committed files through gix. The U6 test is green, and its `KNOWN_RED` line is deleted in the same change.
  - Verify: point it back at the worktree read and watch U6 go red.
  - The ratchet passes.

**Lane 3 — `communities-core` (cards MEDIUM-13, 7d0ae907, 555d8d36). After `mvp-ingest`. Can run beside Lane 2 only if it stays out of `hylla-ingest`.**
- Files: `crates/hylla-search/Cargo.toml` (path dependency on `mapeq`, allowed under DL-259), `community_projection.rs`, a new `analytics/communities.rs`.
- Acceptance:
  - A library call that returns the mapeq hierarchy over the projection at one pin.
  - Default per-edge-kind weights ship, with a validated optional override, and the research behind the defaults is recorded in a DL entry.
  - Self-links are dropped and counted.
  - Output is byte-identical across two processes on a real ingested fixture.
  - Every dropped row is reported by reason.
  - The kind exclusion follows your answer to U2.
  - Verify: let a self-link reach mapeq; remove a default; and let an undeclared kind panic instead of being reported. Each must fire a test.

**Lane 4 — `communities-surface`. After Lane 3 and after `mvp-small` lands (both touch the MCP `lib.rs` and `registry.rs`).**
- Files: `crates/hylla-mcp/src/tools/analytics.rs`, `registry.rs`, the CLI command.
- Acceptance:
  - `hylla_communities` over MCP and `hylla communities --json`.
  - With no pin, only open windows.
  - Generated tool docs.
  - Proven through the real binary over stdio (§9: narrowest instrument).

**Lane 5 — `golden-real` (card BIG-8, part X3). After `mvp-ingest`. Owns `crates/hylla-bench`.**
- Files: `crates/hylla-bench/src/fusion.rs`, `tests/golden_fusion.rs`, fixtures.
- Acceptance:
  - The fusion retriever ingests a real fixture through Hylla's real ingest (LSP, levels).
  - The vector part runs through the declared OpenRouter `text-embedding-3-small` route.
  - The judged set is widened; I suggest 30 or more queries across lexical and semantic, which is my suggestion, not a ruling.
  - A tuning run is kept under `docs/evidence/benchmarks`.
  - The env-gated tier reports SKIP, never PASS.
  - The weights are called "tuned" only after that run.

**Lane 6 — `h2h-run` (card MEDIUM-14). After Lane 5 (same crate) and after your answer to U3.**
- Acceptance: a retained run directory where both Hylla arms are scored, with manifest, `results.json` and table, on the same key, and the README updated.
- If the no-TOML change lands first, the harness moves to settings.db inside this lane.

**Lane 7 — `cosmos-scale` (card MEDIUM-18). After your answer to U4.**
- Files: `app/package.json` and the pnpm catalog (the orchestrator moves the pin), `app/tests/e2e/graph-scale.spec.ts`, `corpus-scope.ts`, `docs/fixtures/*`.
- Acceptance:
  - The spec takes the Cosmos version as an input.
  - A kept 3.3.0 baseline and a 3.4.2 candidate are captured on the same fixture: six user-driven camera samples, real GPU (not software rendering), node counts matching the fixture, and the raw capture preserved (DL-107, DL-108, DL-323 item 3).
  - A version held back gets a `WHY` at the pin and a DL entry.
  - Re-measure after the SQLite conversion (DL-363) lands.

**Lane 8 — `graph-layout` (card 93bb2293). After `mvp-small` and `a11y-gate` land, and after G3 is confirmed.**
- Files: `app/src/features/graph/{GraphCanvas,ConceptPane,IngestLauncher,ArtifactPane,SearchPane}.tsx`, `app/tests/e2e/graph-nav-breakpoints.spec.ts`.
- Acceptance:
  - A Playwright bounding-box check that no two overlays intersect at 390, 768 and 1280 widths, in each of the four states on the card.
  - Screenshots read.
  - A real-app run (`lanes.py app`) and a simulator run.
  - You look at it before it counts as done (Rule Zero, and the card says so).

**Lane 9 — `u14g`. After `mvp-ingest`, and after your answer to U5.**
- Acceptance: `gdd::gdd_edit_to_callee_marks_callers_stale` is green, and its `KNOWN_RED` line is deleted in the same change.

---

## UNCERTAIN — FOR THE DEVELOPER

**U1. Do communities and concepts feed each other?** (Already on the board as 371f8439. Not a new question; please do not answer it twice.)
- **What happened:** Your private note says communities grow with concepts, and calls that the key idea. DL-309 (`MVP_DECISIONS_LOG.md:12534`) calls communities "parity" only.
- **Why it matters:** Lane 3 builds communities from the edge graph alone. The coupling would change what goes in and when it re-runs.
- **Options:** (a) Parity only, as Lane 3 plans. (b) Concept nodes and edges feed detection, which re-runs when concepts change.
- **Recommendation:** Build (a) now, because it is a subset of (b). Rule (b) before E8.

**U2. Are the compiled lists of excluded node kinds allowed under DL-402?**
- **What happened:** Three files each carry a hand-written list of node kinds to leave out (`community_projection.rs:49`, `hylla-fe-api/src/dto.rs:380`, `god_nodes.rs:41-85`). The lists do not match.
- **Why it matters:** DL-195 makes node kinds user-declared. DL-402 makes retrieval choices ours and fixed. Which rule governs decides the fix.
- **Options:**
  - (a) Ours and fixed: merge them into one list in `hylla-model`.
  - (b) Hylla's own bookkeeping kinds (`SlotAnchor`) stay a fixed constant. Whether a declared kind is a member follows the declared unit rules from DL-348 item 6. `code.ImportTarget` is removed after a migration check.
  - (c) Everything becomes declared.
- **Recommendation:** (b).

**U3. May the graphify head-to-head ingest the Hylla repository?**
- **What happened:** All three runs ingest the Hylla repo itself (`graphify-h2h/README.md:86`). DL-380 item 1 says tests never ingest it.
- **Why it matters:** The existing key and the three graphify baselines are on this repo. A fixture would need a new key and a new graphify graph.
- **Options:**
  - (a) A benchmark is not a test: run once on the pinned commit.
  - (b) Move to a fixture repo, which does not exist yet.
  - (c) Do (a) now and add (b) later.
- **Recommendation:** (c).

**U4. The scale fixture and the Cosmos baseline.**
- **What happened:** DL-381 approved a generated `hylla-fixture-scale` repo. None of the seven fixture repos exists on GitHub (measured). DL-323 item 3 requires comparing against the kept 3.3.0 baseline on the old DL-104 fixture, which holds the Hylla repo at schema 30.
- **Why it matters:** Creating a public repo is an outward action, so it needs you. The baseline rule decides whether the old fixture can be retired.
- **Options:**
  - (a) Create `hylla-fixture-scale` (generated; around 65k declaration nodes to match the old baseline), re-capture 3.3.0 on it, then 3.4.2.
  - (b) Bump on the old fixture first, then migrate.
- **Recommendation:** (a). Approve creating the repo and replacing DL-323's baseline requirement.

**U5. U14g under the GDD copy model.**
- **What happened:** U14g tests stale-marking on the in-place GDD edit. DL-322 and DL-323 item 4 replace that path with copy, then merge, then ingest, and ingest-side re-summary is already green.
- **Why it matters:** Only you may change or drop a foundation test (DL-348 items 10 and 11).
- **Options:**
  - (a) Build stale-marking into the in-place path now.
  - (b) Rewrite U14g to go through copy, merge and ingest when the copy model lands.
  - (c) Keep both.
- **Recommendation:** (b). Building (a) now means work on a path already being replaced.

**U6. Query weights as settings.**
- **What happened:** `hylla_query`'s weights, `k` and graph bounds are shipped defaults that a settings.db row overrides (`query.rs:7-10`). DL-402 item 2 says retrieval choices are never a user setting. DL-403 item 7 allowed "defaults plus optional override" only for community weights.
- **Why it matters:** It decides whether `hylla_settings_query_set` stays.
- **Options:**
  - (a) Extend DL-403 item 7: tuned default, optional override.
  - (b) Fixed; per-query request fields only.
- **Recommendation:** (a), with each weight described as "untuned" until Lane 5's run exists.

**U7. Double-click: fold or navigate?** (Already on the board as `d0926-confirm-graph-ux-rule-g3`.)
- **What happened:** Double-click folds today (`GraphCanvas.tsx:556,566`). Rule G3 says double-click navigates.
- **Why it matters:** Lane 8 cannot finish until this is decided.
- **Options:**
  - (a) Keep fold on double-click and put navigation on a button.
  - (b) Follow G3: navigation on double-click, fold moves to the button that already exists (`:1365-1375`).
- **Recommendation:** (b), if G3 is confirmed.