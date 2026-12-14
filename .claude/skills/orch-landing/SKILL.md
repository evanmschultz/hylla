---
name: orch-landing
description: Use when an orch cuts, owns, syncs, frees or releases a lane, or lands a pull request or a batch: the gate, red runs, and docs, rules, install-script and tooling changes.
---

# orch-landing

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How an orch moves a branch from a lane into main.

## landing: lanes

Orch starts a branch with `lane cut`, records a lane's owner with `lane own`, merges main into lanes with `lane sync` and removes a lane with `lane release`, and gives an existing worktree that worktrunk did not make its build settings with `lane prepare --as <orch> <its absolute path>`. An orch may run every command on any worktree. `lane cut --for <builder>` records the builder as the owner; `--slot <absolute path>` starts the branch in a standing, clean lane on /Volumes/Theseus. `lane sync --all` merges into every lane whose uncommitted and untracked files sit at no path main brings, and exits 3 when it skipped or aborted one. The tool runs worktrunk and git for these itself. It refuses when a worktrunk hook is unapproved: then ask the developer. (cards a62797e3-da9f-46eb-b543-914352be7c02, 4057d59d-b5ef-44be-b911-e2b728846453)

A lane on /Volumes/HyllaBuild or /Volumes/HyllaGate finishes the branch it holds and is then released with its build folder. Every new branch is cut into a new lane, whose build folder is on /Volumes/Theseus; a lane there stays for the next branch.

Worktrunk runs the hooks in `.config/wt.toml` unasked only when the developer has approved them (`wt config approvals list`). After a change to that file, or a move of the project's folder, ask him to approve them again. (card 58eefa34-e7ac-427a-b0b5-e11b298b9b3f)

## landing: the gate and lane land

Land each ready branch through its own pull request, or several together as a batch. The merge gate is the hosted gate on GitHub, `.github/workflows/hosted-gate.yml`: its check `gate` must be green on the pull request's exact head commit. Merge small: land a ready piece at once, install each part the change reaches (skill `orch-install`), move on. A change to a stored data format, or to code that signals processes, lands only after a verifier's read; everything else lands on the green `gate` check and is read after. A read after landing holds an install or a merge only when it finds something unsafe.

`lane land` pushes the branch, opens the pull request and merges it. With `--hosted` it lands a commit whose `gate` check is green on the pull request's exact head commit; `--wait` waits for that check. It refuses (exit 77) when main gained commits since that head that meet the head's own change: main changed `xtask/` or `.github/`, or a crate one side changed is one the other side changed or depends on. Then merge main into the lane with `lane sync`, push the lane's head with `lane land --hosted --push-head`, and land on the new green run.

After its merge, `lane land` runs the same sync on every other lane and, when the merge changed `.hylla/constitutions.json`, the rules install in the main checkout and each lane it merged into; what is left undone it prints and exits 3. It then frees the landed lane's build output: it keeps the newest build of each artifact (one, not the three a `ci-job` run keeps) and removes no folder; `--keep-build` leaves the output as it is. `lane free --as <orch> <the lane's absolute path>` does the same by hand for a lane whose branch has landed, and refuses a lane with uncommitted files.

## landing: batches and red runs

Several ready pull requests may land on one run: `lane land --hosted --batch <lane> <lane> ...` opens one pull request of all of them merged onto main, and the green `gate` check on that pull request's exact head commit is the proof for each. When main moves under a batch where the batch reaches, the tool makes a new one. A red batch lands nothing: drop it with `lane land --hosted --drop --batch`. When the failed jobs show which piece is at fault and it is fixed, the pieces may go into one new batch. When they do not show it, or the new batch is red too, land them one at a time. (cards a62797e3-da9f-46eb-b543-914352be7c02, 24e55a62-e4d6-48f7-9cc9-9f9ec417096d)

A red hosted run: the orch that opened the pull request reads the failed jobs, and each red log before assigning cause. The builder fixes them on the same branch, and orch pushes again; a newer push cancels the older run. No test is run again to make it pass (skill `testing`). Name skipped coverage, and every hosted job run again because it failed before any test of ours ran, with its reason.

## landing: changes with no gate check

A docs-only or rules-only change, and a change to the install script alone (`scripts/stable-install.sh` and its test file), need no `gate` check; each lands by its own pull request (`lane land --docs-only` or `--install-script`). The install script's own tests run first, and a verifier reads it. A docs or rules change (AGENTS.md, the constitutions, a skill) is merged into main at once; then follow skill `rules-change`.

A tooling change needs no `gate` check and never waits for one: `xtask/`, `.claude/hooks/`, `.hylla/explain-kit/`, and `scripts/` other than the install script. Land it at once by its own pull request (`lane land --tooling`) when `cargo xtask ci-job lint` and the tool's own tests pass on the exact commit; name both results on the card, and merge main into every worktree as for a docs change. `lane land --tooling` refuses when main gained commits since the branch's head under `xtask/` or under a tool folder the change also changes; then merge main into the lane and run the lint job and the tool's tests again. A pull request that also changes app or core code needs the green `gate` check. A change in `tools/` is not a tooling change: skill `local-tools-change`. Where a rule names its own read or no `gate` check (a crate move, the install script, docs only, a tooling change), that rule holds.

## landing: prove it landed

No stale stamp reuse, red/pending merge or direct-main fallback. Verify merged state before writing that a branch landed: the pull request reads MERGED and `origin/main`, fetched, has the branch's head commit in its history. Then remove the merged branch, and release or keep its lane by its volume. Record proof and true board state in the same turn.
