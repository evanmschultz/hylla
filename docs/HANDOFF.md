# HANDOFF — pointers, and the questions waiting on the developer

> **THIS FILE HOLDS ONLY WHAT NOTHING ELSE HOLDS.** No landed-work log, no lane inventory, no status
> counts — every one of those rotted here before. Facts live where they are derived: `git log`,
> `git worktree list`, `gh run list`, `graphify query` then the bytes (HYLLA.md §7). Ratified intent
> resolves by DL NUMBER in `docs/MVP_DECISIONS_LOG.md`; normative detail is `SPEC.md`; execution
> authority is `HYLLA.md`. Cascade is retired (DL-355) and lives only in git history.
>
> **If you are about to add a status, a count, a line number or a test name here, it belongs in the
> code, in git, or in a dated evidence file — not here.**

## Read these first

1. **`docs/evidence/QUEUE_2026-09-23.md`** — THE ORDER OF WORK, developer-approved. One lane at a
   time until the weekly allowance resets, then wider. Each lane resumes with a cheap read-only check
   of what is already in it.
2. **`docs/evidence/LANE_STATE_2026-09-23.md`** — what each open lane holds and owes. Around forty
   lanes carry uncommitted, mostly UNREVIEWED work, stopped mid-flight by a usage limit. Re-derive a
   lane's real state with `git -C ../lanes/wt-<job> status --porcelain` before acting on it.
3. **`docs/evidence/MVP_OWED_MAP_2026-09-21.md`** — the measured MVP owed map and its waves. Its
   track A ends at **K-f: the orchestrator and the developer exchange a question and answer over
   Hylla's own kanban, with every call in audit.db.**
4. **`docs/evidence/RECOVERY_OWED_AND_QUESTIONS_2026-09-22.md`** — everything the API-error kills
   left owed, stranded or lost, plus the open-question list with a recommendation each.
5. **`docs/MVP_DECISIONS_LOG.md` DL-360 … DL-369** — the rulings of 2026-09-22 to 2026-09-24.

## Deriving state instead of reading it here

```
git log --oneline -15                   # what landed
git rev-list --count origin/main..main  # what is not pushed
git worktree list                       # every open lane
gh run list --limit 3                   # hosted CI
cargo xtask foundation                  # the founding red list, live
```

## Open questions — the developer's, not the orchestrator's

- **Mobile settings sync (DL-362, DL-365 item 2).** The phone keeps its own settings.db; the host
  wins for core logic; mobile→desktop only for MVP, two-way undecided. **He asked to be talked to
  before any of it is built** — a conversation, not a ticket.
- **How a declared effort reaches a spawned CLI harness.** The HTTP half is being wired; how effort
  reaches `claude` or `codex` argv is his call, since each takes it differently or not at all. Named
  in `docs/DEFERRED.md` AF59.
- **Q6: language servers execute repository code.** A trust binding would narrow DL-250, so it is
  his alone.
- **LSP in the default deny set, and whether defaults split by ROLE.** The recommendation is
  measured: deny `LSP` for the enrichment route — that agent is `hylla_enrichment_context` in,
  `hylla_submit_summary` out, and an executed control returned symbol names, signatures and line
  numbers off disk, with `hover` returning doc comments verbatim; LSP takes an absolute path, so a
  RunDir cwd does not contain it, and for claude a bare-name deny also removes the tool from the
  model's context. **What is genuinely his: the SPLIT.** A GDD-editor route plausibly wants LSP and
  DL-304 item 1c makes the deny set per-ROUTE, but the shipped assets are per-HARNESS and cannot
  express it.
- The rest, each with options and a recommendation, are section B of the recovery doc above.

## Follow-ups

`docs/evidence/FOLLOWUPS_2026-09-18.md` until Hylla's own kanban carries them as cards. Some entries
are already closed by later commits — re-derive each before acting. Machine setup (desktop dev build,
simulator, phone) is local-only and is not recorded here.
