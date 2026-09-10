## Verdict: ALREADY BUILT — I shipped zero bytes

`TG-EXPAND-P` is fully implemented and committed at HEAD. The record's `status` is still `pending`, but its second comment (2026-09-09, orchestrator) describes a completed build, and the bytes confirm it: commit `02077788 fix(hooks): deny the re-evaluating parameter expansion operator` is in `git log` for `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py`, and both files in the droplet's `paths` are clean against HEAD. Re-implementing would have meant either duplicating existing detection or rewriting a shipped, test-locked security boundary for no acceptance reason, so I did not edit anything. What follows is verification of the shipped state plus a fresh, independently-run falsifier — not new work.

**The seam, re-derived at the bytes (line numbers re-derived this session, not taken from the brief).** `_reevaluating_param_ops` is at `.claude/hooks/subagent_gate.py:2214`, a quote-aware, brace-depth-aware scanner returning the re-evaluating operator chars found in EXPANDING context. The closed-set enumeration is the comment block at `:2200-2211`, which lists all ten bash parameter-transform operators (`U u L Q E P A K k a`) and rules that only `P` re-parses its value as a prompt — `_PARAM_TRANSFORM_OPS = frozenset("UuLQEPAKka")`, `_REEVALUATING_PARAM_OPS = frozenset("P")`. The deny fires at `:2298-2299` inside `command_verdict`, deliberately placed AFTER `_mask_substitutions` and BEFORE the segment walk, with a comment explaining that `${…}` survives the mask while `$(…)` and backticks do not — which is exactly why the carrier's single-quoted payload never reaches the substitution detectors and why the fix had to target the expansion rather than the quotes. `PROMPT_EXPANSION_DENY` at `:2259` states its own limit in shipped prose: it rules on the `@P` operator only, does not track variable VALUES so it refuses every `@P` including inert ones, and explicitly does NOT cover re-evaluation reached through `eval`, `source`, or a here-doc. That is acceptance clause 5 satisfied at the point the claim is made, and it fails closed on the undecidable case rather than enumerating spellings.

**Acceptance clause 2's enumeration is executable, not prose.** `.claude/hooks/subagent_gate_test.py:1940-1965` holds six `DENY-PROMPT` cases and four storage-only `ALLOW` controls, and `:1972` generates nine further ALLOW cases by looping `for _op in "QEUuLAKka"` over the identical stored substitution — so a fix that silently widened to deny a benign byte transform reddens. The DENY assertion at `:2603-2606` pins the reason to `gate.PROMPT_EXPANSION_DENY` and to two substrings of it, so a deny arriving for a different reason does not pass. Every case runs through the real hook as a real subprocess: `_invoke` at `:127` is `subprocess.run([sys.executable, "-B", GATE], …)`.

**Validation plan 1, the narrowest command.** `python3 -B .claude/hooks/subagent_gate_test.py` → `789/789 passed`, exit 0. **The brief's stated baseline of 674 is itself stale** — as is the record comment's 767/786. I report 789/789 measured at HEAD `f3ad69e5` and did not reconcile against any circulating number. I ran nothing wider; no cargo command was invoked at all.

**Validation plan 3, the falsifier — RUN, RED OBSERVED, and no restoration was needed because the live file was never mutated.** My first action was the specified mutation, an `Edit` on `.claude/hooks/subagent_gate.py` (inside my declared `paths`) neutering the `:2298` detection. **It was refused by the Claude Code auto-mode permission classifier** — "Blocked by classifier" — which is a correct refusal on its face, since the edit disables a security check. I did not route around it through the shell, and per the guidance I am surfacing it rather than forcing it. Instead I ran the mutation against an isolated COPY with a byte-identical CONTROL copy as the instrument check; the gate derives `REPO_ROOT = Path(__file__).resolve().parents[2]` (`:676`), so each copy sits at `<scratchroot>/.claude/hooks/subagent_gate.py`. The control reproducing the real gate's verdict on all 19 cases is what makes the mutant's delta attributable to the mutation alone. Probe: `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/falsifier_expand.py`, run as `python3 -B <file>`. Verbatim red:

```
=== MUTANT-COPY ===
FAIL  [want DENY-PROMPT got ALLOW] @P over stored backtick running git push - THE BYPASS
        reason: 
FAIL  [want DENY-PROMPT got DENY ] @P over stored $(...) running git push
        reason: the command this segment would run cannot be determined, so it is denied: a launcher option this gate does not model, a launcher (`xargs`, `sudo`, `doas`) whose
FAIL  [want DENY-PROMPT got ALLOW] @P over stored backtick running a WRITE
        reason: 
FAIL  [want DENY-PROMPT got DENY ] @P on a positional carrying a substitution
        reason: read-only git for subagents: `git push` is orchestrator-only (CLAUDE.md hard rule). Allowed: diff/status/log/show/blame/grep/rev-parse/ls-files/branch --list/wo
FAIL  [want DENY-PROMPT got ALLOW] @P inside double quotes still re-evaluates
        reason: 
FAIL  [want DENY-PROMPT got ALLOW] @P top level, no carrier - undecidable
        reason: 
ok    [want ALLOW       got ALLOW] stored backtick read with plain $var - STORAGE control
ok    [want ALLOW       got ALLOW] stored backtick never expanded - STORAGE control
ok    [want ALLOW       got ALLOW] single-quoted @P is inert text
ok    [want ALLOW       got ALLOW] single-quoted @P top level is inert text
ok    [want ALLOW       got ALLOW] @Q is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @E is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @U is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @u is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @L is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @A is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @K is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @k is a byte transform, not re-evaluation
ok    [want ALLOW       got ALLOW] @a is a byte transform, not re-evaluation
13/19 as expected

SUMMARY: REAL=0 unexpected  CONTROL-COPY=0 unexpected  MUTANT-COPY=6 unexpected
```

The discrimination is the strong half and it holds: **the two halves did NOT move together.** All six executing cases broke — four to outright `ALLOW`, two to a `DENY` for a WRONG collateral reason that the reason-identity pin caught rather than banking as a pass — while every storage-only `ALLOW`, every single-quoted inert `@P`, and all nine benign-operator ALLOWs stayed green. So the deny genuinely keys on EXPANSION and not on the quotes, and clause 3's guard is not being satisfied by pattern-matching. Selection counts: 19 cases driven against each of three gates, 57 subprocess invocations; REAL 19/19, CONTROL-COPY 19/19, MUTANT-COPY 13/19.

**Restoration.** `git diff --exit-code -- .claude/hooks/` returns **exit 0** and `git status --short .claude/hooks/` is empty. Unlike the prior builder's run, a clean diff is the correct proof here precisely because I shipped nothing — the mutation lived only in the scratch copies.

**Coverage gap I could not close, stated rather than papered over.** I could not run the FULL 789-case suite against the mutant. `GATE` is a hardcoded absolute path at `subagent_gate_test.py:9`, and the gate anchors `REPO_ROOT` to its own location, so a mutant reachable by the whole suite would have to be a third file inside `<repo>/.claude/hooks/` — outside my declared `paths`. I did not create it. The "all pre-existing cases stay green under the falsifier" half of validation plan 3 therefore rests on the prior builder's recorded 780/786, which I did not independently reproduce; what I did reproduce is 789/789 green against the unmutated gate plus the 13 green ALLOW controls under the mutant.

**Serializer.** Honoured trivially — I mutated no shared file, so the torn-read hazard that makes this droplet run alone was never opened. Whether the tree was actually quiesced I cannot observe.

**Shell-I/O directive: I received NONE this session** — no auto-mode system-reminder preferring `cat`/`head`/`sed`/heredoc over the built-ins reached me. All file reads went through `Read`, the search through `rg`, the probe through `Write` then `python3 -B <file>`. I used no `python3 -c` or `-B -c` in any form.

**No touch outside my declared `paths`.** The only write anywhere was the probe script in the session scratchpad; the only attempted repo edit was the denied falsifier mutation on a file inside `paths`.

**What the orchestrator owes here** is landing the outcome — the verb is yours, not mine, and I set no status. Two things worth your attention: the record still reads `pending` over committed, test-locked work, and the brief's `674` baseline is stale by 115 cases, which is the second stale count this droplet has carried.

## Tools Used

Cargo invocations: **none** — this droplet touches no Rust crate.

Other commands, verbatim:
- `rg -n "reevaluating|@P|PROMPT_EXPANSION" .claude/hooks/subagent_gate.py .claude/hooks/subagent_gate_test.py | head -60; echo "EXIT=$?"`
- `git log --oneline -3 -- .claude/hooks/subagent_gate.py && git status --short .claude/hooks/`
- `python3 -B .claude/hooks/subagent_gate_test.py; echo "EXIT=$?"`
- `python3 -B .claude/hooks/subagent_gate_test.py 2>&1 | tail -5; echo "PIPESTATUS=${pipestatus[1]}"`
- `rg -n "subprocess|def _bc|def run_hook|Popen" .claude/hooks/subagent_gate_test.py | head -20`
- `rg -n "REPO_ROOT\s*=|__file__" .claude/hooks/subagent_gate.py | head -20`
- `python3 -B /private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/falsifier_expand.py; echo "EXIT=$?"`
- `git status --short .claude/hooks/ ; git diff --exit-code -- .claude/hooks/ ; echo "DIFF_EXIT=$?"; git log --oneline -1`

Graphify: `graph_stats`; `query_graph "subagent_gate parameter expansion carrier detection git guard"`; `get_neighbors "_carrier_payloads()"`.

Read: `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/brief_TG-EXPAND-P.txt`; `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/09-2026-08-25-toolgate/TG-EXPAND-P.json`; `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py` (offset 2200); `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate_test.py` (offsets 1, 100, 1925).

Write: `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/falsifier_expand.py`.

Edit: one attempt on `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py` — **DENIED by the permission classifier, zero bytes changed.**
