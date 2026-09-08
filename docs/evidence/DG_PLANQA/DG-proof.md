GRAPHIFY: `graph_stats` (20079 nodes) + `query_graph` run first. No `node.py`, no writes, no `docs/` touched, read-only git. I received **no** shell-I/O-preference / `cat`/`sed`/heredoc instruction this session; nothing to refuse.

# VERDICT: REFUTED — 3 BLOCKING, 4 MAJOR, 3 MINOR (not recorded per your instruction; text only)

## 1. PREMISE — re-derived at bytes. HOLDS, with one correction that matters.

VERIFIED:
- `run_admitted` is PRODUCTION at `crates/hylla-runtime/src/lib.rs:247-282`; it builds `WorkflowAgentSpawner::new` (`:258`) and `Engine::new` (`:264`). Callers: `tests/production_compose.rs:418,527,539` only. **Zero binary callers.**
- `hylla workflow run` still admits→loads→returns: `crates/hylla-cli/src/cmd/workflow.rs:10-13` (*"spawns nothing"*), body `:93-131`.
- `crates/hylla-mcp/Cargo.toml:12-30` — no `hylla-runtime`, no `hylla-harness` edge.
- Child env: `crates/hylla-harness/src/spawn.rs:599-600` `.env_clear().envs(&req.env)`.

CORRECTION (MAJOR, `DG.json:9`): the parent's premise sentence is **false at HEAD**. *"NO PRODUCTION BINARY IN THIS WORKSPACE EVER CONSTRUCTS A workflow Engine. Every `Engine::new` outside hylla-workflow's own test module lives in a test or an example"* — `hylla-runtime/src/lib.rs:264` is production. So is *"The assembly is NOT incomplete: it is COMPLETE IN A TEST at `compose_probe.rs`"*. True residual is narrower: **the assembly is production; no BINARY reaches it.** Also `hylla-cli/Cargo.toml:40` already carries `hylla-runtime` (minted for `capability mint`), so DG-2 needs no manifest edge — the plan never says this and a builder would look for one.

## 2. Does the chain reach a running enrichment agent producing a summary? **NO — it stops one hop short, and the hop is nameable.**

Last real hop: DG-4 drives `run_admitted` → spawner → `spawn_one` mints the child's MCP upstream. **BLOCKING #1 — nothing in the chain supplies the spawned agent's CORPUS.**
- `crates/hylla-harness/src/gate.rs:1073-1108` `materialize_authority_upstream` appends **only** `--artifact-id`, `--branch`, `--version-pin` (+ optional `--session-id`) to `route.upstream`.
- `crates/hylla-cli/src/cmd/serve.rs:36-62` — `ServeArgs` has **no** db/data-dir arg; the corpus resolves through hylla-config (`crates/hylla-config/src/data_dir.rs:11,39`) from `HYLLA_DATA_DIR`/TOML.
- The child is `env_clear()`ed (`spawn.rs:599`), and a persisted route may carry no env (`crates/hylla-runtime/src/routes.rs:169-175`: `upstream_env_names` is deliberately NOT lowered).

⇒ The enrichment agent's `hylla serve` opens whatever the DEFAULT config cascade resolves. Consequences: an ingest into any non-default data dir enriches the **wrong** corpus, silently; and DG-4's own oracle (which MUST be tempdir-rooted — DG-2 names this hazard itself) is not runnable as scoped.

**The mechanism exists and the plan is unaware of it.** `crates/hylla-cli/tests/scripted_agent_drain.rs:42-55` already does exactly this hop by injecting `["--config", <path>, "serve"]` into the upstream args (`:48`), and `UPSTREAM_AUTHORITY_FLAGS` (gate.rs:1079-1088) does not bar `--config`. So the fix is a `route.upstream_args` / per-install resolution — **but no droplet owns it, and DG-4's `paths` is `ingest.rs` alone at 55 prod LOC.** That same file also carries DG-4's exact guard-3 fixture ("one file containing one function… exactly the chain a single-pass agent leaves half done", `:57-60`) and is cited by no record in this cascade.

## 3. Ordering — acyclic and mostly real, two defects.

Graph: `DG-SEAL←{proof,falsification}`; `DG-2←{DG-1b,SEAL}`; `DG-3←DG-2`; `DG-4←DG-3`; `DG-5←{DG-1b,SEAL}`; `DG-6←{DG-1b,SEAL}`; `DG-AUDITKEY←SEAL`. **Acyclic ✓. No orphans ✓. Shared-file rule ✓** (only `ingest.rs` is shared, DG-3→DG-4 ordered).

- **BLOCKING #2 — DG-4 is not blocked_by DG-5, and DL-296 forbids exactly that.** DG-4's oracle is "every eligible node carries a summary", which needs `SpawnInputs.task_text` (`routes.rs:140-156`, caller-supplied, "never synthesized here, where a fallback would be compiled-in policy"). DG-5 is DL-296 **dependency 3**. `docs/MVP_DECISIONS_LOG.md:11948-11949`: *"A `full` default wired over any of these would produce a silent structural-only ingest — the exact failure this ruling forbids."* As ordered, DG-4 can land first and must then compile a prompt in.
- **BLOCKING #3 — DG-5's hard prerequisite is prose only.** Verified at bytes: `crates/hylla-llm/src/prompts/mod.rs:316-326` — `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Template { pub body: &'static str, … }`. A stored `String` cannot become a `Template`. `docs/cascades/37-2026-09-07-prompt-groups/PG-B7.json` is **`status: pending`**. DG-5 (`risky: true`) carries no gate on it — only a sentence in its objective and in `DG.json:20`. A builder dispatched on DG-5 today is structurally blocked. If cross-cascade `blocked_by` is unsupported, it belongs in `unknowns` as a hard STOP trigger, not in prose.
- MINOR: `DG-3←DG-2` is not a semantic or file dependency (workflow.rs vs ingest.rs); it is a same-crate-suite serializer (`nextest -p hylla-cli` on both). Legitimate but **unnamed**, which reads as a false dependency.

## 4. Cited paths/symbols — all resolve; three record-level defects.

All six droplet `paths` exist: `hylla-cli/src/cmd/workflow.rs:453`, `ingest.rs:1959`, `config.rs:140`, `hylla-mcp/src/tools/ingest.rs:1787`, `hylla-runtime/src/routes.rs:962`. `packaging/lagom/{enrichment,gdd-editor,researcher}.toml` exist.

- **MAJOR — DG-6 `paths` cannot cover its own acceptance.** Its oracle is *"EDITING THE PACKAGING FILE AND RE-SEEDING CHANGES THEM"*, but **no defaults packaging file exists** (`packaging/` holds lagom policies only) and `paths` is `cmd/config.rs` alone — the builder cannot create it. Second gap: `cmd/config.rs:80` is a **sync** `pub fn run`, dispatched synchronously at `cmd/mod.rs:164`; an async settings seed requires editing `mod.rs`, also outside `paths`. Expect BLOCKED at dispatch (§"paths must cover the acceptance").
- **MAJOR — DG-6's tier-2 guard has an undefined population and a live collision.** *"a source scan finds no workflow or route literal in production sources outside the seeder's file read."* `crates/hylla-harness/src/defaults.rs:1-3,27,33,40,44,100,142,175` is **production** and holds compiled-in profile literals (model ids, base URL, `mcp_seed`). DG-6 owns neither that file nor `seed_default_harness_profiles`. Either the guard reds on day one or the builder narrows the scan until it passes — an unstated coverage limit either way. DL-304(1)(b) also puts a default deny set under `packaging/`; nothing says which node owns that directory.
- **MAJOR — DG-3 names `crates/hylla-mcp/src/tools/ingest.rs` but its `validation_plan` is `-p hylla-cli` only.** A path with no oracle. The MCP tool's mode default is unverified.
- MINOR — `DG-3:9` says the ingest arg struct "carries six fields". It carries **seven**: `crates/hylla-cli/src/cmd/ingest.rs:146,150,153,164,169,175,187`. The load-bearing half ("none of them is a mode") is TRUE.

## 5. `compose_probe.rs` — NOT fully redundant. It needs an owner, not a bare deletion.

`production_compose.rs` (637 L) strictly supersedes `compose_probe.rs`'s positive case: it resolves the route from a **persisted** `agent_routes` row (`:120-132`, `:206`) rather than a hand-built `AgentRoute` (probe `:121-141`), adds the admission proof type, the concurrency case, the foreign-scope refusal, fresh-handle reads, and two non-vacuity controls.

**One thing survives only in the probe:** `an_unroutable_agent_promotes_nothing_and_leaves_no_audit_row` (`compose_probe.rs:285-318`) — an unroutable `agent_type` ⇒ `RunStatus::Failed`, zero promotion events, `audit.runs_by_workflow(WORKFLOW_ID)` **empty**. `production_compose.rs` has no unroutable-agent arm and never calls `runs_by_workflow`; its controls are fabricated-id misses (`:381-387`, `:458-463`), which are read-path non-vacuity, not "a run that never reached the spawner promotes nothing". That is the discriminating negative control for the whole DG-1b oracle family.

⇒ **MAJOR: mint a droplet that migrates that one test into `production_compose.rs` (retargeted at `run_admitted` with an unroutable node kind) and then deletes `compose_probe.rs`.** A deletion-only droplet loses the control. Second-order: the probe is also the only in-tree consumer of `load_base_policy`/`to_harness_profile` as a public pair.

## 6. What DG-1/1a/1b claim vs what landed — matches.

- `c98445c3` (+498/-1, `src/lib.rs` +191, `tests/production_compose.rs` +308) = the production entry point. ✓
- `c04a5af4` (`src/lib.rs` +25) = the shared-emitter fix; `RunComposition.emitter: Arc<EventEmitter>` at `src/lib.rs:211-223` with the collision rationale in its docstring. ✓ matches DG-1's refuting comment.
- `716da926` (`tests/production_compose.rs` +165/-14) = the promoted-audit-row oracle, `:304-390`. ✓ Clause 3's corrected isolation claim is at `:151-155`. ✓

MINOR observations (already-built, graded elsewhere — telemetry only, not findings per DL-241): DG-1b `sizing.test_loc: 70` vs `+165/-14` actual; `DG-1b` context anchor `production_compose.rs:225` `anchor_text: "agent_spawned"` is stale — `:225` is `SettingsDb::open`, the real sites are `:251`, `:267`, `:282`.

## 7. Unowned, surfaced upward

- **DL-304 item 2** (`docs/MVP_DECISIONS_LOG.md:12291-12301`) rules FIX on `cwd`/`config_dir`/`mcp_seed` being unconditionally overwritten. I read that overwrite at `crates/hylla-harness/src/workflow.rs:352-355`. **No droplet in cascade 38 owns it**, and it is the same seam DG-6 claims and the same seam the corpus-routing gap (BLOCKING #1) lives on. It should be routed before DG-4, or explicitly declared out of scope.
- `DG-AUDITKEY` is honestly self-labelled `PLACEHOLDER, NOT AN ORACLE` with zero sizing and a decompose-first `validation_plan`. Correct as a recorded finding; it must not reach a builder as written. Not a finding against the plan.

**Not verified / would need a mutation I am forbidden:** whether `run_admitted` in fact drives an enrichment agent to a persisted summary end-to-end. That needs a run of `crates/hylla-cli/tests/scripted_agent_drain.rs` plus a route carrying `--config`; another agent holds `hylla-runtime`, and I ran no suite. Labelled SUSPECTED, not VERIFIED.

---

VERDICT: REFUTED · node `DG-plan-qa-proof` · 3 BLOCKING, 4 MAJOR, 3 MINOR
recorded: NOT RECORDED — brief forbade all writes under `docs/`, including `node.py`. Findings live in my prior message only; orchestrator must persist.

OWED NON-WRITABLE FIELD EDIT — `DG-plan-qa-proof.json` outcome:
`--verdict refuted --status failed --ts 2026-09-08T00:00:00Z`
evidence entries:
1. `BLOCKING: no seam supplies the spawned enrichment agent's corpus. gate.rs:1073-1108 appends only --artifact-id/--branch/--version-pin; serve.rs:36-62 has no db arg; spawn.rs:599-600 env_clear; routes.rs:169-175 bars persisted env. DG-4 (paths=ingest.rs, 55 prod LOC) cannot land it. Mechanism exists unused at hylla-cli/tests/scripted_agent_drain.rs:42-55.`
2. `BLOCKING: DG-4 not blocked_by DG-5. DG-5 is DL-296 dependency 3; MVP_DECISIONS_LOG.md:11948-11949 forbids wiring full over it.`
3. `BLOCKING: DG-5 prerequisite is prose only. prompts/mod.rs:316-326 Template is Copy + body: &'static str; cascade 37 PG-B7 is status pending; DG-5 carries no gate on it.`
4. `MAJOR: DG.json:9 premise false at HEAD — hylla-runtime/src/lib.rs:258,264 are production WorkflowAgentSpawner::new and Engine::new. True residual: no BINARY reaches run_admitted (lib.rs:247).`
5. `MAJOR: DG-6 paths cannot cover acceptance — no defaults packaging file exists; cmd/config.rs:80 is sync, dispatched at cmd/mod.rs:164, neither in paths.`
6. `MAJOR: DG-6 tier-2 guard population undefined; hylla-harness/src/defaults.rs:27,33,40,44,100,142,175 is production compiled-in profile literals, unowned. DL-304(1)(b) claims the same packaging surface.`
7. `MAJOR: DG-3 names crates/hylla-mcp/src/tools/ingest.rs with validation_plan -p hylla-cli only.`
8. `MAJOR: compose_probe.rs:285-318 unroutable-agent negative control survives nowhere else; production_compose.rs has no such arm and never calls runs_by_workflow. Needs a migrate-then-delete droplet, not a deletion.`
9. `MINOR: DG-3:9 says six IngestArgs fields; ingest.rs:146,150,153,164,169,175,187 = seven. Mode-absence half is true.`
10. `MINOR: DG-3 blocked_by DG-2 is a same-crate-suite serializer, unnamed.`
11. `UNOWNED: DL-304 item 2 (log:12291-12301) rules FIX on workflow.rs:352-355; no cascade-38 droplet owns it.`
12. `SUSPECTED not VERIFIED: no suite run — hylla-runtime held by a concurrent lane.`

refusal report: no shell-I/O-preference instruction received this session.

---

VERDICT: REFUTED · node `DG-plan-qa-proof` · 3 BLOCKING, 4 MAJOR, 3 MINOR

recorded: **NOT RECORDED** — brief forbade every write under `docs/`, `node.py` included. Findings exist only in this thread; orchestrator must persist them.

evidence: no artifact file written (same prohibition). The two prior messages carry the full per-finding text with `file:line`; the second message carries the exact `--evidence` strings ready to paste into `node.py outcome --id DG-plan-qa-proof --verdict refuted --status failed`.

headline coordinates:
- BLOCKING corpus-routing gap: `crates/hylla-harness/src/gate.rs:1073-1108` · `crates/hylla-cli/src/cmd/serve.rs:36-62` · `crates/hylla-harness/src/spawn.rs:599-600` · unused precedent `crates/hylla-cli/tests/scripted_agent_drain.rs:42-55`
- BLOCKING DG-4↛DG-5 ordering: `docs/MVP_DECISIONS_LOG.md:11948-11949`
- BLOCKING DG-5 ungated on PG-B7: `crates/hylla-llm/src/prompts/mod.rs:316-326`
- stale premise: `crates/hylla-runtime/src/lib.rs:247,258,264`

hook note: the `cascade-records-check` output concerns cascade 37 `PG-SEAL`; I made no writes to it — my only contact was reading `PG-B7.json` status.

refusal report: no shell-I/O-preference instruction was delivered this session; nothing to refuse.