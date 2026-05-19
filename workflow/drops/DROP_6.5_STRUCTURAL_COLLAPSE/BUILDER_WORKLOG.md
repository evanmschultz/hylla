# DROP_N — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet N.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** YYYY-MM-DD HH:MM
- **Files touched:** <list>
- **Mage targets run:** <e.g. `mage build` (pass), `mage checkPkg <pkg>` (pass), …>
- **Notes:** <design choices, surprises, library quirks, references to Context7 / `go doc` / LSP queries that mattered>

### Hylla Feedback

<Record any case where Hylla missed and a fallback (LSP / Read / Grep) was needed. Format: Query → Missed because → Worked via → Suggestion. Aggregated into `HYLLA_FEEDBACK.md` at closeout. Write `None — Hylla answered everything needed.` if clean — explicit no-miss is still useful signal.>
