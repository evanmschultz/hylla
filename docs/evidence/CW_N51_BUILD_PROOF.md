VERDICT: SUPPORTED (pass) · node `CW-N51-build-qa-proof` · 0 BLOCKING · 3 MINOR
Not recorded by me (brief line 4 forbids any `docs/` write incl. `node.py`); orchestrator lands the outcome. Note the record already carries a prior `outcome`/`status: complete` — this pass was re-derived independently from bytes, not from it, and not from `docs/evidence/CW_N51_BUILD.md` (never opened).

GRAPHIFY-FIRST: `graph_stats` (21102/54320) → `query_graph` → `get_node agent_audit.py` → `get_neighbors`. Graph is FRESH on this file — it carries `carries_graphify_mandate() L427` and `graphify_verdict() L439`, matching bytes exactly.

EVIDENCE (all re-derived; tree == HEAD, `git diff --exit-code HEAD -- .claude/hooks/agent_audit.py .claude/hooks/agent_audit_test.py` → exit 0)

- C1 ORACLE **SUPPORTED (falsifier half SUSPECTED)**. `agent_audit.py:439-441` delegates to `carries_graphify_mandate` (`:427-436`); call site `:488` receives the FULL `calls` list (`brief_input` truncation applies only to the rendered row at `:479`, so it cannot blind the verdict). Test rows `agent_audit_test.py` GRAPHIFY_CASES, 8 rows, three non-sentinel expectations — all green. **Production firing, VERIFIED, stronger than the test:** `.claude/agent-audits/agent-aa60ded59dd31da54.toon:4,8` `cas_rs_qa_falsification` → `PASS`; `agent-ac06a5f75d96a2fe3.toon:4,8` `cas_rs_qa_proof` → `FAIL_NO_GRAPHIFY`; `agent-a82927af92f92c43b.toon` `cas_probe` → `FAIL_NO_GRAPHIFY`. Corpus-wide 21 FAIL / 62 LATE / 270 PASS. Legacy-era files (`agent-a4ad7519b28e3191b.toon:4` `agent_type: ta-rs-builder`) confirm the dead-prefix history. The clause's falsifier ("restore `ta-` → both collapse to sentinel") I did NOT execute: I hold neither `Edit` nor `Write`, so neither a source mutation nor an in-process monkeypatch script was available. Static discrimination only — `:433` `startswith("cas_")` is false for every `cas_*` name under `"ta-"`, so 5 of 8 rows must go red. **SUSPECTED, not VERIFIED.**
- C2 ORACLE tier RANGES **SUPPORTED at its tier**. Predicate is prefix-derivation + trailing-segment lookup (`:433-436`) — no roster anywhere; verified structurally at bytes, which is stronger than the test row. The `cas_future_lens` rows discriminate against a roster implementation. See MINOR-1 for the coverage limit I exceeded.
- C3 GUARD **SUPPORTED**. `GRAPHIFY_EXEMPT_ROLES = frozenset({"research","retro"})` `:424`; comment `:420-423` names the basis and states verbatim "AN EXEMPTION, NOT AN ABSENCE OF THE RULE". Exemption returns only the sentinel — it can never convert a violation into `PASS`. Checked all 13 personas' trailing segments (`audit closeout build plan falsification proof probe research retro`): only the two intended ones match.
- C4 GUARD **VERIFIED at the diff**. `git show e2c51ca4 -- .claude/hooks/agent_audit.py` = ONE hunk `@@ -410,10 +410,34 @@`, +27/−3. `git_mutates`, `in_allowlist`, `brief_input`, `extract_calls`, `render_toon`, `render_digest` untouched; commit touches exactly 2 files. All 21 pre-existing test rows green.

GATE OUTPUT (pasted, `python3 -B .claude/hooks/agent_audit_test.py`, exit 0):
```
ok    [FAIL_NO_GRAPHIFY] GRAPHIFY: a cascade persona that never reached graphify is a violation
ok    [PASS] GRAPHIFY: a cascade persona that grounded first passes
ok    [LATE_AFTER_SUBSTANTIVE] GRAPHIFY: grounding after substantive work is still late
ok    [FAIL_NO_GRAPHIFY] GRAPHIFY: a persona name no roster could hold is still covered
ok    [PASS] GRAPHIFY: the same later persona passes when it grounds
ok    [N/A_NON_PERSONA] GRAPHIFY: a research persona is exempt, not in violation
ok    [N/A_NON_PERSONA] GRAPHIFY: a retro persona is exempt, not in violation
ok    [N/A_NON_PERSONA] GRAPHIFY: a general-purpose agent is not a cascade persona

29/29 passed
```
Skipped tiers, named: all Rust (`cargo check`/`nextest`/clippy/fmt/`xtask`) — target is Python outside the workspace, nothing Rust changed. Clippy/fmt/coverage are the orchestrator's `cargo xtask ci` row per METHODOLOGY §5.1.

SIZING re-derived: prod `agent_audit.py` +27/−3, `prod_symbols` 3 (2 constants + 1 fn), `prod_files` 1; test `agent_audit_test.py` +46/−1. Node's own `sizing` block is all zeros — correct for a QA node.

FINDINGS
- MINOR-1 — the `cas_` convention is itself unlocked (I exceeded the claimed coverage). C2 promises "a persona added later is covered with no edit here"; true only for a `cas_`-prefixed name. `ls .claude/agents/` = 13 files, all `cas_*` today (`rg -v '^cas_'` → exit 1, zero hits), but nothing asserts that. A persona minted as `fe_probe.md` is silently exempt and prints the same reassuring sentinel — the exact hiding mechanism this droplet repaired, one layer up. Close by ranging a test row over the real `.claude/agents/` listing (the production set) instead of literal names.
- MINOR-2 — `agent_audit.py:457` `meta.get("agentType","unknown")` with `load_meta` (`:364-371`) swallowing every exception → a missing/corrupt `.meta.json` makes the verdict vacuous with no signal. Pre-existing, untouched by this droplet; no test row.
- MINOR-3 — exemption keys on the trailing segment (`:436` `role.rsplit("_",1)[-1]`), so any future `*_research`/`*_retro` inherits it without review. Deliberate per the comment; flagged because this guard SUPPRESSES a violation.

PROCESS
- Two Bash calls were refused by the persona gate (`xargs`, and a loop using shell `read`); I re-spelled both as direct `rg` invocations rather than working around the gate.
- Refused-instruction report: I received NO shell-I/O / auto-mode directive this session, in any of its three shapes — reporting the absence as required. All file content via `Read`, all searching via `rg`; no `cat`/`head`/`sed -n`/heredoc, no `python3 -c`/`-B -c`. No writes, no git mutation, no listening socket.

Key files: `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit.py:413-452`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit_test.py` (GRAPHIFY_CASES + driver loop).
