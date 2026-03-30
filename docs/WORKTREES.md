# Git Worktrees

Git worktrees are optional but recommended for parallel branch work.

## Current Local Model

Hylla now uses the bare-control pattern for local operator setups:

- the bare root is orchestration-only
- the integration checkout is the visible direct child `main/`
- new branch or lane checkouts should also be visible direct children such as `<bare>/<lane>`
- the bare repo's `worktrees/` directory is Git admin metadata, not a human checkout path
- hidden `.tmp/` or `.worktrees/` checkout layouts are legacy-only and should not be the default going forward

Example layout:

```text
/path/to/hylla/
  main/
  feature-x/
  release-audit/
```

## Create A New Lane

From the bare root:

```bash
git worktree add feature-x -b feature-x main
```

That creates a visible sibling checkout at `<bare>/feature-x` based on `main`.

## Day-To-Day Use

1. Launch Codex from the bare root for orchestration.
2. `cd` into the exact checkout you want to edit.
3. Run tracked automation from that checkout with Mage.

Examples:

```bash
cd /path/to/hylla/main
mage check

cd /path/to/hylla/feature-x
mage checkPkg ./internal/cli
```

## Notes

- tracked project automation no longer manages worktree creation or removal
- use raw `git worktree` commands for worktree lifecycle
- treat any older hidden worktree layouts on your machine as legacy leftovers, not as the preferred pattern
- ask for explicit user approval before sync/merge/push/remove/delete completion actions on a worktree lane

## Reference

- https://git-scm.com/docs/git-worktree
