# T0 — eviction identity — CONVERTED, this file is a POINTER

> **SUPERSEDED 2026-08-09. The live cascade is `docs/cascades/01-2026-08-09-t0-eviction/` — 22 JSON node
> records, one file per node, schema `docs/cascades/FORMAT.md` (DL-210 convert-on-touch).**
> Validate with `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/01-2026-08-09-t0-eviction`.
>
> **Do not read the old node table for current state and do not restore it.** Two live sources for
> one cascade is the contradiction class DL-203 exists to kill; that is why this file was reduced
> to a pointer the moment the conversion verified GREEN, rather than left alongside.
>
> The full prior content is in git history (`git show 43c19931:docs/cascades/01-2026-08-09-t0-eviction.md`).
> **This stub is kept, not deleted, because deletion is consent-gated (HYLLA.md §12).**

## What the conversion changed, so nothing is silently lost

- **Node count 17 → 22.** The source table had **17** rows. Two (`T0-QP`/`T0-QF`) were dropped, so
  **15 carried over**; two of those 15 were RENAMED into the build-QA twins (next bullet); the
  orchestrator then authored **6** new plan-QA nodes independently per §4.6; and the cascade ROOT
  `T0` lives in `cascade.json`. 15 + 6 + 1 = 22.
  *(An earlier version of this line said "15 → 22 … minus the two", which double-subtracted the
  dropped rows, double-counted the renamed pair as newly authored, and summed to 21.)*
- **`T0-QP`/`T0-QF` are GONE by id.** They predate §4.6's derived naming and were unresolvable as
  written. Every `blocked_by` naming them now names `T0-plan-qa-proof` /
  `T0-plan-qa-falsification`. Same targets, same phase, same lenses.
- **`T0-C1`/`T0-C2` were RENAMED to `T0-build-qa-proof` / `T0-build-qa-falsification`.** They were
  already T0's build-QA twins in every respect — blocked by all children, targeting T0, phase
  `build` — but their non-derived ids meant the checker's twin assertion could not see them, so a
  `complete` T0 would have passed with its integration QA structurally invisible. `T0-C3`'s
  `blocked_by` and the root's acceptance text were repointed.
- **Three anchors had DRIFTED** in the source and are corrected in the records:
  `mint.rs:143 → :144` (`concept.Concept`), `scope.rs:36-45 → :51`
  (`corpus_concept_namespace`), and the `HYLLA.md §10` citation resolved to `HYLLA.md:556`.
  All three orchestrator-verified against real bytes.
- **One source UNKNOWN is RESOLVED:** `surfaces/lockfile.rs:811 locator: None` is **TEST** code —
  that file's `#[cfg(test)]` opens at `:479`. It is NOT one of DL-208's locator-less production
  kinds and is out of T0 scope.

## Still open, carried into the records

`T0-FORK` remains a **human-verify** gate: the cascade cannot descend past it without a dated
developer ruling on FK-1 and FK-2. That ruling is **not owed yet** — `T0-R1`/`T0-R2` run first and
produce the recommendation it rests on.

`T0-D1`/`T0-D2` sizing is still `(sub-plan)`: no DL-143 arithmetic exists for either, so their
plan-QA has nothing to re-derive against until they decompose. Their `unknowns[]` say so
explicitly, and the zeros in their `sizing` are **placeholders, not measurements**.
