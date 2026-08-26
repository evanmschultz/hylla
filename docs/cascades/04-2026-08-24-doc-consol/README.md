# doc-consol — SUPERSEDED by `docs/consolidation/`

This cascade was retired mid-flight by developer ruling: *"we need to discuss everything that needs
to be deleted, added, consolidated etc. so don't cascade it."*

The work it existed to do was done instead as **eight parallel research slices** writing to
`docs/consolidation/`, with the synthesis in `docs/consolidation/PLAN.md`. Go there.

The 26 node records and the two authored artifacts (`CLAIM_SCHEMA.md`, `CORPUS_MANIFEST.md`) are in
`superseded/`, which the checker does not scan — it globs `*.json` non-recursively. They are kept,
not deleted: `CLAIM_SCHEMA.md`'s claim vocabulary and modality rules were carried forward into the
consolidation row format, and the records hold the audit trail of two plan-QA rounds.

## Why it was retired, recorded because the reason generalizes

Its corpus boundary was wrong **twice, in the same direction**. First `app/` was excluded
wholesale. When plan-QA refuted that, it was replaced with a `find app -maxdepth 1` enumeration —
which is the same directory-shaped rule wearing a disguise, and it missed nine nested files
including one carrying implementation and normative claims. The real corpus is **58** tracked
markdown files; the manifest's final count said 42.

Two rounds of adversarial QA caught the boundary error both times and it was re-made both times.
That is a planning failure the cascade machinery could not fix, because the machinery was validating
the *structure* of a plan whose *scope* was wrong — every node record was GREEN throughout.

The replacement carries no such boundary: `git ls-files "*.md"` is the enumeration, and each of the
eight slices adjudicates its files individually with quoted bytes.

## One residual worth knowing

`inventory/` is empty. The fifteen research lanes never dispatched — the seal was still held when the
cascade was retired. No inventory rows were lost, because none were ever produced.
