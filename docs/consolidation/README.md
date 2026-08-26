# Consolidation analysis — working output

Not a cascade. Each researcher owns a slice, writes ONE file here, and returns only a terse
summary. The orchestrator synthesizes these into a single table and plan for the developer.

## Row format — every finding is one row

| doc:line | claim (one line) | verdict | disposition | note |

**verdict** — what is TRUE of this claim right now:
- `WIRED` — in code AND reachable from a production call path. Name the path.
- `ORPHANED` — the symbol exists, but every caller is a test or an example. Name the search that proved it.
- `PLANNED` — not in code. Normal for a plan; not a defect.
- `STALE` — was true, is not now.
- `CONTRADICTED` — another doc, or the code, says otherwise. Name the other side.
- `DUPLICATE` — the same claim lives elsewhere. Name the other location.
- `UNVERIFIED` — could not settle it. Say what you ran.

**disposition** — what should HAPPEN to the text:
- `DELETE` — finished and recorded elsewhere; the doc no longer needs to carry it.
- `KEEP` — still true and still load-bearing.
- `CONSOLIDATE -> <file>` — belongs in exactly one place, and that place is not here.
- `FIX` — true intent, wrong bytes.
- `ASK` — needs a developer ruling.

## Two rules that decide most rows

**A symbol with zero PRODUCTION callers is not shipped.** It is `ORPHANED`, never `WIRED`.
Measured examples: `crates/hylla-runtime/src/routes.rs` `to_harness_profile` (only its own tests
call it), and `hylla-workflow`'s `Engine` (referenced outside its crate only from tests and one
example).

**A normative MUST is never `DELETE`, even when the code currently satisfies it.** `HYLLA.md` §1
declares itself normative architecture and says outright it is not a status report. Deleting an
invariant because today's code happens to match it destroys the invariant. Those rows are
`KEEP`, or `CONSOLIDATE` if they are duplicated.
