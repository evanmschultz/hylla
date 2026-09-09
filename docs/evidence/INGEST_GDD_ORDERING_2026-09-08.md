VERDICT: **PARTIALLY REFUTED** — the developer's framing is *half* enforced today, and the sharp failure is not where the brief predicted. Notably **Q4's hypothesis is refuted: reconcile IS branch-scoped**, and **the refusal DL-234 asks for already exists in-tree but is unreachable**.

**LENS DECLARATION (DL-140):** this is the **Opus FALLBACK** falsification persona, not Sol. If this unit is RISKY, the independent lens was NOT obtained.

Graphify-first: `graph_stats` (20432 nodes / 52601 edges) → `query_graph "reconcile_working_band ingest working band GDD session"` → `get_neighbors .reconcile_working_band()` (ambiguous, 4 matches — resolved by reading bytes).

---

## The measured claim: CONFIRMED, with a correction

VERIFIED. `crates/hylla-ingest/src/pipeline.rs:858-865` calls `reconcile_working_band` unconditionally *except* on a matching-checkpoint replay (`same_candidate_checkpoint.is_some()` → `Default::default()`). `crates/hylla-storage-libsql/src/reconcile.rs:367-374` (nodes) and `:380-387` (edges) are raw `DELETE` on pure band arithmetic, no liveness predicate. Both named tests executed green:

```
PASS hylla-ingest pipeline::tests::vectorless_eligible_reject_leaves_the_reconcile_write_already_executed
PASS hylla-ingest pipeline::tests::reingest_reconciles_stranded_working_band_rows
2 tests run: 2 passed, 358 skipped
```
(`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-ingest -E 'test(a) + test(b)'`)

Correction to the brief's line numbers: the tests are at `pipeline.rs:2357` and `:2725`; `:2415`/`:2807` are the asserting lines inside them.

---

## Q1 — is there any gate ordering ingest after GDD?

**PARTIAL, and the developer's framing is half-enforced by accident, not by design.**

**BLOCKING-1 · There is a real gate, but it is the WRONG predicate: dirty-tree, not session-liveness.**
`pipeline.rs:763-779` rejects `IngestError::DirtyTree` *before* the forward guard (`:826`) and *before* reconcile (`:858`) — zero mutation. All four production surfaces pass `allow_dirty: false` (`hylla-mcp/src/tools/ingest.rs:711`, `hylla-fe-api/src/api.rs:475`, `:2959`; only `hylla-cli` exposes `--allow-dirty`, `cmd/ingest.rs:297`). GDD writes real worktree bytes (`hylla-gdd/src/coordinator.rs:198` reads back the file it just committed through bage), so a file-backed session leaves a dirty tree and ingest refuses.

**That gate has at least three constructible holes** — each a live session with a CLEAN tree:
1. **Graph-only (mode-2) sessions.** `gdd.rs:4825-4853 session_has_working_graph_rows` exists precisely to recognise a `locator: None` working node or ANY working edge — no file leg, no disk delta. Clean tree → ingest admitted → reconcile deletes the live session.
2. **`update_metadata` on a located node.** `gdd.rs:4855-4870` documents "a graph change whose disk bytes never moved". Same outcome.
3. **THE DEVELOPER'S OWN "TEMP COMMIT".** Agent edits via GDD (tree dirty, working rows live) → someone runs plain `git commit -am wip` → tree now CLEAN, working rows STILL LIVE → ingest admitted → reconcile deletes the live band and reopens the committed originals.

**Discriminator between live and stranded: NONE, and it is structurally unreachable, not merely absent.**
VERIFIED at the *dependency* level, not by `rg`: `crates/hylla-ingest/Cargo.toml:12-20,38` and `crates/hylla-storage-libsql/Cargo.toml:12-13` declare **no `hylla-settings` edge**, direct or transitive. `rg -n "hylla_settings|gdd_session" crates/hylla-ingest/src crates/hylla-storage-libsql/src crates/hylla-storage/src` → zero output. Ingest *cannot compile* a read of `gdd_sessions`. In-corpus, a live band and stranded residue are byte-identical: `version_start >= SCALE AND % SCALE != 0`. `bands_ahead` (`reconcile.rs:263-297`) flags only bands *above* head — a live session at band N == head is not ahead.

And the only liveness-ish store is not liveness: `hylla-settings/src/session.rs:165-178` re-stamps `bound_at` **and** `generation` on every same-identity continuation. It records bind activity. No lease, no TTL, no pid, no heartbeat. (This re-derives DL-234's claim independently; VERIFIED.)

`GATE-BAND-AUTHORITY` (DL-234 RULED 3) is unbuilt: `rg -n "GATE-BAND-AUTHORITY|band_authority"` returns only `apply.rs`'s unrelated `reject_structural_working_band_authority` and two gdd test strings.

---

## Q2 — what does "settled/done" mean in the data model?

**MAJOR-2 · "Settled" is expressible but is a *derived conjunction* nobody computes, and no consumer reads it.**

The two components exist: (a) zero working rows for `(artifact_id, branch)` — computable, see BLOCKING-3; (b) clean tree — `hylla-ingest/src/git.rs:293-313 is_dirty`. `promote_working` (`hylla_gdd_commit`) is the only producer of the settled state: it deletes working residue inside the promote txn and commits the git tree. But **no downstream consumer reads a "settled" signal** — ingest reads only `is_dirty`, and the reconcile call at `pipeline.rs:858` proceeds regardless of (a).

---

## Q3 — the temp-commit path. **This is the sharpest finding, and it is NOT the ordinal.**

**REFUTED, the brief's hypothesis.** A rebase does **not** strand the ordinal mapping via the forward guard, because the snapshot is *not* the ordinal: `hylla-cli/src/cmd/ingest.rs:256` mints `next_committed_snapshot` (ingest count). The ordinal lands in `snapshot_versions.version` under a `GitOrdinal` scheme tag (`hylla-ingest/src/git.rs:7-17,60-69`). Ingest resolves **HEAD only** (`head_provenance`, `cmd/ingest.rs:494`) — it never accepts an arbitrary rev, so "ingest an arbitrary commit" is not a reachable shape.

**BLOCKING-4 · What a rebase actually breaks is `hylla_gdd_commit`, permanently, until a fresh ingest.**
`crates/hylla-mcp/src/tools/gdd.rs:5414-5422`:
```rust
if !reuse
    && !mapping.recorded_hashes.is_empty()
    && let Some(parent_id) = parent
{
    let ph = parent_id.to_string();
    if !mapping.recorded_hashes.contains(&ph) {
        return Err(GddToolError::UnmappedGitHead { head: ph });
    }
}
```
Counterexample, concrete: artifact has ≥1 recorded hash. Developer makes the "temporary commit destined for remote" C1, ingests (C1 recorded). Later `git rebase`/`--amend` rewrites C1 → C1'. HEAD is now C1', absent from `recorded_hashes`. **Every subsequent `hylla_gdd_commit` fails loud `UnmappedGitHead`** — correct fail-loud behaviour, but the only recovery is another full ingest, which is exactly the operation the developer wants to reserve for settled work. The ordering rule becomes circular: you cannot GDD until you ingest, and you should not ingest until GDD is done.

**MAJOR-5 · Rebase also leaves the mapping asserting provenance for GC'd objects, and silently duplicates release identity.**
`snapshot_versions` has a UNIQUE index on `(artifact_id, branch, git_hash)` only (`schema.rs:150-151`) — **no uniqueness on `version`**. Rebasing preserves first-parent depth, so C1 and C1' both yield ordinal 42 at *different* snapshots. Two rows now claim the same `GitOrdinal` release identity 42; `as_of git_hash:<C1>` still resolves to the old snapshot for a commit that no longer exists in the object store. Nothing validates hash reachability at record time (`mapping.rs:142-186` stores the string). Only the same-hash-different-snapshot case is rejected (`DuplicateGitHash`, `mapping.rs:242-251`) — the *different-hash-same-ordinal* case is admitted silently. SUSPECTED for the query-side impact: I did not execute a version-range query over duplicate ordinals; the schema absence is VERIFIED.

---

## Q4 — does branch isolation fix it? **REFUTED — the brief has this backwards, and the mechanism already ships.**

**`reconcile_working_band` is BRANCH-scoped, not artifact-scoped.** VERIFIED from the SQL: `reconcile.rs:224` binds `let (scope_kind, artifact_id, branch) = scope_columns(&scope)`; `scope_columns` returns `("artifact", r.artifact_id, r.branch)` (`hylla-storage-libsql/src/lib.rs:1378-1383`); every predicate is `scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3` (`:369-372`, `:382-386`, and the band-ahead/reopen SQL at `:267-291`, `:167-181`).

**So branch isolation DOES fix the collision** — an ingest of `(A, main)` cannot touch working rows on `(A, shadow/<uuid>)`. And the isolation primitive already exists: `hylla-mcp/src/tools/shadow.rs:10-20` mints `ArtifactRef{artifact_id, branch: "shadow/<uuid>"}` as a real sibling branch with branch-qualified node ids.

**MAJOR-6 · But it is opt-in and the default GDD session runs on the live branch**, so isolation buys nothing unless a policy routes sessions onto shadow branches. Also note DL-234's independent hazard survives isolation: `hylla_shadow_merge` advances committed HEAD on the *live* branch, which can render a live band unpromotable (`promote.rs:139-160`).

---

## Q5 — what breaks if ingest REFUSES on any working row?

**BLOCKING-3 · The refusal DL-234 mandates ALREADY EXISTS in-tree and is unreachable only because reconcile deletes first.**
`crates/hylla-storage-libsql/src/ingest_checkpoint.rs:181-187`:
```rust
let working_rows = working_row_count(&tx, &request.artifact).await?;
if working_rows != 0 {
    return Err(LibsqlError::IngestWorkingStateDrift {
        artifact: request.artifact,
        rows: working_rows,
    });
}
```
`working_row_count` (`:775-805`) is scoped `artifact_id = ?1 AND branch = ?2`, covers **both** endpoints (`version_start` OR `version_end` off a SCALE boundary) and **both tables** — strictly wider than reconcile's delete predicate, which only tests `version_start`. It runs in-txn before `write_prevalidated_batch` (`:191`), zero mutation.

**So the DL-234 RULED-1 repair is small:** delete the `reconcile_working_band` call at `pipeline.rs:858-865` and hoist that same predicate to the pre-walk position reconcile occupies today, so the operator gets the refusal before the walk/provider spend rather than after. The `WHAT A USER MUST OBSERVE` clause-2 DTO is the genuinely new work; the *predicate* is not.

**Tests that go red — VERIFIED by reading assertions, executed for the first two:**
- `hylla-ingest/src/pipeline.rs:2357 reingest_reconciles_stranded_working_band_rows` — asserts `working_rows_removed == 1`, `committed_rows_reopened == 1`. RED.
- `hylla-ingest/src/pipeline.rs:2725 vectorless_eligible_reject_leaves_the_reconcile_write_already_executed` — asserts `stranded_working_rows == 0` after a *rejected* ingest, i.e. it explicitly locks "reconcile swept the residue before eligibility was knowable". RED, and this one is the honest statement of the defect: the test's own name ratifies destroying rows for an ingest that then failed.

SUSPECTED (not executed): `hylla-cli/src/report.rs:655 dirty_ingest_human_line_surfaces_reconcile_removals` and `hylla-mcp/src/tools/ingest.rs:880 ingest_output_carries_the_reconcile_report` construct `ReconcileReport` literals and would survive a call-site-only change; the 32 `reconcile.rs` unit tests and `hylla-test-support/src/contract.rs:4694` also survive if the port fn is retained for the explicit-override path DL-234 RULED-2 requires.

**Is refusing too blunt? NO — with one caveat.** It is *less* blunt than today, because `working_row_count` refuses on a state today's reconcile silently destroys. The caveat: refusal makes stranded residue from a crashed session a **hard ingest blocker** until an explicit `hylla_gdd_abandon` runs (`reconcile.rs:444 abandon_working_band` already ships as the caller-initiated counterpart). That is the correct trade — a human decides — but it must be documented, or a crashed agent bricks the artifact's ingest path.

---

## On the developer's framing

**Incomplete in two ways, both evidenced.**

1. **"Ingest on settled work" is not currently enforceable** — the only in-model discriminator is `is_dirty`, which is a *proxy* for GDD state and has three constructible holes (BLOCKING-1). A genuine discriminator needs either a corpus-side working-row check (which already exists, BLOCKING-3) or a settings-side liveness signal that does not exist and cannot be reached from `hylla-ingest` without a new crate edge.

2. **The "temporary commit destined for remote" is the *most* dangerous variant of the workflow, not the safe one** — it is the exact input that (a) launders a live GDD session past the dirty-tree gate into reconcile's delete (BLOCKING-1 hole 3), and (b) if later rebased, hard-bricks `hylla_gdd_commit` with `UnmappedGitHead` until another ingest runs (BLOCKING-4). Recommend the framing be tightened to: *ingest runs on a commit that is FINAL for that artifact/branch* — a rewritable temp commit is not settled work in this data model, whatever its git status says.

3. **Branch isolation is a better answer than the framing assumes** and is already half-built (`shadow/<uuid>`, MAJOR-6). Routing GDD sessions onto a shadow branch by default makes the ordering rule unnecessary for the collision case, because reconcile physically cannot reach another branch's rows (Q4, VERIFIED).

---

**VERIFIED vs SUSPECTED:** VERIFIED = BLOCKING-1 (bytes + call-site order), BLOCKING-3 (bytes), BLOCKING-4 (bytes), MAJOR-2, MAJOR-5 schema half, MAJOR-6, Q4 branch-scoping, the two executed tests, the `hylla-settings` dependency absence (compile-level, not `rg`). SUSPECTED = MAJOR-5 query-side ambiguity impact, the non-executed red-test list.

**No writes performed. No `cd`, no `cat`/`head`/`sed -n`, no `python3 -c`. No shell-I/O directive was received this session.**

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-ingest/src/pipeline.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/reconcile.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/ingest_checkpoint.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/gdd.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/shadow.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-ingest/src/git.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/session.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/schema.rs`
