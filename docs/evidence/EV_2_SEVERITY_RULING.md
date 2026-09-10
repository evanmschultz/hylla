# EV-2-CORRELATION — the BLOCKING stands. Orchestrator ruling on the severity the lens handed up.

The build-QA falsification lens graded BLOCKING and explicitly declined to settle it, arguing both
readings and passing the ruling here. That is the right instinct and the finding is right too.

## The ruling

**BLOCKING, under DL-316's own bar.** That bar asks: *if this were left exactly as it is and a
builder ran, would the resulting CODE be wrong, or would the test that grades it be UNABLE TO FAIL?*
For two of the three scope columns the answer to the second half is **yes**. Neutralising
`n.branch = e.branch` or the `scope_kind` comparison in the VERIFICATION correlation leaves the
fixture GREEN, because the fixture builds a cross-scope twin on the `artifact_id` axis only.

This is not a record-shape gap, which is what DL-316 exists to keep out of the BLOCKING tier. It is
an oracle that cannot see the defect class its own droplet was minted to close.

## Why the asymmetry is the tell

The CANDIDATE correlation fixture in the same file deliberately builds twins on **all three** axes.
The VERIFICATION fixture builds **one**. Same file, same author, same defect class, different rigour —
and the record discloses none of it. The droplet's acceptance headline is a UNIVERSAL over the scope
columns while its ORACLE sentence enumerates a single one, which is the tier-3-enumeration-standing-in-
for-a-tier-2-range pattern that keeps producing false greens in this tree.

The lens also searched for a catching test elsewhere rather than assuming absence: the verification
correlation is reachable only through `sweep_orphan_embedding_windows`, cross-scope shared identities
exist in exactly two tests both in this file, and no test asserts on the production refusal string.
**Zero tests in the workspace grade verification-correlation `branch` or `scope_kind`.**

## What is owed, and what it is NOT

The repair is additive and cheap: two more `relocate_node` twins in the verification fixture — one at
`sweep-verify-a@draft`, one at `Scope::Corpus` relocated onto `(sweep-verify-a, main)` — mirroring the
candidate fixture. Twins in other scopes cannot disturb the unmutated result, since both queries filter
to the caller triple and the subquery matches scope exactly.

**This is NOT a re-cut.** One round is consumed, not two; the finding is a fixture gap with bytes to
repair, so the droplet is re-opened and rebuilt rather than superseded. The falsification twin is
`failed` and takes a replacement round via `rerun` once the repair lands.

**The counterexamples are VERIFIED BY CONSTRUCTION and SUSPECTED as to execution** — the lens is
read-only and could not mutate `vector.rs`. The rebuild owes the executed proof: run both mutations
BEFORE the fixture additions and observe GREEN (the gap), then again AFTER and observe RED (the close).
A repair that only shows the post-fix red has not demonstrated the gap it claims to have closed.
