# Why the cascade process loops (2026-09-18)

Research subagent report (cas_research, read-only), landed from its hand-back. INFERENCE is marked.

**Verdict:** the process is slow because of the plan-QA round and seal machinery, not because of building.
Cascades 53, 62, 64: zero build droplets finished. Cascade 63: three droplets finished; 6h45m of the 8h52m run
passed before the first builder (about 3h waiting on developer installs), then all 3 built and passed QA in ~2h.
The reviews that caught real bugs were one falsification pass per contract plus the builder running code.
Round 2, seal lenses, twin upkeep and cap audits mostly re-find process state.

## Cost per droplet (walked on HM-B1, cascade 63)
Direct: 4 runs (2 builder + 2 build-QA). Shared across the cascade: 12 (planner, plan-QA 2+2, repair, seal 2,
research, probe x3). Cascade total ~22 runs for 3 droplets (~7.3 each). `docs/CASCADE_METHODOLOGY.md:43`: "One
unit costs 6-10 agents before any failure." Cascade 64 (by 07:02Z): ~31 runs, 0 builder runs, seal capped.

## Rules that generate repeated rounds (ranked by measured cost in 53/62/64)
1. Two-round plan-QA cap -> audit -> supersede (`node.py:1272` MAX_ROUND=2, `:1546`; `advance.py:256-259, 333-336,
   369-370`). Three cascade-64 audits: round-2 findings were churn, not bad authors.
2. Contract changes between rounds landed as comments; `node.py:1355` twin_contract never reads comments.
3. Lensing at the wrong moment (before decomposition; while the planner still writes; re-grading a repair that
   stopped on a DESIGN FORK — `supervise.py:1260` keys only on exit code).
4. Stale and dead twins: twins store a copied contract; brief.py renders the twin's copy; `twin_contract` has 0
   hits in check_nodes.py and mint_seal.py.
5. Seal capped like a planner; cross-cascade seal gate reported 4,686 unordered same-file pairs (cannot pass).
6. Cumulative test counts in contracts — one reorder falsified ~12 droplets' counts.
7. Checker false positives (`check_nodes.py:2312` Playwright rule keys on the command word; `mint_seal.py:142`
   hardcodes GREEN).
8. MAJOR clause-text defects routed to unknowns instead of amended (`supervise.py:248`).

## Tooling defects that forced orchestrator hand-work
Create-only `unknowns`; a planner deadlocked behind the seal (ST-L2); seal wiring by hand; manifest step done out
of band without its oracle (ST-M1); twin regen / dead-twin retirement / count re-derivation; supervisor dropping
or stranding jobs (`advance.py:93-94`, `supervise.py:305-308, 343-344`, commit 32eaece6); agent-supplied
timestamps wrong.

## Real correctness vs process protection
Real catches: HM-HV vacuous oracle (plan-QA r1); nondeterministic 45000000 byte oracle; Origin==Host DNS-rebinding
hole; missing uuid keep/mint rule on in-place UPDATE routes; contiguous seed cannot observe rowid preservation;
HM-B2 non-discriminating test; HM-B3 build rewrites tracked gen files; fabricated builds caught only by the
falsification lens (SKILL.md:161-165); builders hitting real toolchain defects. Process-only: seal round cap,
stale twins, seal self-edges, cumulative counts, the Playwright FP, dead-twin retirement, create-only unknowns,
sizing drift, lens timing, the 4,686-pair gate, timestamps. Pattern: real catches come from round 1 of one
falsification lens, from executed probes, and from builder/build-QA execution. None of cascade 64's six seal
BLOCKINGs was a code defect.

## Minimal cut (a developer fork — it amends CLAUDE.md standing order item 2)
Remove: the two-round cap and audit/supersede cycle; the seal as a separate lensed node (keep a small blocking
checker: cycle, dangling blocked_by, concurrent same-file or same-test-scope); per-planner plan-QA pairs below the
root (one falsification pass over each decomposition, after DECOMPOSED); pre-minted twins (mint at dispatch from
the target's current contract); the proof lens on routine builds (proof+falsification only on RISKY).
Change: no cumulative counts; rulings change a contract only by amending its objective; `unknowns` writable by
planners; Playwright rule keyed on the declared config; no regrade after `DESIGN FORK:`.
Keep: builder TDD with pasted falsifier reds; one independent falsification lens executing real code; the §2.1
gate; fail-loud/no-silent-cap product rules; the tool-call audit; blocked_by ordering.
Expected (INFERENCE): ~3-4 runs per droplet instead of 7-8, no round loops.
