# Dead seals — the single mechanism blocking cascade closure

Measured 2026-09-06 over `docs/cascades/`, script `deadseals.py` (scratchpad), corroborated by
`check_nodes.py` per directory.

## Result

**15 of 34 cascades hold a seal blocked on a lens that is `failed` with no non-failed successor
round.** A seal blocked on a terminal node can never start, so no builder in that cascade can ever
dispatch and the cascade can never close.

| cascade | seal | seal status | dead blockers |
|---|---|---|---|
| 20-temporal-range | TR-SEAL | pending | 13 |
| 01-t0-eviction | T0-SEAL | pending | 8 |
| 18-d25 | D25-SEAL | pending | 8 |
| 14-temporal-proof | TP-SEAL | pending | 7 |
| 03-emb-batch | EB-SEAL | pending | 4 |
| 15-capability-mint | CM-SEAL | in_progress | 3 |
| 05-tooling · 07-seal-enforce · 08-seal-migrate · 12-mvp-parallel · 13-d25-slice · 28-prompt-templates · 30-spawn-marker-scope | — | — | 2 each |

`07-seal-enforce`'s seal is `complete` while still holding two dead blockers, so the state is
reachable in both directions.

## The mechanism

A lens refutes → the lens record goes `failed` → `LEGAL_NEXT` makes `failed` terminal → the seal
that blocks on it can never start. The only exit is a successor round via `node.py rerun`, which
repoints holders. **DL-237 caps plan-QA at two rounds.** A plan refuted twice therefore yields a
permanently dead seal.

This is not carelessness. It is the documented failure flow executed correctly, with one manual
step — mint the successor and repoint — whose omission is invisible until someone counts.

## Why it went unseen

`check_nodes.py` reads exactly one cascade directory per invocation and nothing invokes it
automatically. `cas_audit` reconciles a single delegate against a single dispatch and its output
contract cannot express a graph property. `cas_retro` runs once at cascade close — and only one of
thirty roots has ever closed. No instrument in the repo looks at the whole record graph.

## Corollary

Any ruling that resolves a dead seal resolves it for all fifteen. The blocker is one mechanism, not
fifteen situations.

## Falsifiable

Re-run the script. If a cascade listed here has a non-failed higher round of every failed blocker
family, the entry is wrong.
