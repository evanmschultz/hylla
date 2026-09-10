OPUS FALLBACK LENS — codex/Sol exhausted until 2026-09-14. DL-140 requires Sol on a RISKY unit; this is the documented fallback, not the sanctioned lens. Findings below are static discrimination = SUSPECTED unless marked VERIFIED-by-bytes.

**VERDICT: REFUTED · 4 BLOCKING, 5 MAJOR, 2 MINOR**
No file written (brief §STANDING RULES). No shell-I/O-preference directive was received this session.

Graphify-first: `graph_stats` (21139/54350/910), `query_graph "CompositeLibrary CompositeDef WorkflowDefinition load_declared shipped composite"` — surfaced `CompositeLibrary::{new,insert_json,shipped,declared,resolve,lower,lower_reference}` at def.rs:380-462 and no `from_settings`, which is what the drop adds. All line numbers below re-derived from bytes this session.

---

## BLOCKING

**B1 — `workflow_composites` cannot round-trip a `CompositeDef`; HC-R3-3's stated refusal is impossible. VERIFIED.**
`migrate.rs:620-627` DDL_V17 = `(name, body, created_at, updated_at)`. **No `schema_version` column.** `CompositeRow` (composite.rs:38-48) carries `name, body, created_at, updated_at`.
`CompositeDef` (def.rs:298-307) is `#[serde(deny_unknown_fields)] { name, schema_version, body }`, and `insert_json` (def.rs:389-400) refuses on `def.schema_version != DEFINITION_SCHEMA_VERSION` (def.rs:391).
So HC-R3-3's "admit every stored row through the existing insert_json" is not implementable as stated: `from_settings` must SYNTHESIZE `schema_version = DEFINITION_SCHEMA_VERSION` to build the JSON, which makes the def.rs:391 gate structurally dead for every stored row.
Concrete failure: developer POSTs a composite asset at `schema_version: 2` (HC-R3-5 guard passes, row written); `DEFINITION_SCHEMA_VERSION` later becomes 3; the stale v2 body is admitted as current and lowered into a v3 graph with no refusal.
HC-R3-3 acceptance[2] states the coverage limit as "says nothing about a well-formed row with a stale schema_version, **which insert_json already refuses at def.rs:391**" — that is a FALSE stated limit, the highest-yield class: it reads as already-qualified and closes the search. HC-R3-5 guard[1] and HC-R3-7 guard[1] both validate `schema_version` at ingress and then discard it, so they guard a value with no durable effect.

**B2 — HC-R3-9's recogniser cannot match two of the four lines it names; its FIRST falsifier stays GREEN. VERIFIED.**
Clause: "the token `agent` immediately followed by a slash and then `judge` or `fusion` … **THE RECOGNISER IS THAT SLASH-SEPARATED ALTERNATION AND NOTHING WIDER**. It matches engine.rs:28, :172, :394 and :1243."
Bytes:
- engine.rs:28 → ``//!   Every `agent`/`judge`/`fusion` leaf resolves to ONE [`AgentSpawner::spawn`]``
- engine.rs:394 → ``/// an `agent`/`judge`/`fusion` leaf as ONE call here; the real impl resolves``
- engine.rs:172 / :1243 → plain `agent/judge/fusion`.
`agent` at :28 and :394 is followed by a **backtick**, not a slash. The recogniser as spelled matches 2 of 4. Falsifier 1 is "restore the literal text of engine.rs:28 … goes RED with a match at that line" — it does NOT go red. A prescribed mutation that never reaches its assertion. Widening the recogniser to tolerate backticks is forbidden by the clause's own "NOTHING WIDER".

**B3 — HC-R3-5 adds two ROUTES and asserts nothing about registration; the crate's own bytes say handler tests cannot see it. VERIFIED.**
Route table: `devserver.rs:631-667` (`.route("/workflow", …)` at :665). In-file test idiom is direct handler invocation — `devserver.rs:3008` `workflow_upsert(State(state.clone()), WireJson(declaration("wf-good")))`.
`crates/hylla-fe-api/tests/devserver_routes_wired.rs:1-3` states in production bytes: *"The declaration surface is only real if the ROUTER carries it. Handler-level tests call the functions directly and stay green with every `.route()` deleted."*
HC-R3-5's three clauses are all satisfiable by direct handler calls. Concrete failure: builder adds `composite_upsert`/`composite_list` handlers, omits `.route("/composite", …)`; all three clauses pass; `POST /composite` returns router 404 in the shipped binary. HC-R3-7 names exactly this hazard for its IPC twin (acceptance[2], the source-level registration limit); HC-R3-5 does not, and the instrument that closes it already exists in this crate.

**B4 — HC-R3-8 names an observable the path it names does not return. VERIFIED.**
Clause: "the run path resolves to a `RunSpec` whose step keys carry that composite's body. THE SINGLE OBSERVABLE is the resolved step-key vector."
`crates/hylla-cli/src/cmd/workflow.rs:166` `pub async fn run(...) -> anyhow::Result<WorkflowRunReport>`; `WorkflowRunReport` at :96-110 = `{workflow_id, name, schema_version, run_id, status, error}`. No graph, no step keys. `RunSpec` is minted inside `hylla-runtime` (`routes.rs`/`lib.rs` composition) and is never returned to this module; `run` is the module's only `pub` entry. The named vector is not observable from `-p hylla-cli` on the named path.
SUSPECTED substitute: `event_log` rows carry `step_key` (`event.rs:315`), so an events-table read might serve — but the clause names neither, so the builder is left to invent the oracle, and HYLLA §11's "no clause is executable until run once" applies.

---

## MAJOR

**M1 — THE SEAL IS BREACHED, and this is the ordering damage you asked about. VERIFIED.**
`HC-SEAL.json`: `status: complete`, `outcome.verdict: supported`, `ts 2026-09-10T14:59:35Z`, `blocked_by` = [HC-R2-plan-qa-proof, HC-R2-plan-qa-falsification, **HC-R3-plan-qa-proof, HC-R3-plan-qa-falsification**].
`HC-R3-plan-qa-falsification.json`: `created 2026-09-10T16:07:12Z`, `status: pending`, `outcome: null`.
The DL-212 barrier was closed **68 minutes before one of its own blockers existed**, and that blocker has never run. Its own `validation_plan:30` says "recording any verdict is insufficient"; `validation_plan:31` says "Do not mark the barrier complete while the existing zero placeholders remain unreconciled" — all 9 HC-R3 leaves are `0/0/0/0`.
Consequence, and it is concrete: HC-R3-2 built and closed with **zero plan-QA over HC-R3**, and B1 above — the missing `schema_version` column — is exactly a defect a plan lens grades and a build lens over one droplet cannot, because HC-R3-2's own acceptance only ever asked for "that exact body Value".

**M2 — HC-R3-2 is `complete` while its declared blocker HC-R2-12 is `pending`.** HC-R2-12's own `validation_plan[6]` says its command builds hylla-settings and "it may be co-scheduled with nothing in this cascade". The serializer was a build-collision guard and it was crossed.

**M3 — HC-R3-9 scope misses a fifth stale site.** `crates/hylla-harness/src/workflow.rs:5`: ``//! [`AgentSpawner`] port: every `agent`/`judge`/`fusion`/`audit` leaf the engine``. Same false leaf-kind spelling, outside HC-R3-9's `paths`. The recogniser hardcodes two files = tier-3 ENUMERATES; a new file gets no coverage and the clause states no file-set coverage limit. (`:304` "audit/fusion" and `:366` "sibling fusion code" correctly do NOT match — that half of the clause is sound.)

**M4 — the plan's single acceptance clause is not falsifiable, and its end-to-end chain has no owner.** It asserts a property of the DECOMPOSITION ("every leaf below either advances that single end-to-end claim or is a caller migration DL-315 obliges"), which no test can turn red. Worse, no leaf assembles the chain it names: HC-R3-5/-7 prove store+reference through a transport but never RUN; HC-R3-8 runs but stores its composite through the **repo** (`composite_upsert`), not "through a shipped product transport". "ZERO rebuild between authoring and running" has no named observable anywhere.

**M5 — record shape, all 9 leaves.** `sizing` `0/0/0/0` on HC-R3 and every leaf (only HC-R3-2 carries `sizing_rederived` 7/216/164/3, added post-build). `unknowns: []` on all 9 — including HC-R3-9, whose own objective says "the residual is named in unknowns rather than promised away". `context_blocks: []` and `crates: []` on all 9, while sibling HC-R2-12 carries five context_blocks. Reported, not seal-holding (DL-316).

---

## MINOR
- HC-R3-5 acceptance[1] begins `"GUard, not an oracle"` (case typo; a checker keying on `GUARD,` would skip it).
- HC-R3-8 cites `workflow.rs:135` for the docstring describing shipped-set resolution; the judge/fusion sentence is at `:139`. Hint-level, re-derived, harmless.

## What I tried and could NOT refute (survives)
- Every cited anchor exists: `lib.rs:160/216/233` (persist/load_declared/envelope gate), `def.rs:106/373/391/406`, `devserver.rs:1655/1684/1607-1616`, `settings_cmds.rs:605/632/685`, `cli workflow.rs:198`, `settings/workflow.rs:127`. No fabricated path or symbol.
- HC-R3-4's claim that `devserver.rs:1616`'s `WorkflowPersistError::Composite(_) => Bad(400)` arm is INERT is correct — no route resolves, so no request reaches it.
- HC-R3-1's oracle is a genuine discriminator, not a declared-value readback: a lowered write carries `kind: parallel` where the declaration carried `kind: composite`, and `SettingsDb::workflow_get` (workflow.rs:90) returns the raw row.
- HC-R3-8's sizing basis ("existing tests already build a settings db and persist a definition") is true — `workflow.rs:508-644` does exactly that against a real `SettingsDb` + real `AuditDb`.
- The scheduling verdict in HC-R3 `validation_plan[1]` is manifest-accurate: `crates/hylla-workflow/Cargo.toml:21` takes hylla-settings; app/src-tauri takes no hylla-cli edge.
- HC-R3-3's malformed-row guard IS reachable (a non-`Graph` body yields `CompositeError::Json`), unlike its schema-version sibling.

**Owed to the orchestrator (I cannot write): B1 requires a `schema_version` column on `workflow_composites` (a v18 step, since DDL_V17 is FROZEN once shipped) or an explicit ruling that a stored composite is version-less — either way HC-R3-3 acceptance[2]'s stated limit must be rewritten, and HC-R3-2 is already closed so this is a successor, not an in-place revision. M1 needs the seal audited-then-superseded per DL-292, never revised in place.**
