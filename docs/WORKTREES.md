# Git Worktrees (Optional)

Worktrees are optional but recommended for parallel branch work. They let you
keep multiple branches checked out at once without mixing changes. This repo
supports two valid patterns, and teams can choose either one.

Git model recap:

- A non-bare repository has one main worktree and zero or more linked worktrees.
- A bare repository has no working tree.

## Supported patterns

Use one of these patterns and stay consistent on your machine.

## Pattern A: Main checkout + linked worktrees (non-bare, in place)

Keep this repo root as the main checked-out branch, then create linked
worktrees under a subdirectory (for example, `.worktrees/`) or a sibling
directory.

This is best when you want to keep your current directory path (for editor/Codex
history) and avoid moving folders.

In-repo layout:

```
./.worktrees/<branch>
```

Sibling layout (Justfile default):

```
../hylla.worktrees/<branch>
```

Create a new branch worktree from current `HEAD`:

```
just worktree-add feature-x .worktrees
```

Add an existing local branch:

```
just worktree-add-existing bugfix-123 .worktrees
```

Raw Git equivalent:

```
git worktree add -b feature-x .worktrees/feature-x
```

## Pattern B: Bare control repo + all branches in subdirectories

Keep a bare Git directory at the control root (for example, `.bare/`) and put
every checked-out branch under `.worktrees/<branch>`, including `main`.

This is best when you want a control directory that contains no checked-out
source files.

Example layout:

```
/path/to/hylla-control/
  .bare/
  .worktrees/
    main/
    feature-x/
```

Example setup:

```
mkdir -p /path/to/hylla-control
git clone --bare <repo-url> /path/to/hylla-control/.bare
git --git-dir=/path/to/hylla-control/.bare worktree add /path/to/hylla-control/.worktrees/main main
git --git-dir=/path/to/hylla-control/.bare worktree add -b feature-x /path/to/hylla-control/.worktrees/feature-x main
```

Bootstrap note:

- Pattern B requires this one-time manual Git bootstrap from the bare control
  root because there is no checked-out repo (and no `Justfile`) at that root.
- After `.worktrees/main` exists, `cd /path/to/hylla-control/.worktrees/main`
  and use `just worktree-*` from there for day-to-day worktree operations.

## Choosing a pattern

- Choose Pattern A if you want to keep your current repo path unchanged.
- Choose Pattern B if you want every branch checkout as a subdirectory and no
  checked-out files at the control root.
- For this repo, both patterns use `.worktrees/` as the preferred branch
  checkout directory name.

## Codex workflow

- Run Codex from the main development worktree for your chosen pattern.
- Pattern A: repo root is the main worktree.
- Pattern B: `.worktrees/main` is the main development worktree.
- When working on a branch, `cd` into that worktree to edit, test, and commit.

## Common operations (CLI)

Add a remote-tracking branch (Pattern A example path):

```
git worktree add --track -b release-1.2 ../hylla.worktrees/release-1.2 origin/release-1.2
```

Add a detached review worktree:

```
git worktree add --detach ../hylla.worktrees/review-123 <commit>
```

List worktrees (Pattern A: run inside any repo worktree):

```
git worktree list
```

List worktrees (Pattern B: run from control root):

```
git --git-dir=.bare worktree list
```

Remove a worktree (clean only unless forced):

```
git worktree remove .worktrees/feature-x
```

Prune stale metadata:

```
git worktree prune
```

## Justfile helpers (optional)

These default to `../hylla.worktrees`.

### Just recipe argument order (important)

`just worktree-*` recipe arguments are positional.

Do not pass recipe arguments as `key=value` text.

Wrong:

```
just worktree-add tui start_point=main
```

That invocation is interpreted positionally as:

- `branch=tui`
- `worktree_root=start_point=main`
- `start_point=""`

Correct examples:

- Default root (`../hylla.worktrees`) from current `HEAD`:

```
just worktree-add tui
```

- In-repo root:

```
just worktree-add tui .worktrees
```

- In-repo root with explicit start point:

```
just worktree-add tui .worktrees main
```

- Existing branch in in-repo root:

```
just worktree-add-existing tui .worktrees
```

Common helper usage:

```
just worktree-add feature-x
just worktree-add-existing bugfix-123
just worktree-add-remote release-1.2 origin
just worktree-add-detach review-123 <commit>
just worktree-list
just worktree-remove feature-x
just worktree-prune
```

Pattern B usage from `.worktrees/main`:

```
just worktree-add feature-x ..
just worktree-list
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
- In Pattern A, the main worktree cannot be removed.
- In Pattern B, there is no main worktree at the control root because it is
  bare.

## Repo ignore conventions

When using in-repo worktree layouts, keep worktree infrastructure under:

- `/.worktrees/`
- `/.bare/` (if you use Pattern B inside a repo directory)

These are ignored by this repository's `.gitignore` to avoid accidental commits
of local worktree infrastructure.

## References

- https://git-scm.com/docs/git-worktree
- https://git-scm.com/docs/git-clone
- https://git-scm.com/docs/git-init
