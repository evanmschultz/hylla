**VERDICT: REFUTED — 1 BLOCKING, 2 MAJOR** · node `CW-N51-build-qa-falsification` (not recorded by me; brief forbids `docs/` writes — orchestrator lands it)

**LINE 1 — LENS DECLARATION: OPUS FALLBACK, NOT SOL.** CW-N51 is `risky: true`. DL-140 assigns falsification to Sol via headless `codex exec`; codex is exhausted until 2026-09-14, so this is the documented fallback and the independent cross-family lens was NOT obtained. Treat accordingly.

**Graphify-first: `graph_stats` (21102 nodes / 54320 edges) → `query_graph` → `get_neighbors load_persona_allowlist()`.** No instruction preferring shell I/O over `Read`/`rg` was received this session (reporting its absence, per brief). `cd` and `xargs` were refused by the gate; I re-spelled with absolute paths rather than routing around.

---

## Measured counts (re-derived, never a refutation ground)
- `.claude/hooks/agent_audit_test.py` → **29/29 passed** (21 at HEAD + 8 `GRAPHIFY_CASES`). All 21 pre-existing rows unchanged.
- Diff `e2c51ca4`: `agent_audit.py` +27/−3, one file; 1 new function `carries_graphify_mandate`, 2 module constants. Record sized `prod_loc: 10` — actual added block is `.claude/hooks/agent_audit.py:413-436` (24 lines, ~10 executable). Within noise; not a finding.
- Live corpus `.claude/agent-audits/`: 3603 records. `graphify_first` distribution: `N/A_NON_PERSONA` 3251 · `PASS` 270 · `LATE_AFTER_SUBSTANTIVE` 62 · `FAIL_NO_GRAPHIFY` 20. Agent types: `cas_rs_qa_proof` 984, `cas_rs_build` 907, `cas_rs_qa_falsification` 593, `cas_rs_plan` 378, … `cas_probe` 75, `cas_research` 74, `cas_audit` 42, `cas_retro` 4, `cas_closeout` 4, plus legacy `ta-*` 89.
- **Wire is proven by production data, not only by the tests**: `render_toon` reads `meta["agentType"]` (`agent_audit.py:457`) and on-disk records carry literal `agent_type: cas_rs_build` etc. Post-fix records show computed verdicts for `cas_*`. The in-process test would not have proven this alone; the corpus does. Not a finding.

## What survived
Clauses 1, 2 and 4 have genuine, discriminating locks. Falsifier 1 (restore `ta-`) reddens 5 rows; falsifier 2 (drop exemptions) reddens 2; falsifier 3 (literal roster) reddens the `cas_future_lens` row. Clause 4 holds: the diff touches only `graphify_verdict` and the two new constants — `git_mutates`, `in_allowlist`, `brief_input`, error/oos counting are byte-unchanged. **SUSPECTED, not VERIFIED**, on the falsifier reachability: this persona holds no `Edit`, so the three mutations were discriminated statically, not executed. A clause requiring an executed mutation makes Sol mandatory and this lens cannot supply it.

---

## BLOCKING — the fix ships a live FALSE VIOLATION on two personas, already in 9 records

`carries_graphify_mandate` (`.claude/hooks/agent_audit.py:427-436`) exempts exactly `{"research", "retro"}`. **`cas_audit` and `cas_probe` are cascade personas whose own definitions carry NO graphify mandate**, and they are now held to it.

Byte evidence, both directions:
- `rg -l 'Graphify-First \(MANDATORY' .claude/agents/` returns **9 of 13** personas. The four without it: `cas_audit`, `cas_probe`, `cas_research`, `cas_retro`. `cas_audit.md` and `cas_probe.md` mention graphify **once each — on the `tools:` frontmatter line only** (`cas_audit.md:5`, `cas_probe.md:5`).
- The code's own exemption basis (`agent_audit.py:420-423`) is *"these roles ground their findings in transcripts, records and outside sources rather than in this repository's code graph."* `cas_audit.md:3` describes itself as *"Reconciles a delegate's ACTUAL chronological tool-call stream against its dispatch scope, claimed edits, and real bytes."* That **is** the stated basis. The set contradicts the reason printed above it.
- Consequence is not hypothetical: **9 live records already carry `FAIL_NO_GRAPHIFY` for these types** (5 `cas_probe`, 4 `cas_audit`) — every `cas_*` non-sentinel record is necessarily post-fix, since the old predicate returned the sentinel for all of them. Example `/Users/evanschultz/Developer/hylla/hylla/main/.claude/agent-audits/agent-a82927af92f92c43b.toon:4-8` — `agent_type: cas_probe`, `description: Prove the Tauri desktop app runs`, `graphify_first: FAIL_NO_GRAPHIFY` — a build-and-run probe over `app/src-tauri`, which is workspace-excluded, stamped as violating a rule its brief never gave it.

This violates the file's own written principle at `agent_audit.py:389-392`: *"A false-negative mandate flag is worse than none: it trains the orchestrator to ignore the verdict."* A false POSITIVE trains the same reflex, and HYLLA §5 tells the orchestrator to read zero-graphify as a process violation — so the failure mode is a rejected or re-dispatched compliant agent.

**Concrete scenario:** dispatch `cas_probe` to run a Tauri suite; it correctly never touches graphify; digest reports `FAIL_NO_GRAPHIFY`; the §5 audit reads a process violation and re-dispatches work that was already correct.

## MAJOR — the exemption axis is tier-3 ENUMERATE, and no test distinguishes it from its own absence

`GRAPHIFY_EXEMPT_ROLES = frozenset({"research", "retro"})` is a hand-written roster of today's names — precisely the shape clause 2 rejects, reintroduced on the other axis. Clause 2's ranging row (`cas_future_lens`) exercises only the APPLICABILITY predicate; **not one row asserts anything about how the exemption set is derived.** A future mandate-free persona (exactly what `cas_probe` and `cas_audit` are) gets a false FAIL and the suite stays 29/29 green. That is the "narrowing no test distinguishes from its own absence" class the objective names, surviving inside the very droplet minted to kill it.

The RANGING source of truth exists on disk and is already machine-readable: the `## Graphify-First (MANDATORY` heading in the persona file. The hook **already opens that exact file** — `load_persona_allowlist` at `agent_audit.py:158-161` does `Path(cwd)/".claude"/"agents"/f"{agent_type}.md"`. Deriving the mandate from the persona body ranges over all 13 personas, needs no edit for a 14th, and yields the correct verdict for probe/audit today.

## MAJOR — the comment claims rename-resilience the code does not have; the prefix is a one-element enumeration

`agent_audit.py:413-418`: *"Applicability is DERIVED from that convention rather than rostered: a roster goes dead the moment a persona is renamed or added, and it goes dead SILENTLY."* Then `CASCADE_PERSONA_PREFIX = "cas_"` — a literal. **The historical event that caused this bug was a PREFIX rename (`ta-` → `cas_`), and the next one kills this predicate identically, silently, restoring the same reassuring sentinel.** The comment asserts immunity to the one failure mode it is not immune to; a docstring contradicting the implementation is a MAJOR finding, and this one is worse than average because it stops the next reader from looking. Clause 2 as written only promises coverage for a persona *added* later, so this is not a clause failure — it is a false guarantee in prose that will be read as one.

`load_persona_allowlist`'s file-existence test (`:159-161`) is the rename-proof mechanism, already in the file, unused here.

---

## UNKNOWNS routed to the orchestrator
1. **Ruling needed:** do `cas_audit` and `cas_probe` carry the graphify mandate? Their persona files say no; HYLLA §7's HARD RULE read repo-wide says maybe. Until ruled, 9 records carry a verdict nobody can adjudicate. The fix should follow the ruling, not the other way round.
2. Trailing-segment matching (`role.rsplit("_", 1)[-1]`) silently exempts any future persona whose role ends `_research`/`_retro`. None exist today; SUSPECTED, low.
3. Executed falsifier runs were not performed (no `Edit`); route to Sol after 2026-09-14 if VERIFIED status is required for clauses 1-3.

## Suggested repair (UNGRADED — the planner authors repairs)
Replace both literals with one derivation: a cascade persona is one whose `.claude/agents/{agent_type}.md` exists; it carries the mandate iff that file contains the `Graphify-First (MANDATORY` heading. Add a row asserting the exemption RANGES — a persona file without the heading returns the sentinel — which is the row that would have caught this, and re-render the 9 affected records.
