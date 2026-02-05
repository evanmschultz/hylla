# Git Worktrees (Optional)

Worktrees are optional but recommended for parallel branch work. They let you
keep multiple branches checked out at once without mixing changes. This repo
remains a normal clone; worktrees are linked checkouts that share `.git` history.

## Recommended layout

Use a sibling directory outside the repo root:

```
../hylla.worktrees/<branch>
```

You can override the location in the Justfile helpers with
`worktree_root=/path/to/worktrees`.

## Codex workflow

- Run Codex from the main worktree (the repo root).
- When working on a branch, `cd` into that worktree to edit, test, and commit.

## Common operations (CLI)

Create a new branch worktree from the current `HEAD`:

```
git worktree add -b feature-x ../hylla.worktrees/feature-x
```

Add an existing local branch:

```
git worktree add ../hylla.worktrees/bugfix-123 bugfix-123
```

Add a remote-tracking branch:

```
git worktree add --track -b release-1.2 ../hylla.worktrees/release-1.2 origin/release-1.2
```

Add a detached review worktree:

```
git worktree add --detach ../hylla.worktrees/review-123 <commit>
```

List worktrees:

```
git worktree list
```

Remove a worktree (clean only unless forced):

```
git worktree remove ../hylla.worktrees/feature-x
```

Prune stale metadata:

```
git worktree prune
```

## Justfile helpers (optional)

These follow the same patterns and default to `../hylla.worktrees`:

```
just worktree-add feature-x
just worktree-add-existing bugfix-123
just worktree-add-remote release-1.2 remote=origin
just worktree-add-detach review-123 commit=<commit>
just worktree-list
just worktree-remove feature-x
just worktree-prune
```

## Merge and cleanup

1. `cd` into the main worktree (repo root).
2. Merge or rebase the branch into the target branch.
3. Remove the feature worktree.
4. Optionally delete the branch and prune stale metadata.

Example:

```
cd /path/to/hylla

git checkout main
git merge feature-x

git worktree remove ../hylla.worktrees/feature-x
git branch -d feature-x

git worktree prune
```

## Notes

- A branch can only be checked out in one worktree at a time.
- Use `git worktree lock` if a worktree lives on a removable drive.
- The main worktree cannot be removed.

## References

- https://git-scm.com/docs/git-worktree
