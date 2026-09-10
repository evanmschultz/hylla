NO EDIT SHIPPED. `CW-N51` is ALREADY BUILT AND COMMITTED at HEAD — this is the dispatched-at-finished-code class, not a build.

WHAT I FOUND

`git log -- .claude/hooks/agent_audit.py` shows `e2c51ca4 fix(hooks): the graphify-first audit rule applies to cascade personas` (Sep 8, 2 days before dispatch), touching exactly the two files this droplet is about: `.claude/hooks/agent_audit.py` +27/-3 and `.claude/hooks/agent_audit_test.py` +47/-1. That commit is precisely the described repair: it deleted `if not agent_type.startswith("ta-")` from `graphify_verdict` and replaced it with `carries_graphify_mandate`, deriving applicability from `CASCADE_PERSONA_PREFIX = "cas_"` plus `GRAPHIFY_EXEMPT_ROLES = frozenset({"research", "retro"})` keyed on the trailing role segment. Working tree is clean for `.claude/hooks/` — nothing uncommitted, no sibling WIP.

All four acceptance clauses hold at HEAD, byte-verified in `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit.py:413-452`. Clause 1: the verdict is computed, not sentinel-returned, for `cas_*`. Clause 2 RANGES: the predicate is a prefix derivation over the naming convention, and `ls .claude/agents/` confirms all 13 personas carry `cas_`. Clause 3: exemption stated as an exemption in the comment ("AN EXEMPTION, NOT AN ABSENCE OF THE RULE"), with the basis named — those roles ground in transcripts and outside sources, not this repo's code graph — and non-`cas_` utility agents fall out on the prefix test. Clause 4: the diff touched only `graphify_verdict`'s first branch and the two new module constants; `git_mutates`, `render_toon`'s tool/error/git/out-of-scope legs and `render_digest` are untouched.

THE BRIEF'S HEAD FIGURE IS STALE. It says "the suite is 21 of 21 at HEAD"; HEAD actually runs 29/29, because the eight `GRAPHIFY_CASES` rows this droplet was meant to add are already in `.claude/hooks/agent_audit_test.py:143-163` and `:294-301`, and `total` at `:330-331` already sums `len(GRAPHIFY_CASES)`.

FALSIFIERS — RUN, OBSERVED RED, REVERTED

I ran all three anyway, to prove the landed lock genuinely discriminates rather than merely existing. Each mutation touched only `agent_audit.py`, my sole declared path.

Falsifier 1, legacy prefix restored (`CASCADE_PERSONA_PREFIX = "ta-"`) — RED, exit 1, `24/29 passed`:

```
FAIL  [FAIL_NO_GRAPHIFY] GRAPHIFY: a cascade persona that never reached graphify is a violation
        got=N/A_NON_PERSONA agent_type=cas_rs_build
FAIL  [PASS] GRAPHIFY: a cascade persona that grounded first passes
        got=N/A_NON_PERSONA agent_type=cas_rs_build
FAIL  [LATE_AFTER_SUBSTANTIVE] GRAPHIFY: grounding after substantive work is still late
        got=N/A_NON_PERSONA agent_type=cas_rs_build
FAIL  [FAIL_NO_GRAPHIFY] GRAPHIFY: a persona name no roster could hold is still covered
        got=N/A_NON_PERSONA agent_type=cas_future_lens
FAIL  [PASS] GRAPHIFY: the same later persona passes when it grounds
        got=N/A_NON_PERSONA agent_type=cas_future_lens
```

Every one of the 21 pre-existing GIT_MUT/DIGEST/LINK/SENTINEL rows stayed green under it — the STAYS-GREEN prediction is confirmed, and it is the measured reason a rename went unnoticed for as long as it did. The exemption rows also stayed green, since a broken predicate and a real exemption print the same token; that identity is the whole hiding mechanism.

Falsifier 2, exemption dropped (`GRAPHIFY_EXEMPT_ROLES = frozenset()`) — RED, `27/29 passed`:

```
FAIL  [N/A_NON_PERSONA] GRAPHIFY: a research persona is exempt, not in violation
        got=FAIL_NO_GRAPHIFY agent_type=cas_research
FAIL  [N/A_NON_PERSONA] GRAPHIFY: a retro persona is exempt, not in violation
        got=FAIL_NO_GRAPHIFY agent_type=cas_retro
```

Clause-1 rows stayed green, so restoring the rule and preserving the exemptions are independently observable, exactly as the plan predicted.

Falsifier 3, derived predicate replaced by a literal roster of today's eleven mandate-carrying persona names — RED, exit 1, `27/29 passed`:

```
FAIL  [FAIL_NO_GRAPHIFY] GRAPHIFY: a persona name no roster could hold is still covered
        got=N/A_NON_PERSONA agent_type=cas_future_lens
FAIL  [PASS] GRAPHIFY: the same later persona passes when it grounds
        got=N/A_NON_PERSONA agent_type=cas_future_lens
```

The roster passed all six other graphify rows and died only on the ranging pair — the tier-RANGES lock is real, not decorative.

RESTORE PROVEN. After the third revert, `git diff --exit-code -- .claude/hooks/agent_audit.py` returned `DIFF_EXIT=0` and `git status --short .claude/hooks/` printed nothing. The suite re-runs `29/29 passed`, exit 0.

VALIDATION COMMANDS AND THEIR OWN EXIT STATUS. `python3 -B .claude/hooks/agent_audit_test.py` at HEAD: exit 0, 29 of 29 selected and passed, zero pre-existing rows changed verdict. Under falsifier 1: exit 1. Under falsifier 2: 27/29 (I read that run through an `rg` filter on stdout, so the shell status I captured was the filter's, not the suite's; the 27/29 line is the verdict and two rows are explicitly FAIL). Under falsifier 3: exit 1. After restore: exit 0, verified with a direct non-piped invocation.

SKIPPED TIERS. No cargo tier ran — this droplet touches no Rust and no crate, so `cargo check`/`nextest` have no scope here. Clippy, fmt, coverage and `cargo xtask ci` are the orchestrator's row and I did not run them. Nothing outside `.claude/hooks/agent_audit.py` was touched, transiently or otherwise.

TWO THINGS THE ORCHESTRATOR SHOULD ACT ON

The record's `paths` names only `.claude/hooks/agent_audit.py`, but acceptance clause 1 demands an oracle, and the only place an oracle for `graphify_verdict` can live is `.claude/hooks/agent_audit_test.py`. Had this droplet genuinely been unbuilt I would have returned BLOCKED on that scope gap rather than editing outside my paths — the objective itself says "the fix and its lock land together or not at all", which is a two-file acceptance under a one-file scope. The landed commit touched both, so the defect never bit; it is still a planner defect worth correcting before any similar droplet is cut.

Second, `.claude/hooks/agent_audit_test.py` also EXECUTES during a wave in the same sense `node.py` does — it imports the hook under test. Nothing collided here because I made no net change, but a future droplet editing this hook while agents are in flight has the executes-vs-writes hazard.

SHELL-I/O DIRECTIVE. I received no instruction this session preferring `cat`/`sed`/heredoc over the built-in tools. Reporting its absence as required. All file reads went through `Read`, all mutations through `Edit`; `rg`/`tail` were applied only to command output, never as a file-read vector, and I ran no `python3 -c` or `python3 -B -c` in any spelling. I bound no listening socket. I touched no file under `docs/`, wrote no outcome, and did not touch git state — only `log`, `show`, `diff` and `status` reads.

RECOMMENDATION. Land `CW-N51` against `e2c51ca4` rather than dispatching a rebuild; the falsifier evidence above is the acceptance evidence for that commit. Reconcile the cascade before the next wave — this record was pending over work that had already shipped two days earlier.

## Tools Used

graphify: `graph_stats`, `query_graph "agent_audit graphify_verdict hook applicability predicate"`, `get_node agent_audit.py`.

Read: `/private/tmp/claude-501/.../scratchpad/brief_CW-N51.txt`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/23-2026-08-31-cascade-writes/CW-N51.json`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit.py`, `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit_test.py` (offsets 130 and 280).

Edit (all on `/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit.py`, six edits, three mutate + three revert, net zero): prefix `cas_`→`ta-` then back; `GRAPHIFY_EXEMPT_ROLES` emptied then restored; derived predicate replaced by a literal roster then restored.

Bash: `wc -l .claude/hooks/agent_audit.py .claude/hooks/agent_audit_test.py` · `ls .claude/agents/ && git status --short .claude/hooks/ && git diff HEAD -- .claude/hooks/agent_audit.py` · `git log --oneline -8 -- .claude/hooks/agent_audit.py .claude/hooks/agent_audit_test.py` · `git show --stat e2c51ca4 && rg -n "graphify|mandate|carries" .claude/hooks/agent_audit_test.py` · `git show e2c51ca4 -- .claude/hooks/agent_audit.py` · `python3 -B .claude/hooks/agent_audit_test.py; echo "EXIT=$?"` (×3) · `python3 -B .claude/hooks/agent_audit_test.py 2>&1 | rg -n "GRAPHIFY|passed"` · `git diff --exit-code -- .claude/hooks/agent_audit.py; git status --short .claude/hooks/; python3 -B .claude/hooks/agent_audit_test.py | tail -3` · `python3 -B .claude/hooks/agent_audit_test.py > /dev/null; echo "SUITE_EXIT=$?"`.
