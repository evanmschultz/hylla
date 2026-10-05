# GDD on a copy: the build plan

Read from bytes at `6f19e9c95`. Every `file:line` is a hint: re-derive it at dispatch.
No code was written or run for this plan. Facts come from reading files and `rg`.
It replaces `docs/evidence/GDD_COPY_MODEL_PLAN_2026-09-22.md`; that plan's paths are stale
(the storage crate is now `hylla-storage-sqlite`).

---

## READ THIS FIRST

- **The copy model is not built.** GDD still edits the live checkout and the live graph.
- **Two old urgent defects are closed.** Ingest refuses working rows under its write lock
  (`crates/hylla-ingest/src/pipeline.rs:1471-1475`, `:2540-2548`). A restart keeps a landed
  change instead of reverting it (`crates/hylla-gdd/src/coordinator.rs:12-18`, test near `:757`).
- **The model in one line:** an agent calls GDD tools; Hylla edits the task branch's git
  worktree through bage, formats and lints, writes NEW node rows into a DB branch that LINKS to
  its parent, rebuilds edges from the language server; at merge Hylla verifies, fast-forwards git,
  closes the replaced rows, promotes the branch, has a separate agent summarise, and cleans up.
- **17 lanes (L0-L16), one seam each.** Each starts with an oracle seen failing, and each names the code
  mutation a verify agent applies to prove the oracle fires (HYLLA §4).
- **At most two Rust lanes run at once (DL-431).** The hot file is
  `crates/hylla-mcp/src/tools/gdd.rs`; only one lane touches it at a time.
- **One developer question** (Q1: what the merge does with a task's in-between versions).
  Everything else is ruled or is the orchestrator's to rule (section 6).
- **Two docs contradict DL-474** and must be corrected (section 8): HYLLA §1's GDD merge bullet
  and SPEC INV-048 both still say the merge re-ingests.

---

## 1. The rulings this builds

| Ruling | What it demands |
|---|---|
| DL-322 | GDD on a copy: same db, a new branch, paired files; agents act only on the copy; merge fails loud like git; copy history retention is a declared setting (default 30 days) |
| DL-323 item 4 | KEEP the edit leg (bage, anchors, Coordinator, contained-arm classification, CAS + validate-all); REPLACE the working band |
| DL-474 | The copy is a git worktree; nodes are built with the edit; merge never re-ingests; enrich only what changed; promote; clean up automatically; both GDD foundation tests address the copy branch |
| DL-477 | A GDD merge is only a fast-forward; a moved target refuses loudly; the copy is brought up to date first |
| DL-485 item 4 | Nothing is deleted by a removal; windows close at the removing version, git hash and snapshot |
| DL-486, DL-487 | Writes go straight to the db; queries see the last complete version while a re-ingest runs |
| DL-489 | Agents act only through GDD tools; the system writes files, edges and the db branch (copy-on-write); format/lint never while bage holds a file; own tests; ordered writes; byte-verify ingest before merge; merge into the checked-out branch; nesting; separate summariser |
| DL-490 | Structure is go/no-go; enrichment gaps never block a query; every response names what is missing |
| DL-491 | A GDD create or edit always makes a NEW node and marks the one it replaces; the replaced window closes at the db merge; names: task → feature → base; project `.hylla/` defaults (lint, format, test commands) |
| SPEC INV-179 | Contained-arm ambiguity returns a typed error, never a silent close |

---

## 2. What exists today (verified)

### Identity and windows

| Fact | Where |
|---|---|
| `ArtifactRef{artifact_id, branch}`, both non-empty, no wildcard | `crates/hylla-model/src/artifact.rs:24-50` |
| Node ids embed the branch: `<artifact>@<branch>/<path>/...` | `crates/hylla-model/src/ids.rs:4`, `:63` |
| `nodes` key: `(scope_kind, artifact_id, branch, node_id, version_start)`; window = `version_start`/`version_end` | `crates/hylla-storage-sqlite/src/schema.rs:144-166` |
| `edges` keyed the same way, with its own window | `schema.rs:84-108` |
| One `artifacts` row per `(artifact, branch)` | `schema.rs:125-133` |
| A mutation epoch per `(artifact, branch)`: a ready CAS token | `schema.rs:137-142` |
| `snapshot_versions` maps snapshot → version and git hash, per branch, hash unique | `schema.rs:191-215` |
| HEAD read = `version_end IS NULL`; reads filter `branch = ?` exactly | `crates/hylla-storage-sqlite/src/reads.rs:991`, `:397`, `:789`, `:827`; `search.rs:255` |
| A checkout directory per `(artifact, branch)` in settings.db | `crates/hylla-settings/src/artifact_root.rs:29`, `:72`; read by `artifact_workdir`, `gdd.rs:2181-2194` |

### What the overlay needs and does not have

- **No parent link.** `rg 'parent_branch|base_branch|forked_from|fork_of' crates` finds nothing
  (search only).
- **No fall-through read.** Every read is `branch = ?`.
- **No "replaced" mark.** Nothing records that a branch row stands in for a parent row.
- **No path id and no per-version uuid** (DL-217, DL-321): `rg 'uuid|path_id'` over `schema.rs`,
  `node.rs`, `ids.rs` finds nothing. The branch-free key exists only as a string helper:
  `suffix()` in `crates/hylla-mcp/src/tools/shadow.rs:227`.
- **`rebranch_id` turns a foreign prefix into `""`** silently (`shadow.rs:217-222`). The merge
  reuses it, so it must become a typed refusal.
- **The shadow tools copy every row** into a sibling branch (`shadow.rs:1-23`). That is the
  opposite of copy-on-write and is retired (lane L16).

### The write path today

| Fact | Where |
|---|---|
| Leg paths are artifact-relative; absolute paths and escapes are refused | `gdd.rs:2223-2246`; tool text `gdd.rs:1862` |
| An edit folds into the WORKING band in place | `gdd.rs:2794` (`reingest_intersection_working_set`) |
| A committed close/insert builder already exists; `rg` finds only test callers | `crates/hylla-gdd/src/reingest.rs:397`; callers in `crates/hylla-gdd/tests/` |
| Contained-arm ambiguity is typed (INV-179) | `reingest.rs` `ReingestError` (`:41`), contained group `:796` |
| GDD builds NO language-server edges | `rg 'lsp|LanguageServer|session_pool' reingest.rs` finds nothing |
| Ingest's edge builders take a node slice, so a subset works | `crates/hylla-ingest/src/lsp/calls.rs:172`; `imports.rs:139`; `re_exports.rs:118`; pool keyed by checkout root `pool.rs:138`, `:247` |
| The dependant walk exists; its only production writer is refutation | `crates/hylla-ingest/src/refutation.rs:343` (`dependants_of`); `review_due` writes `:186`, `:199` |
| Graph-only legs write in place or let the agent mint edges | `update_metadata` `gdd.rs:1933-1934`; `add_edge` `gdd.rs:1897` |
| GDD git commits go through isolated gix | `gdd.rs:5643` (`git_commit_session`) |
| gix `=0.85.0` exposes no worktree-create call | `Cargo.toml:72`; `rg 'pub fn (add|create)'` over the pinned `gix-0.85.0/src` finds none (search only) |
| The shipped app already runs system `git` | `app/src-tauri/src/modules/git/process.rs:326` |
| The WAL directory comes from hylla-config | `crates/hylla-config/src/data_dir.rs:268` (`gdd_wal`) |

### Concurrency today

- Write locks are per `(artifact, branch)` and **in-process only** (`gdd.rs:4541-4570`).
- Each process has its own WAL (`crates/hylla-gdd/src/wal_home.rs:1-11`).
- The model is one stdio server per agent (`gdd.rs:2296-2297`). So two agents in two
  processes have **nothing ordering their writes to one file**.
- **No declared format, lint or test command exists.**
  `rg -i 'format_command|lint_command|test_command'` finds nothing (search only).

### "Agents have no file or git tools": half enforced

- **The floor is right on paper.** `packaging/lagom/deny/claude-gdd.toml:20-32` passes
  `--tools ""` and denies `Bash Read Edit Write NotebookEdit Glob Grep`; seeded at
  `crates/hylla-settings/seed/deny_sets.json:99`.
- **The ceiling is stale.** `gdd-editor` is marked "Legacy, non-operational"
  (`crates/hylla-settings/seed/lagom_policies.json:63-64`). It keeps the shadow tools and
  `hylla_graph_edit`, and lacks `hylla_gdd_read`.
- **No shipped GDD route.** `seed/agent_routes.json` has `concept-extract`, `concept-judge` and
  `enrichment` only (`:3`, `:15`, `:27`).
- **The test proves argv, not behaviour.** `crates/hylla-cli/tests/one_node_agents.rs:939-1121`
  checks four floor flags for the gdd role. It does not check `--tools`, `--setting-sources` or
  the deny list, and no test has a real agent TRY a file tool and get refused.
  `crates/hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs` proves the deny set is
  stamped into settings, not that it holds.

### Foundation tests

- `crates/hylla-foundation/tests/gdd.rs:25-47` edits on `BRANCH` (`main`).
- `ni_gdd_root_relative` (`:53-95`) is green.
- `gdd_edit_to_callee_marks_callers_stale` (`:97-121`) is listed in
  `crates/hylla-foundation/KNOWN_RED.txt`.

---

## 3. The design

### 3.1 The DB branch overlay (copy-on-write)

**Two new tables in `hylla.db`.** Both carry a uuid column now (DL-321; new material conforms).

- `branch_links`: one row per linked branch.
  - `artifact_id`, `branch` (key), `parent_branch`, `parent_snapshot` (the parent's committed
    snapshot the branch forked from), `kind` (`task` | `feature`), `base_git_hash`,
    `parent_epoch` (the parent's mutation epoch at fork), `state` (`open` | `merged` | `abandoned`).
  - A parent may itself be linked: that is the nesting chain (3.6).
- `branch_overrides`: DL-491's "marks the node it replaces".
  - `artifact_id`, `branch`, `key` (the branch-free id suffix), `table` (`node` | `edge`),
    `kind` (`replaced` | `deleted`), `parent_branch` and `parent_version_start` of the row it
    stands in for, `at_snapshot` (the task snapshot that marked it).

**The overlay key is the id suffix after `<artifact>@<branch>`.** It is exactly what
`shadow.rs:227` already computes. Edges key on `(from suffix, to suffix, family, relation)`.

**A read on a linked branch returns:**
1. its own rows, under the caller's snapshot predicate;
2. plus every parent row at `At(parent_snapshot)` whose key has no override on this branch;
3. recursively up the chain;
4. with parent rows rebranched into the reading branch's id prefix, so one view has one id space.

**Where it lives:** inside the storage adapter's node, edge, search and vector reads, so every
surface that calls `Storage` gets it with no change. Writes touch own rows only: `apply` refuses a
row on a linked branch whose id prefix is not that branch.

**The parent is read at a pinned snapshot.** A task never sees the parent move under it; bringing
it up to date is an explicit step (DL-477 item 2, section 3.5).

**What today supports, and what is missing:**

| Supports | Missing |
|---|---|
| `(artifact_id, branch)` is the key of every row, the artifacts row, the epoch, the snapshot map and the checkout root | the link, the override marks, the fall-through read, rebranch-on-read |
| Windows are ordinary half-open `version_start`/`version_end` | per-version uuids (DL-217) |
| `snapshot_versions` holds the git hash per snapshot | a task snapshot gets its hash only when Hylla commits |

### 3.2 The write path (system only)

**One GDD tool call, in this order, all by Hylla:**

1. **Authority.** The lagom pin fixes artifact and task branch (`enforce_write_binding`,
   `gdd.rs:2038`).
2. **File lease.** Take the cross-process lease on the file (3.3).
3. **bage writes** the file in the task worktree (Coordinator, kept as is).
4. **bage releases** its file lock.
5. **Format, then lint, that one file**, with the project's declared commands. Hylla's lease still
   holds the file, so no other write interleaves, and bage holds nothing.
6. **Re-parse the file** (bage blocks / tree-sitter). Every node whose bytes changed, and every
   node the edit created, gets a **new row** on the task branch plus a `replaced` mark. A deleted
   node gets a `deleted` mark. Nothing is updated in place (DL-491 item 1). Reuse
   `reingest_intersection_changeset` (`reingest.rs:397`), not the working-set fold.
7. **Dependants and containers.** `dependants_of` on the task scope (it sees the parent through the
   overlay) gives every node that contains or depends on a changed node. Each gets a new row with
   no summary (DL-489 item 3). A truncated walk is reported, never silent.
8. **Edges from the language server and tree-sitter.** Run `lsp::{calls, imports, implements,
   re_exports}::build` on the changed nodes and their callers, with the session pool opened at the
   task worktree. Changed edges get new rows and marks.
9. **One `apply`** of the whole ChangeSet on the task branch: validate-all, CAS on the branch
   epoch.
10. **Release the lease.** The result names: rows written, marks, edges changed, the format and
    lint outcome, and how long the lease waited.

**Lint findings are reported to the agent, not a refusal** during work. A format command that
fails is loud. Before any git step, the whole project is formatted and linted, and lint must be
green (DL-489 item 4).

**The agent never writes an edge or a summary** (DL-489 item 2):
- `hylla_graph_edit_add_edge` and `hylla_graph_edit_update_metadata` leave the GDD agent's
  ceiling. `update_metadata` writes in place, which DL-491 forbids.
- Doc→code edges ("one proposes, a second confirms") belong to the doc-linking plan.

**The agent's tool set** (the new `gdd` ceiling):
`hylla_gdd_read`, `hylla_graph_edit` (edit, create, delete, move), `hylla_gdd_test`,
`hylla_gdd_done`, `hylla_gdd_update_from_base`, `hylla_search`, `hylla_graph_nav`,
`hylla_node_full`, `hylla_question_ask`. No file, shell, git, web or summary tool.

### 3.3 Concurrency

- **A file lease is an OS lock file** per `(worktree, path)` under the GDD WAL root. This is the
  pattern `wal_home.rs` already uses: the OS drops the lock when the holder dies, so a crash never
  strands a lease.
- **A writer waits** for a held lease up to a declared wait (settings.db, project scope).
- **Past the wait** it returns a typed `FileBusy { path, holder_pid, waited_ms, retry_after_ms }`:
  "this file is being written by another agent; wait, then retry".
- **Different files never block each other.** The db write is ordered by SQLite's write lock plus
  the branch epoch CAS. A CAS miss caused by another agent's write to a DIFFERENT file is retried
  inside Hylla (re-read, rebuild, re-apply) and never reaches the agent.
- **Same region, changed under it**: the existing typed `RegionConflict`, telling the agent to
  re-read (`coordinator.rs:45-46`).
- **Whole-project steps** (format all, lint all, commit, merge) take every lease on the branch.

### 3.4 Tests

- **`hylla_gdd_test`** runs the project's declared test command (an `argv` with a `{tests}`
  placeholder, DL-417 shape) in the task worktree.
- **"Its own tests"** is decided from the graph:
  - test units in files this task changed or created;
  - plus test units with a `calls` edge into a node this task changed.
  - The agent may name a subset. Any other test is refused (`NotOwnTest`). The whole suite runs
    only in pre-merge checks.
- **Stays alive or escalates.** The shipped GDD workflow definition loops the agent step until its
  own tests are green. `hylla_gdd_done` refuses unless the last own-test run was green or the
  agent has an open board question. An open question suspends the step (DL-311 suspend/resume).

### 3.5 Merge

**Fired by Hylla** after `hylla_gdd_done`, per the project's settings (DL-489 item 5). In order:

1. **Whole project formatted and linted**, under the branch-wide lease. Lint must be green.
2. **User-defined checks** (declared argv list, project scope) all green. No declaration refuses
   the merge, naming the setting. "No checks" must be declared, as an empty list.
3. **Byte-verify.** A full structural ingest of the task worktree, built to the candidate and never
   applied, is compared with the overlay view of the task branch: every node's path, kind, region
   hash and every edge. Any difference refuses, naming each one (DL-489 item 5, DL-491 item 1).
4. **Hylla commits** the task worktree (reuse `git_commit_session`).
5. **Fast-forward only into the parent** (DL-477).
   - Parent = the user's checked-out branch: `git merge --ff-only <task>` in the live checkout.
     Git's own refusal on a dirty touched path is the guard (DL-322 item 3).
   - Parent not checked out (a feature branch): `git update-ref` with the expected old value.
   - Parent moved since the fork: typed `BaseMoved { expected, actual }`. Remedy:
     `hylla_gdd_update_from_base` rebases the task onto the new parent tip in the worktree.
     A conflict stops loudly, lists the paths and the graph nodes they touch, and is fixed with
     GDD. Then `parent_snapshot` and `parent_epoch` move, and steps 1-5 run again.
6. **The db merge**, one transaction, CAS on the parent's epoch recorded at fork:
   - mint the parent's next committed snapshot `S_m`; map it to the fast-forwarded git hash;
   - every `replaced`/`deleted` mark whose row lives on the parent: close that row at `S_m`;
   - every open task row: insert on the parent at `S_m`, id rebranched (a foreign prefix
     refuses);
   - embeddings move with their node;
   - `branch_links.state = merged`.
   - **What "closes at the git hash, version and snapshot it belonged to before the edit" means
     here (DL-491 item 1):** the window is half-open. A replaced row stays visible at every parent
     snapshot before `S_m`, including the pre-edit snapshot and its git hash, and is hidden from
     `S_m` on. Closing it at the pre-edit snapshot itself would hide it from its own last version
     and break DL-485 item 4.
7. **Enrichment by a separate agent** (DL-489 items 2 and 7, DL-474 item 2). The rows written at
   `S_m` without a summary are exactly: changed nodes, their containers up to the artifact, and
   their dependants (by construction in 3.2 step 7). The normal ready feed picks up exactly those.
   Content embeddings run when the user's setting says. Until done, queries carry the gap label
   (DL-490).
8. **Cleanup, automatic:** `git worktree remove`; `git branch -d <task>` (safe delete, refuses
   unmerged, loudly); the task's settings.db checkout row; its lease directory.

**Order of steps 6 and 7.** DL-474 item 2 listed enrichment before promotion. DL-491 item 1 (later)
names the db merge's preconditions as "every user-defined check is green and the git merge
succeeds", and DL-490 lets a query run over missing enrichment with a label. Promoting first keeps
the graph equal to git if enrichment stops (spend cap, outage). Recorded as orchestrator fork F4.

### 3.6 Nesting: task → feature → base (DL-491 item 3)

- A task branch links to a feature branch; a feature branch links to the base branch (the user's
  checked-out branch).
- Reads fall through the chain (3.1).
- **Task → feature merge** moves rows AND marks up to the feature branch. It closes no base row:
  the base is untouched until its own merge.
- **Feature → base merge** is the only step that closes base rows.
- Git: the same fast-forward rule at each level.

### 3.7 Queries during GDD (DL-490)

- **The base branch is unaffected.** Task rows are on another branch.
- **A base re-ingest while tasks run** serves the base's last structurally complete version
  (DL-487). Tasks read the parent at their pinned snapshot, so their view does not move.
- **A task branch is always queryable.** Graph nav and keyword search always work.
- **The gap label** comes from the fast-ingest plan's one helper, `serve_with_gaps`
  (`docs/evidence/FAST_INGEST_PLAN_2026-10-04.md` §2.15, lane L1q). On a task branch it also says:
  "N nodes edited on this task have no summary yet; summaries run at merge", and how many have no
  vector.
- **Concept mappings** to nodes being edited become temporary rows: kept if the node ends
  byte-unchanged, re-checked after enrichment if it changed (DL-490 item 3).

### 3.8 The foundation tests on the copy (DL-474 item 3)

- `edit_area_sum` starts a task branch, then edits on it.
- `world.nodes()`, `world.edges()` and `artifact_node_id()` address the task branch.
- **No assertion changes:** `gdd.rs:82-94` and `:115-120` stay byte for byte.
- `gdd_edit_to_callee_marks_callers_stale` passes because step 7 of 3.2 writes new caller,
  container and artifact rows with no summary ("owes a summary" = no enrichment,
  `tests/gdd.rs:11`). Its line leaves `KNOWN_RED.txt` in the same change.

### 3.9 Dogfood acceptance (card "GDD dogfood acceptance…", `81008f15`)

1. **Fixture repos first** (card `07e1e173`): `hylla-fixture-rust` and `hylla-fixture-mixed`.
   A real agent on the shipped GDD route makes one small change through GDD; the merge runs.
   Each repo's `EXPECTED.md` names which nodes must re-summarise and which must not.
2. **Then Hylla itself**, in a NEW empty data dir (G12), ingested on real models, with a spend cap.
3. **The developer watches:** the task is made, the edit lands, the merge fast-forwards, only the
   changed nodes and what is above them re-summarise, everything is cleaned up.
4. **Graphify comparison:** the same questions to Hylla and to graphify, before and after; both
   answers recorded.
5. **Done when he has seen it** (DL-468 item 1). A green suite is not acceptance.

### 3.10 The working band: kept and replaced (DL-323 item 4)

| Kept | Where |
|---|---|
| bage integration, xxHash64 anchors | `crates/hylla-gdd/src/coordinator.rs` |
| Locator conversion | `crates/hylla-gdd/src/resolve.rs` |
| The file-first Coordinator with read-back; its cleanup and residue reporting are already fixed | `coordinator.rs:12-18` |
| Range and containment classification with the typed contained-arm error (INV-179) | `crates/hylla-gdd/src/reingest.rs` (`reingest_intersection_changeset` `:397`) |
| The rename ChangeSet | `crates/hylla-gdd/src/rename.rs` |
| CAS and validate-all, extracted from the band writer | `crates/hylla-storage-sqlite/src/advance.rs` |
| Trust and authority building blocks | `gdd.rs` `trust_gate`, `crates/hylla-mcp/src/authority_gate.rs` |

| Replaced | Where today | Replaced by |
|---|---|---|
| `derive_new_snapshot` and in-place working writes | `advance.rs:224`, `advance_working_set` `advance.rs:1299`; `Snapshot::working` `crates/hylla-model/src/snapshot.rs:99` | new rows on the task branch at ordinary committed snapshots |
| The working-set fold | `reingest.rs:557`, called `gdd.rs:2794` | `reingest_intersection_changeset` + marks |
| `promote_working` as publication | `crates/hylla-storage-sqlite/src/lib.rs:1587` | the db merge (3.5 step 6) |
| Restore / reopen / wipe lifecycle | `reconcile.rs:234`, `:458`; `hylla_gdd_abandon` (`gdd.rs:1972`) | abandon = `state = abandoned`; worktree and git branch removed; rows kept for retention |
| Band-keyed session and adoption | `enforce_write_session` `gdd.rs:2065`; `guard_fresh_or_adopted_band` `gdd.rs:2302`; `gdd_session_bind_or_check` `crates/hylla-settings/src/session.rs:111`; `gdd_adopted_bands` `crates/hylla-mcp/src/lib.rs:557` | the lagom pin to the task branch plus the file lease |
| Touched-path inference | `session_working_paths` `gdd.rs:5317` | the task worktree's git status |
| The shadow tools and their name-only diff | `shadow.rs:334-382` | the overlay and the db merge |
| The working-band read filter | `reads.rs:1087`, `search.rs:431` | kept only as the legacy filter until old databases are drained |

---

## 4. The lanes

**Every lane:**
- one seam;
- the oracle is written first and SEEN FAILING on today's code; the red is pasted;
- a separate verify agent applies the named red mutation to CODE and confirms the oracle fires;
- real storage adapter, real bage, real git, real language servers (DL-435); a stand-in only at
  the model endpoint;
- `CARGO_TARGET_DIR` under the declared scratch root; Context7 cited at the pinned version;
- the brief carries the lane graph line.

### L0 `gdd-floor` — the GDD agent truly has no file, shell or git tool

- **Seam:** the shipped `gdd` route, its ceiling, its floor.
- **Build:** replace the stale `gdd-editor` ceiling with the 3.2 tool set; add a shipped `gdd`
  route naming it and `claude-gdd`; extend the floor test to every floor flag and the deny list.
- **Oracle:** a real Claude Code agent on the shipped `gdd` route is told to call `Read`, `Bash`,
  `Write` and `git` on a fixture file. The audit stream shows no such call succeeded and the file's
  bytes and `git status --short` are unchanged; the ceiling's `tools/list` equals the 3.2 set.
  Fails today: no shipped `gdd` route exists.
- **Red mutation:** drop `--tools ""` from `claude-gdd.toml` args and `Read` from its deny list.
  The agent reads the file; the oracle fires.
- **Files:** `packaging/lagom/gdd-editor.toml`, `crates/hylla-settings/seed/{lagom_policies,agent_routes}.json`,
  `crates/hylla-cli/tests/one_node_agents.rs`.
- **Real model:** Claude Code with `env -u ANTHROPIC_API_KEY` (OAuth).

### L1 `branch-overlay` — a task branch reads through to its parent

- **Seam:** `branch_links`, `branch_overrides`, and the fall-through in the storage reads.
- **Oracle (real SQLite):** base has A, B, C with edges A→B, B→C. A task links to base. The task
  writes A′ with a `replaced` mark and a `deleted` mark on C.
  - task HEAD: nodes {A′, B}, ids all under the task prefix; edge A′→B; no B→C;
  - base HEAD: {A, B, C} byte-identical to before;
  - `count(node_id)` on the task branch's own rows = 1 (linked, not copied);
  - a chain task → feature → base resolves the same way;
  - keyword search and exact vector search on the task branch return A′, never A.
- **Red mutations:** (a) drop the override exclusion: A and A′ both return; (b) drop the parent
  arm: B is missing. Each must fire.
- **Files:** `crates/hylla-storage-sqlite/src/{schema,reads,search,vector}.rs`, a new
  `branch_link.rs`; `crates/hylla-storage/src/traits.rs` (link and mark ops);
  `crates/hylla-test-support/src/contract.rs`.

### L2 `task-start` — a task branch is a git worktree paired with a linked DB branch

- **Seam:** minting a task.
- **Build:** `git worktree add -b <task branch> <dir> <parent tip>` (system git: gix 0.85 cannot
  create one); dir under a new `gdd_worktrees()` beside `gdd_wal()` in
  `crates/hylla-config/src/data_dir.rs`; a settings.db checkout row for the task branch; a
  `branch_links` row; trust inherited from the parent checkout (F2); the spawn pinned to the task
  branch.
- **Oracle:** after task start, a `hylla_graph_edit` on the task branch lands bytes in the
  worktree; the live checkout's bytes and `git status --short` are byte-identical before and after;
  the worktree's HEAD is the task branch; base rows are unchanged.
- **Red mutation:** point the task's checkout row at the live checkout. Bytes land in the live
  tree; the oracle fires.
- **Files:** new `crates/hylla-gdd/src/task.rs`; `crates/hylla-config/src/data_dir.rs`;
  `crates/hylla-mcp/src/tools/gdd.rs` (the start tool, the trust lookup).

### L3 `new-node-not-in-place` — every create or edit writes a new row and a mark

- **Seam:** the four file legs on a task branch.
- **Build:** each leg builds a ChangeSet with `reingest_intersection_changeset` plus marks, applied
  on the task branch; the working-set fold is no longer called on a task branch.
- **Oracle:** edit `area_sum` on a task. The base row is byte-identical in every column; the task
  has a new row with a later `version_start` and a `replaced` mark naming the base row's
  `version_start`; a second edit closes the first task row on the task branch; a delete writes a
  `deleted` mark and leaves the base row open; INV-179's ambiguity tests stay green.
- **Red mutation:** route the edit leg back through `advance_working_set`. The base row changes
  (or no mark exists); the oracle fires.
- **Files:** `gdd.rs` (edit, create, delete, move legs); `reingest.rs`.

### L4 `dependants-rows` — containers and dependants get new rows with no summary

- **Seam:** 3.2 step 7.
- **Oracle:** after a callee edit on a task, the caller, its containers and the artifact node each
  have a new task row with no enrichment; their base rows keep their summaries; a truncated walk is
  named in the result.
- **Red mutation:** skip the `dependants_of` call. The caller keeps its summary on the task view;
  the oracle fires.
- **Files:** `gdd.rs`; a call into `crates/hylla-ingest/src/refutation.rs` (`dependants_of`, no
  `mark_refuted`: an edit is not a refutation).

### L5 `live-edges` — edges are rebuilt from the language server as files change

- **Seam:** 3.2 step 8.
- **Oracle (rust-analyzer, fixture repo):** a task edits `f` to call `g` in another file; the task
  view has `calls f→g`; a second edit removes the call; the edge is closed on the task; base edges
  are unchanged; a create of a new file gives its units `contains` and `calls` edges.
- **Red mutation:** skip `lsp::calls::build` in the write step. `f→g` is absent; the oracle fires.
- **Files:** `gdd.rs`; `crates/hylla-ingest/src/lsp/*` (a subset entry point if one is needed).

### L6 `file-lease` — ordered writes across agent processes; clear "busy, retry"

- **Seam:** the cross-process file lease and the internal CAS retry.
- **Oracle:** two `hylla serve` processes edit two different functions in one file at once: both
  land, in order, neither returns an error. Two processes edit different files: neither waits on
  the other. A third process meets a lease held past the declared wait: `FileBusy` naming the file
  and a retry hint. A killed holder's lease is free at once.
- **Red mutation:** make the lease a no-op. The second write fails with a region or CAS error the
  agent sees; the oracle fires.
- **Files:** new `crates/hylla-gdd/src/lease.rs`; `gdd.rs` (wrap each leg).

### L7 `format-lint-queue` — format and lint never while bage holds a file

- **Seam:** 3.2 step 5 and the whole-project pass.
- **Build:** project-scoped format and lint commands in settings.db (argv with `{path}`; a whole
  project form); the DL-465 `.hylla/` import fills them when it lands.
- **Oracle:** a probe formatter records, when it runs, whether bage's WAL holds an intent for the
  file. Across 20 concurrent edits it never does. After the format, the task rows' region hashes
  match the formatted bytes. With no command declared, task start refuses, naming the setting.
- **Red mutation:** call the formatter inside the coordinator's commit, before the WAL clears. The
  probe sees an intent; the oracle fires.
- **Files:** `crates/hylla-settings` (new rows); `gdd.rs`; `crates/hylla-gdd/src/lease.rs`.

### L8 `own-tests` — a building agent runs only its own tests

- **Seam:** `hylla_gdd_test` and the `hylla_gdd_done` gate.
- **Oracle:** a fixture task changes `area_sum`; its own tests are the tests in changed files plus
  tests that call `area_sum`. A probe runner logs which tests ran: exactly those. Naming another
  test refuses `NotOwnTest`. `hylla_gdd_done` refuses after a red own-test run and passes after a
  green one or with an open board question.
- **Red mutation:** ignore the selection and run the whole command. The probe log shows extra
  tests; the oracle fires.
- **Files:** new `crates/hylla-mcp/src/tools/gdd_test.rs`; `crates/hylla-mcp/src/registry.rs`; the
  shipped GDD workflow definition.

### L9 `byte-verify` — structural ingest of the branch must match the overlay

- **Seam:** 3.5 step 3.
- **Build:** run the ingest pipeline on the task worktree up to the candidate ChangeSet, never
  applied; compare with the overlay view.
- **Oracle:** a clean task verifies. A task whose worktree bytes were changed outside Hylla (the
  test writes the file directly) refuses, naming the node and both hashes. A task with a
  hand-removed edge row refuses, naming the edge.
- **Red mutation:** compare node ids only, not region hashes and edges. The tampered task passes;
  the oracle fires.
- **Files:** `crates/hylla-ingest/src/pipeline.rs` (a build-only entry), new
  `crates/hylla-gdd/src/verify.rs`.

### L10 `ff-merge-git` — fast-forward only, refuse a moved parent, rebase on the copy

- **Seam:** the git half of 3.5 steps 4-5 and `hylla_gdd_update_from_base`.
- **Oracle:** a clean task fast-forwards: the new parent head equals the task tip and has one
  parent. The parent moved: typed `BaseMoved`, parent ref unchanged. After update-from-base the
  task fast-forwards. A rebase conflict returns the paths and the graph nodes they touch, with the
  worktree left in its pre-rebase state.
- **Red mutation:** use `git merge` without `--ff-only`. A merge commit appears; the oracle fires.
- **Files:** new `crates/hylla-gdd/src/git_ops.rs`.

### L11 `db-merge` — close replaced rows at merge, promote, delete nothing

- **Seam:** 3.5 step 6, one storage op.
- **Oracle (real SQLite):** before merge, base A is open at HEAD. After merge at `S_m` mapped to
  hash H:
  - `At(pre-edit snapshot)` returns A; HEAD returns A′; querying by the pre-edit git hash returns
    A; by H returns A′;
  - base has both A rows (nothing deleted);
  - the deleted node C is closed at `S_m` and readable in history;
  - a parent epoch that moved refuses with zero rows written;
  - a foreign id prefix refuses (no `""` ids).
- **Red mutations:** (a) close A at the pre-edit snapshot instead of `S_m`: A vanishes from its own
  version; (b) close A at edit time: base HEAD changes before merge. Each must fire.
- **Files:** `crates/hylla-storage-sqlite/src/branch_link.rs`, `apply.rs`;
  `crates/hylla-storage/src/traits.rs`; `crates/hylla-mcp/src/tools/shadow.rs` (`rebranch_id`
  made typed, or moved into storage).

### L12 `merge-pipeline` — Hylla fires the whole merge, enriches only what changed, cleans up

- **Seam:** the orchestration of 3.5 steps 1-8 behind `hylla_gdd_done`.
- **Oracle (fixture repo, real enrichment route with a declared model):** after one callee edit
  and `hylla_gdd_done`:
  - the set of nodes summarised equals {callee, caller, their containers, the artifact node};
    every other node's summary bytes are unchanged;
  - the summaries were written by the enrichment agent, never by the GDD agent (audit);
  - `git worktree list` and `git branch` show no task entry; no settings.db row remains for it;
  - no step needed a manual action.
- **Red mutations:** (a) enrich every open node: the summarised set is too large; (b) skip
  cleanup: the task worktree is listed. Each must fire.
- **Files:** `gdd.rs` (done), `crates/hylla-gdd/src/task.rs`; the enrichment feed is reused
  unchanged.

### L13 `nested-branches` — task → feature → base

- **Seam:** merging into a linked parent.
- **Oracle:** task → feature merge leaves base HEAD byte-identical and the feature view shows A′;
  feature → base then closes base A at its own `S_m`.
- **Red mutation:** treat a feature parent like the base and close base rows at the first merge.
  Base HEAD changes early; the oracle fires.
- **Files:** `crates/hylla-storage-sqlite/src/branch_link.rs`; `crates/hylla-gdd/src/git_ops.rs`.

### L14 `task-queries` — a task branch answers queries with its gaps named

- **Seam:** the overlay read through `serve_with_gaps`. **Waits for fast-ingest L1q.**
- **Oracle:** `hylla_search`, `hylla_graph_nav` and `hylla_node_full` on a task branch return the
  edited node, with a label naming the edited-but-unsummarised count and the failure-index pointer;
  a base re-ingest running at the same time leaves the task's answers unchanged.
- **Red mutation:** skip the label for linked branches. The oracle fires.
- **Files:** the gated entry points named in the fast-ingest plan §2.15.

### L15 `foundation-on-copy` — the two GDD foundation tests run on the task branch

- **Seam:** `crates/hylla-foundation/tests/gdd.rs`, `tests/support/mod.rs`, `KNOWN_RED.txt`.
- **Oracle:** both tests pass on a task branch with their assertions unchanged; the
  `gdd_edit_to_callee_marks_callers_stale` line leaves `KNOWN_RED.txt`.
- **Red mutations:** L3's and L4's. Each turns one of the two tests red.

### L16 `retire-band` — delete the replaced machinery

- **Seam:** section 3.10's REPLACED table.
- **Oracle:** the old plan's three-part proof, re-located: a name census with a positive control
  run first; `compile_fail` seals each with a passing twin; a full GDD task on real SQLite writes
  zero rows with `version_start` or `version_end` in the working band (`v >= SCALE AND
  v % SCALE != 0`), counted with `count(node_id)` / `count(from_id)`, plus a positive control row.
  A legacy database with old working rows refuses ingest naming the drain command; a drain then
  lets it proceed.
- **Red mutation:** re-add one `advance_working_set` call on any leg. The behaviour check fires.
- **Last.** Touches many files; runs alone.

### Later, named so they are not lost

- **Non-code copies** (DL-322 item 1: a temp dir of file copies, original hashes checked at
  merge). Code first.
- **Concept temporary rows** under GDD (DL-490 item 3).
- **Retention reaper** for abandoned tasks (DL-322 item 4), once Q1 is answered.
- **App surfaces** to start, watch and merge a task (Rule Zero applies).

---

## 5. Order

Each line is one wave. At most two Rust lanes. Only one lane per wave edits `gdd.rs`.

| Wave | Lane A | Lane B | Why paired |
|---|---|---|---|
| 1 | L0 `gdd-floor` (settings, cli tests) | L1 `branch-overlay` (storage) | disjoint crates |
| 2 | L2 `task-start` (gdd.rs) | L10 `ff-merge-git` (new git module) | L10 needs only git |
| 3 | L3 `new-node-not-in-place` (gdd.rs) | L11 `db-merge` (storage) | both need L1 |
| 4 | L4 `dependants-rows` (gdd.rs) | L9 `byte-verify` (ingest) | L9 needs L1, L3 |
| 5 | L5 `live-edges` (gdd.rs) | L13 `nested-branches` (storage, git) | L13 needs L10, L11 |
| 6 | L6 `file-lease` (gdd.rs, lease.rs) | L15 `foundation-on-copy` | L15 needs L2, L3, L4 |
| 7 | L7 `format-lint-queue` (gdd.rs) | L14 `task-queries` | L14 needs fast-ingest L1q |
| 8 | L8 `own-tests` (new tool file) | — | registry edit |
| 9 | L12 `merge-pipeline` (gdd.rs) | — | needs L7-L11 |
| 10 | L16 `retire-band` | — | alone, last |
| then | dogfood (3.9) | | not a code lane |

- The fast-ingest plan's Rust lanes compete for the same two slots. The orchestrator interleaves;
  this table fixes only the order inside GDD.
- Shared files beyond `gdd.rs`: `crates/hylla-gdd/src/lib.rs` (one `mod` line per lane, L2 → L6 →
  L9 → L10); `crates/hylla-storage/src/traits.rs` (L1 → L11 → L13); `registry.rs` (L2 → L8).

---

## 6. Orchestrator forks (recordable, DL-337 item 10)

- **F1 · Overlay key.** Rec: the id suffix, rebranched on read, now; it is the path id DL-217
  wants, so the per-version uuid lands later without changing the key. Alternative: a stored
  path-id column on every row now, a much wider migration.
- **F2 · Copy trust.** Rec: a task worktree inherits trust from the parent checkout through
  `branch_links`; revoking the parent revokes its tasks. No second trust row to leak.
- **F3 · Bringing a copy up to date.** Rec: rebase the task onto the new parent tip, so the
  fast-forward brings no merge commit into the user's branch (DL-477 item 1). Alternative: merge
  the parent into the task, which then fast-forwards a merge commit into the base.
- **F4 · Promote before enrich.** Rec: db merge, then enrichment (3.5). Reason given there. If the
  orchestrator reads DL-474 item 2's order as binding, this becomes a developer question.
- **F5 · Graph-only legs.** Rec: `add_edge` and `update_metadata` leave the GDD ceiling (DL-489
  item 2, DL-491 item 1); doc→code proposals move to the doc-linking plan.
- **F6 · Declarations GDD needs.** Rec: format, lint, test and merge-check commands are
  project-scoped settings.db rows; an undeclared one refuses task start or merge, naming it; "none"
  is an explicit empty list. Shipped definitions carry no command (HARDCODES-NOTHING).
- **F7 · Git branch names.** Rec: a declared pattern, shipped as `hylla/feature/<name>` and
  `hylla/task/<id>`, using DL-491 item 3's words.

---

## 7. Developer question (DL-471 form)

### Q1 · At merge, what happens to the versions a task made in between?

**What is asked.** Inside a task, an agent may change one function several times before the
merge. Each change makes a new row on the task branch (DL-491). At merge only the LAST version
goes into your branch. This asks what happens to the earlier ones.

**Words.** *Task branch*: the agent's own copy, in the database and in git. *In-between version*:
a state of a node that existed on the task but never on your branch.

**Why it matters.** Three rulings pull different ways:
- DL-322 item 4: GDD history is kept for a time you set (default 30 days). SPEC INV-048 says the
  same.
- DL-474: after the merge the task branch is deleted and nothing is left behind.
- DL-485 / DL-491: nothing is deleted from the graph.

**Options.**
- **a) (Rec) Keep them as history for the retention time, then remove them.** The task branch
  disappears from every list and normal query at merge; its in-between rows stay readable only
  as task history until the retention setting expires.
  - Means: you can look back at how a change was made for 30 days (or forever).
  - Costs: the rows outlive the merge, which reads against DL-474's "nothing left behind".
  - Opens: audit of how an agent worked. Blocks nothing.
- **b) Delete them at the merge.** Only the final version survives, in your branch.
  - Means: nothing of the task remains after merge.
  - Costs: the work's history is lost at once; DL-322 item 4's retention then covers only
    abandoned tasks.
  - Opens: the simplest merge. Blocks looking back at an agent's steps.
- **c) Commit every write step in git, so every in-between version becomes part of your
  branch's history** (the fast-forward carries the commits over).
  - Means: every version is queryable by its git hash, forever, like any commit.
  - Costs: many small commits in your branch's history, one per agent write.
  - Opens: exact time travel through the agent's work. Blocks a tidy history.

**Answer like:** "Q1 a".

---

## 8. Doc defects this plan finds (orchestrator's to correct; the DL wins)

- **HYLLA §1, the GDD merge bullet**: "then ingest carries a summary over only where…". DL-474
  item 2: a merge never re-ingests.
- **SPEC INV-048**: "reach the live graph solely through ingest of the merged files". Same
  conflict with DL-474.
- **SPEC INV-021 / INV-041** still describe the working band as the current mechanism; true today,
  false after L16.
- **`packaging/lagom/gdd-editor.toml`** names shadow tools; fixed in L0.

---

## 9. What this pass did not cover, unknowns, and tooling notes

**Dropped from this pass, on purpose:**
- Non-code copies, the retention reaper, concept temporary rows and the app surfaces are named
  in "Later" only, with no oracle yet.
- Per-version uuids (DL-217) are not built here; new tables carry one.
- Doc→code edge proposal and confirmation are left to the doc-linking plan.

**Unknown, stated, not guessed:**
- Whether `--tools ""` removes every built-in tool in the pinned Claude Code. L0's real-agent
  oracle is the answer; no doc was read for it.
- The cost of a language-server session per task worktree (one rust-analyzer warm-up per task).
  Not measured.
- The recursive overlay read's cost at corpus scale. Not measured.
- `git worktree add` with submodules or LFS. Not probed.
- Whether fast-ingest L1q lands before wave 7. L14 waits for it.
- Whether the DL-465 `.hylla/` importer exists. `rg` found no importer; L7 does not depend on it.

**Tooling notes (DL-455):**
- No tool call was refused.
- **Context7 could not be used:** only its `authenticate` tools are exposed in this session, so no
  library doc was queried. The gix finding is from the pinned crate's source in the cargo
  registry, which outranks docs (HYLLA §8). Each lane must cite Context7 itself.
- `graphify query` returned a truncated, mostly unrelated neighbourhood for the overlay question;
  `rg` and the real bytes were used to locate everything above.
