VERDICT: SUPPORTED · 4 nodes minted (`DG-1c`, `DG-1d`, `DG-7`, `DG-3M`) · 3 amended (`DG-3`, `DG-4`/`DG-5` ordering, `DG-6` rescoped) · detail in the records' `comments`.

**THE CUTS**

**A · corpus seam → `DG-7`** (`crates/hylla-runtime/src/lib.rs` + new `crates/hylla-runtime/tests/corpus_binding.rs`). Cut in the ASSEMBLY layer, not `gate.rs`/`workflow.rs`: cascade 39 `HD-A`/`HD-B`/`HD-C` declare a serial lock on `crates/hylla-harness/src/workflow.rs`, and `gate.rs` alone cannot pass a corpus in. Design decisions stated in the objective: caller-supplied field beside `RunComposition.policy_root:195`; PREPENDED (the shape `scripted_agent_drain.rs:48` actually executes, so no clap-global-after-subcommand assumption); route declaring its own is REFUSED, absent declaration is REFUSED. Three falsifiers, three different mutations, three different assertions. Stated limit: proves argv, not that the child opens it — that is `DG-4`.

**B · keystone → `DG-1c`** (`production_compose.rs` only, risky). Digest asserted against bytes, not `len() == 16` (`:367`). Requires the fixture change at `:104` — `/bin/echo` echoes argv carrying per-run paths, so no expected digest is derivable today; that is in `unknowns` as a legitimate BLOCKED if no argv-independent program works. Falsifier 1 IS the lens's forgery stub, with the reason its red is reachable (row exists, all seven field equalities pass, digest is the first disagreement). Clause 3 deletes the three false sentences at `:5-7`, `:304`, `:309-311`. **Stopping rule written into the objective**: terminal iff the asserted value cannot be produced without doing the delegated work; an OPEN TAIL — to be refused — is "assert one more field of the same caller-supplied struct"; the only legitimate escalation is structural and is a different crate.

**C · probe → `DG-1d`**. Migrate `compose_probe.rs:286` (`runs_by_workflow` empty + `RunStatus::Failed` + no promotion event) into `production_compose.rs` retargeted at `run_admitted` with an unroutable node kind, THEN delete. Acceptance includes the paired positive using the SAME `runs_by_workflow` read — without it the empty result is vacuous. Records the second-order residual (probe was the only in-tree consumer of `load_base_policy`/`to_harness_profile` as a public pair).

**D · `DG-6` rescoped**. paths now `packaging/defaults/enrichment.toml` (new — `packaging/` holds only `lagom/`) + `cmd/config.rs` + `cmd/mod.rs` (`config.rs:80` sync, dispatched at `mod.rs:164`) + `report.rs` (new `Report` variant; `report.rs:24-49` has seven). Tier-2 source scan DELETED, not narrowed — its population collided with `crates/hylla-harness/src/defaults.rs:27,33,40,44,100,142,175`, which DG-6 does not own. Added a fresh-database precondition: `harness.rs:358` is `ON CONFLICT DO NOTHING`, so a same-db reseed reports unchanged for the wrong reason.

**E · `DG-3` split → `DG-3M`**. `DG-3` paths = `cmd/ingest.rs` only. `DG-3M` owns `crates/hylla-mcp/src/tools/ingest.rs:305` with `-p hylla-mcp`. `full` there must REFUSE, structurally: `hylla-mcp` has no runtime/harness edge and DL-286 bars adding one. `DG-3 blocked_by DG-3M` — named as a TRANSITIVE build collision (`-p hylla-cli` builds `hylla-mcp`), not a semantic one.

**ORDERING** — runtime lane serial by construction (all run `-p hylla-runtime`, four mutate it): `DG-1b → DG-1c → DG-1d → DG-7 → DG-5 → DG-4`. CLI lane: `DG-3M → DG-3 → DG-6`; `DG-2` unchanged.

**UNRESOLVED / UNKNOWNS** (recorded as comments; `node.py` has no `unknowns` writer — OWED FIELD EDITS on `DG-1c`, `DG-3M`, `DG-7`)
1. **Cross-cascade, no edge expressible.** `crates/hylla-runtime/src/routes.rs` is `DG-5`'s only path AND in `HD-A`'s paths. `-p hylla-runtime` BUILDS `hylla-harness` and `hylla-audit`, which `HD-A/B/C` and `HD-AU1/2` mutate. Hard STOP triggers, not prose.
2. **DL-304 overlap, named.** Ruling 2 (`workflow.rs:352-355`) = `HD-C`; ruling 3 (argv placeholders) = `HD-B`. A placeholder is NOT a substitute for `DG-7`: it makes the corpus a per-route declaration that can drift from the corpus the parent opened — the same silent defect wearing a declaration. Reconcile deliberately if `HD-B` lands first.
3. **`crates/hylla-runtime/src/lib.rs` is being mutated RIGHT NOW** — `:250` `_cancel: CancelToken`, `:252` `let mut routes`, neither matching committed `run_admitted`. Consistent with an in-flight falsifier. `DG-7` owns that file; do not co-schedule.
4. **One residual FAIL I did not paper over.** `check_nodes.py` flags `DG-7`'s objective for naming `crates/hylla-cli/src/cmd/serve.rs` with no owning droplet. The record now DECLARES it a residual whose owner is deliberately NOBODY (`--config` already reaches serve through the clap global tree; no edit needed) — the checker matches on path strings only, so the FAIL persists. I did not delete a true sentence to satisfy a string match.
5. Whether `hylla-harness/src/defaults.rs` compiled-in literals are a first-rule violation: NOT graded, NOT minted (INV-001 calls them replaceable defaults and the seeder never clobbers a user row).
6. Pre-existing FAILs untouched: plan-QA twin cycle/parentage, `DG-1`/`DG-1a`/`DG-1b` seal residual.

**PROCESS** · graphify first (`graph_stats` 20079 nodes, `query_graph` on the materialize seam). Read-only on code and git. All searches `rg`. No `python3 -c`. Scratchpad writes are denied to this persona — everything went through `node.py` argv. **No shell-I/O-preference instruction was delivered this session; nothing to refuse.**

---

Hook reports post-completion state. No action owed; nothing regressed.

**Cascade 38 — 9 FAILs, 8 pre-existing, 1 declared.**
- 5 plan-QA twin shape FAILs (`DG-plan-qa-proof`/`-falsification` blocked_by + parentage, `DG-SEAL` on a terminal-failed twin): pre-existing, orchestrator-owned. The hook itself rules them `terminal blocker allowed` — a capped/undecided cascade, not a missed repoint. Untouched by me.
- 3 seal-transitivity FAILs on `DG-1`/`DG-1a`/`DG-1b`: the declared residual already recorded in `DG-1b.json` comments (that chain was cut as emergency remediation and built before a seal existed). Untouched. My new droplets `DG-1c`/`DG-1d`/`DG-7`/`DG-3M` are all transitively sealed — I added `DG-1c ← DG-SEAL` for exactly that, and those FAILs cleared.
- 1 mine, deliberate: `DG-7` objective names `crates/hylla-cli/src/cmd/serve.rs`. The record DECLARES it a residual whose owner is deliberately NOBODY (`--config` already reaches serve via the clap global tree at `cmd/mod.rs:52`; no edit needed, which is *why* argv is a viable channel). `check_nodes.py` matches path strings only, so the declaration cannot clear it. I did not delete a true sentence to satisfy a string match. **Orchestrator's call**: accept as declared residual, or widen the checker.

Problem count went 16 → 9; advisories 14 → 12.

**Cascade 39 — not mine.** Zero writes there this session; my only contact was reading `HD-A/B/C/D1.json` to derive the file-contention and transitive-build-collision STOP triggers now recorded in `DG-5.json` and `DG-7.json` comments. Its 18 FAILs predate me.

VERDICT: SUPPORTED · 4 minted, 3 amended · 3 owed non-writable `unknowns[]` edits in `DG-1c`/`DG-3M`/`DG-7` comments · 1 declared residual FAIL on `DG-7`.

---

Identical hook output, second delivery. State unchanged since my previous reply; nothing new to act on and nothing regressed.

VERDICT: SUPPORTED · node `DG` · 4 minted (`DG-1c`, `DG-1d`, `DG-7`, `DG-3M`), 3 amended (`DG-3`, `DG-6`, plus `DG-4`/`DG-5` ordering).

Where the detail lives:
- Cuts, ordering rationale, and the in-flight-mutation warning on `crates/hylla-runtime/src/lib.rs`: `DG.json` comments.
- 3 owed non-writable `unknowns[]` edits, exact replacement text: `DG-1c.json`, `DG-3M.json`, `DG-7.json` comments.
- Cross-cascade STOP triggers (`routes.rs` contested with `HD-A`; `-p hylla-runtime` transitively builds `hylla-harness`/`hylla-audit` which cascade 39 mutates): `DG-5.json`, `DG-7.json` comments.

Two decisions the orchestrator owns, both already stated:
1. `DG-7` serve.rs FAIL — declared residual with owner NOBODY; `check_nodes.py` matches path strings so the declaration cannot clear it. Accept, or widen the checker.
2. Cascade 38's 8 remaining FAILs are the pre-existing plan-QA twin shape and the `DG-1`/`DG-1a`/`DG-1b` seal residual. Cascade 39 is untouched by me — read-only contact with `HD-A/B/C/D1.json`.