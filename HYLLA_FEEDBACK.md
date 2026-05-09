# Hylla — Self-Use Feedback

Per-drop aggregation of subagent-reported Hylla ergonomics and search-quality issues. Subagents record misses inline in `BUILDER_WORKLOG.md` / `BUILDER_QA_*.md` under `## Hylla Feedback` headings; the drop-orch rolls them up here at closeout.

Hylla is dogfooding itself — every miss recorded here is a candidate refinement for the Hylla codebase itself.

Format per entry:

- **Query:** tool name + key inputs.
- **Missed because:** hypothesis (wrong search mode, schema gap, missing summary, stale ingest, etc.).
- **Worked via:** the fallback tool + inputs that found the thing.
- **Suggestion:** one-liner for what Hylla could do better.

Ergonomic-only gripes (awkward parameters, confusing response shapes, weird IDs) also go here.

## Per-Drop Aggregations

_(No drops closed yet.)_
