# lane

`lane` is the one route for git writes in this repository's worktrees. It is a contributor tool,
like `hylla-build`: it is not part of the Hylla binary and does not ship, except as a template.

The tool's name lives in `TOOL` in `src/lib.rs` and in the package name and the bin name in
`Cargo.toml`. The refusal texts in `src/rules.rs`, `ABOUT` in `src/main.rs` and this README also
write it out. The folder `.hylla/lane` is named in the root `Cargo.toml`, `.gitignore`,
`xtask/src/gate_map.rs` and `xtask/src/cargo_delta.rs`. A rename touches all of them.

## --as is a claim

Every command that writes takes `--as <name>`: your board session name, like `napier` or
`astra5c`. The name is your claim, and only the key the tool reads your agent type by: its
spelling grants nothing. It keeps honest agents in order; it is not a security boundary. The
tool cannot see whether a helper (subagent) calls it. A helper never runs `lane commit`: that is
a rule you keep, not one the tool can check.

## Who may run what

Every command but `status` reads the agent type the board declares for the name with
`hylla --json board agents`, the hylla program found on PATH. That list names each session that holds its name now, with the agent record that holds the name
(`starting`, `living` or `lost`) and that record's type. The tool never opens a Hylla store
itself, and takes no type from a flag or a variable. Before it asks, it removes every variable
whose name starts with `HYLLA_` from the hylla program's environment, so a caller cannot point
the read at another store. It trusts PATH to find `hylla`, as it does for `git`, `gh` and `wt`.

A record in any of the three states grants its type, `lost` too. The developer ruled it: "Your
recs. We revisit if it is an issue in the future" (his answer on board card
`2609a50a-e0b1-412a-a7b6-8ae374bfe36e`; the recommendation was to keep all three). Look again
when the end of a terminal ends the agent's record (board card
`launcher-04-the-end-of-a-terminal-ends-the-agent-2026-11-24`).

| Declared type | status | commit | cut, own, sync, release, land, free, prepare, commit --conclude-merge |
|---|---|---|---|
| `orch` | yes | yes, in any lane | yes, on any worktree |
| `builder` | yes | only in the lane recorded as theirs | no |
| any other type | yes | no | no |

The type must be known for certain, or the command refuses (77) and names why: the hylla program
is missing, fails, does not answer within 10 s (then the tool stops it) or prints no agents list;
the list says a name's lock could not be read and does not hold this name; no running session holds the name; no agent record holds it (a session started
by hand, not by `hylla launch`, has none); its record is in another state; or the list names it
more than once. A lock of another session that could not be read refuses no name the list holds.
A name your session held before, or an older spelling of it, is refused like any name no running
session holds: pass your session's current board name, or ask your orch. A hylla program that is
missing, fails, does not answer in time or prints no agents list is the developer's to repair,
with the install, `scripts/stable-install.sh`; the refusal says so.

### What this read proves, and what it does not

The tool proves the agent type the board declares for the name. It does not prove who typed the
name: `--as` stays the caller's honest claim.

The list holds a name only while that session's board serve runs. So these are refused, each with
exit 77 and its sentence:

- an agent whose record states a type but whose board serve is not running now;
- a session whose tool starts no board serve under its name;
- a session started by hand, or a serve pinned to a card: no agent record holds its name, so it
  has no declared type.

Not proven: that a builder passes. The fixtures prove the rule on a stub list; no real builder
session has run the tool. Two checks prove it, each in a disposable lane: a builder started by
`hylla launch` runs `lane commit` in its own lane; a builder on the Codex line does the same.
Until both have passed, no builder is given a lane under this tool. If one is refused, its exact
refusal goes on the card of the piece, and that builder's path stays blocked until the tool reads
the declared type without the live list, or the developer rules.

### When the read fails

A broken or half-installed `hylla`, or a board that cannot be read, refuses every command but
`status`. No flag and no variable goes around it. The orch that runs the install finishes or
repeats it with `scripts/stable-install.sh`, which runs no lane command. If that does not bring
`hylla --json board agents` back, the developer reinstalls by hand. Until then lanes stay as they
are: the tool has written nothing.

Nobody commits on `main` or in the main checkout.

## Commands

Every fetch of `origin` (`cut`, `sync`, `land` and `free`) is run again when git says another
fetch of the same repository held a lock it needed: `cannot lock ref '<ref>': is at <a> but
expected <b>`, or `Unable to create '<path>.lock': File exists.` (git's `unable to update local
ref` counts only beside one of these). Two lane commands, or another session's git, fetched at
once; the other fetch won, so nothing is wrong. Each new try comes 2 s later and prints
`git -C <main checkout> fetch --quiet origin: another fetch held a ref lock (try <k> of 4:
<git's words>); fetching again in 2 s`, at most 4 tries in all. The fetch is always run again,
never judged done by the ref it wanted. After the 4th try the command fails with git's words and
`; after 4 tries`. Any other fetch failure, such as a network or sign-in error, fails at once,
with no new try. Under `LANE_TEST_POLL_MS` the pause is that step, as for a hosted wait.

Every command that changes a lane's index or files (`sync` for each lane, also inside `land`;
`commit`, `--conclude-merge` too; `cut --slot`; `release`; `prepare`; `free`; cleanup after `land`) holds the lane lock: an
exclusive whole-file lock on `lane.lock` in the lane's own git folder (`git rev-parse --absolute-git-dir`),
whose first line names the holder (`<command> pid <pid> since <UTC time>`). A second command in the
same lane prints `<lane>: another lane command holds this lane (lane <command>, pid <pid>, since
<time>); waiting` and tries again every 2 s for 60 s. Then `sync` skips the lane with
`another lane command holds this lane (...); still held after 60 s` (exit 3), and the other
commands fail with the same words (exit 1). A lock file nobody holds is simply taken.
`cargo xtask check-mine` holds it for its whole run (the waiting line names it `lane check-mine`),
so a sync skips that lane and a commit there waits 60 s, then fails while the check still runs.
The lock ends
with its process, so a merge `--keep-conflict` leaves open is guarded by the next rule: a sync
aborts only a merge its own `git merge` started; a merge or other operation another process
started, or git's `You have not concluded your merge`, is named as busy and left as it is. After
each merge, every path main brought must match the new head in the index and the files; else the
line is `<lane> merged, but its index or files do not match its new head at <n> paths (<up to
20>); an orch must look before any commit there; nothing was repaired`, and `sync` exits 1.

- `lane status`: one line per worktree: path, branch, owner, clean or dirty, and `main` or
  `gate`. It also names owner records whose branch has no worktree. Reads git only; it writes its
  log line.
- `lane commit --as <name> -m <subject> [paths...]`: one commit whose message is the subject
  and nothing else. The subject is one lowercase conventional line, like
  `fix(board): the move keeps its rank`. With paths, only those paths are staged, and a file
  staged outside them refuses. With no path, changes to tracked files are staged, and untracked
  files refuse. Put `--` before a path that starts with `-`. Paths are literal: `*` and `:/`
  name files, not patterns. A lane in the middle of a merge, rebase, cherry-pick, revert or bisect
  refuses; a merge's refusal names `--conclude-merge`. Git's hooks run. Running it again after a
  lost reply prints the commit it made.
- `lane commit --as <orch> --conclude-merge`: orch only. In a lane where a merge is in progress
  (`MERGE_HEAD` exists), with every conflict resolved and staged, it makes the merge commit with
  git's own merge message, its commented conflict list stripped. It takes no `-m` and no paths;
  it stages nothing, so stage each resolved file with `git add` first. It refuses when no merge
  is in progress, and when unmerged paths remain, naming them. Never on `main` or in the main
  checkout. Running it again after it made the commit refuses as no merge is in progress; the
  merge commit is then HEAD.
- `lane cut --as <orch> --for <builder> <branch> [--slot <absolute path>]`: fetches `origin` and
  starts `<branch>` at `origin/main`, with no upstream. With `--slot`, the branch starts in that
  standing worktree; the slot must be clean, not busy, not main or the gate, and its HEAD must be
  reachable from a branch. It prints whether the old branch `is in` `origin/main`, `adds only
  clean merges of` it (merges git redoes with no conflict to the same tree, as after a landing
  whose lane synced main), or `keeps commits not in` it. Without `--slot`, worktrunk makes a new lane with
  `wt switch --create <branch> --base origin/main --no-cd --yes`, once its hooks are approved;
  the tool checks that the pre-start hook named the lane's build folder, then runs
  `wt step copy-ignored --require-include` (it copies only what the main checkout's `.worktreeinclude` lists; with no such file it copies nothing, and the tool warns). Last, it records the builder as the owner. A second run finishes a cut
  that stopped part-way.
- `lane own --as <orch> --for <builder> <absolute path>`: records the owner of an existing lane.
  A lane with no owner refuses a builder's commit until an orch runs this or `lane cut`.
- `lane sync --as <orch> [--lane <absolute path> | --all]`: fetches `origin` once, then merges
  `origin/main` into the lane you run it in, the lane named, or every lane. The main checkout
  only fast-forwards. A lane with an operation in progress, no branch, or the gate's checkout
  while its round runs is skipped and named. The round runs while the gate's e2e mark
  (`/Volumes/HyllaGate/gate-e2e-running`) is younger than 14400 s, or while a run holds the lock
  on `/Volumes/HyllaGate/gate-checkout-run.lock` (xtask's `gate_checkout::hold_checkout`, held
  for the whole round). `LANE_GATE_VOLUME` names another folder to read both files from, as PATH
  names where `wt`, `git`, `gh` and `cargo` are found; only the tests set it. A value that is
  not an absolute path to an existing folder counts as a round that runs. The check runs when the sync reaches the gate's checkout. The lock is
  tried shared without waiting and never created; when the sync gets it, it holds it through that
  lane's merge, so a round that starts meanwhile waits on xtask's own retry. A lane with uncommitted, untracked or ignored files
  is merged when none of them sits at a path that differs between the lane's merge base and
  `origin/main` (the same path, or a folder above or below it); else it is skipped and the line
  names those paths. It never stashes, resets or checks out over a file. A lane with uncommitted
  changes to tracked files that needs a merge commit is skipped when it has staged changes (git's
  merge needs the index to match HEAD), and is test-merged first with
  `git merge-tree --write-tree`: on a conflict it is named and left untouched, so no
  `merge --abort` runs over its changes. In a lane with no change to a tracked file, a conflict is
  aborted, so the lane is as it was, and named. Merge commits take git's own message. A lane
  that needs `origin/main` while a cargo build runs in it is skipped, because a build that reads
  the files while a merge moves them compiles one crate from the old tree and the next from the
  new one and fails with a false error. The line is `<lane> skipped: a build is running in it
  (cargo holds <lock file>); sync it again when the run ends`. A build runs while another process
  holds one of cargo's lock files (`.cargo-lock`, `.cargo-build-lock`, `.cargo-artifact-lock`)
  in a profile folder of the lane's build folders: the folder `.hylla/cargo-build.toml` names, or
  `target` in the lane when it names none, each with its `-tauri` and `-mobile` siblings, and the
  folder `.hylla/cargo-tauri.toml` names. Each lock is tried exclusively without waiting and let
  go at once; none is made, and a missing folder holds no build. A lock that cannot be tried
  counts as a build, so a doubt never merges. This sees a run of the run service and a plain cargo
  alike. A lane already current is never asked. When git
  refuses a lane's merge because another git process holds its index lock (git's `Unable to
  create '<path>/index.lock': File exists.`), git has not begun the merge, so nothing is aborted:
  the sync pauses 2 s and tries that lane again, at most 5 tries in all. Before each new try it
  looks whether the lane already holds `origin/main` (the other process merged it); then the line
  is `already current`. A lock held through every try gives `<lane> skipped: another git process
  holds its lock; run lane sync --as <your name> --lane <lane> again`. The sync never removes a lock file.
- `lane sync --as <orch> --keep-conflict <absolute path>`: the same for that one lane, never
  with `--lane` or `--all`, but a conflict is not aborted: the merge stays in progress and the
  line names every conflicting file. A lane with a live build is skipped as above. Resolve and
  stage each, then run
  `lane commit --as <orch> --conclude-merge` in the lane. The exit code is 3 while the conflict
  is kept.
- `lane release --as <orch> <absolute path>`: removes a lane with
  `wt remove <path> --foreground --yes`, never with `--force` or `-D`. It refuses the main
  checkout, the gate's checkout, a lane with any change (untracked files too), a HEAD no branch
  reaches, and a lane where `lsof` finds a file open in it or in its build folders. Worktrunk
  keeps an unmerged branch; its owner record stays with it.
- `lane prepare --as <orch> <absolute path>`: gives an existing worktree that worktrunk did not
  make, such as the stable app's checkout, the build settings a new lane gets, so a plain `cargo`
  there never builds into `target/` on the boot disk. It runs the one pre-start hook
  `hylla-build` of `.config/wt.toml` for that worktree, with
  `wt -C <path> hook pre-start project:hylla-build --yes`, as `wt switch --create` runs it for a
  new lane: `hylla-build claim` makes and marks `hylla-build-<folder name, lower case>` in
  `$CASCADE_SCRATCH_ROOT`, and the hook writes `.hylla/cargo-build.toml` with that folder and the
  `jobs` cap. Then it writes `.hylla/cargo-tauri.toml`, naming the folder's `-tauri` sibling, which
  `app/src-tauri/.cargo/config.toml` includes; a file that named another folder is replaced and
  the old folder named. A worktree whose build file already names its own folder directly in a
  build volume keeps it and runs no hook. It refuses (77) the main and the gate checkout (their
  files are kept by hand), a path git does not list, hooks that are not approved, and a worktree
  whose `.config/wt.toml` differs from the main checkout's, since `--yes` would run a hook text
  nobody approved. A build file that names a folder outside the build volumes after the hook
  fails. It never makes, moves or removes a worktree, and deletes nothing.
- `lane free --as <orch> <absolute path>`: frees the build output of a lane whose branch landed,
  as step 8 of `lane land` does, for a lane an orch names by hand. It fetches `origin` and
  refuses (77) a lane whose HEAD holds a commit `origin/main` lacks, unless every such commit is
  a merge git redoes with no conflict to the same tree. It refuses the main checkout, the gate's
  checkout, and a lane with any change (untracked files too), as `lane release` does. It prints
  the lines step 8 prints, and exits 3 when a folder was left or left in part.
- `lane land --as <orch> [--docs-only | --install-script | --tooling | --hosted [--wait [--wait-minutes <n>]] [--push-head | --pushed-head | [--drop] --batch <lane> <lane>...]] [--keep-build]`:
  lands the lane's HEAD (H; with `--hosted`, at times origin's tip of the branch, as below) on
  `main` through a pull request. Run it in the lane; the gate's checkout may land too. The lane must be clean, untracked
  files included, have a branch that is not `main`, and not be the main checkout. The steps:
  1. Read `origin`'s URL as `host/owner/name`; every gh call passes it as `--repo`, so gh never
     picks another remote. Fetch `origin`. If `origin/main` holds H already, print the merged pull request whose head
     is H (`already landed H as M (#N)`) and go on at step 7, or print `already in origin/main: H`
     and stop. A lane HEAD that `origin/main` holds is H, whichever head `--hosted` picked. When H
     is HEAD and every commit it holds that `origin/main` lacks is a merge git redoes with no
     conflict to the same tree, the lane holds nothing to land and nothing is pushed: it prints
     `already landed R as M (#N); the lane's head L adds only clean merges of origin/main to it`
     for the newest merged pull request into `main` whose head both hold, and goes on at step 7,
     or prints `already in origin/main: the lane's head L adds only clean merges of origin/main,
     so nothing is left to land` and stops. So a second run after a lost reply, on a repository
     that deletes a head branch on its merge, opens no empty pull request.
  2. The proof: check that the main checkout is on `main`, at or behind `origin/main`, with no
     change to a tracked file anywhere and no untracked file under `xtask/`, `.hylla/launcher/`,
     `crates/` or `.cargo/`, where xtask builds from; else it refuses. An untracked file
     elsewhere, like a root `pnpm-lock.yaml`, does not refuse. Then in the main
     checkout, never the lane, run
     `cargo run --locked --quiet --package xtask -- gate-proof [--docs-only | --install-script | --tooling] H`, so a branch never
     judges itself. That cargo runs without `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR`,
     `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `RUSTC_WRAPPER` and `RUSTC` from the caller, so it
     builds as a plain cargo in the main checkout does. Only exit 0 with one line `gate-proof: landable H ...` (or
     `gate-proof: docs-only H <n> path(s)`, `gate-proof: install-script H <n> path(s)` or
     `gate-proof: tooling H <n> path(s)`, n above 0) goes on. Its exit 1 for H refuses with the
     reason; any other answer fails. Without `--docs-only`, xtask wants the changed-job receipt
     for H's exact tree, a tested base that H holds, and an `origin/main` that moved from that
     base by docs or rules alone. The gate's e2e mark holds no landing. With `--docs-only`, every
     path that differs from `origin/main` must be a docs or rules path: `AGENTS.md`,
     `.hylla/constitutions.json`, a skill's `SKILL.md`, or a prose `.md` no test reads (xtask's
     `receipt_docs_path`). No changed path is not docs only. The install script alone
     (`scripts/stable-install.sh` and its test file) is refused as not docs only. It lands with
     `--install-script`, once its own tests ran and a verifier read it, as AGENTS.md says: every
     changed path must be the install script or its test file. It refuses while a gate round runs
     (the gate's e2e marker is fresh or a run holds the gate checkout's lock), since the install
     script waits for a running round to end. A tooling change (`xtask/`, `.claude/hooks/`, the
     tool crates `.hylla/lane/` and `.hylla/build-clean/`, the explainer kit
     `.hylla/explain-kit/`, the manifest and lock of the workspace the lane and build-clean tools
     share, `.hylla/Cargo.toml` and `.hylla/Cargo.lock`, and `scripts/` other than the install
     script) lands with `--tooling`, once `cargo xtask ci-job lint` and the tool's own tests pass
     on H: every changed path must be a tooling path or a docs or rules path as `--docs-only` takes
     it, since each of those lands with no gate round. A tooling path is under one of those
     folders, a tool's own `.md` there included, and is not an install-script file, or it is one
     of those two files by its exact name. Nothing else under
     `.hylla/` is tooling: `.hylla/cargo-build.toml`, `.hylla/cargo-tauri.toml`,
     `.hylla/gate-checkout` and `.hylla/heavy-run.toml` feed the app build or the gate, the agent
     launcher `.hylla/launcher/` is product and takes the gate, and
     `.hylla/constitutions.json` passes only as a rules path. The install script is neither. A
     path outside both sets refuses with gate-proof's reason (`not a tooling or docs path`), and a change that also touches app or core code lands after a gate round. No
     changed path refuses in both modes, as for `--docs-only`.
  3. Push H to `origin`'s branch by its hash, unless the branch is H already. A remote branch with
     commits H does not hold refuses; the push is never forced. The refusal says how many commits
     each side holds that the other lacks (`origin's <branch> holds 1 commit the lane's head L
     lacks, and the lane's head holds 2 commits origin's <branch> lacks`), or that origin's tip
     was never fetched, and names `git log --oneline L..origin/<branch>` to read them. If a pre-push hook is installed,
     git runs it.
  4. Pick the pull request by head commit, never by the first row: a merged or open one from this
     repository whose head is H, else a new one (`gh pr create`, title the commit's subject). One
     closed for H refuses, and so does an open one from the branch that shows another head. An
     open pull request from the branch into another base than `main` refuses before the push of
     step 3, since a push would move its head too: `Pull request #N from this lane's branch
     targets <base>, not main, ...`. A merged or closed one into another base is not counted.
     When step 3 pushed, an open pull request that still shows another head is read again up to
     4 more times, 30 s apart, before that refusal (see "Right after a push" below); every other
     refusal of this step (closed, another base or repository, several pull requests) is given at
     once, with no look again.
  5. Check the pull request targets `main` and shows H, fetch, check the main checkout again, read
     `origin/main` (P), ask for the proof again, and read `origin/main` again: if it moved during
     the proof, as another session's fetch can move it, it refuses. Then read the pull request again: it must still show H, and its
     `baseRefOid` must be the `origin/main` P just proven (an empty one refuses). With
     `--hosted` or `--tooling`, it then asks where `origin/main` moved since H and refuses (77)
     where that meets H's own change, as "Where main moved since H" below says. Then
     `gh pr merge N --merge --match-head-commit=H`. With `--hosted` the proof judges H alone, so
     P is not read and compared: only the pull request read after the proof must still show H.
  6. Check the pull request reads merged with head H, and that `origin/main` holds a merge commit
     M whose second parent is H and whose first parent is P. If main moved on GitHub between the
     proof and the merge, M sits on another base: the merge cannot be undone, so it fails loudly
     and the log keeps the error. A main that moves during `gh pr merge` is detected after the
     fact, not prevented. With `--hosted` M's first parent is not checked: a main that moved
     during the proof fails nothing once step 5 found it meets nothing H's change reaches, a main
     that moved during the merge fails nothing, and step 7 follows in the same run. If the merge only armed auto-merge (pending required checks), it turns
     auto-merge off with `gh pr merge N --disable-auto` and fails, so nothing lands unproven
     later. Print `landed H as M (#N)`.
  7. First, with `--docs-only`, `--install-script` or `--tooling`, after every merge this run
     made or found: read the pull request runs of the hosted gate for H (`gh run list
     --workflow=hosted-gate.yml --event=pull_request --commit=H`) and cancel each one of H from
     the lane's branch that has not completed (`gh run cancel <id>`), with one line each:
     `hosted gate: cancelled run <id> of H: its pull request is merged, so the run proves nothing
     more`. Such a run only holds
     GitHub's runners. A completed run is never asked to cancel, so a second run does no harm. A
     failed read or cancel prints why (`hosted gate: the runs of H could not be read, so none was
     cancelled: ...`, `hosted gate: run <id> of H not cancelled: ...; it runs on and proves
     nothing`) and never changes the exit code: the merge is done. `--hosted` cancels nothing,
     since its run is the proof. Then sync every other lane as `lane sync --all` does: the main checkout fast-forwards, each
     lane gets one line, the gate's checkout is skipped while its round runs, and a lane with a
     live cargo build is skipped as `lane sync` skips it. The lane that
     landed is left out and keeps its HEAD (H, or with `--hosted` at times H plus clean merges
     of `origin/main`, as below), so a second run picks H again and finds its pull request; for a
     lane that is not the gate's checkout, `lane cut --slot` starts its next branch. When M changed `.hylla/constitutions.json` (against its first parent), run the
     rules install for the main checkout and for each lane the sync merged into:
     `cargo run --locked --quiet --package xtask -- constitution install --root <checkout>` in the
     main checkout, with the same environment as the proof. It reads the install's list and answers
     `yes` on its input, or `no` when the list names a generated file a person changed since the
     last install. Each prints one line. A lane the sync did not merge, a failed or declined
     install, or a main checkout not on M prints the line orch runs instead. Any of these leaves
     the landing as it is and exits 3.
  8. Free the landed lane's build output. It runs after every merge this run made or found, in
     every mode, and never changes the landing's exit code: the merge is done. It frees nothing
     with `--keep-build` (`build output: left, as --keep-build asks`), when the lane holds
     commits that did not land (`--pushed-head`), or in the gate's checkout. The folders it looks
     at are the `target-dir` in the `[build]` table of the lane's `.hylla/cargo-build.toml`
     and its unmarked `-tauri` and `-mobile` siblings beside it. The target must exist, be
     named `hylla-build-<lane folder name, lower case>` and have an owner marker naming the
     lane's full path. `/Volumes/HyllaBuild` and `/Volumes/HyllaGate` are allowed locations,
     not places to search for another target. Each folder is judged by its real path: it is
     freed only when it sits directly in one of the two volumes and is named for this lane, and
     never when it is `hylla-build-main`, a `hylla-stable-*` folder, a link, or a name another
     worktree's build folders also have. A folder that is not there is passed over. Under
     `KeepNewest` a folder is left when a cargo lock in one of its profile folders is held
     (tested without waiting, as xtask's `object_prune::hold_cargo_locks` does), or when
     `lsof +D` finds a file open in it; under `Empty`, xtask's build-empty makes those checks.
     Before the first folder is freed it prints `freeing build output of <lane folder>: trimming
     <n> folder(s)…` (`emptying` under `Empty`). Then one line per folder: `build output:
     <folder> freed N GiB (<what the policy did>)` when the policy reports what it removed, else
     `build output: <folder> <what the policy did>; N MiB left` from one size walk after;
     `build output: <folder> left in part: <n> unit(s) removed only in part; ...` when build-trim
     says so; or `build output: <folder> left: <why>`; with no folder at all, `build output: no
     build folder of <lane folder> to free`. Under `KeepNewest` a folder that holds no
     `.rustc_info.json` file (build-empty removes it, and cargo writes it at its first build there)
     holds no build to trim, and build-trim would refuse it as no cargo build folder: build-trim
     does not run, and the line is `build output: <folder> holds no cargo build (no
     .rustc_info.json), so there is nothing to trim; N MiB`, never `left`. That holds only while
     the folder also holds no profile folder (as `profile_dirs` finds them): one that does, as a
     build stopped before cargo wrote the file leaves it, is `left: no .rustc_info.json but build
     output present, which build-trim refuses; nothing trimmed`. A build-trim that
     fails on a folder that holds the file is still `left: <its failure>`. `LANE_BUILD_VOLUME` sets one allowed root in place of both
     volumes; only the tests set it, and a value that is not an absolute path to an existing
     folder frees nothing.

     Under the lane lock the caller records a one-use request for the main checkout, lane,
     registered base, policy and exact arguments. It releases the lock and sends the random
     request key through a pipe. The worker takes the lane lock without waiting and consumes
     the matching request before its five-minute deadline. An intervening lane holder replaces
     the request, even when the same slot and paths are reused. The worker then locks the volume
     directory without waiting. The installed lane tool rereads the registration and worktree list. It asks `hylla-build
     inspect-owner` for each owner marker on the marked volume. A failed check stops the worker. Just before trimming it checks for open files
     again; an open file or an uncertain check leaves the folder untouched. It keeps both locks through removal, even if
     its caller exits. A worker that cannot prove its scope refuses; there is no unscoped retry.
     Cleanup success requires both a matching consumption receipt and a successful child exit.
     The caller revokes an unconsumed request under the lane lock. It reports cleanup failures
     without changing the landing result.
     Roll out the matching `lane`, main checkout's xtask and `hylla-build` while claims,
     adoptions and cleanup workers are quiescent. Older binaries do not share these locks.

     What is freed is one policy, `POLICY` in `src/free.rs`; a switch is that one line. The
     developer picks between the two:
     - `KeepNewest` (now): runs `cargo run --locked --quiet --package xtask -- lane-cleanup <lane> <registered-base> build-trim
       <folder> --delete` in the main checkout, with the proof's environment and
       `XTASK_OBJECT_KEEP_PER_CRATE=1`, so each profile folder (`debug`, `release`, and each
       target triple's) keeps the newest build of each artifact, and what that build was made
       from, and loses the older ones. That cargo call may build xtask first, outside the run
       service, as the proof does. The freed size is the sum of the GiB its removal lines name.
       A trim that runs longer than 5 minutes (`TRIM_LIMIT`) is ended through its own process
       handle and the folder is left: `left: the trim did not finish in 5 minutes; its cargo was
       ended, but its removal may still be running: run lane free again later`. Only cargo is
       ended, so the xtask it started may still be removing. The wait
       looks every half second, counting real time; under `LANE_TEST_POLL_MS` it looks after
       the milliseconds the key names.
     - `Empty`: removes nothing itself. It runs `cargo run --locked --quiet --package xtask --
       lane-cleanup <lane> <registered-base> build-empty <folder>... --delete --skip-busy` once, over every folder that passed the
       checks above, in the main checkout with the proof's environment and the same 5 minute
       limit (`left: the emptying did not finish in 5 minutes; its cargo was ended, but its removal
       may still be running: run lane free again later`). build-empty is the one reviewed
       tool that empties a build folder; its own rules decide: it empties a lane's build folder
       and keeps its owner marker `.hylla-build-owner`, `CACHEDIR.TAG` and cargo's lock files,
       removes a stray one whole (a `-tauri` or `-mobile` sibling with no owner marker of its own,
       whose base folder is missing or carries no owner marker, is stray and is removed whole,
       while a claimed folder is emptied and kept), refuses `--delete` off macOS, a folder that holds another volume
       and the main checkout's build, and skips a busy folder (a cargo lock held, or a file open
       by `lsof +D`). Its verdict line for each folder becomes that folder's line:
       `emptied` gives `freed N GiB (emptied by xtask build-empty)`, `removed` gives
       `freed N GiB (removed whole by xtask build-empty)`, and `skipped`, `refused` and
       `failed` give `left: xtask build-empty skipped it as busy: <why>`, `left: xtask
       build-empty refused it: <why>` and `left: xtask build-empty failed on it: <why>`. A
       folder it printed no line for is left: `left: xtask build-empty printed no line for it
       (exit N)`. Every other line it printed but its total follows as `build output: xtask
       build-empty: <line>`, and after an exit other than 0, its last error line. If no other
       line shows the failure, it prints `build output: xtask build-empty failed (exit N)`.

  With `--hosted`, the proof is the hosted gate on GitHub, not a local receipt, and no local
  receipt is asked. Step 2 checks the main checkout but runs no proof yet; steps 3 and 4 push H and
  open or reuse its pull request; then, before step 5, the main checkout's xtask runs
  `gate-proof --hosted <host/owner/name> H`. xtask is the one judge of every proof, so a branch
  never judges itself, here too. A green `gate` on H itself proves H's own change. An `origin/main`
  that moved since H's merge base in nothing H's change reaches asks for no merge of main first;
  one that meets H's change refuses, as "Where main moved since H" below says. Main's own run
  after the merge is the net for two changes that break together where the map sees no meeting,
  and GitHub still refuses a merge that conflicts. It reads with `gh api` the hosted gate's pull request runs for H
  (`actions/workflows/hosted-gate.yml/runs?head_sha=H&event=pull_request`) and H's check runs
  (`commits/H/check-runs`, every page). Only the newest such run counts, and of the check runs
  only one named `gate` (the workflow's fan-in job), made by the `github-actions` app in that
  run's check suite, for H itself; a check of the same name from another workflow, another app or
  another commit is never read. A newer check of that name in the suite (a re-run) wins. It lands
  (exit 0, `gate-proof: hosted H run <url>`) only when that check completed with `success`. A
  `skipped` gate (the jobs run only while the repository is public), any other conclusion, or a
  finished run with no gate check refuses; the reason names every failed job (failure, cancelled,
  timed out, action required, startup failure, stale) and the run's URL, and `lane land` exits 77
  with nothing merged. No run yet, a gate check queued or running, or a run still in flight (queued
  or running again, as after a re-run, whatever its older gate check says) is pending (xtask exit 3,
  `gate-proof: hosted-pending H: <state>`): without `--wait`, `lane land` prints the state and
  exits 75 with the pull request open and nothing merged, and a later run reuses that pull request.
  With `--wait` it asks again every 30 s, prints each new state and gives up, exit 75, after
  `--wait-minutes` (120 by default, 1 to 1440). While the state names the hosted gate's run (its
  URL ends `/actions/runs/<id>`), every 10 minutes of the wait at most, and once more when the
  budget runs out, it reads that run's jobs once with `gh run view <id> --json=jobs` and names
  each job not finished with its state and minutes since GitHub started it, or queued it for a
  queued job: `hosted gate: <state>; still waiting at GitHub: mac tauri queued 113 min with no
  runner; mac crates in progress 12 min`. GitHub's Mac runners may leave a job queued for hours.
  A wait that runs out ends, exit 75, with `H has no hosted gate verdict yet: still after <what
  this run waited> of waiting in this run, of the N min --wait allows: <state>; still waiting at
  GitHub: <jobs>; nothing failed and nothing was merged, and the pull request stays open; run lane
  land --hosted --wait again, or add --wait-minutes <n> to wait longer.` A failed read of the
  jobs is never read again: it names no jobs and never ends the wait. Without `--wait` no job is
  read. A look that ends with no verdict at all (its
  cargo killed by a signal, as when something rebuilt or replaced xtask in the main checkout, or
  no line printed; an exit 1 with no line counts only when its error shows a GitHub server error,
  HTTP 500, 502, 503 or 504, or a network error from gh, so a 4xx such as 404 fails at once) is
  no verdict yet under `--wait`: it prints `hosted gate: no verdict from look
  <k> of 3 in a row (...)`, looks again 30 s later in the same budget, and the third such look in
  a row fails with `hosted gate: no verdict from 3 looks in a row, so the wait ends; the last error: ...`, and one when the budget is spent with its error (exit 1), nothing merged; the proof
  asked again just before the merge (step 5) is never retried, so a dead look there fails at once. A look
  that printed a verdict is never looked at again. Without `--wait` such a look fails at once.
  Under `--wait` a read of pull requests (`gh pr list`, `gh pr view`) that gh fails with the same
  kind of error (`HTTP 500`, 502, 503 or 504, gh's GraphQL `non-200 OK status code: 502 ...`, or
  a network error) is read again 30 s later, outside the `--wait-minutes` budget, printing
  `gh ... : no answer from read <k> of 3 in a row (...); reading again in 30 s`; the third such
  failure in a row stands (exit 1). Any other failure (401, 403, 404, an answer that cannot be
  read) ends the landing at once, and without `--wait` every failed read does.
  When GitHub has made no pull request run of the hosted gate for H (`no
  .github/workflows/hosted-gate.yml pull request run for this commit yet`) for 20 looks in a row
  (about 10 minutes), the wait reads the pull request's `mergeable` once and prints one line,
  then goes on waiting; it never closes, reopens or pushes by itself. GitHub makes no run for a
  pull request that conflicts with its base, so on `CONFLICTING` the line says so and names the
  way out: `lane sync --as <name> --lane <lane>`, then `lane land --hosted --push-head`. On any
  other answer it says GitHub has made no run after 10 min and may have lost the event, and names
  the manual way out: close and reopen the pull request, or push a new head. A failed read prints
  nothing. Without `--wait`, a pending proof with no run reads `mergeable` once, and on
  `CONFLICTING` its exit-75 sentence gains the same conflict words.
  Step 5 then asks the hosted proof again, as for
  every proof; a main that moved meanwhile refuses nothing here either.

  With `--hosted`, H is picked right after the fetch of step 1. When origin's branch exists, is
  not HEAD, and HEAD adds to it only merges of `origin/main`, H is origin's tip R and nothing is
  pushed: the pull request, the proof, `--match-head-commit` and the merge check all name R. It
  prints `judging the pushed head R, not the lane's head L: ...`. Only merges means: every commit
  on HEAD's first-parent chain down to R has two parents, its second parent is in `origin/main`,
  and `git merge-tree --write-tree` of its two parents gives no conflict and the commit's own
  tree; and no commit that is not a merge is reachable from HEAD but from neither R nor
  `origin/main`. So a merge whose conflict was resolved by hand, or that holds a hand-made
  change, does not count. This way the sync after another landing, which merges main into every
  lane, never pushes a new head that cancels the hosted run in flight. A green R lands although
  `origin/main` moved since R's base. A pending verdict on R exits 75 with nothing pushed. If R's
  proof refuses (`not-hosted`, GitHub's verdict on R itself: a failed, skipped or cancelled
  gate, or no gate check), it pushes nothing and exits 77, since a push would start a new hosted
  run and cancel R's: `the pushed head R is refused by the hosted proof (<reason>); nothing was
  pushed: do what the reason names, or push the lane's head and judge it with lane land --hosted
  --push-head.` When a pull request of the lane was merged outside the tool, while origin still
  has the lane's branch, running `lane land --hosted` again finds its head landed, pushes and merges nothing, and does step 7,
  the sync of the other lanes and the rules install. A closed, not merged, pull request for R
  refuses the same way: `pull request #N for the pushed head R was closed; nothing was pushed:
  reopen it on GitHub if it should land, or push the lane's head to a new pull request with lane
  land --hosted --push-head.` With `--push-head` (only with `--hosted`) these two cases print `the pushed head R has no passing hosted gate (<reason>)`
  or `pull request #N for the pushed head R was closed`, then `; pushing the lane's head L, as
  --push-head asks`, and go on with HEAD as H, as when nothing was pushed before. When R's proof
  passes, `--push-head` changes nothing: R lands and nothing is pushed. When R's proof passes but
  `gh pr view --json mergeable` says `CONFLICTING` (GitHub cannot make the merge of R into
  main), it pushes nothing and exits 77: `the pushed head R is green but GitHub cannot merge it
  into main (conflicts); nothing was pushed: the lane's head L holds main merged in, and lane land
  --hosted --push-head pushes it, which starts a new hosted run.` With `--push-head` it prints
  those first words, then `; pushing the lane's head L, as --push-head asks`, and judges HEAD,
  which has no verdict yet. Both apply only when L holds `origin/main`. When it does not, it
  pushes nothing and exits 77, with `--push-head` too, since L would conflict as well: `the
  pushed head R is green but GitHub cannot merge it into main (conflicts), and the lane's head L
  does not hold the newest main; nothing was pushed: merge main into the lane (lane sync --as <your name> --lane <lane>),
  then run lane land --hosted --push-head.` `UNKNOWN` (GitHub still computing) merges R as before; when that merge fails with GitHub's `merge conflicts`, R refuses with the same two sentences, and the next run reads `mergeable` again.

  When HEAD holds real commits over R (a commit that is not a clean merge of main on top, as when
  the builder committed a fix while R's run was going) and the lane's branch has any open pull
  request (right after a push GitHub may still show an older head on it), `--hosted` with neither
  flag asks R's hosted proof once, with no wait. A proof that passes or
  has no verdict yet (no run, its gate check queued or running, or its run still in flight) means R's run may still land, and
  a push would cancel it: nothing is pushed and the landing exits 77 with `the lane's head L holds
  commits newer than the pushed head R, whose hosted gate passed` (or `has no verdict yet
  (<state>)`) `; nothing was pushed: lane land --hosted --pushed-head lands the pushed head as it is
  and leaves the lane's newer commits unpushed, and lane land --hosted --push-head pushes the lane's
  head, which cancels the pushed head's run.` A refused proof (a red, cancelled or skipped gate, or a
  finished run with no gate check) is worth nothing: it prints `the pushed head R has no passing
  hosted gate (<reason>); pushing the lane's head L, which holds newer commits` and goes on with
  HEAD as H, as a builder's fix of a red run needs. A run with no verdict yet is worth nothing
  too once a job of it other than `gate` completed with `failure` or `timed_out`: the `gate` job
  fails on every needed job whose result is `failure`, and a timed-out job's result is `failure`.
  It reads the run's jobs once with `gh run view <run> --json=jobs`, prints `the pushed head R's
  hosted run can only end red: job <name> concluded <conclusion>; pushing the lane's head L, which
  holds newer commits, and its push replaces that run` and goes on with HEAD as H, as a first push
  does (75 with no verdict yet for H). A cancelled, skipped or neutral job does not count. When the
  jobs cannot be read, it refuses as above, its state ending `; its run's jobs could not be read:
  <error>`. With no open pull request but a closed one for
  R, it refuses with the closed words above (77, nothing pushed); `--push-head` pushes HEAD to a new
  pull request. With neither, HEAD is pushed as before. `--push-head` pushes HEAD with no look at R and prints `pushing the lane's head L over
  the pushed head R, as --push-head asks; the push cancels the pushed head's hosted run`.
  `--pushed-head` (only with `--hosted`, never with `--push-head`) prints `judging the pushed head R,
  not the lane's head L, as --pushed-head asks; the lane's newer commits stay unpushed` and judges,
  merges and checks R exactly, with `--wait` too, pushing nothing; a refused R or a closed pull
  request for it refuses as above. The lane keeps its HEAD: step 7 prints `<lane> kept at its head
  L, which holds commits newer than R that are not landed and not pushed`, the sync of step 7 leaves
  the lane out, and `lane cut --slot` reports its old branch as `keeps commits not in origin/main`.
  With HEAD and origin's tip the same, `--pushed-head` changes nothing; with no remote branch it
  refuses (77): `origin's <branch> holds no commit the lane's head is ahead of, so --pushed-head has
  nothing to land; run lane land --hosted without it.` With a remote branch that holds commits HEAD
  lacks, it refuses (77) as a push would: `origin's <branch> holds commits this lane does not; ...`.

  After `--push-head` pushed HEAD, a refused proof of HEAD says so: `the lane's head L, pushed as
  --push-head asked, has no passing hosted gate (<reason>); do what the reason names, then run lane
  land --hosted again.` Every wait of one run shares the one `--wait-minutes` budget, counted from
  its first wait, so a run that waits on R and then on HEAD waits at most that long in all. A wait
  prints `at most N min` of what is left, or `one look now` when the budget is spent; a wait that
  runs out says `still after <what this run waited> of waiting in this run, of the N min --wait
  allows`, and the jobs GitHub still queues or runs, as above.

  In every other case (no remote branch, a diverged remote branch) H is HEAD, as above. Right after a push GitHub may still show the old head on the pull request. After a push of
  its own, the run reads the pull request again up to 4 more times, 30 s apart (at most 4 x 30 s,
  about 2 minutes; these looks spend none of the `--wait-minutes` budget, so a run waits at most
  its budget plus these 2 minutes), each time printing `pull request #N still
  shows head <old> after this run's push; looking again in 30 s`; then it refuses (77, the pull
  request shows another head) and the next run goes on. With no push in this run (origin already
  holds the head), that refusal is at once. After
  an R with only clean merges over it lands, the lane keeps its HEAD, which adds only clean merges of `origin/main` to R; step 7
  prints `<lane> kept at its head L, which adds only clean merges of origin/main to the commit
  that landed`, and `lane cut --slot` reports that old branch as `adds only clean merges of
  origin/main`, not as holding commits outside it.

  Each step reads the state first and skips a write already done, so a second run after a lost
  reply repeats none. It never deletes a branch (`--batch` removes only its own batch branch, as
  below), never passes `--admin` or `--auto`, and never forces a push. gh runs with prompts and update checks off; every value goes as `--flag=value`.
  The proof's `cargo run` builds the main checkout's xtask when it is stale: that is a cargo build
  outside the run service. A repository with required checks cannot land through `lane land`
  until they have passed: until then each run arms the merge, turns it off and fails. `--hosted`
  merges only after the `gate` check passed, so a rule that requires that check alone does not
  hold it. A required merge queue is not handled and not
  verified: `lane land` must not be used on a repository with one.

## Where main moved since H

A green `gate` judges H alone. When `origin/main` holds commits H lacks, `lane land --hosted`
asks, right before the merge, whether they meet H's own change, since the gate never ran the two
together. It reads, in the lane, `git rev-list --count H..origin/main`; none means H holds main
and it goes on as before. Otherwise it takes the paths main changed (`git diff --name-only
--no-renames <merge-base> origin/main`) and the paths H changed (`<merge-base> H`), and:

- refuses (77) when main changed anything under `xtask/` (the gate and its change map) or
  `.github/` (hosted CI), and asks nothing more;
- else asks the main checkout's change map:
  `cargo run --locked --quiet --package xtask -- gate-overlap --main <path>... --branch <path>...`.
  It plans each side as the hosted gate plans a pull request, and the two meet where one side
  changes a crate the other side reaches (the same crate, or a crate that depends on the other's,
  either way), where main's side runs every tier (a path no rule names, a root manifest or lock),
  where both sides run the app's vitest project, or where one side changes an e2e spec or a path
  every spec shares and the other side's e2e specs run. Two crates that only share a dependent,
  such as `hylla-cli` or `hylla-fe-api`, do not meet, and neither do two sides whose e2e specs run
  only because each reaches `hylla-fe-api`. It prints one line, `gate-overlap: none` or
  `gate-overlap: overlap <what>`; any other answer or exit fails the landing (1), nothing merged;
- refuses (77) on an overlap, naming it: merge main into the lane (`lane sync`), then
  `lane land --hosted --push-head` pushes the lane's head, whose new gate run judges the two
  together. When the lane's head already holds main (a green pushed head under clean merges of
  main, as step 1 picks it), the refusal says so, and `--push-head` pushes that head in the
  same run;
- with no overlap, prints `main moved N commit(s) since H, but in nothing this change reaches;
  landing it` and merges.

A pushed head R under clean merges of main whose hosted run has no verdict yet is asked the same
question at once, not after its run ends: when main moved where R's change reaches and the
lane's head L holds main, R's verdict could never land. With `--push-head` it prints `the pushed
head R's hosted run is not finished, but main has moved in <what> since it, so its verdict could
not land; pushing the lane's head L, as --push-head asks`, pushes L and goes on with L as H (exit
75 with no verdict yet for L, or a wait on L with `--wait`). With `--wait` it asks this before the
wait, after one look at R's proof, so no budget is spent on R's run. Without `--push-head` it pushes
nothing, and the exit 75 state ends `; main has already moved in <what> since it, so its verdict
could not land, and lane land --hosted --push-head pushes the lane's merged head L now`. When the
two do not meet, or L lacks the newest main, the exit 75 is as above. The map runs at most once
for R in one landing, whatever R's run says.

`--tooling` has no gate run, so it asks no map: it refuses (77) when main changed anything under
`xtask/` (the lint that judged the change), or under a tool folder H's change changes too
(`scripts/`, or two folders deep under a dot-folder, such as `.hylla/lane/` or
`.claude/hooks/`; `.hylla/Cargo.toml` and `.hylla/Cargo.lock`, which the two tools share, count
as both `.hylla/lane/` and `.hylla/build-clean/`): merge main in, run lint and the tool's own tests on the new head, and land
again. Otherwise it prints `main moved N commit(s) since H, but not under xtask or a tool this
change changes; landing it`. `--docs-only`, `--install-script` and a local gate receipt never ask.
There is no flag that skips this check.

## Landing several pull requests on one run (`--batch`)

`lane land --as <orch> --hosted [--wait [--wait-minutes <n>]] [--keep-build] --batch <lane> <lane>...`
lands the open pull requests of two or more lanes, in the order named, on one hosted gate run.
It runs from any checkout of the repository and moves none. One lane alone refuses (77): run
`lane land --hosted` in it. `--batch` takes `--hosted` only: with `--docs-only`,
`--install-script`, `--tooling`, `--push-head` or `--pushed-head` it is a usage error (2).

1. Each lane, before anything is written: a lane git lists, not the main checkout, named once,
   on a branch other than `main`, in no merge or other operation, clean with untracked files
   too. Its head is origin's tip of its branch, or that tip when the lane's head adds only clean
   merges of `origin/main` to it, as a single landing judges it; it must have exactly one pull
   request into `main` for that head, open. Anything else refuses (77) with `<lane> cannot go in
   a batch: <why>; nothing was pushed or opened.`, the why naming what to do (push the head with
   `lane land --hosted --push-head` in that lane, open its pull request, reopen a closed one).
2. The batch commit, without a worktree: fetch `origin`, start at `origin/main` (M0), and for each
   lane in turn run `git merge-tree --write-tree` of the batch so far and the lane's head, then
   `git commit-tree --no-gpg-sign` with those two parents, `Merge pull request #n (<head>) into
   the batch`. Its dates are the newest commit date of M0 and the heads. A conflict refuses the whole batch (77) and writes nothing but
   git objects: `pull request #n conflicts with <main, #m, or the ones before it together> in
   <files>`, the other side found by merging the head with main alone, then with each earlier
   head alone.
3. The batch branch is `batch-` and the first 9 hex digits of git's blob id
   (`git hash-object --stdin`) of the text `main <M0>` and one line `<number> <head>` per pull
   request, in order. It names main, the pull requests and their heads, never F, whose id depends
   on the git identity that made it. When origin already holds that branch, its tip is taken as
   F only when its first-parent line down to M0 is one two-parent commit per pull request, each
   with that head as its second parent, in order, and its tree is the tree F has; anything else
   refuses (77) with `origin's batch branch <branch> does not hold this batch: <why>; ...` and
   names `--drop`. Otherwise it pushes F to that branch (never forced) and opens one pull request
   into `main`, titled `Batch of #a #b`, whose body names each pull request with its head and
   M0. It prints `opened batch pull request #b for #a #b: <url>`.
   Before it builds, it lists the open pull requests into `main` from `batch-` branches and takes
   the one whose branch holds this batch on M0 or an older main: its first-parent line is the
   merges of these heads in order down to a commit M0' that `origin/main` holds, the branch's name
   is the one step 3 gives on M0', and its tree is the tree these heads give on M0'. That batch is
   judged from step 4 on, with M0' as its main, and nothing is built; two such refuse and name
   `--drop`. An open one whose branch does not hold these heads, but whose body is the body this
   step writes and lists exactly these pull requests, not all at their heads now, was built on
   older heads: it prints `batch
   #b was built on older heads of #a #c; dropping it`, drops it as `--drop` does, and goes on.
4. The proof is the single landing's: the main checkout's `gate-proof --hosted` on F, with
   `--wait` as there. No verdict yet exits 75, nothing merged. The same command run again, by
   any git identity, with the heads unmoved, finds that branch and pull request (`found batch
   pull request #b`) and pushes and opens nothing, also after main moved; no state file is kept. A batch pull
   request that reads closed while its branch is still on origin (a person closed it) refuses
   (77) and names `--drop`; once the branch is gone, a run opens a new one.
5. Red, or no hosted proof: it refuses (77) and leaves the batch pull request and its branch as
   they are: `batch pull request #b for #a #c has no passing hosted gate (<failed jobs and run>);
   nothing landed; run the failed job again on GitHub if it failed before our code ran, or drop
   the batch with: lane land --as <orch> --hosted --drop --batch <the same lanes>, then land them
   one at a time to find the one at fault.` Nothing is merged. The same command run later judges
   the same pull request again, and lands it when its run is then green.
6. Green: it fetches again. When a lane's branch or pull request no longer shows the head merged
   in, the batch is void. When `origin/main` is no longer M0, it asks the main-moved rule of a
   single landing ("Where main moved since H") of the batch's whole change, from M0 to F: a gate
   folder main changed, or `cargo xtask gate-overlap` in the main checkout. A main that holds
   nothing F lacks meets nothing. Where main's move meets the batch, the batch is void too. A void batch prints `batch pull request #b is void:
   <why>` (`origin/main moved from <M0> to <now> where the batch reaches: <what>` for main's
   move), removes its branch, closes it if it still reads open, prints `building a new batch for
   #a #c` and starts again at step 1 (at most 3 times in one run). Where main's move meets nothing,
   it prints `main moved <n> commit(s) since the batch was built, but in nothing this batch
   reaches; merging it`. Then it fetches again: when `origin/main` moved while the move was
   judged, it prints `origin/main moved from <a> to <b> after the batch was judged; judging the
   move again` and judges the new move from M0 the same way, at most 3 times in one run, after
   which it stops with nothing merged. Then it reads the batch pull request, merges it with `gh pr merge <b>
   --merge --match-head-commit=F` unless it already reads `MERGED` (a lost reply never merges
   twice), and checks the merge M as a single landing does: `MERGED` with head F, M and F in
   `origin/main`, `M^2` is F, and `M^1` is the `origin/main` it read just before the merge.
   It prints which proof the merge had: `batch pull request #b merged as <M>; proof: the tested
   tree` when main had not moved or holds nothing F lacks, after it checks that M's tree is F's tree, the tree the run
   tested; or `...; proof: main moved where the batch does not reach: <n> commit(s) since <M0>, in
   <paths>`. When main moves between that read and GitHub's merge, the merge has landed but the
   check of `M^1` fails the run loudly, as a single landing's does. A green batch asks the map at
   most once per pass, and only when main moved; a pending, red or unmoved one never asks it.
7. After the merge: the batch branch is removed. Each lane's pull request is read until GitHub
   shows it `MERGED`, at most 4 more looks 30 s apart outside the `--wait` budget. Only then
   does it print `landed <head> as <M> (#n) by batch #b`, and cancel each hosted gate run of that
   pull request's own head and branch that has not completed, one line each, as a landing with no
   hosted verdict does; a failed read or cancel prints why and never changes the exit code. One that still reads otherwise is named
   (`pull request #n reads OPEN although its head <head> is in origin/main by batch #b; ...`),
   never called landed, its lane left as it is, and the run exits 3. Then, once for the whole
   batch, every other lane is synced and, when M changed `.hylla/constitutions.json`, the rules
   install runs, as step 7 of a single landing says; the batch's lanes keep their heads. Last,
   each landed lane's build output is freed as step 8 says, unless `--keep-build`.

`lane land --as <orch> --hosted --drop --batch <lane> <lane>...` drops every batch of these lanes:
each open pull request from a `batch-` branch whose branch holds this batch on any main that
`origin/main` holds (its first-parent line and name as step 3 checks them), each whose body lists
exactly these pull requests (a batch built on older heads), and the batch on
`origin/main` as it is now, also when only its branch is left. The lanes are checked as in step 1.
For each it removes the batch branch first, while it still holds the batch commit, since GitHub
closes a pull request whose head branch is deleted, then closes the pull request if it still reads
open; each step is skipped when already done, so a run that ended between the two is finished by
the next. It prints what it did, or `no batch of #a #c to drop: ...`, and exits 0. It merges and
lands nothing, and asks no map.

A run after a lost reply finds every head in `origin/main` already: it merges nothing, names the
commit on main's first-parent line that brought each head in, prints `already landed <head> as
<M> (#n) by batch #b` for each pull request that reads `MERGED`, and does step 7 again. A head in
`origin/main` while the others are not refuses (77): leave that lane out.

The merge is always a merge commit, never a squash or a rebase: each head then stays reachable
from `main`, and GitHub marks a pull request merged when its head commits become reachable from
its base through another pull request's merge. GitHub's documentation says so; how soon it does
is not documented, so step 7 checks each one rather than trusting it.

The hosted run tests the tree `main` gets while main stays at M0. A batch whose main moved
before its merge is judged by the main-moved check of a single landing (step 6), with F as the head
and M0 as its base, and merges only where main's move meets nothing it changes. The batch branch
is the only branch `lane land` ever deletes, by a plain push of the deletion (while it still holds
F, or the head its pull request shows, except for the batch on `origin/main` as it is now with
`--drop`); a branch whose name is not `batch-` and 9 lowercase hex digits is never deleted, and
neither is one whose pull request's body does not list exactly these pull requests, unless its
first-parent line holds their heads.

## The log

Every call that gets past argument parsing appends one line of JSON to
`<main checkout>/.hylla/logs/lane/YYYY-MM-DD.jsonl`, one file per UTC day. A usage error, `--help`
and `--version` write none. The main checkout is the folder that holds git's common `.git`
folder, found through git alone, so a lane that holds `main` never takes its place. Only in a bare
repository is it the worktree on `main` (`git worktree list`). `.gitignore` ignores `/.hylla/*`, so the log is never committed, and
`wt step copy-ignored` does not copy it.

A line holds: `schema` (1), `at` (the start, UTC), `as` (the `--as` name, or null for `status`),
`command`, `lane` and `branch` (where it ran), `target` (what else it acts on: a path, a branch
and builder, `all`, `<path> keep-conflict` for a sync that keeps a conflict, `conclude-merge`
for a commit that concludes a merge, or `docs-only`, `install-script`, `tooling`, `hosted` or `hosted wait` for a land, with
` push-head` or ` pushed-head` added when that flag is passed, and `hosted batch [drop] [wait] <lane>...`
for a batch), `result` (`done`, `partial`, `refused`, `pending` for `land --hosted` with no hosted verdict yet, or `failed`), `refusal` (its
variant name as `kind`, and its `sentence`), `error` (a failure's first line, at most 400
characters), `commit` (the commit `lane commit` made or found, the merge commit `--conclude-merge` made, or the merge commit `lane land` made or found),
`pr` (the pull request `lane land` merged or found) and `ms`.

Each line is one `write` call on a file opened in append mode, so two calls at once never tear a
line. A log that cannot be written is one stderr line, `lane: log not written: <why>`, and never
changes the command or its exit code. `lane status` still reads git only.

The log keeps 30 days, ruled by the developer (`KEEP_DAYS` in `src/log.rs`). The call that makes a
day's file removes each regular file directly in the folder named `YYYY-MM-DD.jsonl` whose date is
more than 30 days before that day. It reads the date from the name, never the file's time; it
follows no symlink, enters no folder and leaves every other name. A removal that fails is skipped
without a word and never changes the command.

## Where the owner is recorded

In git's own config, shared by every worktree: `branch.<branch>.hyllaowner`. No file and no
service. When worktrunk deletes the branch during `lane release`, the record goes too.

## Exit codes

- 0: done.
- 1: a real failure; the message names the command that failed.
- 2: a usage error.
- 3: `sync` skipped, aborted or kept a conflict in at least one lane; each is named. For
  `land`, its merge landed but the sync or rules install after it left work; each is named; with
  `--batch`, also a pull request GitHub does not show merged after the batch merge. A
  build folder that step 8 leaves never sets it. For `free`, a build folder was left, or left
  in part; each is named.
- 75: `land --hosted` found no hosted gate verdict yet (no run, its `gate` check queued or
  running, or its run not yet completed), or `--wait` ran out, naming the jobs GitHub still queues
  or runs; the branch is pushed and the pull request open, and nothing failed or was merged. Run
  it again later, or with `--wait` or a longer `--wait-minutes`. With `--batch`, the same for the
  batch pull request; the same command finds it again.
- 77: refused by a rule, the same code the run service uses for a denial. For `land` that
  includes a missing proof, a change that is not docs only, not the install script alone or not tooling only, a hosted gate that did not pass, a pushed head whose hosted proof refused or whose pull request was closed (nothing is pushed; `--push-head` pushes the lane's head instead), a lane ahead of a pushed head whose run passed or has no verdict yet and no failed or timed-out job (nothing is pushed; `--pushed-head` lands that head, `--push-head` pushes the lane's), `--pushed-head` with no pushed head to land, a main checkout not ready to run the
  proof, a diverged remote branch, a pull request that is closed, on another base or shows another
  head, several open pull requests from the branch, on every route but `--hosted`, an
  `origin/main` that moved during the proof and a GitHub `main` other than the one just proven,
  and, with `--hosted` or `--tooling`, a head that `origin/main` moved past where the two changes
  meet (nothing is merged), and with `--batch`: one lane alone, a lane not ready to go in a
  batch, a conflict between the heads or with main, a red batch or one with no hosted proof (left
  open, its branch kept), a batch pull request closed while its branch is still on origin, and a
  batch branch that does not hold the batch. The message is one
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
inside it. A stub `wt` on PATH logs each call and hands it to the real worktrunk. The land tests
put a stub `gh` and a stub `cargo` on PATH and prove first that PATH finds them: the stub `gh`
keeps pull requests as files and merges through a seed clone into the bare `origin`, and the stub
`cargo` prints the proof line the test wrote. Origin's URL reads as a GitHub repository and
`insteadOf` sends git to the bare `origin`; the stub `gh` refuses any call without that `--repo`. `GH_CONFIG_DIR` is a temp folder and `GH_HOST` an
invalid host. `LANE_GATE_VOLUME` names an empty folder of the test's own, so the tool sees no
gate round unless the test holds the gate lock there. `LANE_BUILD_VOLUME` names another empty folder of
the test's own, so no test frees a real build folder. `LANE_TEST_POLL_MS` is 0, so each 30 s step
of a hosted wait, each 30 s look again for a head this run just pushed, each 30 s read again of
a pull request, and each look of the wait
on a trim, sleeps no time. A look again for a pushed head spends none of the budget. Under the key a hosted wait's budget counts steps, not real time: each step
spends 30 s of it whatever it slept, so a wait looks no more often than with real 30 s steps.
Only the tests set it; unset, a step sleeps 30 s and the budget runs on the real clock. A test
of a job's minutes sets `LANE_TEST_NOW` to the wall clock's Unix seconds at the start; under it
that clock moves only by the budget the wait spent. Unset, the real clock is read. The test repositories set
`commit.gpgsign` false. Nothing reaches the real lanes, the real repository, the real gate, the
network or GitHub. The stub `cargo` stands in for xtask, so these tests never reach the hosted
judge's own `gh api` reads; xtask's unit tests judge canned check-run JSON instead.
