OPUS LENS — sanctioned cross-family pairing: builder was gpt-5.6-sol, so Opus is the independent falsification lens here per HYLLA.md §5 (DL-318). Not a fallback.

**VERDICT: REFUTED · 1 BLOCKING · 3 MAJOR · 1 MINOR** — node `EV-2-CORRELATION-build-qa-falsification`, target `EV-2-CORRELATION`, commit `4badfb21`.

**Graphify-first:** `graph_stats` (21271/54470/970), `query_graph "promote_working embedding correlation node window scope artifact_id"` → located `promote_sweep_verification_uses_the_embeddings_own_scope_node()` at `crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:678` and the sweep in `crates/hylla-storage-libsql/src/vector.rs`. Then real bytes.

**Shell-I/O directive: NONE RECEIVED this session.** All file reads via `Read`, all searches via `rg`. No writes anywhere; nothing under `docs/`.

---

### The claim I was told to attack SURVIVES

*"A distinct ID could not expose this."* — **UPHELD, verified by construction.**
`open_embeddings_without_live_node` (`vector.rs:881-901`) keeps `n.node_id = e.node_id` in the `NOT EXISTS`; the 15-comparison sweep only neutralises the three SCOPE columns. Widening on a scope column can therefore only ever match rows that already share `node_id`. A survivor whose id exists in no other scope stays uncovered under any scope-column tautology → still refused → still green. So the shared-id-in-two-scopes construction is NECESSARY, exactly as the builder states in `docs/evidence/EV_2_CORRELATION_BUILD.md:5`. I tried to build a distinct-id counterexample and could not: any construction that hides the survivor must place an open `nodes` row with the SAME `node_id` in the widened scope.

The artifact-axis discrimination is also sound on the bytes: at candidate time `verification-probe`'s embedding is closed (`e.version_end IS NULL` excludes it), the trigger reopens it only from the target's retirement UPDATE, and the verification read is the sole observer. With `n.artifact_id = e.artifact_id` neutralised, the s2 twin (open, `version_start = 2000000 <= e.version_start`) satisfies the subquery → `Ok` → assertion at `:798` fails. Matches the builder's captured red.

---

### BLOCKING-1 — the fixture closes 1 of 3 verification-correlation comparisons; acceptance clause 1's headline is false as delivered

Acceptance clause 1 headline: *"NEUTRALISING **A SCOPE COLUMN** IN EITHER EMBEDDING-TO-NODE CORRELATION GROUP TURNS THE FIXTURE RED."* That is a UNIVERSAL over the three scope columns. The stated ORACLE sentence then enumerates ONE (`artifact_id`). Tier-3 ENUMERATES. I exceed it by one input:

- **Counterexample A (`branch` tautology in the verification correlation).** Rewrite `n.branch = e.branch` → `n.branch = n.branch` at `vector.rs:897`. Survivor `e` = reopened `verification-probe` in `sweep-verify-a@main/artifact`. Subquery now seeks any open `nodes` row with `scope_kind='artifact'`, `artifact_id='github.com/hylla-io/sweep-verify-a'`, `node_id='…/verification-probe'`, any branch. The fixture creates exactly one such row and `seed_orphan_close` (`:733`) closed it; the only twin is in a DIFFERENT ARTIFACT (`sweep-verify-b`, `:712-732`). `NOT EXISTS` still true → survivor found → `CasDrift` → `promote.is_err()` at `:798` still true → **test GREEN, defect undetected.**
- **Counterexample B (`scope_kind` tautology).** Same shape at `vector.rs:895`. Requires an open twin at another `scope_kind` on coordinates `(sweep-verify-a, main)`. The fixture has none — the corpus rows the sibling test uses carry `artifact_id=''`. → **GREEN, undetected.**

Contrast the CANDIDATE correlation fixture (`:507-663`), which deliberately builds twins on **all three** axes (`t2` artifact, `t3` branch, `t4` scope_kind, `:553-594`). The verification fixture builds **one**. The asymmetry is undisclosed.

**Absence of any other catching test — searched, not assumed.** `rg -n "open_embeddings_without_live_node" crates/` → one definition, one doc reference, one caller (`vector.rs:1005`), so the verification correlation is reachable only through `sweep_orphan_embedding_windows`. A test can only catch a widening if it currently expects the verification refusal AND has a same-id open node in the widened scope. `rg -n "relocate_node" crates/hylla-storage-libsql/` → cross-scope shared identities exist in exactly two tests, both in this file; the candidate test's promotion SUCCEEDS, so it never reaches the survivor refusal. `rg -n "still lack a live node" crates/` → one hit, the production string; no test asserts on it. **Zero tests in the workspace grade verification-correlation `branch` or `scope_kind`.**

Severity, stated honestly both ways: read against clause 1's narrow ORACLE sentence, the droplet is satisfied and this is MAJOR. Read against clause 1's headline and clause 3 ("must not trade one blind spot for another"), it is a claim the codebase does not support in the SAME defect class the droplet exists to close — DL-316 BLOCKING. I grade BLOCKING; the orchestrator holds the ruling.
**Status: VERIFIED BY CONSTRUCTION (SQL + the exact fixture rows read at `:692-770`), SUSPECTED as to execution** — this persona is read-only and cannot mutate `vector.rs`; an executed mutation needs Sol.
**Repair (cheap, additive):** two more `relocate_node` twins in the verification fixture — one at `sweep-verify-a@draft`, one at `Scope::Corpus` relocated onto `(sweep-verify-a, main)` — mirroring `:553-594`. Twins in other scopes cannot affect the unmutated result, since both queries filter `e` to the caller triple and the subquery matches scope exactly.

---

### MAJOR-1 — module docstring states an unqualified coverage claim it does not meet
`promote_sweep_scope.rs:4-9`: *"The other two grade the candidate and verification queries' embedding-to-node CORRELATIONS: the comparisons deciding WHICH scope's node window bounds an embedding."* Plural, no stated limit, while the verification fixture grades 1 of 3. The per-test docstring at `:673` is honest ("Losing `artifact_id` from that correlation…"); the header is not. HYLLA §8: a docstring contradicting the implementation is MAJOR. A false-but-true-sounding coverage sentence stops the next reader's search — it is why this survived a round.

### MAJOR-2 — the new test's oracle does not pin WHICH query refused
`:798` asserts only `promote.is_err()`. It does not discriminate `LibsqlError` variant or the `"… still lack a live node after the sweep"` detail (`vector.rs:1010`). Today the refusal provably comes from the verification read; but any future change that makes the candidate query refuse this construction first would retire the verification grading **silently while staying green**. The rollback assertions at `:803-812` constrain state, not provenance. Pin the detail substring or the variant.

### MAJOR-3 — record shape (does not hold the seal, per DL-316)
`EV-2-CORRELATION.json` and the twin both carry `sizing` all-zero. Re-derived: `git show --stat 4badfb21` = 1 file, **+187 / −7**, entirely under `tests/` → `prod_loc 0`, `prod_files 0`, `prod_symbols 0`, `test_loc 187`. Twin also has empty `paths`, `unknowns`, `seams`, `context_blocks`. OWED, orchestrator-applied.

### MINOR — stale baseline in `validation_plan`
`EV-2-CORRELATION.json:36` records "BASELINE: 411 run / 411 passed". Re-derived today, `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-storage-libsql --no-fail-fast`: **`Summary [2.756s] 446 tests run: 446 passed, 0 skipped`**, including `promote_sweep_verification_uses_the_embeddings_own_scope_node` and `promote_sweep_bounds_each_embedding_by_its_own_scope_node`. Builder self-reported this. Never a refutation on a count (DL-241).

---

### What HELD
- **Clause 4 GUARD — VERIFIED.** `git diff HEAD --stat -- crates/hylla-storage-libsql/src` empty; `git status --short crates/hylla-storage-libsql` empty; `4badfb21` touches only the test file. **Probe-blob anchors NOT verifiable by me** — `docs/HANDOFF.md:704-707` states the authoritative ids live outside this repo and that the in-tree copies buy nothing; I rely on the empty src diff as the proxy and label the anchor half UNVERIFIED.
- **Clause 3 — structurally intact.** The 7 deletions are the module header only; the caller-scope fixture body (`:~300-505`) is byte-unchanged and runs on its own tempdir/DB, so the new trigger cannot leak into it. The three axis assertions at `:494-503` remain distinct. Their mutation-redness is builder-executed, not re-executed here (SUSPECTED).
- **Clause 2 — met.** Construction stated at `:665-676` and derivable from the rows; discrimination argument holds under my attack (above).
- No `#[ignore]`, no assertion-free test, no substring oracle, no expectation derived from the value under test, no fabricated path or symbol. `seed_embedding_close` (`:275-301`) asserts exactly one row closed, so a silently-empty seed cannot fake the setup. Trigger is non-recursive (fires only NULL→NOT NULL; the reopen writes NULL).

**One oracle, one axis:** all findings are the single "a scope comparison is ungraded / misdescribed" axis over this fixture. No split warranted.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/vector.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/EV_2_CORRELATION_BUILD.md`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/29-2026-09-01-endpoint-validity/EV-2-CORRELATION.json`.
