VERDICT: REFUTED — 1 BLOCKING, 2 MAJOR, 2 MINOR

**LINE 1 / DL-140 DECLARATION: OPUS FALLBACK LENS.** Sol/codex exhausted; falsification ran on the same family as the builder. Independent lens NOT obtained. Additionally I hold neither `Bash`-interpreter nor `Write`: `python3`/`bash` are refused for this persona by the very hook under grade, so **every ALLOW claim below is SUSPECTED (static, byte-derived), not VERIFIED-by-execution.** The `rg` absence proofs and the suite run ARE verified.

Graphify-first: `graph_stats` 21087 nodes / 54309 edges / 921 communities. (Hook files are not Rust; the graph carries no `.claude/hooks` nodes, so location was `rg` + `Read`.)

MEASURED COUNTS (clause 4) — `python3 -B .claude/hooks/subagent_gate_test.py` → **789/789 passed, exit 0** at HEAD. Record's 767→786 (+19) is arithmetically consistent with the diff (6 DENY-PROMPT + 4 ALLOW + 9-op loop = 19); the further +3 is post-02077788 drift, not this droplet. **Clause 4 SURVIVES.** Clause 3 SURVIVES (scanner is genuinely quote/backslash/brace-depth aware; storage-vs-expansion pair is real, not a quote pattern).

---

**F1 — BLOCKING. Clauses 1 and 2 refuted: `@`-transforms are NOT "every bash parameter-expansion operator", and a NON-`@` parameter-expansion operator re-evaluates its operand and executes.**
`.claude/hooks/subagent_gate.py:2205-2211` declares "The closed, documented bash set" and enumerates `U u L Q E P A K k a` — that is the closed set of `${p@op}` TRANSFORM operators only. Acceptance clause 2 demands a ruling on *every bash parameter-expansion operator*; the shipped enumeration silently narrows the class and never rules on `:-  :=  :?  :+  #  ##  %  %%  /  //  ^  ^^  ,  ,,  :off:len  !prefix*  #param`.

That narrowing is load-bearing, not cosmetic: **`${parameter:offset[:length]}` is an ARITHMETIC context**, and bash arithmetic evaluates a referenced variable's VALUE recursively, performing command substitution inside an array subscript. Counterexample, same shape as the closed `@P` bypass (stored single-quoted, so the mask correctly leaves it inert, so no sigil reaches any detector):

```
Y=abcdef; X='a[$(git push)]'; echo "${Y:X}"
```

Trace at the bytes: `_mask_substitutions` (:385-389) keeps the single-quoted assignment verbatim → no body recursed. `_reevaluating_param_ops` (:2229-2246) requires `command[i-2] == "@"`; for `${Y:X}` the char two before `}` is `:` → **no detection**. Remaining arms see an assignment and `echo`. Result: git mutation executes, gate ALLOWS. Clause 1's universal — "a command that reaches a git MUTATION … through a re-evaluating parameter expansion is DENIED, for every operator in that class" — is false; the class was defined to exclude the counterexample. Same route via `${arr[X]}` subscript and `echo $((X))` (`echo $((1+2))` is already a green ALLOW at `subagent_gate_test.py:1662-1663`).
Bash semantics corroborated: https://mywiki.wooledge.org/BashProgramming/05 · https://lists.gnu.org/archive/html/bug-bash/2014-06/msg00007.html · https://www.vidarholen.net/contents/blog/?p=716

This is exactly the tier-3 defect the brief warned of: the closed set was ranged over the wrong universe. Adding `:` to a list is the same defect with a bigger number — the ruling owed is *arithmetic-evaluating contexts*, not *one more operator char*.

**F2 — MAJOR (VERIFIED absence). Clause 5 refuted: `PROMPT_EXPANSION_DENY` contains a false-guarantee sentence.**
`.claude/hooks/subagent_gate.py:2265-2277` ships: *"…does not cover re-evaluation reached through eval/source/a here-doc, **which their own arms judge**."* `eval` has an arm (`EVAL_CMDS`, :111; `_eval_payload`, :582) and here-strings/here-docs have one (`_REDIR_OPS`, :454). **`source`/`.` has NO arm and no test.** Exact commands and output:
- `rg -n 'SOURCE_CMDS|"source"|\{"\."|\bsourcing\b' .claude/hooks/subagent_gate.py` → **zero output**
- `rg -n 'source' .claude/hooks/subagent_gate_test.py` → 7 hits, all the English word "source file"/"mv source"; none a `source`/`.` command case.
- `SHELL_CMDS` (:108) = `{sh,bash,zsh,ksh,dash,fish}` — does not include `source`.

So the sentence asserts coverage that does not exist, in the one guard clause that exists to stop that ("This repository is at twelve false-guarantee sentences"). Repair: delete "which their own arms judge" for `source`, or name `source`/`.` as uncovered.

**F3 — MAJOR (SUSPECTED). The scanner has no shell-comment awareness, so an apostrophe in a `#` comment desyncs its quote state and hides `@P` for the remainder of the command.**
`rg -n 'comment|interactive_comments' .claude/hooks/subagent_gate.py` → the ONLY hit is `_sed_script_writes` (:1014), a *sed* `#`, not a shell comment. `_prerender` (:284-332), `_mask_substitutions` (:355-409) and `_reevaluating_param_ops` (:2229-2246) all treat `'` as a quote unconditionally. Breaking input:

```
X='$(git push)' # it's stored
echo "${X@P}"
```

Bash (non-interactive: `#` after whitespace always begins a comment) executes `git push` at expansion time. Scanner trace: `'`→sq on, `'`→sq off, then the apostrophe in `it's` → sq **on**, and it never closes; `"`, `${`, `}` for the rest of the string are all skipped under `not sq` guards → `found == set()` → no deny. Reachability caveat, stated honestly: this needs a newline in the command string, which HYLLA §11 notes triggers a harness permission prompt — a HUMAN gate, not this one. It is a detector evasion of the *same* route, so clause 1's universal does not survive it either, and clause 5's stated limits do not name it.

**F4 — MINOR. Dead constant.** `_PARAM_TRANSFORM_OPS = frozenset("UuLQEPAKka")` (:2210) is never read — `rg -n '_PARAM_TRANSFORM_OPS' .claude/hooks/*.py` returns exactly one hit, its own definition. Documentation masquerading as code; the enumeration it encodes is executable only through the test loop, not through it.

**F5 — MINOR. The oracle's message pin is partly a declared-value readback.** `subagent_gate_test.py:2586-2593` grades `reason == gate.PROMPT_EXPANSION_DENY` — the expectation is imported from the value under test, so any rewrite of the message body passes. Only the two `in gate.PROMPT_EXPANSION_DENY` phrase checks carry real content, and they are self-checks on the constant, not on the emitted verdict. Net: the message CONTENT outside those two phrases has no oracle.

---

WHAT I GENUINELY TRIED AND COULD NOT BREAK: line-continuation split of `@P` (`"${X@\<newline>P}"`) — `_prerender:306-312,316-319` removes `\`+newline including inside double quotes, so it rejoins and is caught. `$'…'` spellings — prerender decodes and re-emits single-quoted, matching bash inertness, and its `'\''` re-encoding keeps the scanner's quote parity correct. Nested `${X:-${Y@P}}`, `${@@P}`, `${X[@]@P}`, `${!X@P}` — all end `@P}` at nonzero depth → caught. Backslash-escaped `\${X@P}` → correctly inert both in bash and in the scanner. `bash -c` carrier escaping in `_bc` → outer stays single-quoted, detection fires on the recursed payload, which is the correct seam.

PROCESS: no shell-I/O-preference directive was received this session — reporting its ABSENCE as required. No file was written; no `node.py` call was made; `git` used read-only (`show`). Orchestrator must land the outcome on `docs/cascades/09-2026-08-25-toolgate/TG-EXPAND-P-build-qa-falsification.json` as `--verdict refuted --status failed`.

Sources: [Greg's Wiki — BashProgramming/05](https://mywiki.wooledge.org/BashProgramming/05) · [bug-bash: Arithmetic + array allows for code injection](https://lists.gnu.org/archive/html/bug-bash/2014-06/msg00007.html) · [Vidar's Blog — Bash's white collar eval](https://www.vidarholen.net/contents/blog/?p=716)
