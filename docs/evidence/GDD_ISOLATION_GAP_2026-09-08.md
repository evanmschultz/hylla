VERDICT: developer's measurement CONFIRMED on both points; his design intent is already written in SPEC (`DES-160`) and already half-built (`shadow/*` branches); the missing half is the *file* leg, not the graph model.

## Commands run
`graph_stats`, `query_graph "GDD session start working band branch isolation"` (depth 3); then `rg` + `Read` on `crates/hylla-gdd/`, `crates/hylla-mcp/src/tools/{gdd,shadow}.rs`, `crates/hylla-storage-libsql/src/{reconcile,promote}.rs`, `crates/hylla-settings/src/{session,trust}.rs`, `crates/hylla-ingest/src/pipeline.rs`, `SPEC.md`, `docs/MVP_DECISIONS_LOG.md`.

## Verification of your two measurements
- **CONFIRMED.** `crates/hylla-ingest/src/pipeline.rs:858-865` calls `reconcile_working_band` unconditionally on every new-candidate ingest (skipped only on same-candidate checkpoint replay, `:858`). `crates/hylla-storage-libsql/src/reconcile.rs:367-374` (nodes) and `:380-387` (edges) are raw band-arithmetic `DELETE`, no liveness predicate. DL-234 RULED 1 (`docs/MVP_DECISIONS_LOG.md:8070`) — "reconcile REFUSES. It does not delete GDD working rows" — is **unimplemented**. Locking tests: `pipeline.rs:2357 reingest_reconciles_stranded_working_band_rows` and `:2725 vectorless_eligible_reject_leaves_the_reconcile_write_already_executed`.
- **CONFIRMED.** Zero git-branch/worktree creation in `crates/hylla-gdd/src/` or `crates/hylla-mcp/src/tools/gdd.rs`. Every `tempdir` hit in `gdd.rs` is a test (`:6050`, `:6324`, `:7045`…). GDD works in place.

## 1. What is a GDD session's isolation unit today?
**None. There is no session-start path at all** — no `hylla_gdd_start` tool exists (`gdd.rs:1727-1889` = the full tool list: edit legs, `hylla_gdd_commit`, `_abandon`, `_resume`, `_read`).

A session comes into existence **lazily, on the first mutating leg**: `gdd.rs:1932-1974 enforce_write_session` derives `band = self.artifact_head_band(artifact).await?.max(1)` (`:1942`) and calls `gdd_session_bind_or_check` (`crates/hylla-settings/src/session.rs:112-148`), which `INSERT ... ON CONFLICT(artifact_id, branch, band) DO NOTHING`.

So the isolation unit is **working rows written into the SAME `(artifact_id, branch)` as committed data**, discriminated only by the scaled-snapshot band. `repo_path` is a caller-supplied param on every leg (`gdd.rs:1410, 1432, 1459, 1481, 1526, 1577`) — the file leg edits the live checkout directly via `Coordinator::apply_edit` (`crates/hylla-gdd/src/coordinator.rs:177-200`), which holds one process-wide `bage::Session` (`:127-142`) and writes real paths.

**SPEC already says this is wrong.** `SPEC.md:619` (DES-160): *"a shadow graph paired 1:1 with a temporary worktree on a temporary branch… **The PAIRING is the design and the branch namespace alone is not it**: a branch discriminator isolates GRAPH state while the file leg still lands on the live checkout, so isolation without a paired worktree is half a workspace."* Your intent is the ratified design; it is listed as DES (unbuilt), not INV.

**And the graph half already exists**: `crates/hylla-mcp/src/tools/shadow.rs:1-23` models a shadow as *"a REAL, ordinary sibling branch of the same artifact_id (`ArtifactRef{artifact_id, branch: "shadow/<uuid>"}`)"*, with `hylla_shadow_copy`/`_diff`/`_merge` (`:239, :255, :271`) and default dest `shadow/<uuid>` (`:299`). **Nothing wires GDD to it** — the GDD legs never mint or read a shadow branch.

## 2. Working band vs `(artifact_id, branch)`
**Scoped per branch, fully.** `Snapshot` itself is branch-agnostic (`crates/hylla-model/src/snapshot.rs:43-111`, pure `N*SCALE+seq`), but every band operation keys on the triple:
- `reconcile.rs:224` `let (scope_kind, artifact_id, branch) = scope_columns(&scope);` — all four DELETE/REOPEN statements carry `WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3` (`:269-288`, `:370`, `:383`).
- Head derivation: `advance::artifact_head_committed_band(&tx, scope_kind, artifact_id, branch)` (`reconcile.rs:245`).
- Promotion: `promote.rs:130` same triple.
- Session pin key: `ON CONFLICT(artifact_id, branch, band)` (`session.rs:140`).

**Consequence for your question: yes, branch isolation WOULD remove the ingest collision for the normal case.** An ingest of `(A, main)` reconciles only `(A, main)`; working rows on `(A, shadow/xyz)` are out of the `WHERE`. The storage layer does **not** assume single-branch working state. This is the good news — the model already supports it.

## 3. Merge / conflict machinery
**Two promotion paths, neither is a merge.**

- **`hylla_gdd_commit` = fast-forward with a divergence *refusal*, not a resolution.** `promote.rs:139-152` forward guard: if committed HEAD already sits at `>= N+1`, typed `SnapshotVersionConflict`, zero writes. Git side: `gdd.rs:5252-5269` requires the worktree's checked-out branch to *equal* the artifact branch (`GitBranchMismatch`, detached HEAD refused), and `:5292-5309` refuses any dirty path outside the session set. So **if committed data moved under a live session, the commit REFUSES; the operator resolves by hand.** No three-way merge, no base comparison, no rebase.
- **`hylla_shadow_merge` = last-writer-wins overwrite.** `shadow.rs:540-545` computes `merge_band = max(live band)+1` and `:568-583` rewrites every shadow node onto the live branch at `SnapshotWindow::open(merge_version)` with **no comparison against the copy-time base**. Live changes made after the copy are silently superseded. `removed` from `hylla_shadow_diff` (`:207`) is computed but **never acted on** by merge — a node deleted in the shadow survives live. There is no conflict type in `ShadowToolError` (`:84-124`).

**So: no merge machinery exists.** Your "handled the way git does it" is not built anywhere, at either layer.

## 4. The non-git case
**GDD assumes git. There is no tmp-copy path.** `GddToolError::NotAGitRepo` (`gdd.rs:820-826`) fires from `gix::open_opts(..., Options::isolated())` on the commit leg (`:5232-5250`), abandon-verify and restore legs. `SPEC.md:596` (INV-181) makes this normative: *"MVP GDD is scoped to git-tracked sources, and the enforcement point is the COMMIT BOUNDARY (DL-221)"* — lifecycle end held by `NotAGitRepo`. Non-git sources are `SPEC.md:625-627` DES-162 / roadmap RM25, explicitly **open**: *"Inventing a second boundary model before the first is proven would double the surface with no evidence."*

**Today's gap is the write ENTRY, not the concept**: a write leg mutates bytes on an untracked path and only refuses at promotion — `SPEC.md:635-637` DES-164, marked `*S:*` "a commit-boundary gate at the write entry does not [exist]".

## 5. Anything ordering ingest after a GDD session?
**No. Nothing.** `crates/hylla-ingest/Cargo.toml` has **no `hylla-settings` dependency** (`rg` exit 1), and `gdd_sessions` is readable only from `hylla-mcp` and `hylla-settings` — `hylla-ingest` and `hylla-storage-libsql` cannot see it. DL-234 (`:8072-8078`) states this and adds that even if they could, `bound_at`/`generation` are refreshed on every continuation (`session.rs:150-167`), so **there is no liveness signal to gate on** — no lease, no heartbeat.

The only signal is a `tracing::warn!` *after* deletion (`pipeline.rs:871-878`), carrying no session identity.

## 6. Architectural verdict — where I disagree

**Branch-per-session does NOT make the DL-234 collision unconstructible. It narrows it by convention, and convention is what DL-234 already refused.** Three reasons, in order of weight:

1. **The shadow branch is still ingestible.** Nothing stops `hylla ingest` being pointed at `(A, shadow/xyz)`; ingest takes an `ArtifactRef` and reconciles whatever branch it is handed. The collision survives on the isolated branch. Unconstructible requires the *storage-level refusal* (DL-234 RULED 1) regardless of branching — and that refusal is small, single-seam, and already ruled. **Do that first; it is cheap and it is owed.**
2. **Trust is the hidden cost, and it is security-relevant.** `gdd.rs:3626-3689`: a trusted root is bound to one `artifact_id`, and `TrustBinding::Unknown` **fails closed**. Trust matching is longest-ancestor-prefix (`crates/hylla-settings/src/trust.rs:35-51`). A `git worktree add` at the conventional location — a sibling directory *outside* the repo — is `Unknown`, so **every GDD leg in the new worktree refuses.** Minting the worktree therefore requires either (a) programmatically minting a trust row, which converts a deliberate human TOFU decision into a machine-granted one (a real widening of the DL-1 boundary), or (b) placing the worktree *inside* the trusted root so it inherits by prefix — which then puts a second checkout inside the ingest walk. Neither is free, and neither is visible from the framing "it copies the whole thing and makes a new branch".
3. **The temporal model already expresses "GDD first, ingest on settled work" — spatially duplicating it is not obviously better.** The scaled working band exists precisely so edits accumulate *before* a committed snapshot (`snapshot.rs:15-27`). "GDD must be done first" is already true by construction: promotion is what mints the committed band. What is missing is not a second isolation axis, it is **enforcement** (nothing refuses ingest during a live session) and **file-leg isolation** (edits hit the live checkout). Branch-per-session buys you the *second* of those and the *first* only incidentally.

**Where you are right, and it matters:** the file leg landing on the live checkout is a genuine defect, SPEC names it (DES-160), and no amount of graph-side branching fixes it. An agent mid-GDD-session leaves the developer's working tree dirty with half-finished edits and there is no way to see, diff, or drop them as a unit. That is worth building.

**What I would cut from your framing:** the tmp-dir-for-non-git branch. INV-181 already scopes MVP to git; a tmp copy has no commit boundary, so INV-177/178 promotion has nothing to record, and DES-162 explicitly refuses to invent a second boundary model before the first is proven. Build DES-164's write-entry refusal instead — an untracked source is refused with zero mutation, which is the honest MVP answer.

**Recommended order: (a) DL-234 refusal — small, ruled, unblocks nothing else but stops data loss; (b) DES-164 write-entry commit-boundary gate; (c) GDD↔shadow wiring; (d) paired worktree; (e) merge semantics.** (d) and (e) are roadmap-sized, not MVP.

## Candidate work units

| id | seam | one oracle | blocked_by | class |
|---|---|---|---|---|
| **G-1** | `reconcile_working_band` refuses instead of deleting | port-level test: seed a working row on `(A,main)`, call `reconcile_working_band`, assert typed refusal + **row still present**. Ranges over nodes AND edges by draining both tables, not by listing ids. Requires rewriting `pipeline.rs:2357` and `:2725`, which currently lock the deletion green. | — | **MVP-blocking** (DL-234 unimplemented, silent data loss) |
| **G-2** | destructive cleanup moves into `apply_ingest_candidate` behind an explicit override | one txn: override-on + failure after candidate apply ⇒ working rows gone AND candidate committed; failure *before* ⇒ working rows intact. Residual AF36 (`docs/DEFERRED.md:495`) stays declared. | G-1 (same SQL factored) | MVP-blocking (DL-234 RULED 2) |
| **G-3** | `pipeline.rs:858` reconcile-skip on checkpoint replay | already split off as its own defect by the DL at `:10353-10356` — do not fold into G-1/G-2. | — | MVP-blocking |
| **G-4** | DES-164 write-entry commit-boundary gate | a GDD content-landing leg on a path with no reachable commit boundary refuses with **zero bytes written** (assert file mtime+bytes unchanged). Recogniser: `gix` discovery from the target path, classifying repo-absent separately from path-untracked. | — | MVP-blocking (SPEC `*S:*` names it missing) |
| **G-5** | GDD legs accept/derive a `shadow/<uuid>` branch and route working rows there | one observable: after a session on artifact A, `nodes(scope=(A,main))` returns **zero** working-band rows and `nodes(scope=(A,shadow/x))` returns them all. | G-1 | roadmap-leaning; ordering fork below |
| **G-6** | paired temporary worktree, minted with the shadow branch | file leg writes land under the session worktree, live checkout byte-identical after the session. **Trust fork must be resolved before this is plannable.** | G-5, G-4 | roadmap |
| **G-7** | merge semantics for `hylla_shadow_merge` (base-version comparison; `removed` honoured) | a node changed live *after* the copy is a typed conflict, not a silent overwrite. | G-6 | roadmap |

**GATE-BAND-AUTHORITY** (DL-234 RULED 3, `:8111-8119`) is a NAME only per DL-226; its assertion is designed when G-1/G-2 are built, against real code. Do not pre-specify it — five attempts already failed there.

## Design fork for the orchestrator (do not let a planner pick silently)
**Where does a session worktree live, given trust is longest-ancestor-prefix and `Unknown` fails closed?**
(a) outside the repo + programmatic trust mint (widens DL-1: machine-granted trust); or
(b) inside the trusted root (inherits trust, but a second checkout enters the ingest walk's reach). This is a security-posture decision, not a planner's.

## UNKNOWNs (not guessed)
- Whether `crates/hylla-ingest/src/skiplist.rs` + the `ignore`-based walker (`walker.rs`) would exclude an in-repo session worktree. `rtk` mangled identifiers in my `rg` output; I did not `Read` the skiplist. **Cheap probe, one file read — resolve before planning G-6 option (b).**
- Whether `hylla_shadow_copy` copies at a scale that is viable per session (it drains all nodes+edges and re-applies at `Snapshot(SCALE)`, `shadow.rs:~300-500` — I did not read the copy body's band handling in full). Cost per session is unmeasured.
- Whether `hylla-fe-api`/CLI expose any surface that would break if GDD working rows moved off the live branch. Not searched.
- No accept-vs-control probe was run for any absence claim here; the "no branch creation", "no tmp copy", "no merge machinery" and "no ingest ordering gate" claims are **verified-by-reading** across the named files, not by execution.
