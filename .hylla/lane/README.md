# lane

`lane` is the one route for git writes in this repository's worktrees. It is a contributor tool,
like `hylla-build`: it is not part of the Hylla binary and does not ship, except as a template.

The tool's name lives in `TOOL` in `src/lib.rs` and in the package name and the bin name in
`Cargo.toml`. The refusal texts in `src/rules.rs`, `ABOUT` in `src/main.rs` and this README also
write it out. The folder `.hylla/lane` is named in the root `Cargo.toml`, `.gitignore`,
`xtask/src/gate_map.rs` and `xtask/src/cargo_delta.rs`. A rename touches all of them.

## --as is a claim

Every command that writes takes `--as <name>`: your board session name, like `orch`, `orch2` or
`astra5c`. The name is your claim. It keeps honest agents in order; it is not a security
boundary. The tool cannot see whether a helper (subagent) calls it. A helper never runs
`lane commit`: that is a rule you keep, not one the tool can check.

## Who may run what

| Name | status | commit | cut, own, sync, release |
|---|---|---|---|
| an orch: `orch`, or `orch` followed by digits | yes | yes, in any lane | yes, on any worktree |
| anyone else | yes | only in the lane recorded as theirs | no |

Nobody commits on `main` or in the main checkout.

## Commands

- `lane status`: one line per worktree: path, branch, owner, clean or dirty, and `main` or
  `gate`. It also names owner records whose branch has no worktree. Reads git only; it writes its
  log line.
- `lane commit --as <name> -m <subject> [paths...]`: one commit whose message is the subject
  and nothing else. The subject is one lowercase conventional line, like
  `fix(board): the move keeps its rank`. With paths, only those paths are staged, and a file
  staged outside them refuses. With no path, changes to tracked files are staged, and untracked
  files refuse. Put `--` before a path that starts with `-`. Paths are literal: `*` and `:/`
  name files, not patterns. A lane in the middle of a merge, rebase, cherry-pick, revert or bisect
  refuses. Git's hooks run. Running it again after a lost reply prints the commit it made.
- `lane cut --as <orch> --for <builder> <branch> [--slot <absolute path>]`: fetches `origin` and
  starts `<branch>` at `origin/main`, with no upstream. With `--slot`, the branch starts in that
  standing worktree; the slot must be clean, not busy, not main or the gate, and its HEAD must be
  reachable from a branch. Without `--slot`, worktrunk makes a new lane with
  `wt switch --create <branch> --base origin/main --no-cd --yes`, once its hooks are approved;
  the tool checks that the pre-start hook named the lane's build folder, then runs
  `wt step copy-ignored`. Last, it records the builder as the owner. A second run finishes a cut
  that stopped part-way.
- `lane own --as <orch> --for <builder> <absolute path>`: records the owner of an existing lane.
  A lane with no owner refuses a builder's commit until an orch runs this or `lane cut`.
- `lane sync --as <orch> [--lane <absolute path> | --all]`: fetches `origin` once, then merges
  `origin/main` into the lane you run it in, the lane named, or every lane. The main checkout
  only fast-forwards. A lane with uncommitted changes to tracked files, an operation in progress,
  no branch, or the gate's checkout while its round runs is skipped and named. A conflict is
  aborted, so the lane is as it was, and named. Merge commits take git's own message.
- `lane release --as <orch> <absolute path>`: removes a lane with
  `wt remove <path> --foreground --yes`, never with `--force` or `-D`. It refuses the main
  checkout, the gate's checkout, a lane with any change (untracked files too), a HEAD no branch
  reaches, and a lane where `lsof` finds a file open in it or in its build folders. Worktrunk
  keeps an unmerged branch; its owner record stays with it.

## The log

Every call that gets past argument parsing appends one line of JSON to
`<main checkout>/.hylla/logs/lane/YYYY-MM-DD.jsonl`, one file per UTC day. A usage error, `--help`
and `--version` write none. The main checkout is the folder that holds git's common `.git`
folder, found through git alone, so a lane that holds `main` never takes its place. Only in a bare
repository is it the worktree on `main` (`git worktree list`). `.gitignore` ignores `/.hylla/*`, so the log is never committed, and
`wt step copy-ignored` does not copy it.

A line holds: `schema` (1), `at` (the start, UTC), `as` (the `--as` name, or null for `status`),
`command`, `lane` and `branch` (where it ran), `target` (what else it acts on: a path, a branch
and builder, or `all`), `result` (`done`, `partial`, `refused` or `failed`), `refusal` (its
variant name as `kind`, and its `sentence`), `error` (a failure's first line, at most 400
characters), `commit` (the commit `lane commit` made or found) and `ms`.

Each line is one `write` call on a file opened in append mode, so two calls at once never tear a
line. A log that cannot be written is one stderr line, `lane: log not written: <why>`, and never
changes the command or its exit code. `lane status` still reads git only. No tool trims the folder
yet: one file per day bounds each file, not the folder.

## Where the owner is recorded

In git's own config, shared by every worktree: `branch.<branch>.hyllaowner`. No file and no
service. When worktrunk deletes the branch during `lane release`, the record goes too.

## Exit codes

- 0: done.
- 1: a real failure; the message names the command that failed.
- 2: a usage error.
- 3: `sync` skipped or aborted at least one lane; each is named.
- 77: refused by a rule, the same code the run service uses for a denial. The message is one
  sentence that says what to do instead. Never retry with plain git.

## Install

Build it through the heavy-run route, from a lane, naming the commit it is built from. Not yet
proven: that the heavy-run hook accepts `env` as the program.

```sh
cargo xtask heavy-run --holder <name> --wait -- env LANE_BUILD_COMMIT=<commit> cargo build --locked --release -p hylla-lane
install -m 0755 <the lane's build folder>/release/lane /Volumes/HyllaBuild/lane-bin/lane
```

`lane --version` prints the package version and that commit, so a stale install shows.

## Tests

The tests build a temp repository laid out like this machine's (a bare root, `main` as a worktree,
lanes made by real worktrunk, a bare `origin`), and run every command with a cleared environment
inside it. A stub `wt` on PATH logs each call and hands it to the real worktrunk. Nothing reaches
the real lanes, the real repository or GitHub.
