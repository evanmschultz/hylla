VERDICT: **SUPPORTED / pass** · node `TG-EXPAND-P-build-qa-proof` · target `TG-EXPAND-P` · 0 BLOCKING · 0 MAJOR · 2 MINOR · 1 INFO · 1 UNKNOWN routed

Not recorded to a node per brief line 4 (orchestrator lands the outcome). Text-only report follows.

**Graphify-first:** `graph_stats` (21087 nodes) · `query_graph "subagent_gate hook carrier detection parameter expansion"` → `subagent_gate.py`, `subagent_gate_test.py`, `_carrier_payloads()` located; then real bytes.

**Gate output, re-run by me at HEAD (`6e75234a`):**
```
789/789 passed
SUITE_EXIT=0
```
New rows all green, run positions 674-692: 6 × `DENY-PROMPT`, 4 × storage/inert `ALLOW`, 9 × per-operator `ALLOW` = 19.

**Per clause**

1. ORACLE — SUPPORTED. Single entry point verified: `.claude/hooks/subagent_gate.py:2467` `reason = command_verdict(...)` with the comment "EVERY command faces the verdict"; no ALLOW fast path ahead of it (`:2432` returns 0 only for the main session, not a subagent). Detection at `:2298-2299` is the first thing after `_mask_substitutions(_prerender(...))`, so it is persona-independent and pre-empts every other arm. Cases drive the REAL hook as a subprocess (`subagent_gate_test.py:127` `subprocess.run([sys.executable,"-B",GATE], input=stdin_text)`) — the wire, not an in-process call. Refuting pre-fix ALLOW is SUSPECTED, not VERIFIED by me: the gate itself refuses this persona `python3 -B .claude/hooks/subagent_gate.py` and `bash`, so I could not drive the pre-fix file. It reconciles: the only reactor to `@P` is the new block, and the sibling storage-only case with identical carrier/quoting ALLOWs green.
2. ENUMERATION — SUPPORTED at its stated tier. `_PARAM_TRANSFORM_OPS = frozenset("UuLQEPAKka")` (`:2210`) is the complete bash 5.3 `${var@op}` set (U u L Q E P A K k a); `_REEVALUATING_PARAM_OPS = frozenset("P")` (`:2211`). Coverage limit STATED and version-pinned at `:2209` ("Verified against bash 5.3"). Both directions of drift redden: removing `P` kills the 6 DENY rows; widening the deny set to any of the other 9 kills that operator's ALLOW row (`subagent_gate_test.py` loop `for _op in "QEUuLAKka"`). Class is fully covered because it has exactly one member.
3. GUARD storage ≠ expansion — SUPPORTED. Scanner is quote-aware (`:2232-2237`), escape-aware (`:2230`), brace-depth-aware (`:2238-2247`). Attempted counterexample by me and REFUTED at the bytes: `$'a\'b'` desyncing the sq flag and hiding a later `@P` cannot occur, because `_prerender` re-emits a decoded ANSI-C body single-quoted with the `'\''` idiom (`:324`), keeping quotes balanced. Four ALLOW controls green.
4. GUARD suite green — SUPPORTED. Diff is insertions only: `2 files changed, 147 insertions(+)`, zero deletions, so no pre-existing case was edited. Counts reconcile exactly: 789 (my run at HEAD) − 3 (added by later commit `6e75234a`) − 19 (added here) = 767 before / 786 after, matching the builder's report. 767/786 themselves are builder-measured → SUSPECTED, arithmetic-consistent.
5. GUARD stated non-coverage — SUPPORTED with MINOR (see below). `PROMPT_EXPANSION_DENY` (`:2259-2271`) states: rules on the `@P` operator only; does not track variable VALUES so refuses inert `@P` too (fails closed on the undecidable case); does not cover `eval`/`source`/here-doc.

**MINOR-1** `.claude/hooks/subagent_gate.py:2210` — `_PARAM_TRANSFORM_OPS` is DEAD: `rg -n "_PARAM_TRANSFORM_OPS" .claude/hooks/` returns exactly one hit, its own definition. It is documentation shaped as a constant with no reader.

**MINOR-2** `subagent_gate_test.py` operator loop ranges over the literal `"QEUuLAKka"`, a hand-copy of `_PARAM_TRANSFORM_OPS - _REEVALUATING_PARAM_OPS`, not over the production constants. Deriving it (`gate._PARAM_TRANSFORM_OPS - gate._REEVALUATING_PARAM_OPS`) would move the ALLOW side from ENUMERATES to RANGES and simultaneously give MINOR-1's constant a reader. Currently a new operator added to `_PARAM_TRANSFORM_OPS` alone gets no case.

**UNKNOWN routed** — clause 5's uncovered-route list (`eval`/`source`/here-doc) omits a plausible same-class sibling: arithmetic-context re-evaluation, e.g. `X='y[$(cmd)]'; echo $((X))`, where bash evaluates the variable's VALUE as an arithmetic expression and an array subscript there runs command substitution. The gate treats `$((` as a substitution and recurses (`:179-181`), but the recursed body is just `X`, and the payload was stored single-quoted hence masked inert — same shape as the `@P` bypass. I could NOT execute bash to confirm (gate refuses `bash` for this persona), so this is SUSPECTED, not VERIFIED, and it is outside this droplet's declared `${var@op}` seam. Route to the falsification twin or a successor droplet; not blocking here.

**INFO** — commit hygiene: `02077788` also carries `.claude/skills/cascade/mint_twins.py` (+18/−2), outside the node's `paths`. Content is orchestrator twin-minting tooling (phase/allowlist args), not builder production code; the builder's report claims edits to the two hook files only, consistent with `git show 02077788 -- <two hook files>` = 147 insertions, 0 deletions.

**Sizing, re-derived from the real diff vs planner:** planner `prod_symbols 2 / prod_loc 30 / test_loc 60 / prod_files 1`; actual `prod_symbols 4` (`_PARAM_TRANSFORM_OPS`, `_REEVALUATING_PARAM_OPS`, `_reevaluating_param_ops`, `PROMPT_EXPANSION_DENY`) `/ prod_loc 82` (~45 code, ~37 comment/docstring) `/ test_loc 65 / prod_files 1`. Drift reported per DL-241; not a finding.

**Process:** read-only throughout; no file written anywhere (my one attempted scratchpad redirect was itself DENIED by the gate under grade — incidental live evidence the write-region rule fires). No git mutation. **No shell-I/O / auto-mode directive was received this session** — reporting its absence as required.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate_test.py`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/TG-EXPAND-P_REPORT.txt`
