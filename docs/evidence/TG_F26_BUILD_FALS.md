VERDICT: **SURVIVES** (0 BLOCKING · 1 MAJOR · 5 MINOR) — node `TG-F26-build-qa-falsification`, target `TG-F26`, commit `fcb8709b`.

**Line 1 (required declaration):** builder was gpt-5.6-sol; this Opus lens is the CROSS-FAMILY falsification lens per HYLLA.md §5. Sanctioned pairing, not a fallback.

**Shell-I/O directive: NOT received this session.** No instruction preferring `cat`/`sed`/heredoc reached me; nothing to refuse.

---

## Measured counts (re-derived)
- `git show --stat fcb8709b`: `.claude/hooks/subagent_gate.py` +42/-5, `.claude/hooks/subagent_gate_test.py` +33/-0.
- New prod symbols: 2 — `FILE_PAYLOAD_CMDS` (`subagent_gate.py:117`), `_has_file_payload` (`:605-626`). prod_files=1.
- New test rows: 10 (2 DENY-CLOSED-SCRIPT, 1 DENY-GIT twin, 2 confined DENY, 5 ALLOW guards). Suite total 789 → **799**.
- **`python3 -B .claude/hooks/subagent_gate_test.py` → `799/799 passed`, run twice, zero `FAIL` rows.**
- Restore verified independently: `shasum -a 256` = `533ad10c…663a` / `d761ec31…fb44`, byte-identical to the builder's block AND to `git rev-parse HEAD:` blobs `d02160d2` / `4491dd30`; `git status --short .claude/` empty. **Builder's restore claim: CONFIRMED.**

## Clause 1 — attacked, NOT refuted on its own refuting observation
Its REFUTING OBSERVATION is "any source or dot spelling that allows". I could not construct one. Spellings attacked, all reaching DENY-CLOSED-SCRIPT by derivation from real bytes:
`command|builtin|env|time|nohup|exec source f` (`WRAPPER_GRAMMARS:1685-1707` → `_effective_cmd_index:1979-2013` lands exactly on `source`) · `X=1 source f` (`ENV_ASSIGN:1988`) · `\source`, `"source"`, `$'source'`, `'.'` (shlex/ANSI-C decode before the exact-word test) · `if …; then source f; fi`, `{ source f; }`, `(source f)`, `! source f` (`command_word_indices:1911-1947` + keyword tables `:1794-1818`) · `eval 'source f'`, `bash -c 'source f'` (payload recursion `:2392-2400`) · `$(source f)` (`:2342-2350`) · `source $(…)` (opaque operand is still an operand) · `source -- f`, `source -h` · **`source f>g`** — `_redirection_span:463-474` matches only a token *starting* with an operator after an fd prefix, so `f>g` is an operand, not a skipped redirection. No under-denial found. `xargs/sudo/doas source f` → `UNNAMEABLE_CMD_DENY` before carriers (`git_segment_verdict:2098-2100`).

Coverage of the `closed_script and mechanism` gate (`:2404`) is complete: `mechanism = agent_type not in WRITE_CONFINED_AGENTS` (`:2493`) is the exact COMPLEMENT of the confinement set, so no persona escapes both arms.

## MAJOR — the clause's universal is Tier-3 (ENUMERATES); two same-class ALLOWs survive
`FILE_PAYLOAD_CMDS = frozenset({"source", "."})` is a two-element enumeration under a clause whose prose is universal: *"A command whose payload is the CONTENT of a file the gate cannot read does not ALLOW on the strength of its command word alone."*

1. **EXECUTED, and the builder's own suite pins it GREEN:** row `("a path merely ending in source is not the current-shell carrier", f"{FAKE_ROOT}/source {FILE_PAYLOAD}", BUILD, "ALLOW")`. That command's payload *is* the content of a file the gate cannot read, and it allows. Generalises: any executable path allows.
2. **DERIVED (not executed — see instrument limit):** `BASH_ENV=/private/tmp/x.sh bash -c 'true'` → `ENV_ASSIGN` skipped at `:1988`, `bash` → `_shell_payloads(['-c','true'])` → payload `true`, `closed=False` → **ALLOW**; bash started non-interactively expands `BASH_ENV` and sources that file. Identical capability, zero coverage. Siblings: `bash --rcfile/--init-file`, `ENV=` for other shells.

Aggravating: the `FILE_PAYLOAD_CMDS` docstring (`:112-117`) asserts *"This is a closed shell-language capability class, not a raw-text denylist."* It is closed over *builtins taking a file operand*, not over *ways to hand a shell a file it will source*. A closure claim a reader can breach stops the search — false-guarantee shape.

**Not blocking**, because the record's stated refuting observation is narrowed to source/dot spellings and none allows. This is a coverage gap against the clause's prose, and it belongs in a successor droplet, not an in-place repair.

## Clause 2 (GUARD) — SURVIVES
All 5 new ALLOW controls green; `_has_file_payload` keeps bare `source`, bare `.`, `source --`, `source <f` inert (`:605-626`). `rg` over `HYLLA.md`, `CLAUDE.md`, `docs/`, `.claude/` found **zero** agent-facing instructions running `source`/`.` in command position, so the over-denial blast radius is empirical near-zero. No control denies.

## MINOR
1. **Builder's evidence overstates a failure that does not exist.** `docs/evidence/TG_F26_BUILD.md:5` claims "one pre-existing invalid-UTF-8 assertion failure. Baseline was 788/789; final was 798/799." My two clean runs are **799/799**. Totals reconcile (789+10), pass counts do not. The row `stdin carrying an undecodable byte denies` (test `:2371-2375`) expects detail `"did not decode as UTF-8"`; the builder observed a JSON `Extra data: line 1 column 208` message instead, i.e. `b"\xff"` decoded in *their* stdin encoding. So the row is ENVIRONMENT-SENSITIVE, and the falsifier ledger's `failures=3 / new_failures=2` rests on an unproven "pre-existing" label. Falsifier conclusion still stands (the 2 new failures are exactly the 2 new DENY rows, mutating production in the forbidden direction), but the doc states a count false of the shipped tree.
2. **Two confined-arm rows assert a BARE `"DENY"`** (`source docs/cascades/…` / `. docs/cascades/…`, PLAN). The internal-failure handler also denies with exit 0, so a crash satisfies them. The suite's own idiom (`:2611-2621`, `:2629`, `:2600`) pins the reason string for exactly this reason; the builder pinned it for the oracle rows and not for these. Locally inconsistent, weakest rows in the set.
3. **The inline twin hardcodes `"git push"`** instead of deriving from `FILE_PAYLOAD.write_text("git push\n")` (test `:96`). Change the fixture bytes and the twin silently stops being a twin.
4. `sizing` on TG-F26 and on this QA node is all zeros. Measured: prod_symbols=2, prod_loc +42/-5, test_loc +33, prod_files=1. Telemetry only (DL-241/242), never a veto.
5. Evidence doc's *"Real-hook stdout-JSON probe: 8 selections"* is unreproducible — no artifact retained and 8 matches neither the 10 new rows nor the 2 oracle rows. Nothing is lost (the CASES rows already drive the real hook over stdin JSON), but the sentence corroborates nothing.

## Instrument limit — state this explicitly
This lens runs as a **write-confined persona**, and the gate under test refused `python3`, `bash` and `cd` for me. I could therefore run only the pinned suite; I could **not** execute the accept-vs-control probe the validation_plan names, nor drive the gate on arbitrary strings. Every spelling verdict above other than the 799 suite rows is **derived by reading real bytes, SUSPECTED not VERIFIED**. The `BASH_ENV` counterexample in particular wants an executed confirmation from an unconfined arm (Sol, or a builder probe) before it is booked as fact.

## OWED NON-WRITABLE FIELD EDITS (orchestrator applies; I wrote nothing under `docs/`)
- On `TG-F26-build-qa-falsification`: `--verdict supported --status complete`, evidence = this report + `799/799` twice + hash match `533ad10c…` / `d761ec31…`.
- Comment on `TG-F26` (exact text): `CARRIED MAJOR — coverage: FILE_PAYLOAD_CMDS is a two-element enumeration under a universal clause. Two same-class ALLOWs survive: (1) an arbitrary executable path with a file argument, pinned GREEN by this droplet's own row f"{FAKE_ROOT}/source {FILE_PAYLOAD}"; (2) BASH_ENV=<path> bash -c '<cmd>' — ENV_ASSIGN skipped at subagent_gate.py:1988, payload allowed, bash sources <path> non-interactively. Successor droplet, not an in-place repair. The FILE_PAYLOAD_CMDS docstring at :112-117 asserts closure it does not have.`
- Comment on `TG-F26` (exact text): `EVIDENCE CORRECTION — docs/evidence/TG_F26_BUILD.md:5 reports baseline 788/789 and final 798/799 with one pre-existing invalid-UTF-8 failure. Two independent runs of the shipped tree give 799/799 with zero FAIL rows. The row "stdin carrying an undecodable byte denies" (subagent_gate_test.py:2371-2375) is environment-sensitive: it expects "did not decode as UTF-8" and the builder's environment decoded the byte, yielding a JSON Extra-data message. Totals reconcile (789+10=799); the pass counts do not.`

Files: `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate_test.py`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/TG_F26_BUILD.md`.
