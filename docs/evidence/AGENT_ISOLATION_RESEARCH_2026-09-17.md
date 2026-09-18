# Agent isolation research — worktrees versus clones (2026-09-17)

Research subagent report, landed from its hand-back. Git behaviour is backed by documentation, not
an executed probe (the probe was refused by the run gate). Sources accessed 2026-09-17.

## Verdict

Per-agent `git worktree add` is simpler and safe for BUILDERS. The `copies.py` comment is correct
that copying `.git` would share main's index, but that is not a reason to avoid `git worktree add`,
which copies nothing and mints a private admin dir with its own HEAD and index. For FALSIFIER lenses
the no-`.git` APFS clone is still defensible and is the more isolated option.

## Key facts

- git-worktree (https://git-scm.com/docs/git-worktree): a linked worktree shares "everything except
  per-worktree files such as `HEAD`, `index`"; "all refs starting with `refs/` are shared", including
  `refs/stash` and all branches; the repository `config` is shared.
- A crashed job leaves an admin entry, removable with `git worktree prune`; gc prunes after
  3 months by default (`git worktree prune --expire 3.months.ago`). `--lock` prevents a concurrent
  prune racing a live job; a locked worktree needs unlock or `--force` twice to remove.
- `add` refuses a branch already checked out elsewhere. Concurrent `add` can fail with
  `could not lock config file .git/config` when upstream tracking writes config
  (https://github.com/anthropics/claude-code/issues/34645): base on a SHA, pass `--no-track`, and
  serialize `add`/`remove` under a lock (`flock(1)` is absent on this Mac; use Python `fcntl`).
- Reported cross-contamination via shared refs (https://github.com/anthropics/claude-code/issues/83311,
  open, anecdotal): agents creating stash entries in the main repo; one agent's commit on another's
  branch. Forbid `git stash` in agent worktrees.
- A worktree is a full checkout with no `target/` and no ignored files, so each lane needs its own
  `CARGO_TARGET_DIR` and any installed dependencies (e.g. `node_modules`) must be provided.
- Cargo hashes workspace paths relative to the workspace root (`SourceId::stable_hash`), so two
  checkouts sharing one target dir COLLIDE rather than accumulate — a reason for per-lane target dirs.
- Git sets a fresh mtime on files it modifies; `cp -cRp` preserves old mtimes, the hazard
  `copies.py` already handles.
- APFS `cp -c` uses clonefile and shares data blocks, but silently falls back to a full copy across
  filesystems. Repo and `/private/tmp` are on the same volume here.
- `git clone --shared` risks corruption if shared objects are removed; not recommended.

## What real systems do

- Claude Code (https://code.claude.com/docs/en/worktrees): worktrees under `.claude/worktrees/<name>/`
  on branch `worktree-<name>`, a `git worktree lock` held while the agent runs, automatic removal when
  a subagent finishes without changes, and a sweep releasing locks of dead sessions.
- Codex: worktrees in `$CODEX_HOME/worktrees`, started in detached HEAD to avoid polluting the branch
  namespace, keeps the 15 most recent.
- Devin, SWE-agent, GitHub Actions: VM or container isolation per session or job.

## Recommendation

- Builders: one `git worktree add` per job on its own branch, from a SHA with `--no-track`, under an
  fcntl lock, `--lock` with a reason naming the PID, a per-lane `CARGO_TARGET_DIR`, `git stash`
  forbidden.
- Falsifiers: keep the no-`.git` clone, or use a detached worktree (`--detach`, no branch to delete).

Create:
    BASE=$(git rev-parse HEAD)
    git worktree add --lock --reason "cascade pid=$PID job=$JOB" --no-track -b "cas/$JOB" "$ROOT/cas-wt-$JOB" "$BASE"

Cleanup:
    git worktree unlock "$P"; git worktree remove --force "$P"; git branch -d "cas/$JOB"

Crash recovery: list with `git worktree list --porcelain`; for each `cas-wt-*` whose lock-reason PID
is dead, unlock and `remove --force`; `git worktree prune -v`; delete leftover `refs/heads/cas/*`
branches with no worktree once merged or abandoned; remove a stale `config.lock` only when no git
process runs.

## Forks raised

1. HYLLA §6 makes commit/checkout/branch orchestrator-only, so a builder cannot commit in its own
   worktree: either the orchestrator commits inside each worktree, or §6 is amended for a subagent's
   own branch.
2. Whether falsifiers move from clones to detached worktrees; both are safe, the clone has less git
   surface.
