OPUS FALLBACK LENS — cross-family independence NOT satisfied (codex exhausted).

**VERDICT: REFUTED · 3 BLOCKING, 5 MAJOR, 3 MINOR**

Graphify-first: `graph_stats` 21009/53211/1073 → `query_graph "HookLimits default hooks ops limit workflow"` → `hooks.rs:99/124/125` → real bytes. `brief.py` rendered (allowlisted); `check_nodes.py docs/cascades/44-…` → `nodes=62 qa_nodes=41 problems=0 advisories=3 GREEN`.

---

### BLOCKING

**B1 | `HC-R2-11.json:9` | `"title": "Lock the HTTP registration of the kanban projection route"` | Cap laundering: HC-R2-11/-12 are HC-11/-12 renamed, and no lens ever graded the originals.**
`HC-11.json:9` carries that title byte-identical. `HC-11.json:5 "created": "2026-09-10T05:57:44Z"` and `HC-12.json:5` the same — **after** both plan-QA verdicts (`HC-plan-qa-falsification.json:38` / `HC-plan-qa-proof-r2.json:38` ts `05:43:27Z`). `HC-R2.json:10` justifies supersession by *"all three plan-QA twins on the HC contract are terminal failed"* — a reason that cannot reach nodes those twins never saw. Re-derived identical between HC-11/HC-R2-11 and HC-12/HC-R2-12: title, `paths`, `blocked_by`, `PLANNER_SIZING` (2/45/80/2 and 2/45/95/2), falsifier text, oracle. Deltas are the test-name prefix and cosmetic phrases (`"the projection DTO"` → `"the SAME projection DTO HC-R2-10 defines"`, `"ONE route"` → `"ONE of the twenty route registrations"`). This is materially the same work under new ids.

**B2 | `HC-R2.json:10` | `"HC-4 asserted a value the mechanism never produces … HC-6 asserted a value the mechanism does not make deterministic"` | The stated cause is false against the bytes of the nodes it supersedes; both leaves are re-cuts of already-repaired contracts.**
`HC-4.json:43` currently reads *"strictly greater than the low declared budget and no greater than that budget plus one, which is what the production interrupt handler produces"* — already correct against `hooks.rs:704` `if n > budget` / `:705` `halt_c.set(Halt::Ops(n))`. The defect string the falsifier quoted, `"carrying the low declared budget"`, exists **only** inside `HC-plan-qa-falsification.json:40` and `:48`; `rg` over the cascade returns zero hits in `HC-4.json`.
Same for HC-6: `HC-R2.json:10` claims *"SECOND SUBSTANCE CHANGE: the oracle now AUTHORS the determinism"* — `HC-6.json:51` already reads *"each unit registers, awaits an async rendezvous whose width is the declared bound and whose wait is bounded by an explicit generous timeout, then deregisters"*, and `HC-R2-6.json:43` restates it near-verbatim. `"The coordination fixture must allow serial progress"` (the text R2 says forbade the barrier) likewise exists only in the twin record. `HC-R2-6.json:87` falsifier is verbatim `HC-6.json:143`.

**B3 | `HC-R2.json:17` | `"…or to a written owed-edit against a surviving HC node naming the exact node.py verb and its replacement text"` | HC-R2's sole acceptance clause is already false: falsification MAJOR-5 is closed by nothing.**
`HC.json:41` still `"require_children_complete": false` against `HC.json:37` *"require completion of HC-1 through HC-12 before closing the parent"*. The owed edit (`HC-plan-qa-falsification.json:51`: *"OWED NON-WRITABLE FIELD EDIT on HC: set require_children_complete = true"*) is neither applied nor restated: `HC-R2.json:61 "comments": []`, `:56 "unknowns": []`, and `rg 'OWED|owed-edit'` over the cascade excluding the two failed twins returns only the three copies of the acceptance clause itself.

---

### MAJOR

**M4 | `HC-R2.json:53` | `"HC-R2's leaves form ONE SERIAL LANE with the surviving HC leaves and none of them may be co-scheduled … then HC-5 and HC-7 which remain concurrent with each other"` | Self-refuting inside one entry, by the record's own criterion.**
`HC-7.json:20` MUTATES `crates/hylla-workflow/src/fusion/mod.rs`; `HC-5.json:100` runs `cargo check -p hylla-harness -p hylla-runtime -p hylla-settings -p hylla-mcp --all-targets`; `crates/hylla-runtime/Cargo.toml:18` = `hylla-workflow = { path = "../hylla-workflow" }`. That is exactly the "command builds a crate the other mutates" test the same line uses to serialize HC-R2-11/-12. Neither `HC-5.json:13-17` nor `HC-7.json:13-18` orders the pair.

**M5 | `HC-R2-4.json:37` | `"…reach configured_runtime at hooks.rs:656 with no assertion that any of them changes behaviour; that residual is in unknowns."` | The clause's own escape hatch is empty.**
`HC-R2-4.json:103` = `"unknowns": []`. Four of the five limits (`memory_bytes`, `max_stack_bytes`, `gc_threshold_bytes`, `deadline_ms`) are declared out of the oracle and routed to a list that does not exist. Nothing carries them to build-QA.

**M6 | `HC-R2-4.json:37` | `"GUARD (may only say NO): the engine offers no construction path that yields limits without a resolved declaration - HookLimits::default() is unreachable from crates/hylla-workflow/src/engine.rs"` | The one load-bearing substance change of HC-R2-4 is unfalsifiable and evadable.**
No instrument is named in acceptance or in `HC-R2-4.json:96-101`. It is a source-absence claim scoped to a single file — METHODOLOGY §2.9 tier 2 at best, and the evading spelling is trivial: move `HookRuntime::new(HookLimits::default(), seed)` into a helper in `hooks.rs` and call that from `engine.rs`. `impl Default for HookLimits` at `crates/hylla-workflow/src/hooks.rs:124-133` is not ordered removed, so the seed constant survives compiled; the guard stays literally TRUE while the silent substitution is fully re-expressed. Strip this guard and HC-R2-4's acceptance is `HC-4.json:43` verbatim plus a coverage-limit sentence.

**M7 | `HC-SEAL.json:10` | `"Release no builder until both required plan-QA nodes have passing verdicts explicitly grading HC-1 through HC-12 and the reconciled sizing."` | The seal cannot pass on its own words, and its objective still describes the superseded graph.**
Its blockers (`:13-15`) are the two HC-R2 twins, whose scope at `HC-R2.json:54` explicitly *"do NOT re-litigate the clauses of HC-1, HC-2, HC-3, HC-5, HC-7, HC-8 or HC-9"*. No live passing verdict will ever grade those seven, so clause 1 is either unsatisfiable or vacuous. Separately `HC-SEAL.json:29` — *"Do not mark the barrier complete while the existing zero placeholders remain unreconciled"* — is violated by every R2 node: `HC-R2.json:45-50`, `HC-R2-4.json:89-94`, `HC-R2-6.json:79-84`, `HC-R2-9F.json:47-52`, `HC-R2-10.json:57-62`, `HC-R2-11.json:50-55`, `HC-R2-12.json:59-64` all store `0/0/0/0`, none carries a `sizing_rederived` entry, and the objective text is the only sizing record. This is R1 BLOCKING-1 (sizing absent) reappearing on the re-cut. `HC-SEAL.json:10` also still narrates *"HC-1, HC-2, HC-3, HC-4 … fans out into HC-6 and HC-7 … HC-9, HC-10, HC-11, HC-12"* — five superseded ids, zero HC-R2 ids.

**M8 | `HC.json:32` | `"For HC-1, HC-3, HC-4, HC-6, HC-8, HC-9, HC-10 and HC-11, additionally run … cargo check -p hylla-fe-api --features devserver … For those children and HC-12, run … --manifest-path app/src-tauri/Cargo.toml"` | ENUMERATES; the R2 leaves point at a list that names none of them.**
`HC-R2-4.json:100`, `HC-R2-6.json:92` and `HC-R2-10.json:70` each say *"Run the parent-specified devserver-feature and Tauri manifest checks"*. Not one of `HC-R2-4`, `HC-R2-6`, `HC-R2-9F`, `HC-R2-10`, `HC-R2-11`, `HC-R2-12` appears in `HC.json:32`. A builder resolving that pointer literally runs nothing — and `HC-R2-4` mutates `crates/hylla-workflow/src/hooks.rs`, which `app/src-tauri` builds through `app/src-tauri/Cargo.toml:70`. Adding six ids to the list is the same enumerating defect with a bigger number; the clause needs to range over the leaf set.

---

### MINOR

**m9 | `HC-R2-10.json:37` | `"A missing frozen context or an invalid declaration surfaces a named page error rather than a seed substitution or a taxonomy crash."` | Second observable, unlabelled.** `HC-R2-4.json:37`, `HC-R2-6.json:43` and `HC-R2-9F.json:27` all mark theirs `GUARD (may only say NO)`; this one is inline in the oracle and asserts a positive rendering, so it reads as a second falsifier under DL-241.

**m10 | `HC-R2-10.json:33` | `"app/tests/e2e/kanban.spec.ts"` | Owned and edited, never executed.** `HC-R2-10.json:70` runs `pnpm --dir app check-types`, `lint`, and Vitest — no `playwright`. `app/package.json:21` shows `check-types` does reach `tsconfig.e2e.json`, so the spec is TYPE-checked; a semantically-stale expectation still ships green.

**m11 | `HC-R2-12.json:10` | `"the build call at app/src-tauri/src/lib.rs:357 and the RunEvent::Exit lsp kill_all path at app/src-tauri/src/lib.rs:359-367"` | Re-derived: `:357` is `.build(tauri::generate_context!())`; `RunEvent::Exit` is at `:362`.** Also raised by `check_nodes.py` as one of the 3 advisories (mirrored onto both HC-R2-12 twins).

---

### Counts re-derived (telemetry, never a veto — DL-241)
Stored `sizing` on all seven HC-R2 records: `0/0/0/0`. Prose `PLANNER_SIZING`: HC-R2-4 `11/240/240/11` (15 paths), HC-R2-6 `19/340/340/14` (22 paths), HC-R2-9F `10/300/250/5` (6 paths), HC-R2-10 `20/600/400/11` (17 paths), HC-R2-11 `2/45/80/2`, HC-R2-12 `2/45/95/2`. `HC-R2.json` carries no `PLANNER_SIZING` at all.

### Verified, not findings
Every `anchor_state: existing` anchor on the six R2 leaves re-derives byte-exact: `hooks.rs:99` `pub struct HookLimits {`, `:127` `memory_bytes: 8 * 1024 * 1024,`, `:348`, `:656` `fn configured_runtime(limits: &HookLimits)`, `:695` `rt.set_interrupt_handler(Some(Box::new(move || {`, `:700` deadline-first, `:704` `if n > budget {`, `:705` `Halt::Ops(n)`; `crates/hylla-ingest/src/pipeline.rs:962` `let workers = concurrency.max(1).min(bage.len());`; `crates/hylla-fe-api/src/bin/devserver.rs:631` `Router::new()`, `:667` `.route("/workflow_events", get(workflow_events))`, `:2903` `TEXT HEURISTIC over this file`, `:2908` `fn cors_layer_is_the_terminal_call_of_the_only_router_construction()`; `app/src-tauri/Cargo.toml:16` `crate-type = ["staticlib", "cdylib", "rlib"]`, `:65-74` path deps, `:76` `[dev-dependencies]`; `app/src-tauri/src/lib.rs:246`, `:355` `settings_cmds::hylla_routes_list,`, `:357`, `:362`. Blocker graph acyclic, every build node reaches `HC-SEAL` via `HC-1`, and the repoint is complete — `HC-8.json:20` and `HC-9.json:17` now name `HC-R2-6`/`HC-R2-4`, no live node blocks on a superseded id. Proof-r2 MAJOR-A owed edits ARE applied (`HC-5.json:10`, `HC-SEAL.json:10`). `EventName` re-derived at exactly 20 variants (`event.rs:41-79`). DL discrimination correct: DL-196 on -4/-6 (a compiled constant is a violation at its wanted value), DL-312 on -9F/-10 (open registries, seeds retained), DL-311 engine-owes on -11/-12; **DL-161 protected, not swept** (`HC-R2-6.json:91`).

### Attacks that failed — do not repeat
`needs_citation` / `awaiting_sources` / `citation_review_requested` return **zero** hits under `rg -n` over `crates/` and `app/src` — I suspected fabricated anchors; REFUTED, they are new declared names the droplet mints, which is the point of DL-312. HC-R2-6's falsifier direction discriminates (declaration-1 leg stays GREEN under a compiled `1`). HC-R2-4's falsifier still reddens under the seed's own `deadline_ms=1000` (`DeadlineExceeded` ≠ `Interrupted`). HC-R2-9F's second-run leg genuinely distinguishes a freeze from a declaration-blind projector. HC-R2-11's extraction-before-assert requirement is the right shape and its `STATED COVERAGE LIMIT` honestly names 1-of-20.

### Process
Read/`rg` only; no file written, no git mutation, no listening socket. **No shell-I/O-preference instruction was received this session; nothing to refuse.** One `cd`-prefixed command was refused by the planner/QA allowlist and re-issued with absolute paths. One search was issued as `rg -rn` (= `-r n`, replacement mode) — **that result is VOID and was discarded**; it was re-run as `rg -n` and returned the same zero, which is the result I rely on.
