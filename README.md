# next/ — Hylla rebuild root

This directory is the Hylla rebuild's working root on the `polyglot-foundation` branch. All new code lives under `next/`. The old tree at the branch root (`cmd/`, `internal/`, `magefile.go`, etc.) is **reference-only** — kept on this branch for git-history continuity, never imported by rebuild code, scheduled for removal in a later cleanup drop.

## Why a subdirectory

Per `SPEC.md` (closed under DROP_2 on `main`) and the rebuild framing:

- The rebuild is a clean-slate implementation that absorbs the SPEC's concepts as contracts, not the old tree's code as a starting point.
- Keeping the old code visible at the branch root lets us reference it during planning without coupling rebuild code to it.
- Hylla ingests `next/` as a separate artifact (`github.com/evanmschultz/hylla-next@polyglot-foundation`) so subagent search returns only rebuild code, not old code, on the rebuild artifact. The old tree on `main` remains queryable via its own `github.com/evanmschultz/hylla@main` artifact when reference is needed.

## What lives here

Filled in as DROP_3+ progress. Initially empty save for this README. The first rebuild drop scaffolds the SPEC §2 / §6 contracts and the minimum tree shape (top-level `cmd/` + `internal/` + `magefile.go` mirrored INSIDE `next/`).

## How to work here

- This worktree is at `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`.
- All rebuild work — planner, builder, QA — operates with `pwd` inside the worktree root. Subagents should treat `next/` as the rebuild's project root for path-relative reasoning.
- Cascade workflow docs (`PLAN.md`, `CLAUDE.md`, `WORKFLOW.md`, `workflow/drops/`) stay at the worktree root, not inside `next/`. Drop dirs cite `next/` paths in their planner sections.
- Hylla queries against `github.com/evanmschultz/hylla-next@polyglot-foundation` return rebuild code only. Queries against `github.com/evanmschultz/hylla@main` return the old tree for reference.
