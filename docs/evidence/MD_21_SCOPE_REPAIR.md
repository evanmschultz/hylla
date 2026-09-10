# MD-21's `paths` was too narrow to satisfy its own acceptance — a PLANNING defect the builder caught

The rebuild returned **BLOCKED with zero mutations**, which is the DL-242 behaviour this process wants
and is a high-value return rather than a failure. Its reasoning holds at bytes:

- Acceptance clause 1 pins the artifact at exactly `app/tests/e2e/fixtures/embedding-declaration.json`,
  so RELOCATING it out of the enumerator's reach would violate the clause.
- `app/tests/e2e/settled-summary.spec.ts` enumerates every non-directory entry beneath `tests/e2e/`
  recursively, filtering on nothing, so it NECESSARILY claims that artifact.
- Therefore the file needs a LEDGER disposition, and writing one means editing
  `settled-summary.spec.ts` — which was not among MD-21's three declared paths.

**The droplet could not be built as specified.** Adding the artifact and disposing of it in the ledger
are one indivisible act: the tripwire's own docstring says adding an entry without deciding FAILS, so
a droplet that introduces the entry OWNS the decision. That is the same principle DL-315 states for
input contracts — the change that creates the obligation owns discharging it.

`app/tests/e2e/settled-summary.spec.ts` is now MD-21's fourth path.

## The disposition, so the builder is not left to guess a value that carries meaning

The builder judged `"not-readiness"` correct and `"fixture"` wrong, on the ground that `fixture`
specifically means readiness-test material and this JSON is a declaration artifact rather than
readiness input. That reading is adopted. A builder forced to pick between two dispositions it
believes are both wrong would have written a false entry into a tripwire whose whole value is that its
entries are true.

## Cross-cascade serializer, orchestrator-held

`CORS-B1` in `34-2026-09-06-devserver-cors` also declares `settled-summary.spec.ts`. `node.py` refuses
a `blocked_by` across cascade directories, so the edge is inexpressible and lives here. **No live
contention exists today:** `CORS-B1` is `pending` behind `CORS-SEAL`, which is also `pending`, so
DL-212 forbids it dispatching at all. **MD-21 goes first.** If `CORS-SEAL` closes before MD-21 does,
re-read this file before dispatching `CORS-B1`.

*Falsifiable: `CORS-B1` dispatched while MD-21 is non-terminal; a LEDGER entry for this artifact
carrying any disposition other than the one its own semantics support.*
