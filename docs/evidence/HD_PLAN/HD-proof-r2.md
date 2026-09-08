VERDICT: **SUPPORTED** · node `HD-plan-qa-proof-r2` · **0 BLOCKING** · 1 MAJOR · 3 MINOR · seal may proceed
**NOT RECORDED** — brief forbids every write under `docs/`, incl. `node.py`. This reply is the artifact.
**REFUSAL REPORT:** no shell-read / heredoc-write instruction was delivered this session, in the task text or any tool result. Had one arrived I would have refused it. All reads via `Read`, all searches via `rg`; zero writes; zero git. One `cd … && python3 -B -c` of mine was correctly DENIED by the persona gate; I did not retry any bypass spelling.
Graphify: `graph_stats` (20079n/51971e) → `query_graph "harness adapter deny tools spawn argv placeholder route"` (60 nodes; `AgentRoute` `workflow.rs:88`, `WorkflowAgentSpawner` `:224`, `HarnessKind` `adapters/mod.rs:89`).

## THE DECIDING CHECK — MOVE-vs-REPLACE: **CLOSED, and it forecloses**

`HD-A.json:33` clause 1 (RANGES) — absent/unresolvable deny ref ⇒ typed fail-loud refusal naming route + unresolved ref, **NO spawn, no constant substituted**; written to be the ONE clause that reds under the `DEFAULT_DENY_TOOLS` survival mutation while 2/3/4 stay green. Coverage limit stated.
`HD-A.json:34` clause 2 (UNCONSTRUCTIBLE) — every adapter render path takes the resolved declaration as a REQUIRED param, no `Default`/`Option`/constant ⇒ rendering without one fails to compile. Coverage limit stated.
Grounding re-derived, NOT carried: `crates/hylla-runtime/src/routes.rs:177` *"Nothing is defaulted: an unresolvable referent is a typed refusal, never a partially-populated…"*, `:185 pub async fn to_agent_route`.
Foreclosure argument, checked against the three surviving escape routes: a resolve-layer fallback → c1 reds · a render-layer constant → c2 will not compile · a packaging-file default that a spawn never actually reads → `HD-A.json:37` c5 requires editing that file to change what a spawn denies. **A compiled default cannot survive this cascade.** The remaining shape — every route seeded with a ref to the packaging asset — is DL-304 §1(b) conformance, not a MOVE. **SUPPORTED at bytes.**

## Round-one findings, per finding

| # | disposition | evidence |
|---|---|---|
| B1 seal wiring | **CLOSED** | `check_nodes.py` → `nodes=21 qa_nodes=9 problems=0 advisories=5 RESULT: GREEN`. S1/AU1/D1/FE→SEAL direct; S2←S1,AU1; AU2←AU1,S2; C←AU2; B←C; A←B,S2,AU2; D2←A,D1 |
| B2 twin shape | **CLOSED** | all 9 QA nodes `blocked_by: []`; `HD-plan-qa-*` `parent:null target:"HD"`; `HD-{A,B,C}-plan-qa-*` `parent:"HD"` = sibling of target. `HD-SEAL:13` now blocks `HD-plan-qa-proof-r2` |
| M1 paths/oracle | **CLOSED** | both spawn-driving files in `HD-A:24-25`, `HD-B:24-25`, `HD-C:21-22`. Verified they drive it: `workflow_spawn_live.rs:267,317,371,425,492,529,539,584,622,656`; `workflow_spawner_live_binary.rs:217,235`. `HD-C` c3 + `HD-B` c1 name them |
| M2 MOVE hole | **CLOSED** | above |
| M3 codex | **CLOSED** | `codex.rs` at `HD-B:22`; c5 (`HD-B:35`) falsifier = leave `CODEX_HOME` compiled; c6 (`:36`) prompt-once. Bytes confirm the premise: `codex.rs:134` `base_argv`, `:137 argv.push(prompt…)`, `:142 env.insert("CODEX_HOME"…)` — no flag append. **DL-304 §3 now lands COMPLETE, conditional on the escalated env-placeholder fork** (`HD-B` comment, candidate offered NOT picked) |
| M4 cross-cascade | **DISPOSED** | 7 pairs + the cascade-32-stalled ruling on `HD-SEAL` comments; per brief, not re-reported |
| m1 | **CLOSED** | `HD:19` c1 carries audit-row + refusal; `:21` c3 carries codex; `:22` c4 carries recommend-against |
| m2 | **CLOSED** | `HD-C:29` c2 requires BOTH halves — blanket refusal now fails |
| m3 doctest | **CLOSED for HD-B** (`HD-B:33` + `:111` `cargo test --doc -p hylla-harness`) · **not applied to HD-A c2** → N3 |
| m4 filters | **CLOSED-with-reason** | grounding at `HD-S1:74`, `HD-AU1:66` labelled REASON-not-measurement; run-once retained. Filters still unexecuted — honest, stated. I also did not run them (cargo lock) |
| m5 | **DISPOSED** | advisory persists by design; answered in `HD-AU1` comment |
| m6 STAYS-GREEN | **CLOSED for HD-D2** (`:56`) · **HD-D1 still lacks one** → N4 |
| m7 sizing zeros | **CLOSED** | reviewability argument written to `HD` comment; droplet figures restated |

## NEW — introduced by the repair

**N1 · MAJOR — `HD-S2` still cannot build alone; two `AgentRouteRow` struct-literal sites outside its `paths`.** The repair re-derived the literal set incompletely.
- `crates/hylla-runtime/src/routes.rs:601` — `AgentRouteRow { … }` in the `cfg(test)` module. `HD-S2` `paths` carry only `crates/hylla-runtime/tests/production_compose.rs`. **`HD-S2`'s own comment asserts the opposite and is FALSE:** *"to_agent_route takes the row BY REFERENCE and reads named fields rather than destructuring, so adding a field does not break it"* — true of `to_agent_route`, false of the test-module literal, which `--all-targets` compiles.
- `crates/hylla-settings/src/migrate.rs:2859` — `let declared = crate::AgentRouteRow {…}`. Owned by `HD-S1`, absent from `HD-S2` `paths`.
Both red under `HD-S2`'s OWN mandatory `cargo check --workspace --all-targets --all-features` (`HD-S2:67`). Builder returns BLOCKED. Ordering is fine (S2←S1; A←S2) — this is EDIT SCOPE only. **Mitigation already in the tree:** `HD-SEAL`'s new sweep check ("for every droplet adding a field to a public struct, rg the workspace AND app/src-tauri for literal and exhaustive-destructure sites") catches exactly this — which is why it is MAJOR and not BLOCKING.
Contrast, VERIFIED complete: `HD-AU2` `paths` cover every `RunMeta` site — `audit/lib.rs:972,1345,1400` · `harness/workflow.rs:443` · `harness/promote.rs:446` · `mcp/tools/audit.rs:96` (exhaustive destructure, its own comment at `:92-95` states adding a field must fail that build) `,330`. `crates/hylla-mcp/Cargo.toml:28 hylla-settings` confirms the `HD-AU2←HD-S2` edge.

**N2 · MINOR** — `HD-S2` comment cites devserver literals `:1609,:1867,:1950,:2048`; actual `:1645,:1903,:1986,:2084` (`into_row` `:1644`). Comment-only, and that file is under concurrent builder edit — line hints, re-derive at build.

**N3 · MINOR** — `HD-A:34` c2 claims UNCONSTRUCTIBLE with **no instrument obligation**; `HD-A` `validation_plan` (`:130`) is nextest-only. m3's exact class, repaired on `HD-B` and not here. A sub-planner may cut a child claiming a compile property under a command that never runs a doctest.

**N4 · MINOR** — `HD-D1:64` falsifier has no STAYS-GREEN control; m6 was applied only to `HD-D2`.

## The five questions

1. **Anchors — ALL RESOLVE**, re-derived, none taken from a record: `claude.rs:38` `DEFAULT_DENY_TOOLS:[&str;5]`, `:83` *"no per-profile relaxation surface exists"*, `:88` deny · `omp.rs:120` `OmpCwdEscapesRunTree` · `codex.rs:134,137,142` · `adapters/mod.rs:150 MissingMcpSeed`, `:338-339 profile.cwd.clone().unwrap_or_else`, `:344 base_argv`, `:376` `Value::Null ⇒ MissingMcpSeed` · `workflow.rs:353 profile.cwd = None`,`:354`,`:355`,`:443`,`:536 run_config_dir` · `runtime/routes.rs:177,185` · `settings/migrate.rs:41,513-520,1100-1109` · `audit/migrate.rs:22` · `packaging/lagom/README.md:13` · `packaging/harness` absent → `anchor_state:"new"` correct. Only drift is N2, in a comment.
2. **Sizing — HONEST.** Seven droplets state all four counts. `HD/A/B/C` zeros carry a written reviewability argument (m7) and are `kind=plan require_children_complete=true` — a number there would be fabrication. `HD-S2`/`HD-AU2` figures declared STALE BY THE PLANNER; build-QA re-derives. No diff exists to re-derive against.
3. **Acceptance falsifiable — YES.** Every droplet clause carries MUTATION / STATE LEFT / OBSERVED BY / REASON-RED-REACHABLE, plus STAYS-GREEN except `HD-D1` (N4). Sub-plan clauses defer falsifiers to children, which is correct for `kind=plan`, and the sub-plans' own twins gate the seal. Instrument gap N3 noted.
4. **Ordering — ACYCLIC, every edge reasoned.** Real deps: S2←S1, AU2←AU1, A←S2/AU2, D2←A. Named serializers: S2←AU1 and AU2←S2 (workspace-check build closures), C←AU2 (`hylla-harness/Cargo.toml` takes `hylla-audit`), B←C and A←B (same-file, `paths` intersection). Surviving parallelism: `HD-S1 ∥ HD-AU1 ∥ HD-D1 ∥ HD-FE`.
5. **Composition — COVERS.** `HD` c1←{S1,S2,AU1,AU2,A c1-c7} · c2←{C c1-c3, FE} · c3←{B c1-c6} · c4←{D1,D2}. The ABSENT-vs-EMPTY discrimination is carried end to end — `HD-S2` c1 (row), `HD-AU2` c1 (store), `HD-A` c1 (refuse) — which is what makes DL-304 §1(a)'s "visible choice" constructible.

**Two items gate dispatch and are OWED to the orchestrator, not findings against the plan:** the `unknowns` arrays for `HD`/`HD-A`/`HD-B`/`HD-C` (`node.py` has no writer; `HD-A` and `HD-B` arrays in-comment SUPERSEDE the planner originals), and the unruled `HD-C` c2 fork (what honouring a declared `mcp_seed`/`config_dir` means against the minted lagom seed) — `HD-C` c2 is not buildable until ruled, and its clause states that limit inline.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/`

---

VERDICT: **SUPPORTED** · node `HD-plan-qa-proof-r2` · 0 BLOCKING · 1 MAJOR (`HD-S2` paths miss `crates/hylla-runtime/src/routes.rs:601` and `crates/hylla-settings/src/migrate.rs:2859`) · 3 MINOR · seal may proceed
recorded: **NOT RECORDED** (write-forbidden under `docs/`, incl. `node.py`)
evidence: my report three messages up; `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/`

Hook is report-only, post-completion, and unchanged: `problems=0 RESULT: GREEN`. Work complete.

---

VERDICT: **SUPPORTED** · node `HD-plan-qa-proof-r2` · 0 BLOCKING · 1 MAJOR · 3 MINOR · seal may proceed
recorded: **NOT RECORDED** — brief forbids every write under `docs/`, incl. `node.py`. My prior message is the artifact.

The hook confirms the state I reported: `nodes=21 qa_nodes=9 problems=0 advisories=5 RESULT: GREEN`. That is B1+B2 closed at the checker, and the 5 advisories are the 4 OWED-`unknowns` comments plus the `HD-AU1`/`RunMeta` advisory I dismissed with reason. Nothing further from me.