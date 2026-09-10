**VERDICT: REFUTED — 1 BLOCKING, 4 MAJOR, 2 MINOR**

**OPUS FALLBACK LENS, NOT THE SANCTIONED ONE (DL-140).** codex/Sol exhausted until 2026-09-14. Both graded children (`DG-AUDITKEY-SCHEMA`, `DG-AUDITKEY-WRITER`) are `risky: true`; their build-QA falsification MUST go to Sol, not to this family. Graphify called (`graph_stats`: 21130 nodes / 54358 edges; `query_graph` on the audit/RunMeta subgraph). No shell-I/O / auto-mode directive was received this session — reporting its absence as required. No files written.

---

## BLOCKING

**B1 — the successor DROPPED an inherited cross-cascade HARD STOP, and the collision is live at HEAD.**

`DG-AUDITKEY.json:34` (v1, the node this plan supersedes) recorded: *"do not schedule any droplet cut from this node while a cascade-39 harness or audit node is in flight"*, explicitly because `node.py` refuses a cross-cascade `blocked_by` so it can never be an edge. `DG-AUDITKEY-v2.json`, `DG-AUDITKEY-SCHEMA.json` and `DG-AUDITKEY-WRITER.json` carry it **nowhere**: `comments: []`, `unknowns: []`, `context_blocks: []` on all three.

Re-derived at HEAD — four PENDING cascade-39 droplets own `crates/hylla-harness/src/workflow.rs`, which is in **both** children's `paths`:

- `docs/cascades/39-2026-09-08-harness-declaration/HD-A-AUD.json:16-18` — pending
- `.../HD-A-C.json` — pending
- `.../HD-B2.json` — pending
- `.../HD-W-SPLIT.json` — pending

And a fifth, in a *third* cascade, owns `crates/hylla-mcp/src/tools/audit.rs` (in `DG-AUDITKEY-SCHEMA.paths`):

- `docs/cascades/32-2026-09-06-remediation/RM-F3.json` — pending

Failure scenario, concrete: orchestrator reads `DG-AUDITKEY-v2`, sees only in-cascade blockers, dispatches `DG-AUDITKEY-SCHEMA`; `HD-A-AUD` is simultaneously in flight editing the `RunMeta` construction at `crates/hylla-harness/src/workflow.rs:443-460` (its own acceptance is about `applied_deny_json` in that same struct literal). Two builders, one file, one struct literal → lost update. HYLLA §5 names "two droplets touching the same file" as a legitimate serializer; the plan has silently discarded it. In-cascade the plan is correct (`SCHEMA` → `WRITER` serialized by `blocked_by`); it is the cross-cascade half that is gone.

Repair: a comment on `DG-AUDITKEY-v2` naming those five records and the STOP condition, since the edge is inexpressible.

---

## MAJOR

**M2 — MCP wire is in `paths` but in no acceptance clause; the drift guard is a syntax recogniser, not a propagation oracle.**

`crates/hylla-mcp/src/tools/audit.rs:93-131` destructures `RunMeta` deliberately so a new field "fails THIS build (missing binding) instead of being silently dropped from the wire DTO". It forces a **binding**, never a **propagation**. Evading spelling that stays green:

```rust
let RunMeta { run_id, /* … */ applied_deny_json, workflow_run_id: _ } = r;
```

Compiles. `cargo nextest -p hylla-mcp` green. `DG-AUDITKEY-SCHEMA`'s clause names only `AuditDb` roundtrip + query — green. `DG-AUDITKEY-WRITER`'s clause names an "audit-only reader" — green. Both children close and `hylla_audit_query_workflow` output carries no `workflow_run_id`. `validation_plan[0]`'s "MCP audit projection checks" is a DUTY, not an observable. Either add a clause naming the wire result row (driven over the real binary per the stdio instrument rule, cf. `crates/hylla-cli/tests/serve_audit_wired.rs`), or remove `crates/hylla-mcp/src/tools/audit.rs` from `paths`.

**M3 — after both children land, per-workflow-run query still has NO wire surface, and nobody owns it.**

`crates/hylla-mcp/src/registry.rs:203-219` = `hylla_audit_query_{workflow,agent,run}`. `hylla_audit_query_run` takes the **child** audit run id (`tools/audit.rs:199,218`), and `AuditQueryWorkflowParams` (`:181-188`) takes the **definition** id. So "which agent runs did THIS workflow run cause?" becomes answerable in-process from `AuditDb` and remains unanswerable over MCP — which is the surface HYLLA §5's honesty check actually uses. The segment objective ("the audit database alone must distinguish concurrent runs of one definition") is satisfied at the crate seam only. State the limit on the segment or cut a third droplet.

**M4 — `DG-AUDITKEY-SCHEMA`'s single acceptance string carries two oracles.**

"roundtrip distinct workflow_run_id values exactly" (storage column, write-then-read by `run_id`) and "query only the requested workflow run through a fresh AuditDb handle" (a NEW public query projection, filtering by a different key) are different seams with different falsifiers. The remaining parts — legacy/standalone `None`, PK unchanged, migration repeatable — are genuine GUARDS and are fine. DL-241 splits on the second oracle, not on a count.

**M5 — `sizing` is 0/0/0/0 on both RISKY droplets, against this cascade's own convention.**

`DG-7.json:80` carries `prod_loc: 150` and per-clause sizing; both AUDITKEY children carry zeros, so plan-QA has nothing to re-derive and no reviewability argument exists on record. **Re-derived by me, reported as telemetry and NOT as a veto (DL-241):** `DG-AUDITKEY-SCHEMA` needs `DDL_V6` + a `v6_column_present` guard + a `migrate` arm + `SCHEMA_VERSION` bump (`crates/hylla-audit/src/migrate.rs:23,236-243,290-300`), the field (`model.rs:27-65`), `RUN_SELECT` (`lib.rs:963`), `run_from_row`'s positional `row.get(13)` (`lib.rs:1352-1369`), two INSERT sites (`lib.rs:175`, `lib.rs:1203`), `running_meta` (`lib.rs:972`), a new query fn + params, the DTO (`mcp/tools/audit.rs:62,100`), plus two harness construction sites (`workflow.rs:443`, `promote.rs:508`) ≈ **80-120 prod LOC over 6 files / 3 crates**. Reviewable as one droplet; the defect is the missing number, not its size.

---

## MINOR

**m6** — `DG-AUDITKEY-v2.json:36` `require_children_complete: false` contradicts its own `acceptance[2]` ("Both child QA pairs must actually pass before this segment closes"). `blocked_by` carries it de facto; the field that mechanically enforces it is off.

**m7 — OWED NON-WRITABLE FIELD EDIT (orchestrator applies).** `docs/cascades/38-2026-09-08-dogfood-assembly/DG-AUDITKEY.json` has no `superseded_by`. It should be set to `DG-AUDITKEY-v2`. Its `comments[1]` still records a WRONG owner (HD-AU2), corrected only three comments later at `:61` — a scheduler reading v1 top-down finds a false owner and no pointer to the successor.

---

## WHAT I TRIED AND COULD NOT BREAK (VERIFIED, not suspected)

- **WRITER's premise holds end to end, byte-verified:** `AdmissionRecord.workflow_run_id` → `RunAdmission::run_id` (`crates/hylla-runtime/src/lib.rs:169-172`) → `ctx.run_id` → `AgentSpawnRequest.run_id` (`crates/hylla-workflow/src/engine.rs:1318-1319`, decl `:321-323`) → **dropped** at `crates/hylla-harness/src/workflow.rs:443-460`, which writes the fresh child UUID as the durable identity. `rg -c 'req\.run_id' crates/hylla-harness` → no match, exit 1. "No origin or engine change is needed" is TRUE.
- **Migration precedent is exact:** `DDL_V5` + `V5_COLUMN_PRESENT` (`migrate.rs:221-243`) is already the replay-safe nullable-`ADD COLUMN` pattern, with the NULL-vs-empty honesty argument written out. SCHEMA's "repeatable and preserves prior rows" is satisfiable without a table rebuild.
- **No missed construction site.** `rg -n "RunMeta *\{" -l --no-ignore` → `hylla-audit/src/model.rs`, `hylla-audit/src/lib.rs`, `hylla-mcp/src/tools/audit.rs`, `hylla-harness/src/workflow.rs`, `hylla-harness/src/promote.rs` — **all five are inside `DG-AUDITKEY-SCHEMA.paths`**. I hunted specifically for one outside; there is none.
- **No serde legacy hazard.** `RunMeta` derives `Deserialize` but is never deserialized from a persisted artifact — the rundir transcript is an event stream and `AuditDb::promote` takes `&RunMeta` (`lib.rs:443-445`). No `#[serde(default)]` is owed, so the absence of that clause is not a gap.
- **`start_live_run`/`running_meta` (`lib.rs:154,972`) has zero production callers** outside `hylla-audit`'s own tests, so "live-path attribution never gets the id" is a real but INERT gap, not a finding against this plan.
- **WRITER's oracle is non-tautological** ("Expected workflow-run IDs come from admission, not returned audit rows") and both named mutations (`None`, definition id) discriminate the clause rather than merely proving responsiveness.
- **`WRITER.blocked_by` on the DG-7 QA pair is a correct, named serializer** — `DG-7.json:27` owns `crates/hylla-runtime/tests/production_compose.rs`, WRITER's second path.
- **The motivating gap is stated verbatim in the tree already** at `crates/hylla-runtime/tests/production_compose.rs:314-320`, and that suite is not env-gated, so WRITER's oracle runs in the reported tier rather than skipping.

No cargo run: this is a plan node with no code change to measure.
