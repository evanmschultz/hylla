OPUS LENS — sanctioned cross-family pairing: builder was gpt-5.6-sol, so Opus is the independent falsification lens here per HYLLA.md §5 (DL-318). Not a fallback.

**VERDICT: SURVIVES · 0 BLOCKING · 3 MAJOR · 2 MINOR** — node `EV-2-CORRELATION-build-qa-falsification-r2`, target `EV-2-CORRELATION`, repair commit `543b930a`.

**Graphify-first:** `graph_stats` (21309/54498/947 · 98% EXTRACTED), `query_graph "sweep_orphan_embedding_windows promote_working embedding scope correlation"` → `sweep_orphan_embedding_windows()` `crates/hylla-storage-libsql/src/vector.rs:938`, `promote_sweep_verification_uses_the_embeddings_own_scope_node()` `tests/promote_sweep_scope.rs:680`, `promote_sweep_bounds_each_embedding_by_its_own_scope_node()` `:527`. Then real bytes.

**Shell-I/O directive: NONE RECEIVED this session.** All reads via `Read`, all searches via `rg`. No writes anywhere; nothing under `docs/`; no `node.py`. One Bash call was denied by `subagent_gate.py` (`git hash-object`, bundled with an `ls`) — I did not work around it; I re-derived the probe anchors from `git ls-files -s`, which is allowed.

---

### Re-derived measurements (never a refutation on a count — DL-241)

- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-storage-libsql --no-fail-fast` → **`446 tests run: 446 passed, 0 skipped`**. Matches the builder.
- `cargo clippy -p hylla-storage-libsql --all-targets --all-features -- -D warnings` → clean.
- `git show --stat 543b930a` → 1 file, **+68 / −11**, entirely under `tests/`. Cumulative droplet test_loc = 187 + 68 = **255**; record still carries 187.
- Clause 4 GUARD **VERIFIED**: `git diff --stat HEAD -- crates/hylla-storage-libsql/src` empty; `git status --short` shows no storage file. Probe anchors match `git ls-files -s`: `probe_deleted_node_vector_leak.rs` = `f1018ede99508abc98dee435b558fe92a3cbeee5`, `probe_control_evict_retires_embedding.rs` = `98e6054362a0830adec18631e7acc7f867ae52f3` — both the builder's cited hashes. (Round 1 could not verify this half; it is verified now.)
- Unrelated dirty files: `.claude/skills/cascade/node.py`, `node_test.py`, `app/tests/e2e/settled-summary.spec.ts`. None in this crate, no red in this crate → **not** BLOCKED-by-sibling.

---

### Round one's BLOCKING is genuinely CLOSED — and not by enumerating one axis wider

I attacked the repair on the three questions you posed.

**Is the universal now RANGED?** Over the scope-column universe, **yes, exhaustively — 3 of 3, and each twin is UNIQUELY matching under its own neutralisation.** Re-derived from `vector.rs:893-901` against the fixture rows at `tests/promote_sweep_scope.rs:714-783`:

| neutralised conjunct | rows satisfying the widened `NOT EXISTS` subquery |
|---|---|
| `n.artifact_id = e.artifact_id` (`:896`) | s2 `(artifact, sweep-verify-b, main)` ONLY — s3 fails `branch`, s4 fails `scope_kind` |
| `n.branch = e.branch` (`:897`) | s3 `(artifact, sweep-verify-a, draft)` ONLY — s2 fails `artifact_id`, s4 fails `scope_kind` |
| `n.scope_kind = e.scope_kind` (`:895`) | s4 `(corpus, sweep-verify-a, main)` ONLY — s2 fails `artifact_id`, s3 fails `branch` |

No twin is reachable except through the column it exists to isolate, so no cell can go red on another cell's row. That is a range over a closed set, not a wider list.

**Does the relocated corpus twin actually create the match?** **VERIFIED, and it is the only row that can.** `relocate_node(s4_born → s4_cols, verification_probe.id)` at `:776-783` moves the corpus row onto `(corpus, sweep-verify-a, main)` carrying the shared id; `open_node_rows(s4_cols, …) == 1` is asserted pre-promotion at `:812-822`; the promotion closes windows in the `artifact`-kind triple only, so it is still open at verification; `version_start = 2000000 <= e.version_start = 2000000`. Corroborated by execution rather than reasoning alone: the builder's captured `scope_kind` red shows `promote=Ok(PromoteReport{…})`, i.e. the subquery DID find a match, and s2/s4 are the only candidates — s2 is excluded by the surviving `artifact_id` conjunct. Not passing for an unrelated reason. Note also that the panic line the builder pasted, `promote_sweep_scope.rs:855`, is byte-identical to `assert!(promote.is_err(), …)` at HEAD — the captured output is consistent with the shipped file, not fabricated.

**"A distinct node_id could never create that match" — VERIFIED.** `n.node_id = e.node_id` (`vector.rs:898`; candidate join `:801`) survives every prescribed mutation, so no row with a different id can satisfy either correlation whichever scope column is tautologised. The claim is true. It is also, exactly, why MAJOR-1 below exists.

Also verified: clause 3 holds structurally — `git show 543b930a` touches ONLY the verification test's docstring and body; the caller-scope fixture (`:~300-505`, three axis assertions at `:494-503`) and the candidate fixture (`:507-663`) are byte-unchanged, and each fixture runs on its own tempdir DB so the new trigger cannot leak. Clause 2 met at `:665-678`. Round 1's MAJOR-1 (module docstring `:3-9` claiming unqualified correlation coverage) is now **TRUE as written** — the sentence scopes itself to "WHICH scope's node window", and all three scope columns now grade. Closed.

---

### MAJOR-1 (NEW) — a FOURTH neutralisation the new twins still miss: the `node_id` conjunct

**Counterexample.** Rewrite `n.node_id = e.node_id` → `n.node_id = n.node_id` at `vector.rs:898` (verification correlation only). Trace against the repaired fixture: the reopened `verification-probe` embedding sits in `(artifact, sweep-verify-a, main)`; the widened subquery now seeks ANY open `nodes` row in that triple with `version_start <= 2000000`. The triple holds exactly two identities — `target`, closed by the promotion re-stamp at `3000000`, and `verification-probe`, closed by `seed_orphan_close` at `2000001` (`:784`). `n.version_end IS NULL` excludes both → `NOT EXISTS` still true → survivor → `CasDrift` → `promote.is_err()` at `:855` still true → **GREEN, defect undetected.**

**Why it matters and is the same class.** With that conjunct neutralised, an embedding counts as covered by any live node in its scope. The candidate query is the other net, but this fixture's entire construction is a row the candidate query CANNOT see (post-candidate trigger reopen, `:790-804`) — so in precisely the scenario the droplet exists to grade, the vector leaks and answers at HEAD, and nothing reddens.

**Absence searched, not assumed.** `rg -n "open_embeddings_without_live_node" crates/` → 1 def, 1 doc ref, 1 caller (`vector.rs:1005`) — reachable only through the sweep. `rg -ln "relocate_node" crates/` → one file. `rg -n "CREATE TRIGGER" crates/hylla-storage-libsql/tests/` → **one hit**, `:791` — the post-candidate-survivor construction exists in exactly one test in the workspace. `rg -n "still lack a live node" crates/` → the production string only; no test asserts on it. **Zero tests grade the verification correlation's `node_id` conjunct.**

**Status: VERIFIED BY CONSTRUCTION (SQL + the exact fixture rows), SUSPECTED as to execution** — this persona is read-only and cannot mutate `vector.rs`; an executed cell needs Sol.

**Severity, both readings stated.** Against acceptance clause 1 as written — *"NEUTRALISING **A SCOPE COLUMN**"* — and against the objective's own universe (*"five groups, fifteen comparisons"* = 5 × 3 scope columns), `node_id` is OUT OF SCOPE and this is **MAJOR**, owed as follow-on. Against the droplet's TITLE (*"Grade the embedding-to-node correlation"*) it is in-class. I grade MAJOR and do **not** hold the seal: the code is correct today and clause 1's test can fail on every column clause 1 names. The orchestrator holds any escalation.

**Repair (cheap, additive):** give the verification fixture a second identity that is OPEN in `s1` with `version_start <= 2000000` — one more `located_node(&s1, …)` applied and left alone — so a `node_id`-neutralised subquery finds it and the refusal disappears.

### MAJOR-2 (CARRIED from round 1, NOT addressed by the repair) — the oracle does not pin WHICH query refused

`:855` asserts only `promote.is_err()`. It discriminates neither the `LibsqlError` variant nor the `"… still lack a live node after the sweep"` detail (`vector.rs:1010`). Today the refusal provably comes from the verification read (I traced it: candidates = target's embedding only → retired → trigger reopens probe's → survivor → `CasDrift`, and the `(1,1)/(1,0)` rollback assertions at `:860-869` corroborate). The rollback assertions constrain STATE, not PROVENANCE. Concrete way it goes silent: neutralise `n.node_id = e.node_id` in the **candidate** join (`:801`) instead — the s1 triple then yields two matching node windows for the target's embedding, `open_embedding_windows_with_bounding_node` raises the "lies inside more than one node window" `CasDrift` (`:829-838`), `promote.is_err()` is satisfied, `target_embeddings` rolls back to `(1,1)`, `verification_embeddings` to `(1,0)` — **all three assertions green, verification grading fully retired, test still passing.** Pin the detail substring or the variant. The repair added three twins to a fixture whose oracle still cannot say what refused.

### MAJOR-3 — executed proof covers 4 of the 6 cells clause 1's headline asserts; record sizing still stale

Clause 1's headline ranges over 2 groups × 3 columns = 6. Executed across both rounds: candidate/`artifact_id` and verification/`artifact_id` (round 1, `EV_2_CORRELATION_BUILD.md:20-40`), verification/`branch` and verification/`scope_kind` (round 2). **Never executed: candidate/`branch`, candidate/`scope_kind`.** Both are sound by construction — `t2/t3/t4` at `:553-594` are one-column twins and the duplicate-detection at `:828-838` is column-symmetric — so this is SUSPECTED-only and cheap to close with one Sol run. Clause 1's ORACLE sentence also still enumerates `n.artifact_id = e.artifact_id` alone, unamended after round 1; the fixture now exceeds its own oracle text. Record shape (DL-316, does not hold the seal): `EV-2-CORRELATION.json` `sizing.test_loc` = 187, re-derived **255**; the r2 twin carries all-zero `sizing`, empty `paths`, `crates`, `unknowns`, `seams`, `context_blocks`. OWED, orchestrator-applied.

### MINOR-1 — `n.version_start <= e.version_start` in the verification subquery (`vector.rs:900`) is ungraded

Deleting it changes nothing in this fixture: `n.version_end IS NULL` already excludes both s1 nodes, so the row is still a survivor and the test stays GREEN. `vector.rs:865-868` makes a positive claim for it — *"dropping it would pass any row whose identity is live at HEAD however stale the embedding's own generation"* — with, on my search, no test behind it. Grading it wants an embedding whose identity has an OPEN node that STARTS AFTER the embedding. Same search as MAJOR-1; SUSPECTED as to absence (I read the test names in `embedding_window_overlap.rs`, not every body).

### MINOR-2 — the three twins are hand-written, not derived from the production scope tuple

Exhaustive over today's closed set, but nothing ties the fixture to `scope_columns` (`lib.rs:1378-1383`). A fourth scope column would compile fine while the fixture silently graded three of four. Tier-2 in effect, tier-3 in mechanism. Observation, not a finding — a fourth scope column is a schema-wide event.

---

**ONE ORACLE:** every finding sits on the single axis *"a correlation comparison is ungraded, or the oracle cannot say which query refused"* over one fixture. No split warranted.

**What I genuinely tried and could not break:** a distinct-id counterexample (impossible — `node_id` survives every prescribed mutation); a twin that reddens the wrong cell (none — the isolation table above is exclusive); the corpus twin passing for an unrelated reason (it is the sole match, and the builder's `promote=Ok` red corroborates); a two-column simultaneous neutralisation (strictly widening → still red); a cross-column swap `n.artifact_id = e.branch` (narrows the match → over-refusal → still red, and loud in production); trigger recursion (fires only NULL→NOT NULL, the reopen writes NULL); twin contamination of the candidate query (both queries filter `e` to the caller triple and match scope exactly); a red file outside the node's paths (none in this crate).

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/vector.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/EV_2_REBUILD.md`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/29-2026-09-01-endpoint-validity/EV-2-CORRELATION.json`.
