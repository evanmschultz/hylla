VERDICT: **PASS (supported)** · node `TG-F26-build-qa-proof` · target `TG-F26` @ `fcb8709b` · 0 BLOCKING, 0 MAJOR, 3 MINOR/observation. Not recorded by me — brief forbids `node.py`/`docs/` writes; orchestrator lands it.

**Graphify-first**: `graph_stats` (21271/54470) → `query_graph "subagent_gate hook command classifier deny source dot spelling"` → located `_carrier_payloads` `.claude/hooks/subagent_gate.py:629`, `command_verdict:2311`, `_has_file_payload:605`. All re-derived against bytes.

**Diff read myself.** `git show fcb8709b` = exactly the 2 files in `paths`. `fcb8709b` is **HEAD~3**, not HEAD; `git log fcb8709b..HEAD -- .claude/hooks/` = empty, so worktree bytes == commit bytes. Hashes match the builder's: `533ad10c…` / `d761ec31…`. No out-of-scope shipped code.

**Acceptance 1** — unreadable file payload does not ALLOW: SUPPORTED.
- `FILE_PAYLOAD_CMDS = {"source","."}` `:112-117`; `_has_file_payload` `:605-626`; wired at `_carrier_payloads:652-658`; consumed `command_verdict:2404-2405 → CLOSED_SCRIPT_DENY:666`.
- Pre-image `8ee4825e` has **zero** hits for `FILE_PAYLOAD_CMDS|_has_file_payload` (rg exit 1) → pre-change `payloads=[], closed=False` → ALLOW. Tree is not inert.
- Executed, real hook over stdin JSON, stdout parsed (`subagent_gate_test.py:131-135`, `:200-202`) — never exit code:
```
ok    [DENY-CLOSED-SCRIPT] source cannot allow an unreadable file payload — THE FILE-PAYLOAD BYPASS
ok    [DENY-CLOSED-SCRIPT] dot cannot allow the same unreadable file payload
ok    [DENY-GIT] the same file payload inline reaches the git verdict
ok    [DENY ] the confined arm already refuses the source spelling
ok    [DENY ] the confined arm already refuses the dot spelling
799/799 passed
```
- Inline twin is REAL: fixture content is literally `git push` (`:96`), and the inline row denies with the git-rule pin (`:2629`). Refuting observation not found.
- Assertion FIRES and is identity-pinned, not substring: `reason == gate.CLOSED_SCRIPT_DENY and "Spell the command inline" in …` (`:2611-2621`). A stub allowing-always reddens rows 1-2; a stub denying-always reddens the 5 ALLOW controls.
- Both persona arms covered by construction, not by list: `mechanism = agent_type not in WRITE_CONFINED_AGENTS` (`:2493`) is the exact complement of the first `write_confined` disjunct (`:2479-2484`), so every persona hits either the closed-script arm or the allowlist arm.

**Acceptance 2** — GUARD may only say NO: SUPPORTED. `ALLOW` measured for `cat <payload>` on BOTH arms, bare `source`, bare `.`, and `<abs>/source <payload>` (rows 118-122 of the run). `.` is only tested at **command-word indices** (`_carrier_payloads:638`), so `graphify update .`, `rg -n x .`, `find . -name x` are untouched. `rg` over `.claude/`, `docs/`, `HYLLA.md`, `CLAUDE.md` finds **no** instruction that tells an agent to `source` anything → over-denial cost is ~0. Deny carries a remedy.

**Universal tier (METHODOLOGY §2.9).** Clause 1 quantifies over "any source or dot spelling". Instrument reaches **RANGES** for spelling: exact-word match runs *after* the shared resolver (`_prerender`, ANSI-C/quote-stripping tokenizer, `_word_break`, `_effective_cmd_index` skipping `ENV_ASSIGN`, redirections and `WRAPPER_GRAMMARS` incl. `command`/`builtin`/`env`/`nohup`/`exec` `:1685-1698`), so `\source`, `so''urce`, `$'\x73ource'`, `X=1 . f`, `builtin source f` all resolve to the pinned word rather than needing their own row; `$(echo source) f` dies earlier at `_effective_cmd_index → None` (UNNAMEABLE). The **capability set** `{source, "."}` is a 2-element literal, complete for every member of `SHELL_CMDS` (POSIX `.`; bash/zsh/fish `source`) — I found no third current-shell file carrier. Basename is deliberately NOT used here (`:652` uses `tokens[i]`), which is correct: `/x/source` is an external program, not the builtin.
LIMIT, stated honestly: I could **not execute** those evasion spellings — my own persona is allowlist-confined and the gate refused both my `probe()` shell function and a `PYTHONUTF8=1` prefix (refusals pasted below). Evasion-spelling coverage is therefore **VERIFIED by construction / SUSPECTED by measurement**; only the 10 committed rows are measured.

**Sizing re-derived** (planner recorded `0/0/0/0` — unstated, not merely drifted): `prod_files=1`, `prod_loc=+42/-5`, `prod_symbols=2 new` (`FILE_PAYLOAD_CMDS`, `_has_file_payload`) + 2 modified (`_carrier_payloads`, `CLOSED_SCRIPT_DENY`), `test_loc=+33` / 10 cases. Reported, not a finding (DL-241).

**MINOR-1 (resolves your discrepancy).** Builder's "pre-existing invalid-UTF-8 failure, 798/799" does **not** reproduce: I measure **799/799**. Cause SUSPECTED, not verified: `main()` reads `sys.stdin.read()` (`:2447`) in text mode and relies on a strict `UnicodeDecodeError` (`:2448-2449`), but under PEP 540 UTF-8 mode (`PYTHONUTF8=1`, or a C/POSIX locale auto-enabling it) stdin's handler is `surrogateescape`, so `\xff` decodes and the case lands on `not valid JSON: Extra data` instead — exactly the reason string in `docs/evidence/TG_F26_BUILD.md:17`. Fail-closed is preserved (still DENY); only the pinned *reason* changes. **Pre-existing, outside `TG-F26`'s diff.** I could not confirm it: the gate refused `PYTHONUTF8=1 python3 -B …` with *"environment assignment before an exempt script denied"*. Routed upward as an UNKNOWN, not guessed.

**MINOR-2.** Builder's baseline claim "788/789" is unverifiable here for the same reason; treat its MINOR line as environment-conditioned. Its falsifier arithmetic is independently consistent with my pre-image byte-read (`new_failures=2`, the two new rows going `got=ALLOW`).

**MINOR-3 (§8 comments).** `subagent_gate_test.py` new comment *"…would leave the bypass looking closed before this ruling exists"* is mild decision-history phrasing; §8 wants state, not provenance. Suggested replacement text, orchestrator's to apply — **OWED NON-WRITABLE FIELD EDIT** is not needed, this is a source comment outside my write scope: `…so a confined-only probe reports the bypass as ABSENT.` Everything else in the diff is WHY-register, no dates, no DL narrative.

**Shell-I/O directive: I received NONE this session.** Reporting its absence as required. All file reads via `Read`, all searches via `rg -n` (never `rg -r`, never `grep --no-ignore`). No listening socket bound. No git mutation, no file written.

Key paths: `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate_test.py`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/TG_F26_BUILD.md`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/09-2026-08-25-toolgate/TG-F26.json`.
