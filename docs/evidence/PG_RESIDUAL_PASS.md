OPUS FALLBACK PLANNER

**52 → 46.** One `block` call cleared six failures. No `anchor`, no `unblock` needed — the checker reports **zero** citation/anchor problems in this cascade; the report of "~52 anchor-ish failures" was wrong about the kind.

## Failure classification (all 52)

| # | Kind | Nodes | Reachable by my verbs? |
|---|---|---|---|
| 6 | Ordering on `crates/hylla-settings/src/prompt_group.rs` + seal-transitivity, all rooted in `PG-A4b` | PG-A4b × {A4b2, A4d, A4n, A5, E11} + DL-236 seal reach | **YES — FIXED** |
| 34 | OWED non-writable FIELD EDIT | see below | no (`set`/`replace`/`outcome`) |
| 8 | DL-212 breach: COMPLETE while `blocked_by PG-SEAL-r2` (pending) | PG-A1, PG-A2, PG-A4, PG-B1, PG-B4c2, PG-B5a1, PG-B6a, PG-H1 | no — and you told me to leave them |
| 2 | SPLIT VERDICT at plan-QA | PG-A, PG-B | no (ruling) |
| 1 | UNRUN build-QA over a complete target | PG-B4c2-build-qa-proof | no (dispatch + `outcome`) |
| 1 | ESCALATED with no discharge | PG-G3 | no (`create` + `comment`) |

## What I fixed

`python3 -B .claude/skills/cascade/node.py block docs/cascades/37-2026-09-07-prompt-groups --id PG-A4b --on PG-A4d` → `OK PG-A4b.json`

**Why that one edge and no other.** `PG-A4b` is a dead, superseded, no-builder record (`objective`: *"Historical blocked group-registry cut. PG-A4b2 owns the module and its registration; this node dispatches no builder."*) with `status: blocked` and an **empty** `blocked_by`. Empty blocked_by is what made it an unordered writer against five live owners of `prompt_group.rs` and what made it unreachable from the seal.

The five others already form a chain: `PG-A4b2 → PG-A5 → PG-A4n → PG-A4d`, with `PG-E11 → PG-A4n`, and `PG-A4b2` blocked on `PG-SEAL-r2`. `PG-A4d` is the chain's sink. `check_nodes.py:780` clears a pair when either is in `downstream_of` the other, so one edge onto the sink dominates all five pairs **and** the DL-236 seal reach. Cycle-checked: `rg '"PG-A4b"'` returns only its own file and its two twins — nothing blocks on it.

## Handed back — exact edits

**1. `PG-A4b` needs `supersede`, not a blocker (my edge is a workaround).**
The record carries no `superseded_by` field at all. Correct:
`node.py supersede <dir> --id PG-A4b --by PG-A4b2`
If supersession sets `status: failed`, `check_nodes.py:768` drops it from the file-owner collector entirely and my `PG-A4d` edge becomes redundant — remove it then with `unblock`.

**2. The 34 OWED edits are ONE tool gap, not 34 authoring tasks.** Sampled every one: they are `unknowns`, `seams`, and canonical `sizing`. `node.py` exposes **no writer for `unknowns` or `seams`** (create-only, `node.py:48`) and `node.py sizing` **appends** to `sizing_rederived` without rewriting canonical `sizing`. Every comment already carries verbatim replacement JSON. Nodes: PG-B4, PG-C1, PG-C1a, PG-C2, PG-C2b, PG-C2c, PG-C3, PG-C3b, PG-C4, PG-D1..D9, PG-D5b, PG-E1..E9, PG-G3, PG-G8b, PG-H2a, PG-H6, PG-H7.
One exception — **`PG-B5a1-build-qa-proof`'s owed edit is not a field at all**, it is a literal `node.py outcome ...` command the comment tells you to run.

**3. Split verdicts are REAL and are the root of the other 9 failures.** Both r2 rounds are graded:

| target | proof-r2 | falsification-r2 (Sol) |
|---|---|---|
| PG-A | `supported` | `refuted` — 3 BLOCKING |
| PG-B | `supported` | `refuted` — 1 BLOCKING |

`PG-SEAL-r2.blocked_by` names `PG-A-plan-qa-proof-r2` and `PG-B-plan-qa-proof-r2` — the *sealing* halves. So the seal is wired to the half that agrees, which is exactly what `check_nodes.py:1595-1598` refuses. **The seal cannot pass until this is ruled**, and that is why the eight DL-212 breaches exist. DL-237 caps at two rounds, so this needs your ruling, not a round 3.

**4. Two of Sol's PG-A r2 BLOCKING/MAJOR ordering findings are already DISCHARGED at HEAD — do not act on them.** `PG-A4c.blocked_by` now names `PG-A4b2` (not the superseded `PG-A4b`), and `PG-NUL-1.blocked_by` names `PG-A4b2`. The record moved after Sol graded. The third half of that BLOCKING — the two registry records owning `prompt_group.rs` with no edge — is what I just fixed.

**5. `PG-G3` ESCALATED, undischarged.** Text: *"whether the seal is a sealed trait gating the run-spec constructor, private `RunSpec` fields with a proof-taking constructor, or a proof-taking `Engine::run`. `hylla-runtime` depends on `hylla-workflow` so the reverse edge is unavailable."* This is a genuine design fork. Needs a node minted plus a `ROUTED TO <id>` comment, or a recorded drop.

**6. `PG-B4c2-build-qa-proof` is pending with no verdict while `PG-B4c2` is complete.** Needs a dispatched proof twin then `node.py outcome`.

## Confirmation

Called only `node.py block`, exactly once. No `anchor`, no `unblock`, no `set`/`replace`/`create`/`outcome`/`supersede`/`rerun`. No source file, no doc, no git, no cargo/pnpm. All reads via `Read`/`rg`; `cd` and heredoc attempts were refused by the gate and I did not route around them. I received no shell-preference/auto-mode directive this session.
