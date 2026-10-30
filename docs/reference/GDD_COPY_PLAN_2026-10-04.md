# GDD on a copy: the build plan

Read from bytes at `6f19e9c95`. Every `file:line` is a hint: re-derive it at dispatch.
No code was written or run for this plan. Facts come from reading files and `rg`.
It replaces `docs/evidence/GDD_COPY_MODEL_PLAN_2026-09-22.md` (at commit 54510fe6e); that plan's paths are stale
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
- **17 lanes (L0-L16), one seam each, three MVP lanes (L17-L19, DL-515 item 4)** for the Q4 items,
  **plus DL-496 lanes L20-L28** (section 4a). Each starts with an oracle seen failing, and each
  names the code mutation a verify agent applies to prove the oracle fires (HYLLA §4).
- **At most two Rust lanes run at once (DL-431).** The hot file is
  `crates/hylla-mcp/src/tools/gdd.rs`; only one lane touches it at a time.
- **DL-496 answered Q1, Q2 and Q3.** Q1: merge order is a setting, default enrich-then-promote.
  Q2/Q3: GDD iterations are not node history; each edit is a one-sentence claim plus a count in
  audit.db. **DL-515 answered P1, P2 and Q4:** a failed or abandoned task's copy is kept for a
  configurable number of hours (default 24), then cleaned up; non-code drafts use a
  `release_draft` scheme in the existing version column; L17-L19 are MVP. L23's windows question
  becomes a benchmark of both shapes; the developer picks (section 7).
- **An edited or created node always owes a fresh summary** (3.2 step 6): today's fold carries
  enrichment over, so L3 clears it.
- **Every whole-project write (format-all, the rebase) goes through the same path as an edit**
  (3.2a).
- **What shares a copy is the user's declared grouping** (DL-322 item 2, 3.11), never a compiled
  one-task-per-agent.
- **HYLLA §1's GDD merge bullet and SPEC INV-048 now follow DL-474** (corrected in `e07b52367`):
  a GDD merge never re-ingests (section 8).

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
| DL-496 | Merge order is a setting (default enrich, then promote); version = semver, "at version X" = earliest git hash carrying X; a reconciliation tool keeps windows true; GDD edits are claims and counts in audit.db, not node history; a configurable try limit escalates to the board |
| DL-217, DL-219 | Two ids on every node and edge (path id + per-version uuid); window columns renamed `snapshot_start`/`snapshot_end` |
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
| A committed close/insert builder already exists, with ONE production caller: the working-set fold calls it at `reingest.rs:582`, inside `reingest_intersection_working_set` (`reingest.rs:557`), which `gdd.rs:2794` calls; the rest are tests (`reingest.rs:1602` on) | `crates/hylla-gdd/src/reingest.rs:397` |
| That builder carries `enrichment` across UNCHANGED, by design: "this module has no seam that could even touch it" | `reingest.rs:19-24` |
| Contained-arm ambiguity is typed (INV-179) | `reingest.rs` `ReingestError` (`:41`), contained group `:796` |
| GDD builds NO language-server edges | `rg 'lsp|LanguageServer|session_pool' reingest.rs` finds nothing |
| Ingest's edge builders take a node slice, so a subset works | `crates/hylla-ingest/src/lsp/calls.rs:172`; `imports.rs:139`; `re_exports.rs:118`; pool keyed by checkout root `pool.rs:138`, `:247` |
| The dependant walk exists; its only production writer is refutation | `crates/hylla-ingest/src/refutation.rs:343` (`dependants_of`); `review_due` writes `:186`, `:199` |
| `dependants_of` EXCLUDES the origin node and DROPS the cut-short list: the walk's `Reach` holds `dependants` (origin excluded, `:244-245`) and `truncated` (`:246-247`), but `dependants_of` returns only `.dependants` | `refutation.rs:243-248`, `:353-355` |
| `RefutationPolicy` (verbs, `include_containment_ancestors`, `max_depth`) has no production constructor: `rg 'RefutationPolicy'` outside its module finds only the re-export and tests (search only) | `refutation.rs:56-72`; `crates/hylla-ingest/src/lib.rs:89`; `crates/hylla-ingest/tests/refutation_bubble_sqlite.rs:36` |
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
   - **Every node whose bytes changed, and every created node, gets its `enrichment` CLEARED on its
     new row.** The builder passes enrichment through untouched (`reingest.rs:19-24`), and step 7
     never reaches the edited node itself, because `dependants_of` excludes the origin
     (`refutation.rs:244-245`). Without this clear, the edited node keeps its old summary and no
     step ever re-summarises it (DL-489 item 3, DL-474 item 2).
   - A node whose bytes did NOT change (a disjoint sibling shifted by offset) keeps its enrichment.
7. **Dependants and containers.** `dependants_of` on the task scope (it sees the parent through the
   overlay) gives every node that contains or depends on a changed node. Each gets a new row with
   no summary (DL-489 item 3).
   - **The cut-short list is exposed.** `dependants_of` today returns only `.dependants` and drops
     `truncated` (`refutation.rs:353-355`); L4 returns both, and the tool result names every
     cut-short node. Never silent.
   - **The walk uses a DECLARED `RefutationPolicy`**: a project-scoped settings.db row (dependency
     verbs, `include_containment_ancestors = true`, `max_depth`), shipped as a default definition
     (HYLLA §1 first rule). No production constructor exists today (section 2), so L4 adds the
     declaration; an undeclared policy refuses the edit, naming the setting.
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

### 3.2a Whole-project writes take the same path as an edit

A format-all (3.5 step 1) and the rebase in `hylla_gdd_update_from_base` (3.5 step 5, F3) change
files the agent never touched through a leg. **Each runs 3.2 steps 6-9 for every file it
changed:** re-parse, new rows plus marks, enrichment cleared on changed nodes, dependants, edges
from the language server and tree-sitter, ONE `apply`.
- **Marks move to the new parent rows after a rebase:** the parent row a mark names
  (`parent_branch`, `parent_version_start`) is re-pointed at the row the new parent tip carries.
- **Byte-verify (3.5 step 3) must pass after each.**
- No whole-project step writes bytes the graph does not see.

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
- **Whole-project steps** (format all, lint all, rebase, commit, merge) take every lease on the
  branch, and their file writes go through 3.2a.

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

1. **Whole project formatted and linted**, under the branch-wide lease. Lint must be green. Every
   file the format-all changed goes through 3.2a.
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
     GDD. A clean rebase writes the graph through 3.2a (new rows, marks moved to the new parent
     rows, edges, one apply). Then `parent_snapshot` and `parent_epoch` move, and steps 1-5 run
     again.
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
   - **This is the ORCHESTRATOR'S READING of DL-491 item 1, recorded, not a developer ruling.**
     Basis: windows are half-open `[version_start, version_end)` (`snapshot.rs:194`); `contains`
     is `v >= version_start && v < version_end` (`snapshot.rs:289-290`); the SQL point-in-time
     predicate is `version_end IS NULL OR version_end > ?` (`search.rs:382`). So `version_end =
     S_m` keeps the row visible at its last version, and hidden at `S_m`.
7. **Enrichment by a separate agent** (DL-489 items 2 and 7, DL-474 item 2). The rows without a
   summary are exactly: changed and created nodes (3.2 step 6), their containers up to the
   artifact, and their dependants (3.2 step 7). The normal ready feed picks up exactly those.
   Content embeddings run when the user's setting says. Until done, queries carry the gap label
   (DL-490).
8. **Cleanup, automatic:** `git worktree remove`; `git branch -d <task>` (safe delete, refuses
   unmerged, loudly); the task's settings.db checkout row; its lease directory.

**Order of steps 6 and 7 is a SETTING (DL-496 item 1).** A project-scoped settings.db row,
Tauri and MCP, shipped default `enrich_then_promote` (DL-474 item 2): step 7 runs on the task
branch, then step 6. The other value, `promote_then_enrich`, runs them as written above, with the
gaps labelled (DL-490). An undeclared order refuses the merge, naming the setting.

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
  (`docs/evidence/FAST_INGEST_PLAN_2026-10-04.md` at commit 54510fe6e, §2.15, lane L1q). On a task branch it also says:
  "N nodes edited on this task have no summary yet; summaries run at merge", and how many have no
  vector.
- **Concept mappings** to nodes being edited become temporary rows: kept if the node ends
  byte-unchanged, re-checked after enrichment if it changed (DL-490 item 3). Lane L19 (MVP,
  DL-515 item 4).

### 3.8 The foundation tests on the copy (DL-474 item 3)

- `edit_area_sum` starts a task branch, then edits on it.
- `world.nodes()`, `world.edges()` and `artifact_node_id()` address the task branch.
- **No assertion changes:** `gdd.rs:82-94` and `:115-120` stay byte for byte.
- `gdd_edit_to_callee_marks_callers_stale` passes because 3.2 step 6 clears the edited callee's
  own enrichment and 3.2 step 7 writes new caller, container and artifact rows with no summary ("owes a summary" = no enrichment,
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

### 3.11 What shares a copy: the user's declared grouping (DL-322 item 2)

- **DL-322 item 2: "WHAT SHARES A COPY IS THE USER'S DECLARED GROUPING — never a compiled workflow
  concept"** (`docs/MVP_DECISIONS_LOG.md`, DL-322). HYLLA §1's GDD-on-a-copy bullet says the same:
  "grouping is user-declared".
- **So nothing in Hylla compiles "one task per agent".** A task branch is minted per declared
  grouping unit; every agent the declaration puts in that unit is pinned to the same task branch
  and worktree. Within one copy, 3.3's leases order their writes.
- **The declaration** lives in settings.db (project scope, settable through Tauri and MCP; the
  `.hylla/` import fills it, DL-491 item 4). It names the grouping key, e.g. per workflow run, per
  workflow step, or per agent. The shipped default is a DEFINITION the user edits.
- **No declaration refuses task start**, naming the setting (as F6).
- The docs and README describe the grouping and how to change it (DL-322 item 2).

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
- **Grouping is a declaration (3.11, DL-322 item 2).** Which agents share one task branch comes
  from the user's declared grouping in settings.db. No compiled one-task-per-agent.
- **Oracle A, the copy (no edit tool needed):** after task start,
  - the worktree exists, `git worktree list` names it, and its HEAD is the task branch at the parent
    tip;
  - the `branch_links` row names the parent branch, `parent_snapshot` and `parent_epoch`;
  - the spawn's lagom pin names the task branch, never the parent;
  - a direct bage write (the test drives `Coordinator` at the task checkout root) lands bytes in the
    worktree, while the live checkout's bytes and `git status --short` are byte-identical before
    and after; base rows are unchanged.
- **Oracle B, the grouping:** a declaration grouping two agents per workflow run gives both the
  same task branch; a declaration grouping per agent gives two; no declaration refuses task start,
  naming the setting.
- **Red mutations:** (a) point the task's checkout row at the live checkout: bytes land in the live
  tree, Oracle A fires; (b) mint one task per spawn whatever the declaration says: the two agents
  get two branches, Oracle B fires.
- **The through-the-tool edit check moves to L3**, which builds the leg on a task branch.
- **Files:** new `crates/hylla-gdd/src/task.rs`; `crates/hylla-config/src/data_dir.rs`;
  `crates/hylla-settings` (the grouping row); `crates/hylla-mcp/src/tools/gdd.rs` (the start tool,
  the trust lookup).

### L3 `new-node-not-in-place` — every create or edit writes a new row and a mark

- **Seam:** the four file legs on a task branch.
- **Build:** each leg builds a ChangeSet with `reingest_intersection_changeset` plus marks, applied
  on the task branch; the working-set fold is no longer called on a task branch. **Clear
  `enrichment` on every node whose bytes changed and on every created node** (3.2 step 6); the
  builder passes it through today (`reingest.rs:19-24`).
- **Oracle:** `hylla_graph_edit` on `area_sum` on a task, through the tool (moved here from L2).
  - the bytes land in the task worktree; the live checkout is byte-identical;
  - the base row is byte-identical in every column;
  - the task has a new row with a later `version_start` and a `replaced` mark naming the base
    row's `version_start`;
  - **the callee owes a summary:** the new `area_sum` row has no enrichment, while its base row
    keeps its summary; a created node has no enrichment; a byte-unchanged sibling keeps its own;
  - a delete writes a `deleted` mark and leaves the base row open;
  - INV-179's ambiguity tests stay green.
  - **Q3, answered by DL-496 item 4:** iterations are not node history. A second edit of a node
    on the task REPLACES its task-only row (no second window on the task); the base row is
    untouched until merge. The claim and count go to audit.db (L20). This mechanism is the
    orchestrator's reading of item 4, recorded.
- **Red mutations:** (a) route the edit leg back through `advance_working_set`: the base row
  changes (or no mark exists); (b) **carry the enrichment over** (skip the clear): the new callee
  row keeps the base summary. Each must fire.
- **Files:** `gdd.rs` (edit, create, delete, move legs); `reingest.rs`.

### L4 `dependants-rows` — containers and dependants get new rows with no summary

- **Seam:** 3.2 step 7.
- **Build:**
  - `dependants_of` (or a sibling beside it) returns BOTH lists from `Reach`: dependants and the
    cut-short `truncated` list it drops today (`refutation.rs:353-355`). The tool result names
    every cut-short node.
  - The walk takes a DECLARED `RefutationPolicy`: a project-scoped settings.db row with the
    dependency verbs, `include_containment_ancestors = true` and `max_depth`, shipped as a default
    definition. None is constructed in production today (section 2). An undeclared policy refuses
    the edit, naming the setting.
- **Oracle:** after a callee edit on a task, the caller, its containers and the artifact node each
  have a new task row with no enrichment; their base rows keep their summaries. With a declared
  `max_depth = 1` on a two-hop chain, the result names the cut-short node. With no policy
  declared, the edit refuses naming the setting.
- **Red mutations:** (a) skip the `dependants_of` call: the caller keeps its summary on the task
  view; (b) return only `.dependants`, as today: the cut-short node is not named. Each must fire.
- **Files:** `gdd.rs`; `crates/hylla-ingest/src/refutation.rs` (`dependants_of` returns the
  truncated list; no `mark_refuted`: an edit is not a refutation); `crates/hylla-settings` (the
  policy row).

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
  **A format-all that rewrites a file the task never edited** writes new rows and marks for it
  through 3.2a, and byte-verify passes afterwards.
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
  - **A parent change in a file the task also edited, rebased without conflict:** the rebase
    writes the graph through 3.2a (re-parse, new rows, edges, one apply); the task's marks name
    the NEW parent rows; byte-verify passes.
  - **A format-all touching a file the task did not edit:** new rows and marks through 3.2a;
    byte-verify passes.
- **Red mutations:** (a) use `git merge` without `--ff-only`: a merge commit appears; (b) rebase
  the files without the graph write: byte-verify refuses after the rebase; (c) leave marks on the
  old parent rows: the mark check fires. Each must fire.
- **Files:** new `crates/hylla-gdd/src/git_ops.rs`; the 3.2a entry in `gdd.rs`.
- **Order:** the 3.2a clauses need L3, L5 and L9. L10's git-only half runs in wave 2; its 3.2a
  clauses are a follow-up `L10b` after wave 5 (section 5).

### L11 `db-merge` — close replaced rows at merge, promote, delete nothing

- **Unblocked by DL-496.** The op is order-agnostic (the setting lives in L12); a task holds no
  in-between rows (L3).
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

- **Builds the merge-order setting** (DL-496 item 1). Cleanup of a FAILED or abandoned task
  follows P1 (DL-515 item 2): its copy is kept for the declared hours (default 24), then L18's
  reaper removes it.
- **Seam:** the orchestration of 3.5 steps 1-8 behind `hylla_gdd_done`.
- **Oracle (fixture repo, real enrichment route with a declared model):** after one callee edit
  and `hylla_gdd_done`:
  - the set of nodes summarised equals {callee, caller, their containers, the artifact node};
    every other node's summary bytes are unchanged;
  - the summaries were written by the enrichment agent, never by the GDD agent (audit);
  - `git worktree list` and `git branch` show no task entry; no settings.db row remains for it;
  - no step needed a manual action;
  - with the default order, no base row changes before enrichment is done; with
    `promote_then_enrich`, base HEAD shows A′ before its summary lands, with the gap label.
- **Red mutations:** (a) enrich every open node: the summarised set is too large; (b) skip
  cleanup: the task worktree is listed; (c) ignore the setting and always promote first: the
  default-order clause fires. Each must fire.
- **Files:** `gdd.rs` (done), `crates/hylla-gdd/src/task.rs`; the enrichment feed is reused
  unchanged.

### L13 `nested-branches` — task → feature → base

- **Waits on L11.**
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

### MVP lanes for Q4 (DL-515 item 4)

These are ruled requirements, and DL-515 item 4 keeps all three in MVP.

### L17 `non-code-copy` — GDD on Markdown and data files (DL-322 items 1 and 3)

- **Seam:** a task over a non-code artifact: a temp dir of file copies (location per OS, from
  hylla-config) paired with a linked DB branch; the original hashes recorded at copy.
- **Oracle:** an edit to a Markdown section on a task lands in the temp copy only; the original
  file and base rows are unchanged; at merge, an original changed since the copy refuses loudly,
  naming the file; an unchanged original merges.
- **Red mutation:** skip the original-hash check. The changed original is overwritten; the oracle
  fires.
- **Files:** `crates/hylla-gdd/src/task.rs`; `crates/hylla-config/src/data_dir.rs`.
- **Waits on L2, L11.**

### L18 `task-retention` — the retention setting and its reaper (DL-322 item 4, DL-515 item 2)

- **Seam:** a settings.db retention row in hours (project scope, Tauri and MCP, default 24,
  documented) and the reaper that removes a FAILED or abandoned task's copy (worktree, git branch,
  db branch) once it is older than that. DL-496 item 4 and DL-515 item 2 leave no in-between edit
  store, so the copy is the only task history.
- **Oracle:** with retention 0, a failed or abandoned task's copy is gone after one reap, and every
  base row is byte-identical; at the default, a copy younger than 24 h is kept and an older one is
  reaped; the setting round-trips through MCP.
- **Red mutation:** reap base rows too. A base row disappears; the oracle fires.
- **Files:** `crates/hylla-settings`; `crates/hylla-storage-sqlite/src/branch_link.rs`.

### L19 `concept-temp-rows` — concept mappings to edited nodes are temporary (DL-490 item 3)

- **Seam:** concept membership rows on a task branch.
- **Oracle:** a node in a concept group is edited on a task: its mapping becomes a temporary row
  on the task; if the node ends byte-unchanged the mapping stays at merge; if it changed, the
  mapping is re-checked after enrichment and is not served as confirmed before that.
- **Red mutation:** carry the mapping over as confirmed. The changed node's mapping is served as
  confirmed before re-check; the oracle fires.
- **Files:** the concept-group storage ops; `crates/hylla-storage-sqlite/src/branch_link.rs`.
- **Waits on L11** (the re-check runs after the merge-time enrichment, in either order).

### 4a. DL-496 lanes (L20-L28)

Audit of DL-496 (2026-10-04, 122 tests run green): snapshot windows and comparators are built;
version and git hash are a per-ingest lookup (`snapshot_versions`, `schema.rs:191-200`), not
windows on rows; the only version or git-hash query is an exact point; no reconciliation tool.
Same lane rules as section 4. Each oracle is seen failing first.

- **L20 `edit-claims`** — each GDD edit writes a one-sentence claim (what and why) plus a running
  count to audit.db, linked to that edit's tool-call rows. Oracle: three edits → three claims,
  count 3, each joined to its `tool_calls` rows; no task node history. Red: drop the link.
  Files: `crates/hylla-audit`, `gdd.rs`. Needs L3.
- **L21 `try-limit`** — a declared GDD try limit (settings.db); reaching it suspends the step and
  posts to the board (and the user, per settings). Oracle: limit 2, three red own-test runs →
  board card, step suspended. Red: never count. Needs L8, L20.
- **L22 `uuid-and-rename`** — DL-217 per-version uuid on node and edge rows, and DL-219's rename
  to `snapshot_start`/`snapshot_end` (incl. the edges index, `schema.rs:189`). Oracle: a
  dependency change gives the dependant a new uuid, same path id; the old names are absent
  (census with positive control). Runs ALONE: touches most storage files.
- **L23 `version-axis`** — a BENCHMARK LANE (DL-515 item 1, audit gap 1). A mapping row holds
  semver AND ordinal together in both shapes (today `--release-version` drops the ordinal,
  `ingest.rs:842-846`); that part is kept whatever he picks.
  - **Builds BOTH shapes, temporarily:** (A) version and git-hash ordinal start/end columns on
    node AND edge rows, top-level and indexed (dgraph-style); (B) the per-snapshot lookup
    (`snapshot_versions`, `schema.rs:191-200`) joined at query time.
  - **Benchmarks:** filter and point-lookup latency, write cost (ingest and merge) and on-disk
    size, on the real fixture repos (DL-513) and a scaled synthetic set sized for released use, not
    internal builds (DL-515 item 3).
  - **Delivers:** scaling charts plus a plain explanation for the developer; he picks; the losing
    shape is deleted from the code in this lane.
  - **Oracle:** both shapes return the same rows for the same version and git-hash range on every
    fixture and the synthetic set (a row-set diff, with a positive control: one hand-shifted window
    makes the diff non-empty); after the pick, a name census (positive control first) finds no
    trace of the loser.
  - **Red mutation:** shift shape A's `version_end` by one on edges only. The row-set diff fires.
  - **Files:** `crates/hylla-storage-sqlite/src/schema.rs`, `apply.rs`; `crates/hylla-model/src/release.rs`;
    a bench target under `crates/hylla-storage-sqlite/benches/`.
- **L24 `version-comparators`** — `< <= > >= =` over git ordinal and version that FILTER ROWS on
  MCP, CLI and Tauri; an `ordinal:` pin spelling; open end = infinity. Today `version_range` is a
  ceiling check only (`authority_gate.rs:71-74`). Oracle: the same range on all three surfaces
  returns the same rows. Needs L23's lookup half.
- **L25 `earliest-release`** — "at version X" resolves to the earliest git commit carrying X,
  semver read from the manifest per commit. Oracle: X in three commits → the first; today's
  tie-break keeps the earliest ingest (`resolve.rs:419-437`). Red: keep the latest.
- **L26-L28 `reconcile`** — the reconciliation tool, three lanes: **L26** the sweep (version,
  git-hash and snapshot windows vs bytes and git history, corrected); **L27** the triggers (every
  re-ingest of an existing artifact, PR review, on demand); **L28** the user prompt naming what
  changed and the handoff to the project's running agents. Oracle (L26): hand-corrupt a window →
  sweep restores it, naming the row. Needs L22.
- **Non-code draft/release (audit gap 7)** follows P2 (DL-515 item 3): a `release_draft` scheme in
  the existing version column, every snapshot after a release its next draft. Lane to be written.

### Later, named so they are not lost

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
| 6b | L10b (3.2a clauses of L10: rebase through the edit path) | — | needs L3, L5, L9 |
| 7 | L7 `format-lint-queue` (gdd.rs) | L14 `task-queries` | L14 needs fast-ingest L1q |
| 8 | L8 `own-tests` (new tool file) | L17 `non-code-copy` | L17 needs L2, L11 |
| 9 | L12 `merge-pipeline` (gdd.rs) | L18 `task-retention` | L12 needs L7-L11 |
| 9b | L19 `concept-temp-rows` | L20 `edit-claims` (audit) | L19 needs L11; L20 needs L3 |
| 9c | L21 `try-limit` | L25 `earliest-release` (ingest, resolve) | L21 needs L8, L20 |
| 10 | L16 `retire-band` | — | alone |
| 11 | L22 `uuid-and-rename` | — | alone: touches most storage files |
| 12 | L23 `version-axis` (both shapes, benchmark, he picks) | L24 `version-comparators` | L24 needs L23 |
| 13 | L26 → L27 → L28 `reconcile` | — | need L22, L23 |
| then | dogfood (3.9) | | not a code lane |

- **Question gates.** DL-515 cleared P1, P2 and Q4. Only L23's final pick waits on the developer,
  after the benchmark; every other part proceeds (DL-496 item 5). A held slot goes to the next
  unblocked lane.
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
- **F4 · WITHDRAWN.** The order of enrichment and the db merge is DL-474 item 2's, so it is the
  developer's: now Q1 (section 7).
- **F5 · Graph-only legs.** Rec: `add_edge` and `update_metadata` leave the GDD ceiling (DL-489
  item 2, DL-491 item 1); doc→code proposals move to the doc-linking plan.
- **F6 · Declarations GDD needs.** Rec: format, lint, test and merge-check commands are
  project-scoped settings.db rows; an undeclared one refuses task start or merge, naming it; "none"
  is an explicit empty list. Shipped definitions carry no command (HARDCODES-NOTHING).
- **F7 · Git branch names.** Rec: a declared pattern, shipped as `hylla/feature/<name>` and
  `hylla/task/<id>`, using DL-491 item 3's words.
- **Not a fork: the grouping per copy.** DL-322 item 2 rules it a user declaration (3.11). The
  orchestrator rules only the shipped default definition's value.
- **The orchestrator's reading of DL-491 item 1's closing point** (3.5 step 6): close at `S_m`,
  which keeps the row visible at its last version under half-open windows. Recorded as a reading,
  not a developer ruling.

---

## 7. Developer questions

Card "GDD copy plan: 4 questions only you can answer" (`4bd57c54`, closed). P1, P2, Q4 and the
L23 windows question are asked on card "Version audit: most of DL-496 is NOT built yet…"
(`c251b115`), questions 2, 3, 4 and 1.

- **Q1 · ANSWERED (DL-496 item 1):** merge order is a setting, default enrich-then-promote (3.5).
- **Q2, Q3 · ANSWERED (DL-496 item 4):** iterations are not node history; claim + count in
  audit.db, linked to tool calls (L20); configurable try limit escalates to the board (L21).

### P1 · Keep a failed task's copy for a few hours? — ANSWERED (DL-515 item 2)

- **Ruled:** no store of intermediate edits; a failed or abandoned task's copy is kept for a
  configurable number of hours (default 24), then cleaned up automatically (L18).


- **Debate rec:** no store of intermediate versions (DL-496 item 4 stands). Debugging uses
  audit.db, which already keeps edit arguments verbatim for its retention (default 30 days,
  `crates/hylla-audit/src/model.rs:19`, `:97`). A FAILED or ABANDONED task's copy (worktree, git
  branch, db branch) is kept for a configurable number of hours, then cleaned up (DL-474). Docs
  say audit.db holds edit payloads; its retention is the privacy control.
- **Not proven:** that stored arguments rebuild each intermediate file exactly (format and lint run
  after each edit). A test shows it first if a case needs it.
- **Unblocked:** L18; L12's failed-task cleanup.

### P2 · Non-code draft/release: new fields or existing ones? — ANSWERED (DL-515 item 3)

- **Ruled:** the debate rec below, no new columns; every snapshot after a release is that
  release's next draft, automatically (answers the sub-question).


- **Debate rec:** no new columns. Add a `release_draft` scheme to `VersionScheme`
  (`crates/hylla-model/src/release.rs`), packed `release << 21 | draft`, `draft == 0` = the
  release; the earliest snapshot carrying a value is the release. No migration.
- **Sub-question:** is every snapshot a draft, or only one the user marks? It changes only who
  writes the draft number.
- **Unblocked:** the non-code half of DL-496 item 2.

### Q4 · Three ruled items with no lane — ANSWERED (DL-515 item 4: a, all three are MVP)

- **Asked:** only the developer defers a ruled requirement (DL-348 item 11). Three had no lane:
  (1) GDD copies of non-code files (DL-322 items 1, 3); (2) the retention setting itself (DL-322
  item 4); (3) temporary concept rows under GDD (DL-490 item 3).
- **a) (Rec) Give each a lane now** (they are small): provisional L17, L18, L19 (section 4).
- **b)** Defer one or more, naming which.
- **Unblocked:** L17, L18, L19.

---

## 8. Doc defects this plan finds (orchestrator's to correct; the DL wins)

- **HYLLA §1, the GDD merge bullet** and **SPEC INV-048**: corrected in `e07b52367` to DL-474
  item 2 (a merge never re-ingests; the copy branch is promoted after a byte-verify ingest).
- **SPEC INV-021 / INV-041** still describe the working band as the current mechanism; true today,
  false after L16.
- **`packaging/lagom/gdd-editor.toml`** names shadow tools; fixed in L0.

---

## 9. What this pass did not cover, unknowns, and tooling notes

**Dropped from this pass, on purpose:**
- The app surfaces are named in "Later" only, with no oracle yet. Non-code copies, retention and
  concept temporary rows have MVP lanes (L17-L19, DL-515 item 4).
- Per-version uuids (DL-217) are not built in L0-L16; L22 (section 4a) builds them. New tables
  carry one.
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

---

## Changelog

- **2026-10-04, revision 4 (DL-515 folded in; Read/Edit only, read-only git).** P1, P2, Q4
  answered: L17-L19 are MVP, no longer provisional; L18 reaps failed or abandoned task copies after
  a declared number of hours (default 24); non-code drafts use `release_draft`. L23 becomes a
  benchmark lane building both version shapes; the developer picks and the loser is deleted.

- **2026-10-04, revision 3 (DL-496 folded in; Read/Edit only, read-only git).** Q1-Q3 answered
  (merge-order setting in 3.5 and L12; Q3 = a second edit replaces the task-only row, recorded as
  the orchestrator's reading). L11 and L13 unblocked. New section 4a: L20 claims, L21 try limit,
  L22 uuid + rename, L23-L25 version axis, comparators, earliest release, L26-L28 reconciliation.
  P1 (failed-task copy retention) and P2 (non-code draft fields) pending, with debate recs. Q4
  still open.

- **2026-10-04, revision 2 (orchestrator fixes 4-8; Read/Edit only, read-only git, no code run).**
  - **Fix 4:** an edited or created node re-summarises. 3.2 step 6 and L3 clear `enrichment` on
    every byte-changed and created node, because `reingest_intersection_changeset` passes it
    through (`reingest.rs:19-24`) and `dependants_of` excludes the origin (`refutation.rs:245`).
    L3 oracle "the callee owes a summary"; red mutation "carry the enrichment over". L4 exposes
    the cut-short list `dependants_of` drops (`refutation.rs:353-355`) and takes a declared
    `RefutationPolicy` (none is constructed in production today).
  - **Fix 5:** new 3.2a: format-all (3.5 step 1) and the rebase (3.5 step 5, F3) go through the
    edit path; marks move to the new parent rows; byte-verify after each. L7 and L10 oracles
    extended; L10's 3.2a half is wave 6b (L10b).
  - **Fix 6:** new 3.11: what shares a copy is the user's declared grouping (DL-322 item 2, HYLLA
    §1); L2 reads it from a declaration, with its own oracle.
  - **Fix 7:** L2's oracle checks worktree, link, pin and a direct bage write; the through-the-tool
    edit check moved to L3.
  - **Fix 8:** section 2 corrected: `reingest_intersection_changeset` has a production caller at
    `reingest.rs:582`, inside `reingest_intersection_working_set`, called from `gdd.rs:2794`.
  - Recorded as the orchestrator's reading: closing a replaced row at `S_m` keeps it visible at
    its last version (`snapshot.rs:194`, `:289`; `search.rs:382`).
  - Section 7 now mirrors the four OPEN questions on card `4bd57c54`. F4 withdrawn into Q1. L11,
    L12, L13 wait on Q1 and Q2; L3's second-edit clause on Q3. Provisional lanes L17
    `non-code-copy`, L18 `task-retention`, L19 `concept-temp-rows` wait on Q4.
