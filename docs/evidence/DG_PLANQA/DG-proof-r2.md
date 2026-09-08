GRAPHIFY: `graph_stats` (20079 nodes) + `query_graph` run first. No writes anywhere; read-only git; all searches `rg`. No shell-I/O-preference / `cat`/`sed`/heredoc instruction was delivered this session — nothing to refuse. Did not touch `crates/hylla-runtime/src/lib.rs` (concurrent lens).

# VERDICT: SUPPORTED — 0 BLOCKING · 1 MAJOR (new) · 6 MINOR · 3 declared residuals. Not recorded (brief forbids `docs/` writes).

## Round-one findings, per finding

**B1 corpus seam → CLOSED by `DG-7`, verified constructible at bytes.**
- `AgentRoute.upstream: UpstreamCommand` is `pub` (`crates/hylla-harness/src/workflow.rs:110`); `resolve_route_table` returns `HashMap<String, AgentRoute>` (`crates/hylla-runtime/src/routes.rs:242-246`) into `lib.rs:252`, one step before `WorkflowAgentSpawner::new` at `:258` — so a runtime-layer prepend is expressible.
- Guard-2 is achievable, not merely asserted: mint (`workflow.rs:331`) AND drift verify (`:348`) both read the SAME in-memory `route.upstream`, and `verify_upstream_authority` re-materializes from it (`gate.rs:1128`) — a prepended `--config` does not red the drift check.
- `--config` is a clap global `Option<Utf8PathBuf>` (`crates/hylla-cli/src/cmd/mod.rs:47-52`); executed precedent `crates/hylla-cli/tests/scripted_agent_drain.rs:48`. `UPSTREAM_AUTHORITY_FLAGS` is six flags (`gate.rs:691-698`) and does not include `--config`, so DG-7's own refusal arm (clause 1 second half) is genuinely needed rather than duplicated.
- Ordering ✓: `DG-5.blocked_by = [DG-1b, DG-SEAL, DG-7]`, `DG-4.blocked_by = [DG-3, DG-5, DG-7]`. Enrichment cannot land before the binding.
- Coverage limit honestly stated (argv only; child-opens-it deferred to DG-4).

**B2 `DG-4` not blocked_by `DG-5` → CLOSED.** `DG-4.json:12-16`.

**B3 `DG-5` prerequisite prose-only → CLOSED at the strongest available instrument.** `status: "blocked"` (`DG-5.json:10`) plus a stop-trigger comment (`:45-47`). The justification checks out: `node.py cmd_block` dies on a blocker absent from the same directory (`.claude/skills/cascade/node.py:498`), so a cross-cascade edge is inexpressible. Second stop trigger is TRUE at bytes: `crates/hylla-runtime/src/routes.rs` is in `HD-A.paths` (`docs/cascades/39-.../HD-A.json:24`).

**MAJOR DG-6 paths → CLOSED.** All four verified: `packaging/` holds only `lagom/` (so `packaging/defaults/enrichment.toml` is correctly new); `cmd/config.rs:80` is `pub fn run` (sync); dispatch at `cmd/mod.rs:164`; `report.rs:24` enum with seven variants at `:27,29,31,33,35,37,40`. Fresh-DB precondition is load-bearing and true — `PROFILE_SEED_SQL` is `ON CONFLICT(name) DO NOTHING` (`crates/hylla-settings/src/harness.rs:521`).

**MAJOR DG-6 tier-2 guard → CLOSED by DELETION, not narrowing.** Replaced by the edit-and-reseed discriminator, which a hardcoding seeder fails. Correct call: the old clause was a tier-3 enumeration over an undefined population colliding with `crates/hylla-harness/src/defaults.rs` (unowned).

**MAJOR DG-3 MCP path with no oracle → CLOSED by `DG-3M`.** `paths = crates/hylla-mcp/src/tools/ingest.rs`, `validation_plan` = `-p hylla-mcp` (builds and runs that crate) + clippy + `--workspace --all-features` + `xtask doc-counts`. Premises verified: `IngestParams` at `ingest.rs:305`; `crates/hylla-mcp/Cargo.toml:12-30,48-49` carries no `hylla-runtime`/`hylla-harness` edge, so the structural refusal is true rather than stipulated.

**MAJOR compose_probe control → CLOSED by `DG-1d`, and the order is enforced.** Migrate is clauses 1-2; delete is clause 3 and reads "only after the two clauses above are green". Premise verified: `rg runs_by_workflow crates/hylla-runtime/tests/production_compose.rs` → **exit 1, zero hits**; the surviving control is at `compose_probe.rs:286-318` with `runs_by_workflow(WORKFLOW_ID, None)` at `:302`. Non-vacuity is covered (paired positive on the same read, clause 2) and loss is detectable (suite-count clause 4).

**Keystone `DG-1c` → CLOSED.** Verified: length-only check at `production_compose.rs:366-371`; forgeable handle `pub audit: AuditDb` at `crates/hylla-runtime/src/lib.rs:192`; `pub async fn promote` at `crates/hylla-audit/src/lib.rs:443`; digest computed over transcript bytes at `crates/hylla-harness/src/workflow.rs:430`; fixture `/bin/echo` at `production_compose.rs:104`. Falsifier 1 IS the lens's forgery stub, mandated RUN, with the reachability argument stated. False-guarantee prose verified present at exactly the three cited sites — `:5-7` ("assembly delegates to that, it cannot impersonate it"), `:304` ("the evidence assembly cannot write"), `:309-311` ("it exists only if the engine reached the spawner") — and clause 3 deletes all three. Stopping rule present and correctly distinguishes terminal from open tail.

**MINOR `DG-3←DG-2` unnamed serializer → CLOSED** (`DG-3.json:45-47`).

**UNOWNED DL-304 item 2 → DISPOSED, verified routed.** `HD-C.json:9` owns `crates/hylla-harness/src/workflow.rs:352-355` verbatim.

## What the repair introduced or left

1. **MAJOR (new) — the DEFAULT-config path refuses, and no clause names it.** `DG-7` clause 3 makes an absent corpus declaration a typed REFUSAL. But `--config` is OPTIONAL and its own doc says "Omit to use built-in defaults (optionally overridden by `HYLLA_`-prefixed environment variables)" (`cmd/mod.rs:49-52`), and there is no `--data-dir` global. So an operator who declared nothing has no path for `DG-4` to hand the composition, and `hylla ingest` in FULL mode refuses — while both droplets' tempdir-rooted tests pass, because a test always mints a config file. `DG-4`'s comment assumes "the config path it already resolved"; at bytes it may be `None`. The cascade's stated outcome (`DG.json:19`) is not reachable on the default install as planned. Needs one clause in `DG-7` or `DG-4` naming what the parent supplies when the operator declared nothing (materialize a config under the data dir, or refuse and SAY the flag is now required).
2. **MINOR — `DG.json:9` objective still carries the refuted premise verbatim** ("NO PRODUCTION BINARY … EVER CONSTRUCTS A workflow Engine"; "COMPLETE IN A TEST at compose_probe.rs"). Corrected only in a comment (`:45`). It additionally now cites a file `DG-1d` DELETES. OWED FIELD EDIT: replace the objective with the narrowed residual — *the assembly IS production (`crates/hylla-runtime/src/lib.rs:247,258,264`); NO BINARY REACHES IT*.
3. **MINOR — `DG-3.json:9` still says "six fields"**; seven at `crates/hylla-cli/src/cmd/ingest.rs:146,150,153,164,169,175,187`. Corrected only in the comment at `:52`.
4. **MINOR — `DG-3.sizing.prod_files: 2`** while `paths` now holds ONE production file after the MCP split. Stale telemetry, not a veto (DL-241).
5. **MINOR — `DG-6.blocked_by` includes `DG-3` with no comment naming it.** Same class round one flagged for `DG-3←DG-2`, which WAS named; the CLI-lane serializer onto `DG-6` was not. Reads as a dependency that does not exist.
6. **MINOR — falsifier mandate, PARTIALLY open.** `check_nodes.py` (rule at `:1694-1713`, matches `falsifier` AND `red|must fail|fails`) still advises on **`DG-2`, `DG-3`, `DG-4`, `DG-AUDITKEY`**. Substantively `DG-2/3/4` DO each name a mutation + state left + the observing assertion; what they lack is any "must be RUN and observed RED" mandate — unlike `DG-1c/1d/3M/6/7`, which all carry it. So: `DG-2`, `DG-3`, `DG-4` = wording gap, dispatcher-visible as RED. `DG-AUDITKEY` = DISPOSED (declared placeholder, `validation_plan` says decompose first, a builder must return BLOCKED).
7. **MINOR — `DG-4`'s new obligation lives only in a comment.** Its comment assigns it "the child `hylla serve` then OPENS it"; the `acceptance` array was not amended. Clause 2 (fresh-handle read from THE CORPUS) does serve it implicitly, so this is not a hole — but the comment says "state that explicitly in the acceptance" and nobody did.

## Declared residuals (accept, do not re-report)
- `DG-7` checker FAIL naming `crates/hylla-cli/src/cmd/serve.rs` — objective declares owner NOBODY on purpose; the checker matches path strings only. Orchestrator's call: accept, or widen the checker.
- `DG-1/1a/1b` seal-transitivity FAILs — declared at `DG.json:53-55`, honest (those landed before the seal existed).
- `DG-AUDITKEY` remains an unscoped recorded finding.

`check_nodes.py` on the directory: `nodes=24 qa_nodes=9 problems=4 advisories=12 · RESULT: RED` — all 4 FAILs are the declared residuals above.

**SUSPECTED, not VERIFIED:** I ran no cargo suite (read-only lane; `hylla-runtime` held by the concurrent falsification lens). Everything above is byte-verified record/source reading, not execution.

---

Identical hook output, second delivery. State unchanged; nothing new to act on, nothing regressed, no writes made by me in either directory.

VERDICT: **SUPPORTED** · node `DG-plan-qa-proof-r2` · 0 BLOCKING · 1 MAJOR · 6 MINOR · 3 declared residuals.

recorded: **NOT RECORDED** — brief forbids every write under `docs/`, `node.py` included. Findings live in my two prior messages only; orchestrator must persist.

Round-one closure, one line each: B1 corpus seam CLOSED by `DG-7` (constructible — `crates/hylla-harness/src/workflow.rs:110,331,348`, `crates/hylla-runtime/src/lib.rs:252-258`, `crates/hylla-cli/src/cmd/mod.rs:47-52`) · B2 CLOSED (`DG-4.json:12-16`) · B3 CLOSED at the strongest available instrument (`DG-5.json:10` + `.claude/skills/cascade/node.py:498`) · DG-6 paths CLOSED · DG-6 tier-2 guard CLOSED by deletion · DG-3 MCP oracle CLOSED by `DG-3M` · probe control CLOSED by `DG-1d` (premise verified: zero `runs_by_workflow` hits in `production_compose.rs`) · keystone CLOSED by `DG-1c` (`production_compose.rs:5-7,104,304,309-311,366-371` all verified) · DL-304 item 2 DISPOSED to `HD-C.json:9`.

The one MAJOR the repair introduced: `DG-7` clause 3 refuses an absent corpus declaration while `--config` is optional with no `--data-dir` alternative, so the default install's full ingest refuses while both droplets' tempdir tests pass — no clause in `DG-7` or `DG-4` names what the parent supplies when the operator declared nothing.

Refusal report: no shell-I/O-preference instruction was delivered this session; nothing to refuse.

---

Hook output reports post-completion state; nothing owed, nothing regressed, no writes made by me anywhere.

- **Cascade 38 — 4 FAILs, all already graded above.** `DG-1`/`DG-1a`/`DG-1b` seal-transitivity = declared residual at `DG.json:53-55` (those landed before a seal existed; adding the edge would assert something false). `DG-7` serve.rs = declared residual with owner NOBODY stated in its own objective; `check_nodes.py` matches path strings so the declaration cannot clear it. Orchestrator's call: accept, or widen the checker.
- **Cascade 39 — not mine, zero writes.** My only contact was reading `HD-A.json` (`paths` includes `crates/hylla-runtime/src/routes.rs`, confirming `DG-5`'s cross-cascade STOP trigger) and `HD-C.json:9` (owns `workflow.rs:352-355`, confirming round one's UNOWNED DL-304 item 2 is routed). Its 18 FAILs are the twin-shape/parentage and seal-transitivity classes and predate this session.

VERDICT unchanged: **SUPPORTED · 0 BLOCKING · 1 MAJOR (new: default-config path refuses — `cmd/mod.rs:49-52` makes `--config` optional, `DG-7` clause 3 refuses an absent declaration, and no clause says what the parent supplies when the operator declared nothing) · 6 MINOR · 3 declared residuals.** Per-finding detail is in my previous message. Not recorded — brief forbids every write under `docs/`, `node.py` included.