# DROP_N — Closeout

Written once at drop close. See `workflow/drops/WORKFLOW.md` § "Phase 7 — Closeout" for the full step list.

- **Closed:** YYYY-MM-DD
- **Final commit:** <sha>
- **CI run:** <gh run url>

Hylla currently runs **lean closeout** (single orch, only two aggregations: refinements + Hylla feedback). Ledger and wiki rollups are deferred — when we want them later this template grows.

**Failures retention.** Every QA round, every builder round, every plan revision stays in tree forever. Never `git rm` plan / QA / builder artifacts.

## Hylla Feedback Aggregation

<Roll up every `## Hylla Feedback` subsection from `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, and `BUILDER_QA_FALSIFICATION.md`. Deduplicate. Append the consolidated entry to the project-root `HYLLA_FEEDBACK.md` so feedback survives the drop dir. The point is to drive Hylla ergonomic + search-quality fixes drop by drop.>

## Refinements

<Roll up usage findings that surfaced during the drop — things worth revisiting but out of scope for this drop. Append to `REFINEMENTS.md`. One bullet per refinement with enough context for future-you.>

## Hylla Self-Reingest

- **Triggered:** YYYY-MM-DD HH:MM (after CI green — never before)
- **Mode:** `full_enrichment`
- **Source:** `github.com/evanmschultz/hylla@main` (always from the remote, never from a local working copy)
- **Result:** <ingest run id + outcome>
