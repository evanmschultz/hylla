# GDD on a copy — the plan, re-derived

Derived from bytes at `5d3b822f`. Every `file:line` below was read.
Two docs exist only on main (`e9e411f1`) and were read with `git show e9e411f1:<path>`:
DL-360 (`docs/MVP_DECISIONS_LOG.md:13957+` there) and `docs/evidence/RECOVERY_OWED_AND_QUESTIONS_2026-09-22.md` ("RECOVERY" below).
DL-361 exists only on main at `75affbd4` (`docs/MVP_DECISIONS_LOG.md:14064+` there), read the same way.
DL-362 exists only on main at `dc61afd6` (`docs/MVP_DECISIONS_LOG.md:14103-14130` there), read the same way. It supersedes part of DL-361 item 2 (see fact 9).
No code was written. This is a plan.
It replaces `GDD_COPY_MODEL_PLAN_2026-09-20.md`, which was measured at `42d235fb`.
RECOVERY item 51 still points at the 09-20 plan. Repointing it is the orchestrator's.

---

## READ THIS FIRST

- The copy model has **not** shipped. Edits still land on live state.
- Two things can destroy an edit today. Both need no question answered:
  - **G0** — ingest can delete a working row.
  - **G1d** — a landed edit, create, delete or move whose WAL clear failed is REVERTED at the next server start. The fix is in bage AND in Hylla: once the bytes stay, the graph leg must run too, or disk and graph split for good.
- **Every setting a unit here adds lives in settings.db**, set through the app and MCP. No TOML key (DL-361 item 2, `:14081` at `75affbd4`).
  Each is HOST-owned in DL-362's declared phone-vs-host split, and declared for no child app (DL-362 item 4 and its clarification, `:14120-14130` at `dc61afd6`).
- **G10 cannot land alone.** Refusing live-branch writes turns a GREEN foundation test red (`ni_gdd_root_relative`). So the refusal is its own unit, G10r, blocked on Q4 and G7.
- **U14g lands inside the copy model** (orchestrator ruling): the copy edit's own ChangeSet raises `review_due` on everything `refutation::dependants_of` returns. That is G15.
- **A legacy raw row is NOT a working row.** A row below `SCALE` is old committed content. The working-row test is `value >= SCALE AND value % SCALE != 0` (fact 11). Bare `is_working()` is wrong for it.
- **Old working rows get an explicit drain (G17m) before G17 deletes the band machinery.** Without it a database holding them has no way out. How the drain treats them is fork F2.
- Developer questions (RECOVERY numbering in brackets):
  - **Q1 [Q15]** — how the code copy is made: run `git`, or wait for gix. Includes a clash between DL-322 and DL-329. Blocks G7, G12, and through G7 the live-write refusal G10r.
  - **Q2 [Q16]** — the GDD write-gate bar: keep the language-declaration check, or spawn-probe like ingest. **Blocks no unit here.**
  - **Q3** — what a merge does to the live checkout. Blocks G12.
  - **Q4** — may the TWO foundation GDD tests address the copy branch instead of `main`? Their assertions stay as they are. Blocks G10r and G15's proof.
- The copy-pairing gate (DES-164), copy trust and copy ownership (F1), the legacy drain (F2) and legacy raw rows (F3) are **planner forks, not developer questions**. The orchestrator may rule them (DL-337 item 10).
- Priority is code first (DL-360 item 6). Non-code is not dropped.

---

## 1. PREMISE CHECK

### The copy model is not built

| Required (DL-322, SPEC DES-160) | Today |
|---|---|
| Edits land in a copy dir | Edits land at the artifact's recorded live checkout: `crates/hylla-mcp/src/tools/gdd.rs:2101-2114` (`artifact_workdir`) |
| Graph edits on a copy branch | Working rows on the live branch: `crates/hylla-storage-libsql/src/advance.rs:1259`, `:1299` |
| Files-first merge | `promote_working`: `crates/hylla-storage-libsql/src/promote.rs:91` |
| Declared grouping, through Tauri or MCP | No grouping concept in `crates/hylla-gdd`, `crates/hylla-mcp`, `crates/hylla-settings`, `crates/hylla-fe-api`, `app/src-tauri` |
| Declared copy retention, through Tauri and MCP | None. The only 30-day retention is audit's: `crates/hylla-audit/src/model.rs:19` |
| Write gate on a paired copy (DES-164) | None. SPEC `:653` says so. |

HANDOFF agrees: `docs/HANDOFF.md:317-318`.

### Done since the old plan — dropped

| Old unit | Now | Evidence |
|---|---|---|
| U2a/U2b WAL-clear after an edit lands — **classification only** | The error is typed; the edit is NOT safe (see below) | `crates/hylla-gdd/src/coordinator.rs:147-155` maps `SessionError::Wal` to `PostCommitWalClear`; `applied_landed_disk` answers TRUE: `gdd.rs:1179-1184`; test `coordinator.rs:524` |
| Summary carry-over on re-ingest (half of U10) | DONE for the SAME branch | `crates/hylla-ingest/src/carryover.rs:33-96`, called at `pipeline.rs:1668` |

Why the classification is correct in Hylla:
in bage `v0.9.2` (`144c35a`) `commit_file` raises no WAL error,
so a `Wal` from `commit` can only come from the clear at `session.rs:679`, after the writes.

### NOT done — a landed edit can be reverted on restart (G1d)

- `coordinator.rs:67-74`: the new bytes "ARE durable and the surviving intent will REVERT them at the next [`Coordinator::recover`]. The caller owns a landed mutation to reconcile".
- The test says so too: `coordinator.rs:560-561`, "the intent survives, so recovery will revert the landed edit".
- `recover` runs at server start: called at `crates/hylla-cli/src/cmd/serve.rs:379` (`.recover_gdd()`), defined at `crates/hylla-mcp/src/lib.rs:805` (→ `self.gdd.recover()`).
- bage's `recover` undoes every surviving intent, unconditionally (bage `144c35a` `src/session.rs:852-907`). The WAL has no committed marker for it to check. It:
  - writes every `originals` entry back (`:863-871`) — undoes an edit, resurrects a delete;
  - converges moves back to the source (`:873-899`);
  - unlinks every `creates` path (`:903-905`) — undoes a create.
- The same clear-after-write exists on every mutating op, not just edits:
  `commit` `:679`, `create_file` `:962`, `delete_file` `:1009`, `move_file` `:1088`, `apply_batch` `:1133`.
  Hylla calls the first four: `commit` at `coordinator.rs:241`; `create_file` `:283`, `delete_file` `:348`, `move_file` `:374` (inside the wrappers declared at `:281`, `:342`, `:367`). `recover` is `:192`. No Hylla code calls `apply_batch`.
- Nothing reconciles. `PostCommitWalClear` is consumed only by `applied_landed_disk` (`gdd.rs:1184`, keeps the trust pin) and the transport mapping (`gdd.rs:1156-1160`, `:1299`).
- **The graph leg does not run after a landed op whose WAL clear failed:**
  - edit: `gdd.rs:2626 let applied = applied?;` returns before the fold at `:2668`;
  - create and move: `mutated = created.is_ok()` / `moved.is_ok()` (`:2768`, `:3054`), so a landed create or move reads as "not landed" and releases the pin;
  - delete closes its graph rows BEFORE the unlink (`advance_working_set` at `:2931-2934`, unlink `:2943`).
- So today, for edit, create and move, the restart revert happens to put disk back in line with the graph. For delete it does not: the rows are closed and the file comes back.
- The error text says so: `PostEditWalDangling`, "(recovery will revert it)" (`gdd.rs:726-729`).
- **Consequence for G1d:** fixing bage alone turns a revert into a silent, permanent disk-vs-graph split for edit, create and move. G1d must run the graph leg too.
- RECOVERY item 52 lists it: "A dangling WAL intent can revert correct bytes."
- RECOVERY item 32 lists the bage side: "GDD create/delete/move partial write".

### NOT done — the ingest refusal has a window (was old U1)

- `crates/hylla-ingest/src/pipeline.rs:1074-1085` READS `working_band_state` and refuses if rows exist.
- It then walks, detects language servers and acquires a session pool (`:1105-1165`). No lock is held.
- Then `:1174-1175` calls `reconcile_working_band`. In its own transaction it reopens committed rows and runs `DELETE FROM nodes` / `DELETE FROM edges` on every working row (`crates/hylla-storage-libsql/src/reconcile.rs:346-387`).
- An edit that lands in that window is destroyed.
  It is reported, after the fact: `tracing::warn!` (`pipeline.rs:1184`), the success report's `reconcile` field (`:1800`), and the error variants that carry it (`:1243`, `:1352`, `:1532`, `:1541`, `:1560`, `:1749-1779`).
  A report does not bring the edit back.
- Nothing stops a GDD write while an ingest runs: `rg -n -i 'ingest.?(lock|in.?progress|running|lease)'` over `gdd.rs`, `advance.rs`, `reconcile.rs` exits 1 (no match).
- SPEC INV-077 (`SPEC.md:221`): "Reconcile is read-and-report only … no destructive capability … Cleanup happens ONLY under an explicit recorded override, and that override's delete commits INSIDE the candidate-apply transaction". Today reconcile deletes up front, and no override exists (`rg -i override` over `pipeline.rs` finds only `allow_dirty`).
- Read from the code. The race was not executed. G0 fixes it.

### Still true from the old plan — re-located

| Claim | Where now |
|---|---|
| In-place working `UPDATE`s | `advance.rs:750`, `:773`, `:1215` |
| Scaled clock `N*SCALE+seq` | `crates/hylla-model/src/snapshot.rs:50`, `:99` |
| Band projection DL-323 item 4 replaces (`reingest_intersection_working_set`'s) | `crates/hylla-gdd/src/reingest.rs:556` (emits `WorkingSetOp::Advance`/`Close` at `:612`, `:618`); its one production call is `crates/hylla-mcp/src/tools/gdd.rs:2668` |
| Read-side working-band filter (not the projection) | `crates/hylla-storage-libsql/src/reads.rs:841` (`push_exclude_working_band`) |
| Read-then-add snapshot allocators (corpus) | CLI `crates/hylla-cli/src/cmd/ingest.rs:589-605` (callers `ingest.rs:375`, `retraction.rs:364`); MCP `crates/hylla-mcp/src/tools/ingest.rs:1084-1094` (caller `:980`); fe-api `crates/hylla-fe-api/src/api.rs:203-212`; refutation `crates/hylla-ingest/src/refutation.rs:328-335` (caller `mark_refuted` `:180`, applies at `:229`); retraction run band `crates/hylla-ingest/src/retraction/apply.rs:722-725` (`head + 1`) |
| Same pattern, work graph | `crates/hylla-work/src/lib.rs:420`, `:541` (`max_snapshot / SCALE + 1`) |
| Same pattern, replaced machinery (goes in G17) | `crates/hylla-storage-libsql/src/promote.rs:118-122`; `crates/hylla-mcp/src/tools/shadow.rs:540-551` |
| Structural CAS writes batch siblings UNGATED | `crates/hylla-storage/src/traits.rs:1939-1948` |
| Markdown edit closes nested sections silently | `crates/hylla-gdd/src/reingest.rs:954-958` returns before the guard at `:960-969`; bage gives Markdown no blocks: `crates/hylla-ingest/src/builder/doc.rs:8-13` |
| Shadow copy drops edges silently | `crates/hylla-mcp/src/tools/shadow.rs:372-374` |
| Shadow id rewrite turns a foreign prefix into `""` | `shadow.rs:150` |
| Shadow copy writes no embeddings, no artifact row, open rows only | `shadow.rs:287-404` |
| Markdown routes to the bage arm, not the doc arm | `crates/hylla-ingest/src/router.rs:48-50` |
| No `gdd` CLI subcommand | `crates/hylla-cli/src/cmd/mod.rs` (only trust + lsp) |
| No production writer sets `review_due` | `crates/hylla-foundation/KNOWN_RED.txt:6` |

### DL-323's four silent failures — status

| Failure | Status | Where |
|---|---|---|
| Create/move preflight treats every read error as "not found" | STILL THERE | `gdd.rs:2747`, `:3018`, `:3174` (`get_node(..).await.is_ok()`) |
| Ignored rollback error | STILL THERE | `coordinator.rs:259` (`let _ = self.session.rollback(..)`) |
| MCP transport stringifies typed causes | STILL THERE | `gdd.rs:1162`, `:1333`; `shadow.rs:137` |
| False docstring on `applied_landed_disk` | FIXED | `gdd.rs:1167-1178` |

One more, same class:
`create_file` returns the same `SessionError::Wal` whether the file was removed or kept.
bage `session.rs:948-951` (before the write, file removed) and `:962` (after the write, file kept).
Hylla documents the ambiguity at `coordinator.rs:276-280`.
This fix belongs in bage (we own it).

### Gates a copy must pass that exist today

A copy will hit three gates built for live state. Each needs a copy-aware answer.

1. **Trust gate.** `trust_gate(path, artifact)` canonicalizes the path and looks it up against trusted roots bound to an artifact (`gdd.rs:3794-3844`). A temp-dir copy sits under no trusted root, so every edit returns `UntrustedRepo` (`:3840-3843`).
2. **Branch pin.** `enforce_write_authority` refuses a branch other than the pinned one (`crates/hylla-mcp/src/authority_gate.rs:472-477`). An unbound server enforces nothing (`:463-466`). Nothing sets the pin to a copy branch.
3. **Session pin.** `enforce_write_session` binds one identity per `(artifact, band)` (`gdd.rs:2010-2053`, calling `session_bind_or_check` at `:2022`). DL-323 item 4 replaces "band-keyed session"; nothing replaces it yet.
   It has two halves:
   - MCP wrappers: `session_bind_or_check` (`crates/hylla-mcp/src/lib.rs:222`), `session_clear` (`:243`), `session_clear_generation` (`:264`). Callers in `gdd.rs`: `:554`, `:603`, `:2340`, `:4684`, `:4814`.
   - settings.db: `gdd_session_bind_or_check` (`crates/hylla-settings/src/session.rs:112`), `gdd_session_clear` (`:224`), `gdd_session_clear_generation` (`:262`), on the `gdd_sessions` table (`migrate.rs:298` v7, `:321` v8). Retry SQL: `retry.rs:1099`, `:1110`; retry table test `:690-702`. Table list assertion: `crates/hylla-settings/src/lib.rs:252`.

### New facts the old plan missed

1. **Carry-over reads only the live branch.**
   `carry_summaries` takes the previous open set of the SAME branch (`carryover.rs:31-37`).
   A summary written on a copy branch never reaches the live ingest.
   Node ids embed `<artifact>@<branch>` (`shadow.rs:142-152`), so matching "by path id" across branches needs a rebranch.
2. **Corpus rows carry no per-version uuid yet** (DL-217, DL-321).
   `rg -i uuid` over `crates/hylla-model/src/node.rs` and `crates/hylla-storage-libsql/src/*.rs`: zero hits.
   A copy must mint fresh uuids once that lands. Not blocking; stated so nobody copies a uuid later.
3. **GDD edits embed nothing.** The edit legs set `embedding_rejected: false` and call no embedder (`gdd.rs:2798`, `:3084`, `:3203`).
   On a copy branch, an edited node would have no vector. That breaks EMBEDDINGS ALWAYS on the copy.
4. **The copy has a natural seam already.** Edit legs find their directory from `artifact_roots`, keyed by `(artifact_id, branch)`: `crates/hylla-settings/src/artifact_root.rs:29-100`.
   A copy branch with its own row points every leg at the copy dir with no new lookup.
5. **gix at our pin cannot make a worktree.** gix `=0.85.0` (`Cargo.toml:73`).
   Context7 `/gitoxidelabs/gitoxide`, `crate-status.md`: worktrees "create, move, remove, and repair" is unchecked.
   Tree merge exists upstream (`gix merge commit`, report 24-11). Whether our feature set enables it: NOT checked.
   Caveat: Context7 served `main`, not a 0.85-tagged page.
6. **The workspace crates shell out to `git` only in `hylla-bench`** (`crates/hylla-bench/src/headtohead/exec.rs:259`, `:288`, `:495`). GDD uses gix only (`gdd.rs:5395-5410`).
   **The desktop app already runs `git` as a subprocess:** `app/src-tauri/src/modules/git/process.rs:326` and `app/src-tauri/src/modules/remote/rpc/cmd_git.rs:211` (`Command::new("git")`). Evidence for Q1: the shipped product already depends on a system `git`.
7. **The working band has users outside GDD.** Any deletion must reach all of them.
   Production:
   - the trait: `crates/hylla-storage/src/traits.rs:2122-2386` (`advance_working`, `advance_working_set`, `max_working_seq_in_band`, `promote_working`, `reconcile_working_band`, `abandon_working_band`, `working_band_state`);
   - the libsql forwarders: `crates/hylla-storage-libsql/src/lib.rs:1428-1479`;
   - the skill view `CommittedOnlyReads`, which overrides `reconcile_working_band` and `working_band_state`: `crates/hylla-mcp/src/tools/skill.rs:419`, `:429`;
   - the ingest pre-check and reconcile: `crates/hylla-ingest/src/pipeline.rs:1074-1085`, `:1175`. `:1175` is the only production CALLER of `reconcile_working_band`.
   - the SQL working-band filter and its twin: `crates/hylla-storage-libsql/src/reads.rs:841` (called `:785`) and `crates/hylla-storage-libsql/src/search.rs:431` (called `:378`);
   - `run_gdd_resume` (`crates/hylla-mcp/src/tools/gdd.rs:2272`), the body of `hylla_gdd_resume`;
   - production `is_working()` readers outside GDD:
     - `@LATEST` collapses a working head to its base: `crates/hylla-mcp/src/authority_gate.rs:273`;
     - the devserver refuses a working head when seeding concepts: `crates/hylla-fe-api/src/bin/devserver/concept_seed.rs:153`;
     - enrichment skips working rows: `crates/hylla-enrich/src/handlers/context.rs:243`, `ready.rs:92`;
     - ingest refuses a working-shaped version or head: `crates/hylla-ingest/src/pipeline.rs:941`, `:1019`;
     - retraction does the same: `crates/hylla-ingest/src/retraction/apply.rs:515`, `:660`;
     - session path inference: `gdd.rs:4996`, `:5007`, `:5064`, `:5083`, `:5150`.
   - doc comments naming the band machinery, which go false with it: `crates/hylla-search/src/imports.rs:188`, `analytics/endpoint.rs:48`, `analytics/concept_group.rs:100`, `crates/hylla-skill/src/group.rs:38`, `crates/hylla-mcp/src/tools/search.rs:181`, `crates/hylla-concept/src/handlers/{submit.rs:47,link.rs:45}`, `crates/hylla-concept/src/mint.rs:38`, `crates/hylla-fe-api/src/dto.rs:61`, `crates/hylla-mcp/src/tools/skill.rs:222-223`, `crates/hylla-storage-libsql/src/apply.rs:3038-3040`. This list is a guide; the census (G17) is the check.
   - lagom policies naming tools G17 deletes: `packaging/lagom/researcher.toml:78`, `:81` (`hylla_shadow_diff`, `hylla_shadow_merge`), `packaging/lagom/gdd-editor.toml:38`, `:42`, and its header `:6` (`abandon/resume`). `packaging/lagom/README.md:20` names them too.
     `researcher.toml` is the route policy every test route points at (e.g. `crates/hylla-settings/src/migrate.rs:3472`, inside `mod tests` from `:1868`). A production seed of it was not traced.
   Test-only (`#[cfg(test)]`, still reached by the deletion):
   - fe-api's `DrainSpy` forwarders: `crates/hylla-fe-api/src/api.rs:1185-1216`, inside `mod tests` (`:1082-1083`). fe-api has no production working-band user.
   - `crates/hylla-mcp/src/tools/skill.rs:1818` (test module from `:1076`).
   - The storage contract suite (`crates/hylla-test-support/src/contract.rs:1350`, `:3156-3227`; `reconcile_working_band` at `:68`, `:5129`).
   - Test modules building legacy working rows with `Snapshot::working`: `crates/hylla-search/src/imports.rs`, `activation.rs`, `analytics/concept_group.rs`, `analytics/shortest_path.rs`, `analytics/endpoint.rs`; `crates/hylla-skill/src/lib.rs`; `crates/hylla-cli/src/cmd/skill.rs`; `crates/hylla-mcp/src/{authority_gate,tools/skill,tools/enrich,tools/ingest}.rs`.
   - The G17 census list (below), run with `rg -l -w` over `crates app/src-tauri/src mobile/src-tauri/src`, touches 67 files at `5d3b822f`.
8. **The dependant bubble already exists, with no production caller.**
   `mark_refuted` (`crates/hylla-ingest/src/refutation.rs:159`, raises `review_due` at `:186`, `:199`) and `dependants_of` (`:343`), exported at `crates/hylla-ingest/src/lib.rs:80`.
   Their only callers are tests (`crates/hylla-ingest/tests/refutation_bubble_libsql.rs`). RECOVERY item 17 says the same.
   `dependants_of` follows `depends_on` edges whose verb the policy declares, plus `contains` backwards when `include_containment_ancestors` is set (`:313-324`).
   `mark_refuted` is refutation, not edit: it also lowers `veracity` (`:209-214`) and mints its own snapshot (`:180`). An edit must not do either.
   The enrichment frontier's dependency set is `Edge::is_dependency_ordering` (`crates/hylla-model/src/edge.rs:394-399`, verbs `DEPENDENCY_VERBS` `:363`), used by `crates/hylla-enrich/src/handlers/context.rs:139-140`.
9. **GDD process config is TOML today.** `[gdd]` holds `gdd.wal_dir` and the commit identity (`crates/hylla-config/src/git_identity.rs:22`).
   DL-361 item 2 removes TOML; every setting moves to settings.db. Moving `[gdd]` is DL-361's own work, not a unit here. No unit here adds a TOML key.
   DL-362 (`dc61afd6` `:14103-14130`) supersedes DL-361 item 2's "a change on either side changes the other". The rest of item 2 stands. For this plan it adds two rules:
   - "Which settings are phone-local and which are host-owned is a declared split, never guessed at runtime" (item 4). Copy settings run where the copies are, so they are HOST-owned. A phone write goes to the host, and the host's answer is final.
   - "a child app receives only the settings declared for it" (clarification). Copy settings are declared for no child app.
   The declared split does not exist in this tree: `rg -i 'host.?owned|phone.?local|child.?app'` over `crates/hylla-settings/src` finds nothing. Building it is DL-362's own work, not a unit here. G6 and G6t declare into it (see G6).
10. **Create, delete and move may still take absolute or caller paths** (RECOVERY item 53). Not re-verified here. F1's "canonical path inside its root" check (G10) depends on it; see G10.
11. **Three snapshot tests exist. They answer different questions and must not be merged.**
    - **Is this ROW a GDD working row?** `value >= SCALE AND value % SCALE != 0`. The storage side already uses it: `is_gdd_working_band` (`crates/hylla-storage-libsql/src/apply.rs:965`), `working_band_state` (`reads.rs:207-209`), reconcile (`reconcile.rs:195-199`), the read filter (`reads.rs:841-842`), the pin gate (`authority_gate.rs:200-203`).
    - **Is this a legacy raw row?** `0 < value < SCALE`. Old committed content from before the scaled clock. `authority_gate.rs:201-203`: it "reports working by that same modulo while being ordinary committed content, so refusing on `is_working` alone would deny readable history". Guard test `authority_gate.rs:1458-1462`. Same point: `skill.rs:222-224`, `snapshot.rs:160-167`.
    - **May a NEW write use this value?** Only an exact non-negative multiple of SCALE. Ingest refuses legacy raw values here ON PURPOSE (`pipeline.rs:931-946`, `:1011-1024`; retraction `apply.rs:512-515`).
    - Bare `Snapshot::is_working()` (`snapshot.rs:175`) is the third test's negation. It is WRONG as a row classifier: it calls legacy raw rows working. The row-classifying readers still use it: `authority_gate.rs:273`, `concept_seed.rs:153`, enrich `context.rs:243`, `ready.rs:92`, retraction `apply.rs:660`. So today, on a legacy database, bounded enrichment skips legacy content, and `@LATEST` over a raw head `7` collapses to `committed(0)` = `0`. Read from code; not executed.
    - `@LATEST`'s effect on a legacy raw head is why fork F3 exists.

---

## 2. THE OPEN QUESTIONS

These are the developer's. Recommendations only.

### Q1 — How is the code copy made? BLOCKS G7, G12.

- **A. Run `git worktree add -b <copy-branch> <tmp>`**, and `git merge` for the merge.
  GDD is the trusted arm (HYLLA §1 trust boundary), where git and LSP are already legitimate.
  The desktop app already runs `git` (fact 6). Ingest gains no subprocess from this; it already spawns language servers (`pipeline.rs:1109`, `lsp_detect::detect`), and only its non-LSP part is static.
- **B. Wait for gix.** Worktree create is unimplemented upstream. Could be contributed.
- **C. gix without a worktree.** Make the copy branch ref with gix, check its tree out into a plain temp dir, commit back with gix (the tree-editor path GDD already uses, `gdd.rs:5395+`).
  No `.git/worktrees` entry. But the temp dir is not a git checkout, so `git status` there does not work.

**Two rulings clash here. The developer must settle it; this plan does not.**
- DL-322 item 1 asks for "a git worktree on a matching branch in a temp dir".
- DL-329 item 2 (`docs/MVP_DECISIONS_LOG.md:13229`), ruled later, says: "A copy is never a git worktree or branch: `git worktree add` writes metadata into the real repository".
- DL-329 was written about review-lane copies. Whether it binds GDD copies is not stated.
- Evidence for scope: DL-329's falsifiable clause is scoped to lenses: "a git worktree or branch created for a lens" (`:13235`).
- Evidence for scope: DL-355 (`:13802+`), ruled later, retires the lens process DL-329 governed. It names DL-329's "per-call routing overrides" as superseded (`:13806`), NOT item 2. Its "WHAT SURVIVES" keeps "a git worktree lane and its own build dir per mutating agent" (`:13822`).
- Options:
  - (i) DL-329 item 2 is scoped to review lanes. A, B and C all stand.
  - (ii) DL-329 item 2 binds GDD too. Then **every** option is out: A makes a worktree, and C (and B) make a branch. DL-322's own "matching git branch" is barred too. Under (ii) the two rulings cannot both hold, and only the developer can say which wins.
- If (i): G16 must prove no branch or worktree outlives its copy.

**Recommendation: A, under reading (i).**
DL-322 names a worktree on a matching branch. A does that today. B has no date. C is more code for a weaker copy.
RECOVERY Q15 makes the same recommendation ("run `git`").

### Q2 [RECOVERY Q16] — The GDD write-gate bar. Blocks NO unit here.

The question is the LSP gate on a GDD write, not the copy.

- Today the bar is a declaration row, not a running server: `crates/hylla-mcp/src/tools/gdd.rs:3876-3887`.
  "THE BAR IS THE ROW, NOT A RUNNING SERVER — and it is DELIBERATELY WEAKER than the one ingest applies … a spawn probe here would refuse writes that work".
- Ingest spawn-probes each declared server (`pipeline.rs:1109`, `lsp_detect::detect`).
- Options (RECOVERY `:450-452`): keep the declaration bar, or spawn-probe like ingest does.
- RECOVERY recommends keep. This plan agrees: a GDD write leg consumes no server.
- Why it blocks nothing: the LSP gate runs on every write, copy or live. G10 adds the copy gate beside it and leaves it as it is. Whatever is ruled lands as its own change in `gdd.rs`, serialized on that file's chain (§4).

### F1 — The copy-pairing gate (DES-164). A planner fork, not a developer question.

The orchestrator may rule this (DL-337 item 10). It is recorded here with a recommendation so it can be ruled, and marked ruled on the record, before G10a/G10 are dispatched.

What must a write prove, about the copy, before any byte lands?

- **A. Registry only.** Target `(artifact, branch)` is a registered copy, and the canonical path is inside its root. One settings read.
- **B. A + boundary check.** Code: the copy repo's HEAD is the copy branch (repo handle cached per copy, so not opened twice per edit). Non-code: the path is in the copy's hash manifest, or is a new file.
- **C. B + live branches can never be copies.** A registered copy whose branch equals a live ingested branch is refused.

**Recommendation: B, with C's refusal as a cheap extra check.**

Sub-forks. Each changes what G10a/G10 build:

- **F1a — A new, untracked file inside a code copy: writable?**
  DES-164 wants "no paired workspace" and "untracked" told apart.
  Recommend: writable, because the merge commit on the copy branch will stage it.
- **F1b — How is a copy trusted?** (Gate 1 above.)
  - (i) A copy inherits trust from the live checkout it was minted from, through its registry row. The trust gate asks the registry before the trusted-roots table.
  - (ii) Minting a copy writes a trusted-root row for the copy dir, bound to the artifact, removed with the copy.
  - Recommend (i): no second trust record to leak, and a revoke on the live root revokes its copies.
- **F1c — Whose copy is it, and how is the branch pin set?** (Gates 2 and 3 above.)
  - (i) The copy registry row holds the owning session identity. A write whose identity does not own the copy is refused. The lagom policy for a spawned agent pins `branch` to the copy branch.
  - (ii) Any holder of the pinned authority may write any copy of the artifact.
  - Recommend (i). It replaces the band-keyed session pin one-for-one, keyed by copy.
- If the orchestrator judges that F1b touches the scope of the trust-popup ruling (HYLLA §1 trust boundary), it goes to the developer instead (DL-348 item 11).

### F2 — What the legacy drain does with old working rows. A planner fork. Blocks G17m.

DL-323 item 4: "Legacy decoding and fail-closed legacy admission stay until migration completes" (`docs/MVP_DECISIONS_LOG.md:13155`). Nothing says how migration completes. G17m is that migration.

- **A. Discard the graph half only.** Reopen committed rows closed into the band, delete the working rows (today's reconcile sweep, `reconcile.rs:346-387`). Never touch files.
- **B. Publish them.** Run today's `promote_working` one last time.
- **C. Move them onto a copy branch.**

**Recommendation: A.**
- The edited bytes are already on disk in the live checkout (edits land in place today). A leaves them there as ordinary uncommitted changes, which the next ingest meets through the dirty-tree rule. No user bytes are lost.
- No summary is lost: enrichment never reads working rows (`context.rs:243`, `ready.rs:92`).
- B publishes an edit nobody reviewed. C needs G9 and G7 and buys nothing A lacks.
- A differs from today's `hylla_gdd_abandon` on purpose: that one also runs `git_restore_session` (`gdd.rs:5780`), which reverts the files.
- If the orchestrator judges A touches ruled scope, it goes to the developer instead (DL-348 item 11).

### F3 — Legacy raw rows and the row-classifying readers. A planner fork. Blocks G17.

The readers in fact 11 that classify ROWS with bare `is_working()` go through the legacy decoder in G17. Which test do they use there?

- **A. The row test** (`value >= SCALE AND value % SCALE != 0`), like every storage-side reader and the pin gate.
  - Changes behaviour on a legacy database: `@LATEST` over raw head `7` returns `7`, not `0`; bounded enrichment stops skipping legacy content; the devserver seed and retraction stop refusing a legacy raw head.
- **B. Keep bare `is_working()` semantics.** No behaviour change. Keeps the bug `authority_gate.rs:201-203` and `skill.rs:222-224` describe.

**Recommendation: A**, with a test per site written BEFORE G17 that pins today's answer on a legacy raw row, then flips with G17. The flip is the evidence the change was deliberate.

### Q3 — What does a merge do to the live checkout? BLOCKS G12.

The live checkout is often the developer's own working tree.

- **A. Merge in the live checkout.** Refuse loudly if it is dirty or on another branch.
- **B. Move only the live branch ref.** The checkout falls behind silently. Not recommended.
- **C. Merge in a separate clean worktree**, then fast-forward the live one.

**Recommendation: A.** It is what "git merges" means, and a dirty tree already refuses ingest.

### Q4 — May the two foundation GDD tests address the copy? Blocks G10r and G15's proof.

The mechanism is ruled: the copy edit's own ChangeSet raises `review_due` on everything `dependants_of` returns (orchestrator ruling on U14g; that is option (i) of the earlier question). G15 builds it.
What is left is the tests. Both edit through `edit_area_sum` (`crates/hylla-foundation/tests/gdd.rs:25-47`), which sends `"branch": BRANCH` (`:40`; `BRANCH = "main"`, `tests/support/mod.rs:34`).

- **`ni_gdd_root_relative` (`:53-95`) — GREEN today, NOT in `KNOWN_RED.txt`.** It asserts no checkout-absolute path leaks, then `edited.is_ok()` (`:90-94`).
  - A live-branch refusal makes `edited` an `Err`, so `:90-94` fails.
  - `KNOWN_RED.txt:4` says "nothing is ever added back". So it cannot be listed; the gate reads it as red.
  - So the live-branch refusal cannot land until this test addresses a copy. That is why the refusal is split out as G10r.
  - Its fixture is a Rust repo (`rust/src/shapes.rs`), so its copy is a CODE copy: G10r also needs G7, and so Q1.
- **`gdd_edit_to_callee_marks_callers_stale` (`:97-121`) — in `KNOWN_RED.txt:6`.** It reads the live scope (`support/mod.rs:56`, `:373-379`) and expects the callers marked stale.
  - Under the copy model it cannot pass as written, whatever G15 does: its edit is refused at the precondition (`:102-104`), and its read is the live branch, where G11 leaves rows unchanged.
- Changing where a foundation test edits and reads is not a planner's call (DL-348 items 10-11). Neither assertion changes: `:82-94` (no absolute path, edit succeeds) and `:115-120` (caller, its containers, the artifact node all owe a summary).
- Options, for both tests:
  - (a) The test mints a copy, edits it, reads the COPY branch.
  - (b) For the stale-marks test, also add a second test: edit, merge, read live. Stale marks come from the ingest of the merged commit (DL-348 item 3). Needs G12.
- Recommend (a) for both now, (b) with G12. (a) is what an agent on the copy sees; (b) is what users see.
- Until Q4 is ruled: G15 is built and tested by its own unit tests, the stale-marks test stays in `KNOWN_RED.txt`, and live-branch writes keep today's path (G10r waits).

### Still open from the old plan (not re-asked here)

| Old | Question | Blocks |
|---|---|---|
| OQ2 | Does a copy carry history or open rows only? (rec: open rows) | G9 |
| OQ3 | Copy embedding rows, or re-embed? (rec: copy rows) | G9 |
| OQ4 | Retention covers graph rows, git branch, or both? (rec: both, one key) | G16 |
| OQ5 | `hylla gdd abandon` / `list` CLI for recovery? (rec: yes, two commands) | none |
| OQ6 | Markdown inside git: code arm or doc arm? (rec: git-tracked → code arm) | G8 scope |
| OQ7 | Wire the rename ChangeSet into copy edits? (rec: yes, in G11) | G11 scope |

---

## 3. THE UNITS

Each has ONE observable that proves it.
RISKY = a second agent tries to break it, plus an executed probe.

### Start now — nothing blocks these

**G0 — Ingest can never delete a working row.** RISKY. URGENT: it destroys edits today.
Makes SPEC INV-077 true: reconcile is read-and-report only; the working-row check happens inside the candidate-apply transaction.
Files: `crates/hylla-storage-libsql/src/reconcile.rs`, `crates/hylla-ingest/src/pipeline.rs` (`:1074-1192`), `crates/hylla-storage-libsql/src/apply.rs` (candidate apply), `crates/hylla-storage/src/traits.rs` (reconcile's contract docs), `crates/hylla-test-support/src/contract.rs`.
No override is built here. INV-077 permits one; none exists; adding it is separate work.
Observable: a working row written AFTER the pre-check and BEFORE the candidate apply (injected between the two) makes ingest return `EditSessionOpen`, and a row count read after the ingest shows that working row still present and no candidate published.

**G1a — Coordinator stops swallowing its rollback error.** RISKY.
Files: `crates/hylla-gdd/src/coordinator.rs`.
Observable: a fault-injected commit failure whose rollback ALSO fails returns an error naming both causes.

**G1b — Preflight and transport keep typed causes.** RISKY.
Files: `crates/hylla-mcp/src/tools/gdd.rs` (`:2747`, `:3018`, `:3174`, `:1162`, `:1333`).
Observable: a storage backend error during the create preflight returns that storage error, and no file is created.

**G1c — bage splits the `create_file` WAL error.** Lands in bage, released, then Hylla bumps.
Files: bage `src/session.rs:948-962`; then Hylla `coordinator.rs:276-284` and `Cargo.toml:47`.
Observable: a forced WAL-clear failure after the write returns a distinct error, and the file is still on disk.

**G1d — Restart never reverts a landed edit, create, delete or move.** RISKY. URGENT: it undoes work today.
bage's WAL records no "committed" state, so `recover` undoes every surviving intent (bage `src/session.rs:852-907`): originals written back, moves converged to the source, creates unlinked.
Every mutating op clears the WAL only after its bytes land: `commit` `:679`, `create_file` `:962`, `delete_file` `:1009`, `move_file` `:1088`, `apply_batch` `:1133`.
The fix is in bage (we own it, HYLLA §2), in `recover` or in one shared commit marker, so it covers all five ops, not just `commit`. Recovery must tell a committed intent from an uncommitted one (e.g. a marker written before the clear, or the post-image checked). Released, then Hylla bumps.
Folds in RECOVERY item 32's "GDD create/delete/move partial write" bullet.
**Hylla half — the bytes now stay, so the graph must follow them.** Today the graph leg is skipped on a landed-then-WAL-clear-failed op (§1, "NOT done"). After the bage fix nothing would ever reconcile that. So each leg treats "landed, WAL clear failed" as LANDED:
- it runs its graph leg exactly as on success (edit: past `gdd.rs:2626`; create and move: `mutated` true, not `is_ok()`, `:2768`, `:3054`);
- it keeps the trust pin (`applied_landed_disk`, `:1179-1184`);
- it returns success AND names the WAL residue in the result. Never a silent pass, never an error that invites a retry of a landed op.
- The `PostEditWalDangling` text "(recovery will revert it)" (`gdd.rs:726-729`) becomes false and is rewritten; the `PostCommitWalClear` docs (`coordinator.rs:67-74`) too.
Files: bage `src/wal.rs`, `src/session.rs` (`commit`, `create_file`, `delete_file`, `move_file`, `apply_batch`, `recover`); then Hylla `crates/hylla-gdd/src/coordinator.rs` (`:67-74`, `:147-155`, `:276-280`, and the test at `:524-561`), `crates/hylla-mcp/src/tools/gdd.rs` (`:722-735`, `:1156-1184`, `:2613-2626`, `:2767-2772`, `:2943`, `:3053-3058`), and `Cargo.toml:47`.
Shares bage `session.rs` and the Hylla bump with G1c: land them as one bage release.
Observable, one case per op, each: the op lands, its WAL clear is forced to fail, a fresh session/coordinator calls `recover` on the same WAL dir, and the landed state stands with the WAL empty:
- edit (`commit`): the file holds the NEW bytes;
- `create_file`: the created file exists with its content;
- `delete_file`: the file is still gone;
- `move_file`: the file is at the destination and not at the source;
- `apply_batch` (bage suite only; Hylla does not call it): every op's result stands.
And through the MCP tool, on real libsql, for edit, create, delete and move: the same forced failure returns a result naming the residue, AND the graph agrees with disk after the restart — the edited node's `region_hash` matches the new bytes; the created file has an open node; the deleted file's node is closed; the moved file's node is at the destination.
And an intent that never committed is still rolled back (existing test `coordinator.rs:471` stays green).
A fix placed only in `commit` fails four of the five bage cases. A fix placed only in bage fails the MCP cases for edit, create and move.

**G2 — Extract validate-all and CAS from the working-band writer.** RISKY.
Files: `crates/hylla-storage-libsql/src/advance.rs` (`:181`, `:343-1009`) → new band-free module.
Observable: the extracted validator, given a batch whose LAST op is invalid, changes zero rows; the new module has no `% SCALE` predicate.

**G4 — Atomic per-branch revision allocation, for EVERY ingest surface.** RISKY.
The copy's advancing counter (SPEC INV-171). Today every corpus writer below reads the head, adds one, and applies later, outside one transaction:
- CLI `crates/hylla-cli/src/cmd/ingest.rs:589-605`, called by `ingest.rs:375` and by the retraction command `crates/hylla-cli/src/cmd/retraction.rs:364`;
- MCP `crates/hylla-mcp/src/tools/ingest.rs:1084-1094`, called at `:980`;
- fe-api `crates/hylla-fe-api/src/api.rs:203-212`;
- refutation `crates/hylla-ingest/src/refutation.rs:328-335`, used by `mark_refuted` (`:180`) before its apply (`:229`);
- retraction run band `crates/hylla-ingest/src/retraction/apply.rs:722-725`.
The work graph repeats it (`crates/hylla-work/src/lib.rs:420`, `:541`). Same port, same race; included so the allocator has one home.
`promote.rs:118-122` and `shadow.rs:540-551` are the same pattern inside replaced machinery; G17 deletes them, G4 leaves them.
This list came from `rg -n 'Snapshot::committed\('` over production code plus a read of each hit. A builder re-runs that search at dispatch and adds any new hit.
Files: `crates/hylla-storage/src/traits.rs`, `crates/hylla-storage-libsql/src/apply.rs`, and every site above.
Observable: N concurrent writers on one branch get N distinct, strictly increasing `version_start` values, zero duplicates, on real libsql, driven through each surface above: CLI ingest, CLI retraction, MCP ingest, fe-api ingest, `mark_refuted`, the retraction apply, and the two work-graph writes. (A text search for the old allocator proves nothing: a rename passes it.)
Note: SPEC INV-041 names ingest/apply as the one mint authority. Allocation inside apply stays within it.

**G5 — Markdown edits stop losing sections.** RISKY.
Files: `crates/hylla-gdd/src/reingest.rs:954-969`.
If the right fix is bage returning Markdown blocks, it lands in bage first (we own it).
Observable: an edit spanning three nested sections leaves all three open; an unmatchable node returns a typed error.

**G6 — Copy registry, retention and grouping in settings.db, with its MCP surface.** RISKY (a migration).
Files: `crates/hylla-settings/src/migrate.rs` + a new `crates/hylla-settings/src/copies.rs`; MCP surface in a new `crates/hylla-mcp/src/tools/copies.rs`, declared in the `pub mod tools { … }` block of `crates/hylla-mcp/src/lib.rs` (`:32`) and listed in `crates/hylla-mcp/src/registry.rs`.
Holds: artifact, live branch, copy branch, kind (code / non-code), root, base commit or hash manifest, group key, owning session identity (for F1c).
Retention: declared, default 30 days, "forever" allowed (DL-322 item 4). Ships as a definition, not a constant.
Where the setting lives: a settings.db row, seeded from a shipped definition, set through MCP here and the app in G6t. Never a TOML or config-file key (DL-361 item 2). The same holds for the copy root directory and the group key, if either is declarable.
Who owns it (DL-362, fact 9): retention, grouping and copy root are HOST-owned, the host's settings.db. They are declared for no child app. If DL-362's declared split has landed when G6 is dispatched, G6 adds these three to it. If it has not, G6 lands them desktop-only, no phone or child surface reads them, and adding them to the split is part of the split's own work.
Docs owed with it (checked in G18): the MCP tool docstrings name the grouping and retention settings and how to change them.
Observable: a copy row round-trips; a retention of "forever" and of N days persist and read back from settings.db; an undeclared group key is refused, naming it; the unit's diff touches nothing under `crates/hylla-config/`. If the split exists: it lists all three as host-owned, and a child app reading any of them is refused.

### Next

**G6t — Grouping and retention settable through Tauri.** After G6. UI work: Rule Zero applies.
DL-322 items 2 and 4 name Tauri as well as MCP (`docs/MVP_DECISIONS_LOG.md:13106`, `:13115`).
Files: `crates/hylla-fe-api/src/api.rs` + `dto.rs`; `app/src-tauri` commands; a settings view in `app/src`.
Serialize with G4 and G17 on `api.rs`.
Docs owed with it (checked in G18): the settings view's own help text says what a group is and what retention does, short and plain.
The view lives in full desktop Hylla only. No child app gets it (DL-362 clarification). On the phone it appears only once DL-362's split exists, and then as the host's value: a phone write goes to the host, and the host's answer is final.
Observable: a retention and a group declared through the running app read back from settings.db unchanged, proven by the `--manifest-path app/src-tauri` suite plus a Playwright run whose screenshots were read.

**G3 — Gate every node in a batch.** RISKY. After G2, G4.
Files: `traits.rs:1939-1948`, `apply.rs`.
Observable: a batch whose sibling was rewritten concurrently returns `CasDrift` naming the sibling, and writes nothing.

**G8 — Mint a non-code copy.** RISKY. After G6. Not blocked by Q1.
Files: new `crates/hylla-gdd/src/copy_files.rs`, `crates/hylla-gdd/src/lib.rs`.
Observable: every file lands in the temp dir with its original's hash recorded; the originals' bytes and mtimes are unchanged.

**G9 — Copy the graph onto the copy branch.** RISKY. After G6. Blocked by OQ2, OQ3.
Files: `crates/hylla-mcp/src/tools/shadow.rs` (copy half) or moved into `hylla-gdd`.
Fixes: report dropped edges (`:372-374`); refuse a foreign id prefix (`:150`); write the artifact row; copy embeddings.
Observable: node count AND embedding count on the copy equal the live branch's; every copied id carries the copy branch; a dropped edge is reported.

**G9b — A fresh graph when none exists.** RISKY. After G6, G8. Not blocked by any question.
DL-322 item 1: the copy holds "a copy of the current graph (or a fresh graph when none exists)" (`docs/MVP_DECISIONS_LOG.md:13098-13099`).
G9 assumes a live graph. A never-ingested directory has none, so G9 has nothing to copy.
Build: when the live `(artifact, branch)` has no open rows, ingest the COPY dir onto the copy branch, through the normal ingest path (so embeddings and labels follow the ingest's declared mode).
Files: new `crates/hylla-gdd/src/fresh_graph.rs`, `crates/hylla-gdd/src/lib.rs` (hylla-gdd already depends on hylla-ingest, `crates/hylla-gdd/Cargo.toml:14`).
Observable: a copy minted from a never-ingested Markdown directory has an artifact row and nodes on the copy branch equal to a direct ingest of that directory, and the live branch still has zero rows.
For code, whether a never-ingested repo gets a copy at all follows Q1; G9b's code arm waits on G7.

**G7 — Mint a code copy.** RISKY. After G6. **Blocked by Q1.**
Files: new `crates/hylla-gdd/src/copy_git.rs`, `crates/hylla-gdd/src/lib.rs`.
Observable: the copy's HEAD branch equals the declared copy branch; its dir is outside the live checkout; the live checkout's `git status --short` is byte-identical before and after.

### Then

**G10a — A copy is trusted and owned.** RISKY. After G6. **Waits for the orchestrator to rule F1b, F1c.**
Replaces, for copies, the trust lookup (`gdd.rs:3794-3844`), the branch pin (`authority_gate.rs:459-487`) and the band-keyed session pin (`gdd.rs:2010-2053`).
Files: `crates/hylla-mcp/src/tools/gdd.rs` (`trust_gate`, `enforce_write_session`), `crates/hylla-mcp/src/authority_gate.rs`, `crates/hylla-mcp/src/lib.rs` (the session wrappers `:222-280`, if the copy-owner check sits beside them), `crates/hylla-settings/src/copies.rs` and `migrate.rs` (owner lookup, trust via the copy registry).
The band-keyed pin stays in place for live-branch writes until G10r; G17 deletes it.
Observable: an edit to a path in a registered copy of a trusted checkout passes the trust gate; the same edit after the live root's trust is revoked returns `UntrustedRepo`; an edit by a session that does not own the copy is refused naming both identities.

**G10 — The copy-pairing gate (DES-164), for writes aimed at a copy.** RISKY. After G10a, and G7 or G8. **Waits for the orchestrator to rule F1, F1a.** Leaves the LSP gate (Q2) as it is.
A write aimed at a live branch keeps today's path here. Refusing it is G10r, because the refusal turns a green foundation test red (Q4).
Files: `crates/hylla-mcp/src/tools/gdd.rs` (the pre-mutation gates).
The "canonical path inside its root" check needs every leg to take artifact-relative paths. RECOVERY item 53 says create, delete and move still take absolute or caller paths. The builder checks it first; if still true, fixing it is part of G10.
Observable: a write aimed at a registered copy passes; a write aimed at a copy branch with no registry row refuses with zero mutation; "no paired workspace" and "untracked path" are two distinct typed errors; a create, delete and move on a copy, each given an absolute path or one that escapes the copy root, refuse with zero mutation. `ni_gdd_root_relative` stays green.

**G10r — A write aimed at a live branch refuses.** RISKY. After G10, G7, G11. **Blocked by Q4, and by Q1 through G7.**
Lands in ONE change with `ni_gdd_root_relative` re-addressed to a code copy as Q4 rules, so the foundation gate is never red in between. Removes the live-branch working-band path G11 left in place.
Files: `crates/hylla-mcp/src/tools/gdd.rs` (the pre-mutation gates, the live-branch fold); `crates/hylla-foundation/tests/gdd.rs` (`ni_gdd_root_relative`, `edit_area_sum`), `tests/support/mod.rs`.
Observable: a write aimed at a live branch refuses with zero mutation (row count and file bytes unchanged); `ni_gdd_root_relative`, now editing a copy, passes with its assertions (`:82-94`) unchanged; `cargo xtask foundation` reports no unlisted red.

**G11 — Edits land on the copy, ordinary close/insert, and embed.** RISKY. After G2, G3, G4, G5, G9, G10, G1d (Hylla half).
Files: `gdd.rs` edit legs (the working-op build at `:2668`); `crates/hylla-gdd/src/reingest.rs:556-618` (`reingest_intersection_working_set` emits `WorkingSetOp::Advance`/`Close`; a new close/insert ChangeSet builder sits beside it for copy writes); the extracted module from G2.
Until G10r, a live-branch write keeps the working-band fold. G10r removes it; G17 deletes the name.
Observable: two sequential edits to one node produce two row versions with distinct `version_start` on the copy branch; the live branch's rows and live checkout bytes are unchanged; each edited node has an embedding row (a missing embedder declaration refuses).

**G12 — Merge a code copy, files first.** RISKY. After G7, G11. **Blocked by Q1 and Q3.**
Files: `crates/hylla-gdd/src/merge.rs` (code arm); `hylla_gdd_commit` in `crates/hylla-mcp/src/tools/gdd.rs` commits on the COPY branch (it stays the one commit surface); the merge tool in `crates/hylla-mcp/src/tools/copy_merge.rs` gains its code arm. Whichever of G12/G13 goes first creates `merge.rs` and `copy_merge.rs`.
The merge commit's identity is read from settings.db, never from `[gdd]` TOML (DL-361 item 2; fact 9). If DL-361's move of `[gdd]` has not landed, G12 waits for it rather than adding a new TOML reader.
Observable: a conflicting live edit makes the merge return a typed conflict naming the path, with zero graph mutation; a clean merge is followed by an ingest of the merged commit on the live branch.

**G13 — Merge a non-code copy.** RISKY. After G8, G11.
Files: `crates/hylla-gdd/src/merge.rs` (non-code arm); the MCP surface, a new `hylla_copy_merge` tool in a new `crates/hylla-mcp/src/tools/copy_merge.rs`, declared in `crates/hylla-mcp/src/lib.rs`'s `pub mod tools` block and listed in `crates/hylla-mcp/src/registry.rs`. No `gdd.rs` edit: a non-code merge makes no git commit. Shares `merge.rs` and `copy_merge.rs` with G12 — serialize.
Observable: an original changed since the copy refuses, naming it, with zero mutation.

**G14 — Summaries made on the copy reach the live graph.** RISKY. After G9, G12 or G13.
Files: `crates/hylla-ingest/src/carryover.rs`, `crates/hylla-ingest/src/pipeline.rs:1668`.
Setup: live D has NO summary before the copy is made; D is summarised on the copy only; A is changed on the copy; B depends on A; D depends on nothing changed.
Observable: after the merge and its ingest, live D carries the summary written on the copy, byte for byte (it had none before, so only a copy-to-live carry-over can explain it); live A and B carry none.

**G15 — U14g: a copy edit marks its dependants stale.** RISKY. After G11. Build is NOT blocked. The foundation proof waits on Q4 and on G7 (the fixture is a Rust repo, so its copy is a code copy), and lands after G10r on the foundation files.
Ruled (orchestrator): the copy edit's OWN ChangeSet raises `review_due` on every node `hylla_ingest::refutation::dependants_of` (`refutation.rs:343`) returns for each node the edit changed. One apply: the edit and its marks land together or not at all.
Build:
- In G11's close/insert builder, for each changed node call `dependants_of` on the COPY scope, then add each dependant to the same ChangeSet with `review_due = true`. The edited node itself is marked too (its bytes changed).
- Do NOT call `mark_refuted`: an edit is not a refutation, so no `veracity` change, and no second snapshot mint (fact 8).
- A dependant with no enrichment already "owes a summary" (`tests/gdd.rs:11`); it is left unwritten and counted in the result.
- The policy's verb set is the enrichment frontier's (`Edge::is_dependency_ordering`, `edge.rs:394-399`), so what is marked stale is exactly what the frontier later waits on. `include_containment_ancestors = true` and no depth ceiling, so the marks reach the artifact node (DL-348 item 3).
- That verb set is a compiled constant today (`DEPENDENCY_VERBS`, `edge.rs:363`). Moving it to a settings.db declaration is a §1 / DL-361 question for the frontier and the marking together; G15 does not open a second source for it.
Files: G11's ChangeSet builder in `crates/hylla-gdd/src/reingest.rs`; `crates/hylla-mcp/src/tools/gdd.rs` (edit result reports the marked count); after Q4, `crates/hylla-foundation/tests/gdd.rs`, `tests/support/mod.rs` and `KNOWN_RED.txt:6`.
Observables:
- Unit (no Q4 needed), real libsql: an edit to a callee on a copy leaves the caller, its containers and the copy's artifact node with `review_due = true` on the COPY branch; the live branch's rows are byte-identical; a forced apply failure leaves neither the edit nor any mark.
- Proof: foundation test `gdd::gdd_edit_to_callee_marks_callers_stale` passes, addressed as Q4 rules, and its line leaves `KNOWN_RED.txt`. Break G15's marking and it goes red; restore and it goes green.

### Finish

**G16 — Retention reaper.** RISKY (it deletes graph rows, git branches, worktrees and copy dirs). After G6, G7, G8. **Blocked by OQ4** (what retention covers). Its code arm needs G7, so Q1.
Runs at `hylla serve` start, beside `recover_gdd` (`crates/hylla-cli/src/cmd/serve.rs:379`). Deletes only copies whose registry row says they expired. Never touches a path it did not mint, never the live checkout or branch.
Files: new `crates/hylla-gdd/src/copy_reap.rs`; `crates/hylla-gdd/src/lib.rs` (one `mod` line); `crates/hylla-settings/src/copies.rs` (row removal); `crates/hylla-cli/src/cmd/serve.rs` (the start-time call).
Observable: an expired copy's graph rows, branch, worktree and dir are gone and each is named in the returned report; a "forever" copy and an unexpired copy are kept byte for byte; `git branch` and `git worktree list` in the live repo show no entry for any reaped copy, and the live checkout's `git status --short` is unchanged; a copy row whose dir is outside the declared copy root is refused, not deleted.

**G17m — Drain legacy working rows.** RISKY (it deletes rows). After G0 (both edit `reconcile.rs`). **Waits for the orchestrator to rule F2.** Must land before G17.
The migration DL-323 item 4 names ("until migration completes"). The only thing that removes old working rows once G17 lands.
Build, under F2 option A:
- ONE decoder module per side, named so the census can allow them:
  - `crates/hylla-model/src/legacy_band.rs`: `is_gdd_working_row(Snapshot)` = `value >= SCALE && value % SCALE != 0` (fact 11). The one Rust row test.
  - `crates/hylla-storage-libsql/src/legacy_band.rs`: the SQL half. Counts legacy working rows for an artifact across `nodes`, `edges`, `node_embeddings` (both window ends); holds the drain (today's reopen + delete SQL, `reconcile.rs:346-387`, which `abandon_working_band` `:444` shares; moved, not copied, from wherever G0 leaves it). An inherent method on the libsql adapter, not a `Storage` trait method: only libsql databases can hold legacy rows.
- A user-run command, `hylla gdd drain --artifact <id> --branch <b>`. Never run implicitly, never by ingest. Files are never touched. Reports, per artifact: rows reopened, rows deleted, and the paths whose working rows were dropped, so the user knows which uncommitted files to check.
- Without a flag it is a dry run that only reports. `--apply` deletes. (A dry run first is how a user sees what the drain would drop.)
- Output follows Rule Zero: one short line per artifact first, the path list on `--json` or `--verbose`. The refusal text that sends a user here is one line naming the command.
Files: new `crates/hylla-model/src/legacy_band.rs` + `lib.rs` `mod` line; new `crates/hylla-storage-libsql/src/legacy_band.rs` + `lib.rs` `mod` line; `crates/hylla-storage-libsql/src/reconcile.rs` (the SQL moves out); new `crates/hylla-cli/src/cmd/gdd.rs` + `crates/hylla-cli/src/cmd/mod.rs`. The CLI gains its first `gdd` subcommand (OQ5 recommended one).
Observable, on real libsql, with a database built by today's code holding: an open working edit, a closed working residue, a committed row closed into the band, a working edge, and legacy raw rows at `Snapshot::new(7)` (today's GDD writes no embeddings, fact 3, so no working `node_embeddings` row can be built this way; the count still covers the table):
- dry run: reports every working row, deletes nothing (row counts read before and after are equal);
- `--apply`: the legacy decoder's count reads zero; the committed row is open again; the legacy raw rows are byte-identical; the live checkout's file bytes and `git status --short` are unchanged;
- a second `--apply` reports zero and changes nothing.

**G17 — Delete the replaced machinery.** RISKY. Last. After G17m and G10r. **Waits for the orchestrator to rule F3.**
DL-323 item 4's REPLACED list (`docs/MVP_DECISIONS_LOG.md:13155`), each item mapped to the code that carries it today:

| DL-323 item 4 names | Code today |
|---|---|
| `derive_new_snapshot` and in-place working writes as the edit clock | `advance.rs:223` `derive_new_snapshot`; `advance_working` `advance.rs:1259`, `advance_working_set` `:1299`; in-place `UPDATE`s `:750`, `:773`, `:1215`; `max_working_seq_in_band` `reads.rs:119`; the minting constructor `Snapshot::working` `snapshot.rs:99` |
| `reingest_intersection_working_set`'s band projection | `crates/hylla-gdd/src/reingest.rs:556` (called `gdd.rs:2668`); G11 adds its replacement and G10r removes its last caller, so the name and `WorkingSetOp` go here |
| the read-side working-band filter (part of the band projection's read half) | `push_exclude_working_band` twice: `crates/hylla-storage-libsql/src/reads.rs:841` (called `:785`) and its `n.`-qualified twin `crates/hylla-storage-libsql/src/search.rs:431` (called `:378`). Both merge into ONE function in `crates/hylla-storage-libsql/src/legacy_band.rs` taking the table alias, under a new name. KEPT until drained, not deleted: an undrained database still holds working rows, and without the filter a HEAD read would return an uncommitted legacy edit |
| `promote_working` as GDD publication | `promote.rs:91`; trait `traits.rs:2303`; `hylla_gdd_commit` as promotion (`gdd.rs:1899`) |
| the live restore/reopen/wipe lifecycle | `reconcile_working_band` `reconcile.rs:214`; `abandon_working_band` `reconcile.rs:444`; `working_band_state` `reads.rs:174`; the report types `ReconcileReport`, `AbandonReport`, `WorkingBandState` (`crates/hylla-storage/src/traits.rs:1105`, `:1172`, `:1221`); the `hylla_gdd_abandon` tool (`registry.rs:586`) and its body `run_gdd_abandon` `gdd.rs:4740`; `git_restore_session` `gdd.rs:5780`. The legacy drain (G17m) is what remains |
| band-keyed session, MCP half | `enforce_write_session` `gdd.rs:2010-2053`; the wrappers `session_bind_or_check` / `session_clear` / `session_clear_generation` `crates/hylla-mcp/src/lib.rs:222`, `:243`, `:264` and their `gdd.rs` callers (`:554`, `:603`, `:2022`, `:2340`, `:4684`, `:4814`); `adopted_band_key` `gdd.rs:2142` |
| band-keyed session, settings.db half | `gdd_session_bind_or_check` / `gdd_session_clear` / `gdd_session_clear_generation` `crates/hylla-settings/src/session.rs:112`, `:224`, `:262`; retry SQL `retry.rs:1099`, `:1110` and its test rows `:690-702`; the table-list assertion `crates/hylla-settings/src/lib.rs:252`. The `gdd_sessions` table is dropped by a NEW settings migration step. The frozen v7/v8 DDL (`migrate.rs:298`, `:321`) stays as history. Its rows only guarded band writes, which no longer exist, so the drop needs no drain |
| adoption | `gdd_adopted_bands` `crates/hylla-mcp/src/lib.rs:490` (built `:596`); `guard_fresh_or_adopted_band` `gdd.rs:2189`, called at `:2543`, `:2722`, `:2865`, `:2992`, `:3161`, `:3295`, `:3434`, `:3562`; the `hylla_gdd_resume` tool (`registry.rs:594`, `:847`, `:1030`; `gdd.rs:1935-1938`) and its body `run_gdd_resume` (`gdd.rs:2272`); the comment at `crates/hylla-cli/src/cmd/serve.rs:375` |
| touched-path inference | `session_working_paths` `gdd.rs:5123`, with its `is_working()` tests at `:4996`, `:5007`, `:5064`, `:5083`, `:5150` |
| the shadow graph merge and its kind/name-only diff | `hylla_shadow_merge` / `run_shadow_merge` `shadow.rs:271-274`, `:500`; `hylla_shadow_diff` (`registry.rs:629`) / `run_shadow_diff` `:406`; merge band `:540-551`; the lagom policy entries naming them (`packaging/lagom/researcher.toml:78`, `:81`; `gdd-editor.toml:6`, `:38`, `:42`; `packaging/lagom/README.md:20`) |

**What "the switch" means.** It is G17 landing. From then on:
- no code writes a working row (observable 3);
- a database still holding legacy working rows (the row test, fact 11) keeps READING: the one legacy read filter hides them;
- it REFUSES ingest and copy minting for that artifact, naming the artifact and `hylla gdd drain` (G17m). The ingest pre-check (`pipeline.rs:1074-1085`) is where the ingest refusal already lives; it switches from `working_band_state` to the legacy decoder's count;
- `hylla gdd drain` is the way out;
- a database holding ONLY legacy raw rows (`0 < value < SCALE`) and no working rows is not refused at all.

**Every production `is_working()` reader outside GDD, assigned** (facts 7, 11). An undrained database can still hold working rows, so none of these is simply deleted:
| Site | Goes |
|---|---|
| `authority_gate.rs:273` (`@LATEST` collapses a working head to its base) | KEPT, rewritten on `legacy_band::is_gdd_working_row`. Under F3 A, a legacy raw head is returned as read |
| `concept_seed.rs:153` (devserver refuses a working head) | KEPT, rewritten on the row test |
| `crates/hylla-enrich/src/handlers/context.rs:243`, `ready.rs:92` (skip working rows) | KEPT, rewritten on the row test |
| `retraction/apply.rs:660` (skip a paper whose HEAD row is working) | KEPT, rewritten on the row test. It classifies a ROW |
| `crates/hylla-ingest/src/pipeline.rs:941`, `:1019`; `retraction/apply.rs:515` (refuse a new write value that is not committed-shaped) | KEPT with today's meaning, rewritten as `!is_committed() \|\| value() < 0`. These admit NEW values, where refusing a legacy raw value is intended (`pipeline.rs:931-940`). They must NOT move to the row test |
| the doc comments in fact 7 | Rewritten or removed |

Under F3 A, each row-test site gets a legacy-raw-row test written BEFORE G17 that pins today's answer, then flips with G17. Under F3 B, the same tests pin today's answer and must NOT flip.

Reaches every user in fact 7: the trait, the libsql forwarders, the `CommittedOnlyReads` view (`skill.rs:419`, `:429`), the ingest pre-check, the `is_working()` readers above, fe-api's test spy, the contract suite and `InMemoryStorage`, the test modules, MCP tools, the registry, the settings.db session store, and the lagom policies.
The legacy decoder is the two `legacy_band.rs` modules G17m creates. They stay until every database is drained; removing them is later work, not this plan's.
Observables — all three, because each alone can be passed while replaced code lives:
1. **Name census with a positive control.** A script loops over the list below and runs `rg -n -F <name> crates app/src-tauri/src mobile/src-tauri/src packaging xtask` (tests, doubles, comments and policy files INCLUDED), failing on any hit outside the allowed places.
   - Fixed-string, never `-w`: `_` is a word character, so `rg -w session_bind_or_check` misses `gdd_session_bind_or_check` (`rg -n -w session_bind_or_check crates/hylla-settings` exits 1 while the method lives).
   - Names: `derive_new_snapshot advance_working advance_working_set max_working_seq_in_band promote_working reconcile_working_band abandon_working_band working_band_state WorkingBandState ReconcileReport AbandonReport reingest_intersection_working_set WorkingSetOp push_exclude_working_band gdd_adopted_bands adopted_band_key guard_fresh_or_adopted_band hylla_gdd_resume run_gdd_resume hylla_gdd_abandon run_gdd_abandon git_restore_session session_working_paths session_bind_or_check gdd_session_bind_or_check session_clear session_clear_generation gdd_session_clear gdd_session_clear_generation gdd_sessions hylla_shadow_merge run_shadow_merge hylla_shadow_diff run_shadow_diff is_working Snapshot::working`.
   - Allowed places, and nothing else:
     - `crates/hylla-model/src/legacy_band.rs` and `crates/hylla-storage-libsql/src/legacy_band.rs`, for any name;
     - `crates/hylla-model/src/snapshot.rs`, for `is_working` (its definition);
     - `crates/hylla-settings/src/migrate.rs`, for `gdd_sessions` only (the frozen v7/v8 DDL and the new drop step).
   - The script also fails on an `rg` exit code other than 0 or 1, so a tool error never reads as zero hits.
   - **Positive control first:** run it on the tree before G17 and record that EVERY name has at least one hit. A name with zero hits before deletion is a misspelling, and the census would pass with the code alive.
   - Run at `5d3b822f` while writing this plan: `ZERO_HIT_NAMES: none`, `CONTROL: PASS` (fewest: `adopted_band_key` 5 lines, `git_restore_session` 5, `run_gdd_resume` 7, `session_working_paths` 7, `gdd_session_clear_generation` 8 in 3 files; `gdd_sessions` 22 in 6 files; `hylla_shadow_diff` 15 in 5 files; `is_working` 102 in 23 files; `Snapshot::working` 302 in 33 files).
2. **Compile seal, with a positive control.** `compile_fail` doctests in `hylla-storage` call `advance_working`, `advance_working_set`, `promote_working`, `reconcile_working_band` and `abandon_working_band` on a `dyn Storage`. They go red if any of those methods is re-added.
   A `compile_fail` doctest passes on ANY compile error, so a typo or a missing import passes it while the method lives. On stable, an error-code check (`compile_fail,E0599`) is not available: rustdoc reads it as plain text there (Context7 `/rust-lang/rust`, rustdoc `unstable-features.md`, "Error numbers for `compile-fail` doctests"). So:
   - **Before the deletion**, the seals are written and run, and EVERY one must FAIL ("test compiled successfully"). A seal that passes while its method still exists is broken.
   - Each seal has a twin ordinary doctest with the same setup and imports that calls a method that stays (e.g. `apply`). The twin compiles, so the setup is not what fails.
   - Doctests run in the §2.1 gate's `step doctests`, not in hosted CI (HYLLA §2.1). The seal is evidence only through that gate.
3. **Behaviour — catches a rename, which 1 and 2 cannot.**
   - On real libsql, a full GDD session on a copy (edit, create, delete, move, graph edits, merge) writes zero working rows, read with the ROW test (fact 11), never bare modulo. With `S = 1000000` (`Snapshot::SCALE`, `snapshot.rs:50`) and `W(c)` = `(c >= S AND c % S != 0)`:
     - `nodes`: `SELECT count(node_id) FROM nodes WHERE W(version_start) OR (version_end IS NOT NULL AND W(version_end))` reads 0;
     - `edges`: the same, counting `from_id`, reads 0;
     - `node_embeddings`: the same, counting `node_id`, reads 0. It has its own window (`crates/hylla-storage-libsql/src/vector.rs:133-135`, `version_start` in the primary key), and G11 writes embeddings on copy edits;
     - `snapshot_versions`: `count(snapshot)` where `W(snapshot)` reads 0 (`schema.rs:135-143`).
     Columns: `schema.rs:82-83`, `:114-115`. Use `count(<column>)`, never `count(*)` (HYLLA §11).
   - Positive control for that query, on the same database: one row inserted at raw value `1000001` into each table is counted (1) (`Snapshot::working` is gone by then, so tests spell the value raw); one inserted at `Snapshot::new(7)` is NOT (0). The second half is what stops the query calling legacy history working.
   - The real `hylla serve` binary's `tools/list` over stdio has none of `hylla_gdd_resume`, `hylla_gdd_abandon`, `hylla_shadow_merge`, `hylla_shadow_diff`.
   - A write aimed at a live branch refuses (G10r).
   - A database holding legacy working rows refuses ingest naming the artifact and `hylla gdd drain`; after `hylla gdd drain --apply` the same ingest proceeds.
   - A database holding only legacy raw rows (`Snapshot::new(7)`) is NOT refused, and its rows read back unchanged.
   - settings.db after the upgrade has no `gdd_sessions` table, and the migration test proves a v8+ database with rows in it upgrades cleanly.

**G18 — Docs stop describing in-place GDD.** Orchestrator. After G11, G6, G6t.
DL-322's full list (`docs/MVP_DECISIONS_LOG.md:13126-13128`): HYLLA.md, SPEC.md (DES-160 `S:` line), the README, PLATFORM_VISION, MVP_EXECUTION_PLAN, generated tool docstrings.
Plus DL-322 item 2 (`:13107`): the docs and README describe the grouping and how to change it.
Plus DL-322 item 4 (`:13115-13116`): retention and its default are documented so users know to change it.
`docs/PLATFORM_VISION.md:200-204` is PROTECTED (HYLLA preamble). If the in-place text sits there, report it to the developer; do not edit it.
Observable: a search for in-place GDD wording (`in place`, `working band`, `promote_working`, `hylla_gdd_commit` as promotion) over the six named docs returns only historical DL entries; the README has a section naming the grouping setting and the retention setting (default 30 days, "forever" allowed) and how to change each through the app and MCP.

---

## 4. ORDERING

### Shared files — the only reasons to serialize

| File | Units, in order |
|---|---|
| `crates/hylla-mcp/src/tools/gdd.rs` | G1b → G1d Hylla half → G10a → G10 → G11 → (G10r, G12, G15 in any order, never two in one wave) → G17 |
| `crates/hylla-storage-libsql/src/advance.rs` | G2 → G17 |
| `crates/hylla-storage-libsql/src/apply.rs`, `crates/hylla-storage/src/traits.rs` | G0 → G4 → G3 → G17 |
| `crates/hylla-storage-libsql/src/reconcile.rs` | G0 → G17m → G17 |
| `crates/hylla-storage-libsql/src/lib.rs` | G4 and G3 (if either adds a forwarder) → G17m (`mod` line) → G17 (the forwarders) |
| `crates/hylla-model/src/lib.rs`; `crates/hylla-cli/src/cmd/mod.rs` | G17m alone |
| `crates/hylla-ingest/src/pipeline.rs` | G0 → G14 → G17 (`:941`, `:1019`, the pre-check) |
| `crates/hylla-test-support/src/contract.rs` | G0 → G17 |
| `crates/hylla-fe-api/src/api.rs` | G4 → G6t → G17 |
| `crates/hylla-mcp/src/authority_gate.rs` | G10a → G17 (`:273`, and test-module `Snapshot::working` uses) |
| `crates/hylla-gdd/src/reingest.rs` | G5 → G11 → G15 → G17 |
| `crates/hylla-ingest/src/retraction/apply.rs` | G4 → G17 (`:515`, `:660`, and test modules) |
| `crates/hylla-ingest/src/refutation.rs`; `crates/hylla-cli/src/cmd/ingest.rs`, `retraction.rs`; `crates/hylla-mcp/src/tools/ingest.rs`; `crates/hylla-work/src/lib.rs` | G4 → G17 (test-module uses only, where any) |
| `crates/hylla-mcp/src/lib.rs` | G6 (`mod` line) → G10a (if it touches the session wrappers) → G13 (`mod` line) → G17 |
| `crates/hylla-mcp/src/registry.rs` | G6 → G13 → G17 |
| `crates/hylla-mcp/src/tools/copy_merge.rs`, `crates/hylla-gdd/src/merge.rs` | G12 ↔ G13, either order, never together |
| `crates/hylla-cli/src/cmd/serve.rs` | G16 → G17 |
| `crates/hylla-settings/src/copies.rs` | G6 → G10a → G16 |
| `crates/hylla-settings/src/session.rs`, `retry.rs`, `lib.rs`; `packaging/lagom/*` | G17 alone |
| `crates/hylla-mcp/src/tools/skill.rs` | G17 alone |
| `crates/hylla-storage-libsql/src/reads.rs`, `search.rs`; `crates/hylla-enrich/src/handlers/context.rs`, `ready.rs`; `crates/hylla-fe-api/src/bin/devserver/concept_seed.rs`, `dto.rs`; the hylla-search, hylla-skill and hylla-concept files carrying fact 7's comments | G17 alone |
| `crates/hylla-foundation/tests/gdd.rs`, `tests/support/mod.rs` | G10r → G15's proof (both after Q4 and G7) |
| `crates/hylla-foundation/KNOWN_RED.txt` | G15's proof alone |
| `crates/hylla-gdd/src/lib.rs` | G8 → G7 → G9b → G16 (one `mod` line each; never two in one wave) |
| `crates/hylla-mcp/src/tools/shadow.rs` | G9 → G17 |
| `crates/hylla-gdd/src/coordinator.rs` | G1a → G1c+G1d Hylla half (one bump; its `gdd.rs` half also sits on the `gdd.rs` chain above) |
| bage `src/session.rs`, `Cargo.toml:47` | G1c + G1d as one bage release, one Hylla bump |
| `crates/hylla-mcp/src/tools/gdd.rs` (LSP gate) | a Q2 ruling, if it changes anything, joins the `gdd.rs` chain above |
| `crates/hylla-settings/src/migrate.rs` | G6 → G10a (if F1b(i) adds a column) → G17 (drops `gdd_sessions`) |

Also: no builder mutating a crate while another agent runs that crate's suite.

### Waves

```
Wave 1 (now, parallel):  G0  G1a  G1b  G1c+G1d (bage)  G2  G5  G6
Wave 2:                  G4(G0)  G8(G6)  G9(G6,OQ2,OQ3)
                         G1c+G1d Hylla half (G1a, G1b, the bage release)
Wave 3:                  G10a(G6, F1b, F1c; after G1d Hylla half on gdd.rs)
                         G6t(G6,G4)  G3(G2,G4)  G7(G6, Q1; after G8 on lib.rs)
Wave 4:                  G10(G10a, G7|G8, F1)  G9b(G6,G8; after G7 on lib.rs)
                         G17m(G0, F2; after G4, G3 on the libsql lib.rs)
Wave 5:                  G11(G2,G3,G4,G5,G9,G10,G1d)
Wave 6:                  G15 build (G11)  G13(G8,G11)  G16(G6,G7,G8,G10a,OQ4; after G9b on lib.rs)
Wave 6b:                 G10r(G10,G7,G11,Q4,Q1; after G15 on gdd.rs)
Wave 6c:                 G12(G7,G11,Q1,Q3; after G10r on gdd.rs, after G13 on merge.rs)
                         G15 foundation proof (Q4, G7; after G10r on the foundation files)
Wave 7:                  G14(G9, G12|G13)
Last:                    G17(G10r, G17m, F3; after every unit above on its files)  G18(G6,G6t,G11)
```

G1d's Hylla half goes before G10a because both edit `gdd.rs`, and G1d is urgent.
G10r, G12 and G15 all edit `gdd.rs`: one per wave. Whichever has its questions ruled first goes first.

G4 waits on G0 only because both edit `apply.rs` and `traits.rs`.
G6t waits on G4 because both edit `api.rs`.
G7 goes after G8 only because both add a line to `hylla-gdd/src/lib.rs`. If Q1 is ruled before G8 is dispatched, swap them: code first (DL-360 item 6).
If Q1 is still open at Wave 3, G9b moves up into G7's slot on `lib.rs`.

### What each question blocks

| Question | Blocks directly | Blocks downstream |
|---|---|---|
| Q1 [Q15] git vs gix (incl. DL-322 vs DL-329) — developer | G7, G12 | G10 for code, G10r, G15's proof, G16 for code, G9b code arm |
| Q2 [Q16] LSP write-gate bar — developer | none | none |
| Q3 live checkout on merge — developer | G12 | G14 for code |
| Q4 may the two foundation GDD tests address the copy — developer | G10r, G15's foundation proof | G17 (it asserts the live-branch refusal) |
| F1, F1a copy-pairing gate — orchestrator | G10 | G11, G12, G13, G14, G15 |
| F1b copy trust, F1c copy ownership — orchestrator | G10a | G10 and all after it |
| F2 legacy drain semantics — orchestrator | G17m | G17 |
| F3 legacy raw rows in the row-classifying readers — orchestrator | G17 | none |
| OQ2, OQ3 | G9 | G11, G14 |
| OQ4 what retention covers | G16 | none |

**Non-code can reach a working end to end with no developer question answered:** G6 → G8 → G9 → G10a → G10 → G11 → G13 → G14 (G9b for a never-ingested dir). Only the orchestrator forks F1–F1c and OQ2/OQ3 stand in the way.
That end to end still lets a write aimed at a LIVE branch take today's path. Closing it is G10r, which needs Q4 and G7.
**Code needs Q1 and Q3** (G7, G12). **Refusing live writes, and G17, need Q4 too.** Code is the priority (DL-360 item 6), so Q1, Q3 and Q4 are the questions to put to the developer first.

---

## UNKNOWNS — stated, not guessed

- Whether gix 0.85 with our features exposes tree merge. Not checked against the pinned crate.
- Whether `.txt` goes through the same Markdown fold failure. Not traced.
- The cost of copying embeddings for a large artifact. Not measured.
- `git worktree add` with submodules or LFS. Not probed.
- Whether the G0 race can be hit in practice by the MCP server and an ingest in one process. Read from code only; not executed.
- Whether lagom refuses a policy naming a tool the server no longer has. G17 removes those entries either way.
- Whether any production code seeds `packaging/lagom/researcher.toml` as a default route. Every hit found is a test or a doc.
- Whether any real database holds legacy raw sub-SCALE rows or legacy working rows. G17m and F3 assume one might.
- Whether legacy working rows ever exist on edges or `node_embeddings` alone. The drain counts all three tables.
- Nothing in this plan was executed except `rg` searches and G17's census positive control (`CONTROL: PASS` at `5d3b822f`). The `compile_fail` error-code limit is from Context7, not a probe. All other claims are from reading bytes.
- Whether DL-362's declared phone-vs-host split lands before G6. G6 states both paths.
- Whether `dependants_of` with containment ancestors reaches the fixture's artifact node through `contains` edges. G15's unit test shows it; not traced here.
- RECOVERY item 53 (absolute paths on create/delete/move) was not re-verified.
