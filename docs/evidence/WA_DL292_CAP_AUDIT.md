# DL-292 audit — the plan-QA cap fired on WA

DL-237 caps plan-QA at two rounds. Both rounds ran on the WA contract and round 2 split:
`WA-plan-qa-falsification-r2` REFUTED (3 BLOCKING, 5 MAJOR, 3 MINOR) while `WA-plan-qa-proof-r2`
reported SUPPORTED with 4 MAJOR. One lens refuting IS the verdict, so the contract failed.

DL-292 requires the shared cause be audited before the target is superseded or re-cut, rather than
a third reading being attempted. This is that audit.

## The shared cause

**The three BLOCKING findings are one defect wearing three faces: the WA contract graded
BEHAVIOUR that no droplet in the tree was made to AUTHOR.**

- `WA-6.json:35` — a compiled `EventName` enum satisfies the clause, so the clause cannot fail. The
  droplet was asked to prove a name round-trips without first being asked to open the vocabulary.
- `WA-13.json:29` and `WA-14.json:33` — resume and expiry assert ORDERING, not causality. Nothing in
  the tree made the causing event id structurally unomittable, so an implementation that records no
  cause passes both clauses.
- `WA-11W.json:21` — grades an escalation stanza in a `cascade.json` declaration that **no droplet in
  the cascade authors**. Its `paths` are the test alone and its production sizing is zero.

The common shape: **an oracle over a property the plan never gave anyone the job of creating.** That
is why a second reading could not fix it — the defect is in the decomposition's coverage, not in how
the clauses were worded, and re-reading the same tree returns the same finding.

## Why this is a defect in the plan and not in the lens or the brief

DL-292 asks whether the repeat refutation came from misleading docs, a checker that accuses wrongly,
or a brief pointing the lens at the wrong contract. None applies: both rounds cited real record bytes
with re-derived coordinates, the checker was not involved in any of the three BLOCKING findings, and
the briefs were rendered from the records rather than typed. The lens read the tree correctly twice.

## Disposition

Re-cut, not revised. `WA-R3` supersedes the defective leaves and adds the authoring droplets the old
tree lacked: the vocabularies stop being compiled enums, the causing event id becomes structurally
unomittable via a constructor rather than by instrumenting sites one at a time, and the same droplet
that grades the escalation stanza now authors it. Executed supersessions: `WA-11`→`WA-11C`,
`WA-13`→`WA-R3-13`, `WA-14`→`WA-R3-14`, `WA-11W`→`WA-R3-11W`.

`WA-11P` is NOT superseded — it is a live scope fork recorded in `WA-R3.unknowns`, and it needs an
owning seam with explicit paths or an explicit retirement. It is the one open item from this audit.

## Residual, stated rather than papered over

`WA-SEAL` still reports RED because it must block every plan-QA twin in the cascade and
`WA-plan-qa-proof-r2` is terminal. The obligation genuinely moved to `WA-R3`'s own twins, but the
tooling cannot express that: `rerun` is refused by the DL-237 cap and `supersede` is refused on a QA
lens by construction. So the cap's blocking state survives its own discharge. **This is a gap in the
cascade tooling, not an unmet obligation** — the audit DL-292 asks for is this document, and the
re-cut it asks for is `WA-R3`.
