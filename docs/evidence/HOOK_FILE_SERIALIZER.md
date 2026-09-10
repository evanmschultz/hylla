CROSS-CASCADE SERIALIZER ON `.claude/hooks/subagent_gate.py` AND ITS TEST — held by the orchestrator, because `blocked_by` cannot express it.

FOUR live droplets declare BOTH of those files in `paths`, and they span two cascades: `TG-F26` and
`TG-EXPAND-P` in `09-2026-08-25-toolgate`, `CW-N29o` and `CW-N29k` in `23-2026-08-31-cascade-writes`.
A reconcile sweep found all six pairs unordered. `node.py` refuses a `blocked_by` naming a node
outside its own cascade directory, so only the two WITHIN-cascade edges could be written:
`TG-EXPAND-P` now waits on `TG-F26`, and `CW-N29k` waits on `CW-N29o`. The four cross edges are
INEXPRESSIBLE as fields and live here instead.

**DISPATCH ONE OF THESE FOUR AT A TIME, IN THIS ORDER**, which is the reconcile sweep's, derived from
what each droplet actually consumes rather than from convenience:

1. `TG-F26` — closes the unreadable file-payload gap: `_carrier_payloads` handles shell commands and
   `eval`, but neither `source` nor `.` feeds its file payload into the refusal.
2. `CW-N29o` — the required function-substitution position table and shared substitution-body masking
   are absent; the existing mask covers other substitution forms.
3. `TG-EXPAND-P` — completes the operator enumeration. `02077788` already implements the `@P` arm and
   MUST BE PRESERVED; the clause requires EVERY parameter-expansion operator and the ALLOW table
   covers only `@` transforms, which is why its own falsification lens found `${p:offset}` escaping.
4. `CW-N29k` — locks the two docstrings' shell examples to executable cases; `_paren_words` still
   makes an unlocked whitespace claim.

**WHY SERIAL RATHER THAN SPLIT BY REGION:** these four all edit the SAME predicate family in one
file, not disjoint regions of it, and each one's test additions read the neighbouring behaviour. A
region split here would produce four builders each believing it owns the shape of the same function.

**THE ONE SAFE PARALLEL PAIR:** `EV-2-CORRELATION` and `MD-21` touch neither hook file and may run
alongside whichever hook droplet is active.

*Falsifiable: two of these four dispatched concurrently; a fifth droplet declaring either hook file
without appearing in this ordering.*
