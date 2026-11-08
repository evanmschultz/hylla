"""Warm lanes: every lane builds its OWN branch into its OWN target dir, starting from a warm seed.

    python3 -B lanes.py seed status
    python3 -B lanes.py seed refresh [--set S]... [--steps a,b] [--base main]
    python3 -B lanes.py new <job> --card <key> [--set S]... [--allow-stale-seed] [--no-pnpm]
                                  [--owner-pid P] [--owner <session>]
                                                       refused at the declared lane cap
    python3 -B lanes.py note <job> [--owner <session>] [--next "<next step>"]
                                                       record who owns a lane and its next step
    python3 -B lanes.py board                          every live lane: priority, then oldest last
                                                       commit; owner, next, ahead/behind, runs
    python3 -B lanes.py keep <job> --card <key> --ruling <DL or card> [--until YYYY-MM-DD]
                                                       keep an unmerged lane past its lease
    python3 -B lanes.py renew <job> [--card <key>]     lease the lane another day
    python3 -B lanes.py env <job>
    python3 -B lanes.py run <job> -- <command>       wait for load1, load5, memory and a heavy-run
                                                       slot; run with the lane's env and a declared
                                                       budget
    python3 -B lanes.py queue                        show holders, waiters, settings, guards, stops
    python3 -B lanes.py queue --history [N]          also the last N runs: load, memory, block,
                                                       budget, peaks
    python3 -B lanes.py queue [--load-limit N] [--slots N] [--wait-s N] [--poll-s N]
                             [--budget-capacity N]     wait/poll/capacity changes only while idle
    python3 -B lanes.py queue [--load1-limit N] [--pressure-max N] [--free-memory-min-pct N]
                             [--app-memory-limit-bytes N]
                                                       the run guards, any time; a first
                                                       declaration needs all four
    python3 -B lanes.py queue --sim-boot-load1-limit N  the load1 a simulator boot holds at, any time
    python3 -B lanes.py queue [--lane-cap N] [--lane-cap-floor N]
                                                       the most live lanes `new` mints; each
                                                       landing lowers the cap by one to its floor;
                                                       a first declaration needs both
    python3 -B lanes.py reseed <job> [--set S]... [--base main]
                                                       swap a moved lane's build dirs for the
                                                       current seed's (the hooks run it)
    python3 -B lanes.py after-merge --checkout <dir>  what the post-merge/post-commit hooks run
    python3 -B lanes.py hooks install|check           the after-merge hooks (`new` installs them)
    python3 -B lanes.py gate-backend --checkout <dir> [--base main]
                                                       `shared` for a front-end-only checkout
    python3 -B lanes.py gate-tier real-app|e2e --checkout <dir> [--base main] [--filter E]
                                     [-- <command>]    the gate tier on <base>'s prebuilt binaries;
                                                       e2e runs <command> for `pnpm test:e2e`
    python3 -B lanes.py shared-e2e [--base main]     build <base>'s e2e binaries if <base> moved
                                                       or one is missing; print their dir, for a
                                                       direct HYLLA_E2E_PREBUILT_DIR run (heavy:
                                                       run it through `run`)
    python3 -B lanes.py shared-app [--base main]     build <base>'s shared wdio desktop if <base>
                                                       moved or a product is missing; print its
                                                       dir. `cargo xtask tool-suites` runs it first,
                                                       for lanes_pair_test's shared tier (heavy)
    python3 -B lanes.py graph <job>                    rebuild the lane's own graphify graph
    python3 -B lanes.py cli <job>                      build the lane's `hylla`; print how to run it
    python3 -B lanes.py app <job> [--no-launch] [--wdio] [--backend auto|main|lane] [--env K=V]...
                                  [--env-from NAME]... [--owner-pid P]
                                                       build + launch the lane's desktop app as
                                                       its slot, `Hylla Test slot<k>` (a
                                                       front-end-only lane: main's shared build,
                                                       no Rust compiled);
                                                       --env-from copies NAME (an API key) from
                                                       this shell into the app, never via argv
    python3 -B lanes.py sim <job> --app <path.app> [--device-type T] [--runtime R] [--ttl-minutes N]
                                  [--show]
    python3 -B lanes.py sim-pick [--runtime R] [--device-type T]
                                                       print `<runtime> <device type>` sim would use
    python3 -B lanes.py focus-check <job> [--seconds N] [--sim]
    python3 -B lanes.py declare <job> full-app --port <webdriver port> [--lane <checkout>]
                                                       let a paired phone start the shipped list
    python3 -B lanes.py declare <job> <list> --check [--lane <checkout>]
                                                       does <list> ship? touches nothing
    python3 -B lanes.py pair <job> --port <webdriver port> [--declare full-app] [--udid U]
                                   [--shot <png>] [--lane <checkout>]
                                                       pair the lane simulator to the lane desktop
    python3 -B lanes.py tap <job> --label <accessibility label> [--role R] [--udid U]
                                  [--source native|web]
                                                       tap the ONE element with that label on the
                                                       lane simulator; zero or several tap nothing
    python3 -B lanes.py memory-watch <job> --role R -- <argv>
    python3 -B lanes.py memory-watch <job> --pid P     hold one process recorded under the job to the
                                                       declared memory limit, by exact pid
    python3 -B lanes.py click <job> <css selector> [--words W] [--port P]
                                                       click the ONE shown element it matches in
                                                       the job's own `app --wdio` app, by AppKit's
                                                       mouse; any other app or port clicks nothing
    python3 -B lanes.py board-seed <job> <batch.json> [--attach <file>]... [--attach-card <key>]
                                                       put test cards on the lane test app's board;
                                                       a relative <batch.json> is read from
                                                       <root>/hylla-lanetest-<job>/, where it lives
    python3 -B lanes.py release <job>                  what land.py runs: processes, sims, data

THE LANE CAP, `note` AND `board` ARE TEMPORARY, until board dispatch replaces them (card
lanes-cap-reorder-view-2026-11-07). The cap lives in `.hylla-lane-cap.json` at the scratch root,
beside the run policy and never inside it, so an older lanes.py that refuses unknown policy keys
keeps working. A missing or bad cap file refuses `new` naming its setter: no cap is compiled in. A
live lane is a registered lane with no standing keep that is unmerged into main or on a live
lease; a kept lane does not count. `new` counts inside the worktrees lock that adds the worktree,
so two mints at cap-1 cannot both pass. Another repository's lane is not capped. Each landing
(`land.py`, and `land.py --reap` of a merged lane) lowers the cap by one while it is above its
floor. A lane's owner and next step are `lane.<job>.owner` and `lane.<job>.next` in git config.

HEAVY RUNS AND TEST APPS NEED DECLARED GUARDS (`.hylla-run-guards.json` at the scratch root). A run
is admitted only with load1 under `load1_limit`, memory pressure at most `pressure_max` and free
memory at least `free_memory_min_pct`, all read again on every look, beside load5 and the slots. A
missing or bad file refuses `run` and `app` before anything starts; nothing is compiled in as a
default. `release` and `queue` never refuse: they are how a person gets out of the pressure. A test
app over `app_memory_limit_bytes` is stopped (`focus.quit_with_owner`), and the stop is recorded.

A LANE APP NEVER GETS THE DEVELOPER'S HOME. `app` launches it with HOME, ZDOTDIR, HISTFILE and the
XDG dirs inside `hylla-lanetest-<job>/home`, whose shell startup files source nothing of his, and
opens it on `home/workspace`; `focus.launch` refuses any launch that would reach his home, and
`release` deletes it with the test dir (`lanetest.home_env`, `focus.check_app_env`).

APPS AND SIMULATORS LAUNCH IN THE BACKGROUND, NEVER IN FRONT (`focus.py`). `app` and `sim` watch the
front app through the launch and exit 1 if theirs took it; `focus-check` runs the same watch around
any later step, and fails when the lane's app is ALREADY in front as it begins. Every watch also
fails when the focused workspace moves TO the parking workspace, both read through the machine's
declared window hook (`focus.workspaces`): the developer's screen moved even though the front app
stayed his. His other switches are noted, never failed. Under a tiling
window manager, `app` parks the lane window through the machine's declared window hook
(`focus.park`, `$PARK_TEST_WINDOW_HOOK`): left where the developer works, it is what the manager
activates when another lane's app quits. WebDriver screenshots still render wherever it is parked.

A LANE APP QUITS WHEN ITS OWNER ENDS (`focus.quit_with_owner`, DL-663). `app` names an owner
process, `--owner-pid` or else the nearest `claude` process above it, and starts a watch, recorded
as `owner`, that quits the app the moment that process is gone. Run a test as the owner
(`--owner-pid $$` from its script) so the app goes when the test does; `release` still ends it
sooner.

A SIMULATOR BOOTS HEADLESS; THE VIEWER IS OPT-IN (`sim --show`). `simctl io <udid> screenshot`
needs no viewer. `--show` reuses a running viewer (Simulator.app, or Device Hub from Xcode 27) and
opens one with `open -g` only when none runs; a viewer this lane opened is recorded and `release`
closes it. One opened per call, never closed, is how Device Hubs piled up.

A SIMULATOR'S RUNTIME AND DEVICE TYPE COME FROM `simctl list runtimes --json` (`sim_pick`). An
omitted runtime is the newest available iOS one; an omitted device type is that runtime's own first
iPhone; a given one must be one the runtime supports, or `sim` refuses before creating anything and
names the types that would work. `sim-pick` prints the pair, for scripts that create their own.

ONE SIMULATOR BOOTS AT A TIME ON THIS HOST, under its own declared load1 limit and the run guards
(`sim_boot_slot`): two booting at once took the load to ~700. A boot waits, reported and bounded,
then refuses with nothing created;
a job with a booted simulator is refused a second one until `release` deletes it.

SETS are the three package sets, each its own cargo resolve and so its own target dir:
    workspace  <root>/hylla-gate-lane-<job>          Cargo.lock
    tauri      <root>/hylla-gate-lane-<job>-tauri    app/src-tauri/Cargo.lock
    mobile     <root>/hylla-gate-lane-<job>-mobile   mobile/src-tauri/Cargo.lock

WHY A CLONE PER LANE AND NEVER A SHARED DIR: a shared target dir was measured running one lane's code
in another lane's tests. A lane's dir is an APFS clone (`cp -c`) of the seed, so it costs no bytes
until the lane writes, and it is the lane's alone.

WHY A LANE KEEPS ITS SEED'S COMPILED LOCAL PACKAGES: cargo hashes a path package by its path
RELATIVE to the workspace root, so main's `hylla-model` and a lane's share one artifact name, and a
clone made after the lane's checkout carries NEWER outputs than the lane's sources: main's code
would pass as the lane's. The evidence cargo trusts is the mtime, so `prepare_inputs` closes that
hole without a clean: it backdates every input the stamp proves identical to the seed to below every
seed output, and gives every changed input a CURRENT mtime, so cargo rebuilds exactly the packages
whose sources differ and keeps the rest warm. Registry packages keep their seed artifacts, which is
the whole saving. `cp -p` keeps the seed's mtimes, so outputs stay older than a checkout made after
the seed was built: a second line, not a guarantee. A future mtime, a missing stamp input or an
interrupted preparation refuses the reuse loudly instead of guessing.

WHY PATH_BAKED IS REWRITTEN IN EVERY CLONE: a build script may write its own absolute OUT_DIR into a
file a dependant's build script reads (tauri's `*-permission-files` lists). Cargo rewrites the old
dir in a moved unit's cached OUTPUT, never inside files, and the unit stays Fresh, so a clone serves
paths of the dir the seed was BUILT in (`build-<set>-<pid>`), which the swap renamed away. Measured
in a lane and in a refresh: `failed to read plugin permissions ... No such file`. `rewrite_baked`
applies cargo's own mapping (the run dir's `root-output` to where the clone lives) inside those
files, keeping their mtimes, so tauri and every plugin above it stay Fresh. Cleaning tauri instead
rebuilt it and its eleven plugins in every clone.

WHY A STAMP: a seed built from another Cargo.lock, toolchain, `[profile]` tables or profile env
rebuilds silently in every lane. `<seed>/.hylla-seed.json` records the lock hash, `rustc -vV`, a
hash of the set manifest's `[profile.*]` tables, the profile env, main's commit, the steps built,
and per step a hash of each input that decides what it builds (`step_inputs`: its argv, the command
and dir it runs as, the override content, the install before it, the frontend dir), so a change to
any reads stale and is named. `new` REFRESHES a stale seed before cloning it; `--allow-stale-seed` clones it as it is,
with a warning. A clone carries the stamp, so a lane's build dir records which seed it came from.

WHY ONE PROFILE ENV EVERYWHERE: a unit's fingerprint includes its profile, so a seed built under
one env and a lane building under another share nothing. The seed, every cargo this tool runs and
the env line a lane's agent exports all carry the gate's PROFILE_ENV (docs/constitution/gate.md),
and lanes_test fails when the two differ. A lane agent takes its env from `lanes.py env <job>`
and nowhere else.

WHY THE SEED BUILDS COMPILE STEPS: cargo hashes features, profile and target into each unit, so
an unseeded compile mode builds its dependencies cold in every lane. STEPS covers those modes,
including desktop and simulator builds. Lint judges the lane's code in the actual gate, not
whether dependency artifacts can be materialized.

A MERGE INTO A LANE RESEEDS IT BY ITSELF (DL-591): cargo never deletes a stale generation, so a
lane dir whose lock, toolchain, `[profile]` tables or profile env moved keeps every old unit beside
the new ones. `reseed` compares each of the lane's build dirs with the lane's checkout, and where
they differ and the current seed is not the one the dir was cloned from, `cargo clean`s the dir,
clones the seed and re-prepares its inputs, as `new` does. It refuses a stale seed, a dir whose
cargo lock is held (a build is running) and a lane whose recorded app still runs, touching
nothing. Run twice, it does nothing the second time. Nobody runs it by hand: `new` installs a
block into the repository's post-merge and post-commit hooks (one hooks dir serves every
worktree), and after any merge into a lane they run `after-merge`, which refreshes a stale seed
(queueing behind a running refresh) and then reseeds. `hooks check` says whether they are in.
A hook runs once, so a merge landing while cargo builds in the lane leaves the reseed OWED: each
dir it could not swap carries `.hylla-reseed-owed`, and the next `env`, `cli`, `app` or `graph` on
that lane finishes it before its own work, refusing, debt named, while the build still runs.
WHY NO CARGO GC INSTEAD: cargo has none for a target dir. `cargo clean gc` is nightly-only and,
like the stable `[cache] auto-clean-frequency` (default daily), covers only the global download
cache under CARGO_HOME (cargo reference: config `cache.auto-clean-frequency`, unstable `gc`).

THE GATE'S PREBUILT TIERS (DL-591 item 3): a checkout whose tree differs from <base>'s tip only in
paths the gate map calls prose or front end (`cargo xtask gate-plan --backend`, DL-440; it builds in
$CARGO_TARGET_DIR) runs the gate's real-app and e2e tiers on <base>'s shared builds (`gate-tier`): the
wdio dev app and a nextest archive of the Tauri crate's tests, and the e2e binaries, each built once
per <base> commit. A run clones what it uses into its own `hylla-prebuilt-run-*` dir, so a rebuild
for a newer commit never swaps a binary under it, and removes that dir when it ends. The sweep may
delete the shared e2e dir; `shared-e2e` rebuilds it and prints the dir for a run that sets
HYLLA_E2E_PREBUILT_DIR itself.

A STALE OR MISSING SEED REFRESHES ITSELF: `new` and `after-merge` rebuild it from <base> before
cloning (`ensure_fresh`), so a moved Cargo.lock or toolchain never needs a person to notice.

WHY CARGO_BUILD_JOBS: cargo defaults to one job per core, so every lane demands the whole machine
and N lanes thrash it. Each lane takes a slice instead; `cargo_target_guard.py` refuses a compiling
cargo command that names no bound.

WHY A LOCKED WORKTREE: `worktrees.py recover` tells a crashed lane from a live one only by the pid
in its lock reason. `lanes.py new` exits at once, so the lane is stamped with the Claude session
above it (or `--owner-pid`), which lives as long as the work.

WHY REFRESH IS SAFE WHILE LANES RUN: lanes hold clones, never the seed. A refresh builds in
`hylla-seeds/build-<set>-<pid>` from a detached worktree of <base>, and swaps it in under an
exclusive lock that every clone takes shared. A failed build leaves the current seed untouched.

WHY A REFRESH STARTS EMPTY: cargo has no GC, so a build dir cloned from the previous seed keeps every
unit any earlier build made, and the seed only grows. A refresh is a cold build of each step, and
the seed holds exactly what those steps make: `--steps` names everything the new seed carries.

EVERY LANE GETS ITS OWN GRAPHIFY GRAPH OF ITS OWN BRANCH (`lanegraph.rebuild`), built last in
`new`; `new` and `env` print the line an agent in the lane queries it with. A failed build is a
failed `new`. After that the hooks keep it current: `hooks install` puts a `lanegraph.py
rebuild-bg` block in post-commit, post-merge, post-rewrite and post-checkout, and removes
graphify's own blocks, which rebuilt only one commit's files and whose current template skips
every linked worktree (main is one here); `hooks check` fails while one of graphify's is present.

NO NEW LANE OVER UNMERGED WORK NOBODY ACCOUNTS FOR (`worktrees.unlanded`). `new` takes the card
the lane serves and records it with a day's lease in the common git config; the post-commit hook
and `env`, `cli` and `app` renew the lease. A `work/*` branch holding commits main lacks whose
lease ran out and that has no unexpired KEEP (`keep`) is UNACCOUNTED, and `new` refuses while any
is, naming each with its commits, age and card, and the four ways out: land it, discard it, keep
it, or renew it.

`seed refresh` and `new` write git state (`worktree add`); only the orchestrator runs them.

`declare` WIDENS WHAT A PHONE MAY START, SO IT ACTS ONLY ON A DESKTOP WHOSE DATA IS THROWAWAY, and
it proves that from the running process, never from a flag. In order, refusing at the first miss:
the list ships in the LANE's checkout, the job's worktree the app is built from (`--lane` names
another), never the checkout running this tool, whose list a lane adding a phone command outgrows;
`hylla-lanetest-<job>` is a dir lanetest minted for <job>; exactly one process listens on the
port, and every settings.db it holds open is inside that dir's data;
only then is the app asked, and it must say it is the slot identity that dir holds
(`app.hylla.test.slot<k>`, `lanetest.app_slot`). The installed app
(`app.hylla`) and the dev app (`app.hylla.dev`) can never match. The port comes from `app --wdio`
or self-pair.sh, which print it and record it nowhere, so it is required; the verb opens its own
WebDriver session and ends it. A refusal exits 3 with nothing saved; a save that did not hold
exits 1.

`pair` TURNS A PHONE LINK ON AND ADMITS A PHONE, SO IT TAKES `declare`'S GUARDS AND ONE MORE: the
simulator must be `cas-sim-<job>-<pid>`, booted, with pid a keeper `lanes.py sim <job>` recorded
that still runs. Any other device, the developer's own above all, is refused, named or not. Then:
`--declare` runs `declare` itself first, since an unlocked phone starts its first terminal at once;
the link on at 127.0.0.1 on a free port (the rest of the row kept), a pairing link minted, typed
into the phone's paste field by idb, the request allowed on the desktop, a new enrolled device
seen, and the lock passed with a simulated Face ID. Every
step prints its outcome; the link never prints, and an error that would carry it is redacted.
Exit 3 on a refusal (nothing done), 1 on a failed step.

`memory-watch` HOLDS A PROCESS OF THE JOB TO `app_memory_limit_bytes`. `--role R -- <argv>` starts
the command detached and recorded under the job (log `<testdir>/R.log`); `--pid P` takes one already
recorded, with its start identity unchanged. Nothing else is accepted, so stable Hylla and other
jobs' work cannot be named, a recorded `app` is refused since its owner watch holds it, and a role the
tools read from the records is refused. Over the limit it writes the record, looks again, then sends
TERM and KILL to that pid alone. The figure is that one pid's footprint, so its children are outside
it. It runs until the process ends. Exit: the command's own in the `--role` form (a signal N is
128 + N); 0 for a `--pid` that ended, whose real exit only its starter can read, and it says so; 90
when stopped over the limit; 3 on a refusal, with nothing started or watched, or with a command that
could not be recorded ended again and said so. If the watch itself is killed, the process runs on
unwatched until `release` ends it by its record. Run it through `lanes.py run`, which holds the slot
while it lives.

`board-seed` WRITES CARDS ONLY INTO A LANE TEST APP'S THROWAWAY DATA. It refuses (exit 3, nothing
run) unless `hylla-lanetest-<job>` is a dir lanetest minted for <job>, then runs the lane's own
`hylla serve` (the one `cli` builds) with a scrubbed env whose only HYLLA_DATA_DIR is that dir's
`data`, so a caller's HYLLA_* can never point it at real state. The seed file lives in that test
dir (`release` deletes it with the rest): a relative <batch.json> is read from there. `hylla serve`
refuses data that declares no embedding model, and a fresh lane app's declares none, so when the
lane data has no `models.embed_content` the verb declares an unreachable one there (the route the
Rust suites serve with, `UNREACHABLE_EMBED_ROWS`) through `hylla settings set`, and says so; a
route the lane declares itself is kept. A board write embeds nothing. It sends the file's items
as one `hylla_board_batch` as the orchestrator; `--attach` adds one attach item, paths made
absolute, so the cards and the files land together or not at all. The serve runs in the test dir's
`project` folder, a git repository the verb mints, so a file from outside it is copied into
`project/.hylla/attachments` (the shipped default folder) and `release` deletes the copy too.
It prints each created card id; a refusal from the server exits 1 with the server's message and code. A lane CLI older than
the lane data (the settings.db schema refusal) exits 3 and says to run `lanes.py cli <job>` first.

THE SETS A REPOSITORY HAS are the ones whose Cargo.lock is committed at the base: `new` and `seed`
with no --set take exactly those, and a --set the base lacks is refused by name.

ANOTHER REPOSITORY'S LANE (`--repo <bage>`, an owned package): a worktree on `work/<job>` cut from
--base, default `origin/main` (the package's local `main` lags its remote), and ONE empty build dir,
`<name>-gate-lane-<job>` (`reap.lane_prefix`), that builds COLD under the lane's CARGO_BUILD_JOBS.
WHY NO SEED: seeds are this repository's, one per set name; a seed of another resolve shares
nothing with it, and refreshing one for bage would overwrite Hylla's. WHY ITS OWN PREFIX: the sweep
judges `hylla-gate-lane-*` by THIS repository's worktrees and would delete a live bage lane's dir.
The dir carries an owner stamp the sweep asks instead, and appears by one rename only AFTER the
worktree is registered, so no sweep ever sees it unstamped or unowned. A short disk sweeps with
THIS repository's lanes, never bage's. `seed`, `cli`, `app`, `sim`, `focus-check` and `release` are
Hylla's and refuse another repository; land.py `--repo <bage> <job> --reap` and `worktrees.py
recover --repo <bage>` reap its lanes. With no --repo, `new` acts on THIS repository wherever it
runs, so run inside another repository it refuses, naming that repository and `--repo`: the
working directory never picks the repository silently.
"""

import argparse
import calendar
import concurrent.futures
import contextlib
import fcntl
import hashlib
import json
import math
import os
import pathlib
import re
import shlex
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import focus  # noqa: E402
import lanegraph  # noqa: E402
import lanetest  # noqa: E402
import reap  # noqa: E402
import worktrees  # noqa: E402

HOOKS = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "hooks")


def _hook(name):
    """A hook module of this checkout. The cargo target rule and the boot reading live in the
    hooks; a queued run applies the same rule to cargo the hook cannot see (inside `lanes.py run`,
    `bash -c`), never a copy of it. Imported when a run needs it, so every other verb works in a
    checkout that carries the tools alone."""
    if HOOKS not in sys.path:
        sys.path.insert(1, HOOKS)
    import importlib
    return importlib.import_module(name)

SEEDS = reap.SEEDS_DIR
STAMP = reap.SEED_STAMP
LOCK = ".lock"
REFRESH_LOCK = ".refresh.lock"
CARGO_BIN = os.path.expanduser("~/.cargo/bin")
# How long a clone waits for a refresh's swap. The swap is two renames; waiting longer means a
# refresh died holding the lock, which is a loud failure, not a reason to wait forever.
LOCK_WAIT_S = 120.0
# The §2.1 gate's profile env. Incremental state belongs to local packages, which every lane
# cleans, so it is pure weight; test debuginfo is the gate's own disk saving.
PROFILE_ENV = {"CARGO_INCREMENTAL": "0", "CARGO_PROFILE_TEST_DEBUG": "0"}
JOBS_VAR = "CARGO_BUILD_JOBS"
# Where every real-pdfium test finds the library (`hylla_test_support::pdfium`), and the flag that
# makes its absence FAIL those tests instead of passing them as skips. Outside the product's HYLLA_
# prefix: the product reads every such variable as configuration. The library is gitignored, so it
# lives only in the integration checkout's `vendor/`; a lane borrows that copy.
PDFIUM_DIR_VAR = "PDFIUM_TEST_LIB_DIR"
PDFIUM_REQUIRED_VAR = "PDFIUM_TEST_REQUIRED"
PDFIUM_VENDOR = ("vendor", "pdfium", "lib")
# The flag that turns a test proving "nothing was read" by a mode-000 folder from a passing skip
# into a failure (`hylla_test_support::file_modes`). A lane runs as the developer on a file system
# that obeys permission bits, so such a test always means something there; under root it would
# not, which is why an act container never gets it.
FILE_MODES_REQUIRED_VAR = "FILE_MODES_TEST_REQUIRED"
# A lane's share of the cores when CARGO_BUILD_JOBS is not exported: three lanes compiling at once
# fill the machine, and a fourth queues on the CPU instead of multiplying the load.
JOBS_SHARE = 3
# The process a lane is stamped with when no --owner-pid is given.
OWNER_COMM = "claude"
# Where another repository's lane is cut from: its pull requests merge there, and its local `main`
# lags it.
FOREIGN_BASE = "origin/main"
MINT_PREFIX = ".hylla-mint-"
# The machine's one simulator boot slot, under the scratch root. A dot name, so no sweep prefix
# (`hylla-`, `cas-`) ever matches it.
SIM_BOOT_LOCK = ".hylla-sim-boot.lock"
# How long a boot waits for the slot and the load, in all, before it refuses; and how often it looks.
# How long a lane simulator's keeper owns it when the agent names no `--ttl-minutes`. A dead agent's
# simulator stays "owned", and unsweepable, until then; at 120 it held a booted device for two hours.
SIM_KEEPER_TTL_MIN = 60
SIM_BOOT_WAIT_S = 1800.0
SIM_BOOT_POLL_S = 5.0

SETS = {
    "workspace": {"suffix": "", "manifest": None, "lock": "Cargo.lock"},
    "tauri": {"suffix": "-tauri", "manifest": "app/src-tauri/Cargo.toml",
              "lock": "app/src-tauri/Cargo.lock"},
    "mobile": {"suffix": "-mobile", "manifest": "mobile/src-tauri/Cargo.toml",
               "lock": "mobile/src-tauri/Cargo.lock"},
}

# THE argv a lane runs, declared once: a lane step is Fresh on the seed only when its argv (so its
# feature set and profile) is byte-identical to the seed's. `cli` is what `lanes.py cli` runs; the
# rest are what a builder's gate runs.
STEPS = {
    "workspace": [
        ("cli", ["cargo", "build", "--locked", "-p", "hylla-cli", "--bins"]),
        ("bins", ["cargo", "build", "--locked", "--workspace", "--all-features", "--bins"]),
        # Seeds materialize compile artifacts; lint remains a lane/gate acceptance check.
        ("tests", ["cargo", "nextest", "run", "--locked", "--workspace", "--all-features",
                   "--no-run"]),
        ("check", ["cargo", "check", "--locked", "--workspace", "--all-targets", "--all-features"]),
        # Every `cargo xtask` is `cargo run -p xtask` and gate-tests is `nextest run -p xtask`:
        # selected alone, xtask unifies a smaller feature set than `--workspace` gives it, so its
        # dependency units are their own and need their own seed steps.
        ("xtask", ["cargo", "build", "--locked", "-p", "xtask"]),
        ("xtask-tests", ["cargo", "nextest", "run", "--locked", "-p", "xtask", "--no-run"]),
    ],
    # `app` goes through the tauri CLI itself, never an equivalent `cargo build`: the CLI exports
    # MACOSX_DEPLOYMENT_TARGET and TAURI_ENV_* into the build, and every build script tracking
    # them (cc, objc2, tauri, libsqlite3-sys, the tree-sitter grammars) reran on a plain-cargo seed —
    # measured, 65 dependency units recompiled in the lane. `{override}` is the seed's own
    # identity; a lane passes its own.
    # `app-wdio` is what `lanes.py app --wdio` runs; `tests-realapp` is the gate's real-app tier
    # (docs/constitution/gate.md); `check` is the gate's tauri-check; `doc` is the rustdoc check
    # both run, whose dependencies build in check mode
    # without dev targets. Each has its own feature set or mode, so each its own dependency units.
    "tauri": [
        ("app", ["pnpm", "tauri", "build", "--debug", "--no-bundle", "--config", "{override}"]),
        ("app-wdio", ["pnpm", "tauri", "build", "--debug", "--no-bundle", "--config", "{override}",
                      "--features", "wdio"]),
        ("tests", ["cargo", "nextest", "run", "--locked", "--no-run"]),
        ("tests-realapp", ["cargo", "nextest", "run", "--locked", "--no-run", "--features",
                           "wdio,tauri/custom-protocol"]),
        ("check", ["cargo", "check", "--locked", "--all-targets"]),
        ("doc", ["cargo", "doc", "--locked", "--no-deps"]),
    ],
    # The unsigned simulator seed keeps the tracked production identity so its materialized
    # inputs stay valid for publication. Lane builds apply their own identity.
    "mobile": [
        ("tests", ["cargo", "nextest", "run", "--locked", "--no-run"]),
        ("check", ["cargo", "check", "--locked", "--all-targets"]),
        ("doc", ["cargo", "doc", "--locked", "--no-deps"]),
        ("ios-sim", ["pnpm", "tauri", "ios", "build", "--debug", "--target", "aarch64-sim",
                     "--no-sign", "--config", "{override}"]),
    ],
}

# Where a set's non-cargo step runs: the dir holding the tauri CLI that set's package.json pins.
TOOL_DIR = {"tauri": "app", "mobile": "mobile"}

# Registry packages whose build script bakes its absolute OUT_DIR into files a dependant reads:
# their baked paths are rewritten in every clone (module docstring). A name the set's resolve
# lacks fails loudly.
PATH_BAKED = {"workspace": [], "tauri": ["tauri"], "mobile": ["tauri"]}

# The frontend dirs `tauri/custom-protocol` embeds at compile time. A seed needs only that they
# exist: the app crate is local, so every lane recompiles it against its own frontend.
FRONTEND_DIST = {"tauri": "app/dist", "mobile": "app/dist-mobile"}


class LaneError(RuntimeError):
    pass


def _say(msg):
    print(msg, flush=True)


# ------------------------------------------------------------------ plumbing


def build_jobs(env=None):
    """The job count every lane's cargo runs with: an exported CARGO_BUILD_JOBS, else a share."""
    env = os.environ if env is None else env
    cores = os.cpu_count() or 1
    raw = (env.get(JOBS_VAR) or "").strip()
    if not raw:
        return max(1, cores // JOBS_SHARE)
    # Cargo reads a negative count as "all cores but N", which is no bound at all.
    if not raw.isdigit() or not 1 <= int(raw) <= cores:
        raise LaneError(f"{JOBS_VAR}={raw!r} must be a whole number from 1 to {cores}, the cores "
                        "here; refusing")
    return int(raw)


def lane_env():
    """The profile env and the job bound: what the seed built under and every lane must match."""
    return {**PROFILE_ENV, JOBS_VAR: str(build_jobs())}


def pdfium_dir(checkout=None):
    """The pdfium dir a gate or lane hands its tests: `vendor/pdfium/lib` of the main checkout
    `checkout` belongs to (default this tool's own), as git records it
    (`worktrees.primary_checkout`), so a lane finds main's copy."""
    return os.path.join(worktrees.primary_checkout(checkout or reap.REPO), *PDFIUM_VENDOR)


def pdfium_env(checkout=None):
    """Both pdfium variables: the library's dir, and the flag that makes its absence a failure."""
    return {PDFIUM_DIR_VAR: pdfium_dir(checkout), PDFIUM_REQUIRED_VAR: "1"}


def file_modes_env():
    """The flag that makes a mode-000 test's skip a failure on a lane, which runs as a user."""
    return {FILE_MODES_REQUIRED_VAR: "1"}


def cargo_env(target, extra=None):
    """The env every cargo child gets: its target dir pinned, nothing able to point it elsewhere,
    and the seed's profile env, so what it builds matches what the seed holds."""
    env = {k: v for k, v in os.environ.items() if k not in reap.CARGO_DIR_ENV}
    env["CARGO_TARGET_DIR"] = target
    env["PATH"] = CARGO_BIN + os.pathsep + env.get("PATH", "")
    env.update(lane_env())
    env.update(extra or {})
    return env


def _argv(set_name, argv, override=None):
    """(argv, cwd relative to the checkout). Cargo runs from the root with the set's manifest,
    placed before any `--`, past which every word is the compiler's; the tauri CLI runs from the
    set's TOOL_DIR, where its package.json is."""
    if argv[0] != "cargo":
        return [override if a == "{override}" else a for a in argv], TOOL_DIR[set_name]
    manifest = SETS[set_name]["manifest"]
    if not manifest:
        return list(argv), ""
    cut = argv.index("--") if "--" in argv else len(argv)
    return list(argv[:cut]) + ["--manifest-path", manifest] + list(argv[cut:]), ""


# The app crate is local, so every lane rebuilds it against its own frontend: the seed's build
# command does nothing. The desktop seed takes an identity no lane or installed app has; the
# phone's keeps the dev config's, the one `ios:build:sim:dev` builds.
SEED_OVERRIDES = {
    "tauri": {"identifier": "app.hylla.test.seed", "productName": "Hylla Test seed",
              "mainBinaryName": "Hylla Test seed", "build": {"beforeBuildCommand": "true"}},
    "mobile": {"build": {"beforeBuildCommand": "true"}},
}


def _run(argv, cwd, env=None, log=None, stdin=None):
    """Run to completion; raise naming the command and its tail on failure. Returns seconds."""
    t0 = time.monotonic()
    out = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True, input=stdin)
    secs = time.monotonic() - t0
    if log:
        with open(log, "a", encoding="utf-8") as fh:
            fh.write(f"$ {' '.join(argv)}  ({secs:.1f}s, exit {out.returncode})\n")
            fh.write(out.stdout + out.stderr)
    if out.returncode:
        tail = "\n".join((out.stderr or out.stdout).strip().splitlines()[-25:])
        raise LaneError(f"`{' '.join(argv)}` in {cwd} failed (exit {out.returncode}):\n{tail}")
    return secs


CONSTITUTION = os.path.join("constitutions", "hylla.json")


def install_constitution(checkout, target):
    """`cargo xtask constitution install` in `checkout`, built in its own `target`, where the
    checkout declares a constitution. Its yes is answered here: a lane is the agents' own, while
    in the developer's checkouts the yes stays his."""
    if not os.path.isfile(os.path.join(checkout, CONSTITUTION)):
        return None
    secs = _run(["cargo", "xtask", "constitution", "install", "--root", checkout], checkout,
                cargo_env(target), stdin="yes\n")
    _say(f"ok constitution installed ({secs:.1f}s)")
    return secs


def _git(repo, *args):
    p = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if p.returncode:
        raise LaneError(f"git {' '.join(args)}: {(p.stderr or p.stdout).strip()}")
    return p.stdout


def _sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def manifest_of(set_name):
    """The manifest whose `[profile.*]` tables the set builds under."""
    return SETS[set_name]["manifest"] or "Cargo.toml"


def profile_sha(text, where):
    """sha256 of a manifest's `[profile.*]` tables, key order ignored. A unit's hash includes its
    profile, so a seed built under other tables shares nothing with a lane though the lock agrees."""
    # Imported here: lsp.py imports this module under macOS's own python3, a 3.9 without tomllib,
    # and never reaches a seed.
    import tomllib
    try:
        profiles = tomllib.loads(text).get("profile", {})
    except tomllib.TOMLDecodeError as e:
        raise LaneError(f"{where} is not valid TOML ({e})") from None
    return hashlib.sha256(json.dumps(profiles, sort_keys=True).encode()).hexdigest()


def profile_sha_in(checkout, set_name):
    path = os.path.join(checkout, manifest_of(set_name))
    try:
        with open(path, encoding="utf-8") as fh:
            return profile_sha(fh.read(), path)
    except OSError as e:
        raise LaneError(f"{path} unreadable ({e})") from None


def profile_sha_at(repo, base, set_name):
    rel = manifest_of(set_name)
    p = subprocess.run(["git", "-C", repo, "show", f"{base}:{rel}"], capture_output=True, text=True)
    if p.returncode:
        raise LaneError(f"git show {base}:{rel}: {p.stderr.strip()}")
    return profile_sha(p.stdout, f"{base}:{rel}")


# What a build dir's dependency units rest on besides the sources: what a stamp records, and what
# `reseed` compares a lane's checkout against.
STATE_KEYS = ("lock_sha256", "toolchain", "profile_sha256", "profile_env")


def checkout_state(checkout, set_name):
    """The STATE_KEYS of `checkout` for one set, read from its files as they are now."""
    lock = os.path.join(checkout, SETS[set_name]["lock"])
    try:
        lock_sha = _sha256(lock)
    except OSError as e:
        raise LaneError(f"{lock} unreadable ({e})") from None
    return {"lock_sha256": lock_sha, "toolchain": toolchain(checkout),
            "profile_sha256": profile_sha_in(checkout, set_name), "profile_env": dict(PROFILE_ENV)}


def toolchain(cwd):
    """`rustc -vV` as the rustup shim resolves it in `cwd`, so `rust-toolchain.toml` counts."""
    p = subprocess.run(["rustc", "-vV"], cwd=cwd, capture_output=True, text=True,
                       env=cargo_env(os.devnull))
    if p.returncode:
        raise LaneError(f"rustc -vV in {cwd}: {(p.stderr or p.stdout).strip()}")
    return p.stdout.strip()


def seeds_dir(root):
    return os.path.join(root, SEEDS)


def seed_path(root, set_name):
    return os.path.join(seeds_dir(root), set_name)


def lane_target(root, job, set_name):
    return os.path.join(root, reap.LANE_PREFIX + job + SETS[set_name]["suffix"])


@contextlib.contextmanager
def _seed_lock(root, exclusive, wait_s=None):
    """The lock clones take shared and a refresh's swap takes exclusive. Raises on timeout."""
    wait_s = LOCK_WAIT_S if wait_s is None else wait_s
    os.makedirs(seeds_dir(root), exist_ok=True)
    with open(os.path.join(seeds_dir(root), LOCK), "a") as fh:
        mode = (fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH) | fcntl.LOCK_NB
        deadline = time.monotonic() + wait_s
        while True:
            try:
                fcntl.flock(fh, mode)
                break
            except BlockingIOError:
                if time.monotonic() >= deadline:
                    raise LaneError(f"seed lock {fh.name} still held after {wait_s:g}s: a refresh "
                                    "is swapping, or died holding it") from None
                time.sleep(0.2)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def clone(src, dest, preparing=False):
    """APFS clone of `src` to `dest`, mtimes kept, tagged as cargo's. `dest` must not exist.

    WHY THE TAG: cargo tags only a target dir it creates, and a clone is created by `cp`, so an
    untagged seed made untagged lanes that no reap would `cargo clean`.
    """
    if os.path.lexists(dest):
        raise LaneError(f"{dest} already exists; refusing to clone over it")
    reap._confine(dest)
    if preparing:
        os.mkdir(dest)
        with open(os.path.join(dest, ".hylla-preparing"), "x", encoding="utf-8") as fh:
            fh.write("cloning\n")
    source = os.path.join(src, ".") if preparing else src
    p = subprocess.run(["cp", "-c", "-p", "-R", source, dest], capture_output=True, text=True)
    if p.returncode:
        raise LaneError(f"cp -c -p -R {source} {dest}: {(p.stderr or p.stdout).strip()}")
    try:
        reap.write_cargo_tag(dest)
    except OSError as e:
        # Nothing else has seen `dest` yet, and callers track a clone only once it returns.
        shutil.rmtree(dest, ignore_errors=True)
        raise LaneError(f"cannot tag {dest} as cargo's ({e}); removed the clone") from e


# ------------------------------------------------------------------ seeds


def read_stamp(target, preparing=False):
    if not preparing and os.path.lexists(os.path.join(target, ".hylla-preparing")):
        raise LaneError(f"{target}: interrupted input preparation; refusing reuse")
    try:
        with open(os.path.join(target, STAMP), encoding="utf-8") as fh:
            return json.load(fh)
    except FileNotFoundError:
        return None
    except (OSError, ValueError) as e:
        raise LaneError(f"{target}/{STAMP} unreadable ({e})") from None


def available_sets(repo, base):
    """The sets whose Cargo.lock is committed at `base`, sorted: what the repository HAS."""
    _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}")
    return [s for s in sorted(SETS)
            if subprocess.run(["git", "-C", repo, "cat-file", "-e", f"{base}:{SETS[s]['lock']}"],
                              capture_output=True).returncode == 0]


def _check_sets(repo, base, sets):
    have = available_sets(repo, base)
    missing = [s for s in sets if s not in have]
    if missing:
        raise LaneError(f"{repo} at {base} commits no Cargo.lock for set(s) {missing} "
                        f"({', '.join(SETS[s]['lock'] for s in missing)}); its sets are {have}")


def lock_sha_at(repo, base, set_name):
    """sha256 of the set's Cargo.lock as committed at `base`: what a lane cut from it builds."""
    p = subprocess.run(["git", "-C", repo, "show", f"{base}:{SETS[set_name]['lock']}"],
                       capture_output=True)
    if p.returncode:
        raise LaneError(f"git show {base}:{SETS[set_name]['lock']}: "
                        f"{p.stderr.decode(errors='replace').strip()}")
    return hashlib.sha256(p.stdout).hexdigest()


# What a non-cargo step's tool dir gets before its first step runs there.
PNPM_INSTALL = ["pnpm", "install", "--frozen-lockfile"]
# The word in a STEPS argv the seed's override file replaces. Hashed as the word: the file's path
# differs every refresh, so its CONTENT is hashed on its own (`overrides`).
OVERRIDE_WORD = "{override}"


def step_inputs(set_name, argv):
    """Every input besides the checkout's bytes that decides what one STEPS argv builds in the
    seed, by name: the argv as declared; the command and dir it runs as (`_argv`, so the set's
    manifest for cargo and its TOOL_DIR for the tauri CLI); the override content it is handed
    (SEED_OVERRIDES); the install before it; the frontend dir the seed fills with a placeholder.
    The lock, toolchain, `[profile]` tables and profile env are stamped on their own (STATE_KEYS).
    """
    run, rel = _argv(set_name, argv, OVERRIDE_WORD)
    return {"argv": list(argv), "command": {"argv": run, "cwd": rel},
            "overrides": SEED_OVERRIDES.get(set_name) if OVERRIDE_WORD in argv else None,
            "install": PNPM_INSTALL if argv[0] != "cargo" else None,
            "frontend": FRONTEND_DIST.get(set_name)}


def step_input_shas(set_name, argv):
    """sha256 of each of `step_inputs`, keys sorted: what a seed's stamp records per step."""
    return {k: hashlib.sha256(json.dumps(v, sort_keys=True).encode()).hexdigest()
            for k, v in step_inputs(set_name, argv).items()}


def seed_status(root, set_name, repo, base="main"):
    """("missing" | "stale" | "fresh", why) of the set's seed against `base`'s lock + toolchain."""
    seed = seed_path(root, set_name)
    if not os.path.isdir(seed):
        return "missing", f"no seed at {seed}"
    stamp = read_stamp(seed)
    if stamp is None:
        return "stale", f"{seed} has no {STAMP}: built by nothing this tool can vouch for"
    if not stamp.get("inputs"):
        return "stale", f"{seed} records no materialized input identity"
    want = lock_sha_at(repo, base, set_name)
    if stamp.get("lock_sha256") != want:
        return "stale", (f"built from Cargo.lock {stamp.get('lock_sha256', '?')[:12]} at "
                         f"{stamp.get('commit', '?')[:12]}; {base}'s {SETS[set_name]['lock']} is "
                         f"{want[:12]}")
    if stamp.get("toolchain") != toolchain(repo):
        return "stale", "built by a different rustc than this checkout resolves"
    # No field means the seed predates it, and nothing then says which tables it was built under.
    recorded_profile = stamp.get("profile_sha256")
    if recorded_profile != profile_sha_at(repo, base, set_name):
        return "stale", (f"built under other [profile] tables than {base}'s "
                         f"{manifest_of(set_name)}" if recorded_profile else
                         f"{STAMP} records no [profile] hash: the tables it was built under are "
                         "unknown")
    # A stamp with no profile env predates the field. Measured: its registry units are all Fresh
    # under PROFILE_ENV (the manifest's `[profile.dev.package."*"]` outranks the test-debug
    # override), so only a DIFFERENT recorded env is stale.
    recorded = stamp.get("profile_env")
    if recorded is not None and recorded != PROFILE_ENV:
        return "stale", (f"built under profile env {recorded}; lanes build under {PROFILE_ENV}, "
                         "so its units may not match")
    # A changed input (a flag, a feature, a manifest, an identity) builds other units under the
    # same step name. No field means a seed from before it, built from inputs nothing records.
    recorded_inputs = stamp.get("step_inputs_sha256")
    if not isinstance(recorded_inputs, dict):
        return "stale", (f"{STAMP} records no step input hashes: the argv, command and overrides "
                         "its steps were built from are unknown")
    declared = dict(STEPS[set_name])
    for name in stamp.get("steps", []):
        got = recorded_inputs.get(name)
        if not isinstance(got, dict):
            return "stale", f"{STAMP} records no input hashes for step {name}"
        if name not in declared:
            continue
        want, now = step_input_shas(set_name, declared[name]), step_inputs(set_name, declared[name])
        changed = sorted(k for k in set(want) | set(got) if want.get(k) != got.get(k))
        if changed:
            shown = "; ".join(f"{k} {json.dumps(now.get(k), sort_keys=True)}" for k in changed)
            return "stale", (f"step {name}'s {', '.join(changed)} changed since the seed was "
                             f"built: now {shown}")
    # Fresh, not stale: `seed refresh --steps` builds a subset on purpose, and what it lacks only
    # starts cold.
    lacking = [n for n, _ in STEPS[set_name] if n not in stamp.get("steps", [])]
    return "fresh", f"lock {stamp['lock_sha256'][:12]}, commit {stamp.get('commit', '?')[:12]}, " \
                    f"steps {','.join(stamp.get('steps', []))}" \
                    + ("" if recorded is not None else ", profile env not recorded") \
                    + (f"; lacks steps {','.join(lacking)}, which build cold in a lane"
                       if lacking else "")


def _placeholder_frontend(src, set_name):
    rel = FRONTEND_DIST.get(set_name)
    if not rel:
        return
    dist = os.path.join(src, rel)
    if not os.path.isdir(dist):
        os.makedirs(dist)
        for page in ("index.html", "mobile.html"):
            with open(os.path.join(dist, page), "w", encoding="utf-8") as fh:
                fh.write("<!doctype html><title>seed</title>\n")


def _minted_seed_child(root, path, prefix):
    """Refuse deleting anything under hylla-seeds this module did not name."""
    name = os.path.basename(path)
    if (os.path.realpath(os.path.dirname(path)) != os.path.realpath(seeds_dir(root))
            or os.path.islink(path) or not name.startswith(prefix)
            or not re.fullmatch(r"[a-z]+-\d+", name[len(prefix):] or "x")):
        raise LaneError(f"{path} is not a {prefix}<set>-<pid> dir this tool minted; refusing")
    reap._confine(path)


def _valid_generation(stamp):
    """Recovery must not discard the last complete generation for an incomplete publication."""
    if not isinstance(stamp, dict):
        return False
    hashes = ("lock_sha256", "profile_sha256")
    inputs = stamp.get("inputs")
    return (all(isinstance(stamp.get(k), str) and re.fullmatch(r"[0-9a-f]{64}", stamp[k])
                for k in hashes)
            and isinstance(stamp.get("commit"), str)
            and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", stamp["commit"]) is not None
            and all(isinstance(stamp.get(k), str) and stamp[k] for k in ("toolchain", "built_at"))
            and isinstance(stamp.get("profile_env"), dict)
            and isinstance(stamp.get("steps"), list) and bool(stamp["steps"])
            and all(isinstance(step, str) and step for step in stamp["steps"])
            and isinstance(inputs, dict) and bool(inputs)
            and all(isinstance(path, str) and path and not os.path.isabs(path)
                    and ".." not in pathlib.PurePath(path).parts
                    and isinstance(digest, str) and re.fullmatch(r"[0-9a-f]{64}", digest)
                    for path, digest in inputs.items()))


def _clear_dead_refreshes(repo, root):
    """What a killed refresh left: `build-`/`old-`/`src-<...>-<pid>` whose pid is gone.

    Called under the refresh lock, so no live refresh owns any of them; the pid check is a second
    guard, never the only one.
    """
    for name in sorted(os.listdir(seeds_dir(root))):
        m = re.fullmatch(r"(build|old)-[a-z]+-(\d+)|src-(\d+)", name)
        if not m:
            continue
        pid = int(m.group(2) or m.group(3))
        if lanetest._alive(pid) and pid != os.getpid():
            continue
        path = os.path.join(seeds_dir(root), name)
        if name.startswith("old-"):
            set_name = name.split("-")[1]
            current = seed_path(root, set_name)
            with _seed_lock(root, exclusive=True):
                if not _valid_generation(read_stamp(current)):
                    if os.path.lexists(current):
                        raise LaneError(f"{current}: invalid current seed; kept recovery {path}")
                    _minted_seed_child(root, path, "old-")
                    if not _valid_generation(read_stamp(path)):
                        raise LaneError(f"{path}: recovery seed is incomplete; kept for inspection")
                    os.rename(path, current)
                    _say(f"ok restored {name}: sole published generation")
                    continue
        if name.startswith("src-"):
            subprocess.run(["git", "-C", repo, "worktree", "remove", "--force", path],
                           capture_output=True)
            subprocess.run(["git", "-C", repo, "worktree", "prune"], capture_output=True)
        if os.path.lexists(path):
            if name.startswith("src-"):
                reap._confine(path)
            else:
                _minted_seed_child(root, path, name.split("-", 1)[0] + "-")
            shutil.rmtree(path)
        _say(f"ok removed {name}, left by a refresh that died")


def refresh(repo, sets, root=None, steps=None, base="main", log=None, wait=False):
    """Rebuild each set's seed from `base` and swap it in. Returns {set: {step: seconds}}.

    `wait` queues behind a running refresh instead of refusing, then rebuilds only the sets still
    not fresh: two lanes merging one moved lock build the seed once.
    """
    root = reap._root(root)
    # Refuse before staging a checkout or a cold build, not after a refresh filled the volume.
    reap.check_free([root, worktrees.common_dir(repo)], root=root)
    os.makedirs(seeds_dir(root), exist_ok=True)
    times = {}
    with open(os.path.join(seeds_dir(root), REFRESH_LOCK), "a") as guard:
        try:
            fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if not wait:
                raise LaneError("another seed refresh is running; refusing a second") from None
            _say("waiting for the seed refresh already running ...")
            fcntl.flock(guard, fcntl.LOCK_EX)
        if wait:
            sets = [s for s in sets if seed_status(root, s, repo, base)[0] != "fresh"]
            if not sets:
                return times
        _clear_dead_refreshes(repo, root)
        pid = os.getpid()
        src = os.path.join(seeds_dir(root), f"src-{pid}")
        commit = _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}").strip()
        _git(repo, "worktree", "add", "--detach", src, commit)
        try:
            for set_name in sets:
                times[set_name] = _refresh_one(root, src, set_name, commit, steps, pid, log)
        finally:
            _git(repo, "worktree", "remove", "--force", src)
            _git(repo, "worktree", "prune")
    return times


def _refresh_one(root, src, set_name, commit, steps, pid, log):
    wanted = [(n, a) for n, a in STEPS[set_name] if steps is None or n in steps]
    if not wanted:
        raise LaneError(f"no step of {set_name} is in {sorted(steps)}; known: "
                        f"{[n for n, _ in STEPS[set_name]]}")
    seed = seed_path(root, set_name)
    build = os.path.join(seeds_dir(root), f"build-{set_name}-{pid}")
    _minted_seed_child(root, build, "build-")
    # Always EMPTY, never a clone of the current seed: cargo has no GC, so a seed cloned forward
    # keeps every unit any earlier build made and only grows. Made here, before cargo runs, so
    # cargo will not tag it.
    os.mkdir(build)
    reap.write_cargo_tag(build)
    times = {}
    try:
        inputs = materialized_inputs(src)
        _placeholder_frontend(src, set_name)
        env = cargo_env(build)
        if set_name == "mobile":
            # Unsigned seeds must not bake a caller's signing team into tracked Xcode inputs.
            env.pop("APPLE_DEVELOPMENT_TEAM", None)
        override = os.path.join(src, f".seed-override-{set_name}.json")
        with open(override, "w", encoding="utf-8") as fh:
            json.dump(SEED_OVERRIDES.get(set_name, {}), fh)
        installed = set()
        for name, argv in wanted:
            argv, rel = _argv(set_name, argv, override)
            if rel and rel not in installed:
                _run(PNPM_INSTALL, os.path.join(src, rel), env, log)
                installed.add(rel)
            _say(f"seed {set_name}: {name} ...")
            times[name] = _run(argv, os.path.join(src, rel), env, log)
            _say(f"seed {set_name}: {name} {times[name]:.0f}s")
        state = checkout_state(src, set_name)
        old = os.path.join(seeds_dir(root), f"old-{set_name}-{pid}")
        _minted_seed_child(root, old, "old-")
        with _seed_lock(root, exclusive=True):
            # Build tools create outputs outside the captured input domain. Only the bytes
            # promised by the stamp must remain identical before publication.
            current = materialized_inputs(src, paths=inputs)
            changed = sorted(rel for rel, digest in inputs.items() if current.get(rel) != digest)
            if changed:
                raise LaneError("seed materialized inputs changed during build; refusing "
                                "publication: " + ", ".join(changed))
            with open(os.path.join(build, STAMP), "w", encoding="utf-8") as fh:
                json.dump({**state, "commit": commit, "inputs": inputs,
                           "steps": sorted(times),
                           "step_inputs_sha256": {n: step_input_shas(set_name, a)
                                                  for n, a in wanted},
                           "built_at": time.strftime("%Y-%m-%dT%H:%M:%S%z")}, fh, indent=1)
            if os.path.isdir(seed):
                os.rename(seed, old)
            try:
                os.rename(build, seed)
            except BaseException:
                if os.path.isdir(old) and not os.path.lexists(seed):
                    os.rename(old, seed)
                raise
    except BaseException:
        shutil.rmtree(build, ignore_errors=True)
        raise
    if os.path.isdir(old):
        shutil.rmtree(old)
    return times


# ------------------------------------------------------------------ lanes


def local_packages(checkout, set_name):
    """Every package in the set's resolve whose source is a path: workspace members + path deps."""
    manifest = SETS[set_name]["manifest"]
    argv = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if manifest:
        argv += ["--manifest-path", manifest]
    p = subprocess.run(argv, cwd=checkout, capture_output=True, text=True,
                       env=cargo_env(os.devnull))
    if p.returncode:
        raise LaneError(f"cargo metadata ({set_name}) in {checkout}: {p.stderr.strip()[-2000:]}")
    names = sorted({pkg["name"] for pkg in json.loads(p.stdout)["packages"]
                    if pkg.get("source") is None})
    if not names:
        raise LaneError(f"cargo metadata ({set_name}) named no local package: refusing to call "
                        "a clone clean")
    return names


def _clean_packages(checkout, target, set_name, names):
    argv = ["cargo", "clean"]
    for n in names:
        argv += ["-p", n]
    _run(_argv(set_name, argv)[0], checkout, cargo_env(target))


def _baked_units(target, name):
    """Every build-script run dir of package `name` in `target`, under any target triple."""
    pattern = re.compile(re.escape(name) + r"-[0-9a-f]{16}")
    for top in sorted(os.listdir(target)):
        for profile in ((top,) if top in ("debug", "release") else
                        tuple(os.path.join(top, p) for p in ("debug", "release"))):
            build = os.path.join(target, profile, "build")
            if not os.path.isdir(build):
                continue
            for unit in sorted(os.listdir(build)):
                run = os.path.join(build, unit)
                if pattern.fullmatch(unit) and os.path.isfile(os.path.join(run, "root-output")):
                    yield run


def rewrite_baked(target, set_name):
    """In `target`, a clone, point the files the set's PATH_BAKED build scripts hand their
    dependants at the clone's own path, keeping each file's mtime. Returns the number rewritten.

    Each run dir's `root-output` holds the OUT_DIR the script ran in, which is the dir cargo itself
    maps to the new one on load. The files are exactly those its `cargo:KEY=<path>` metadata names
    inside that OUT_DIR, which cargo hands dependants as `DEP_<links>_<KEY>`: anything else under
    `out/` (tauri's iOS run keeps a whole SwiftPM checkout there) no dependant is told about. A
    declared package with no run dir, or a `root-output` that does not end in its own run dir, is
    refused.
    """
    target = os.path.abspath(target)
    rewritten = 0
    for name in PATH_BAKED[set_name]:
        runs = list(_baked_units(target, name))
        if not runs:
            raise LaneError(f"PATH_BAKED names {name} for {set_name}, but {target} holds no build "
                            "script run of it; refusing to call the clone's baked paths fixed")
        for run in runs:
            with open(os.path.join(run, "root-output"), encoding="utf-8") as fh:
                old_out = fh.read().strip()
            tail = os.sep + os.path.join(os.path.relpath(run, target), "out")
            if not old_out.endswith(tail):
                raise LaneError(f"{run}/root-output names {old_out!r}, not a dir ending in {tail}; "
                                "refusing to guess where it was built")
            old, new = (old_out[:-len(tail)] + os.sep).encode(), (target + os.sep).encode()
            if old == new:
                continue
            for rel in _exported_files(os.path.join(run, "output"), old_out):
                path = os.path.join(run, "out", rel)
                with open(path, "rb") as fh:
                    data = fh.read()
                if old not in data:
                    continue
                st = os.stat(path)
                with open(path, "wb") as fh:
                    fh.write(data.replace(old, new))
                # A script tracking this file by mtime would rerun, and its dependants with it.
                os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))
                rewritten += 1
    return rewritten


def _profile_dirs(target):
    """Every profile dir in `target`: `debug`, `release`, and the same under each target triple."""
    for top in sorted(os.listdir(target)):
        for profile in ((top,) if top in ("debug", "release") else
                        tuple(os.path.join(top, p) for p in ("debug", "release"))):
            if os.path.isdir(os.path.join(target, profile, "deps")):
                yield os.path.join(target, profile)


def _env_deps(path):
    """The `# env-dep:NAME=VALUE` values of one dep-info file, unescaped as rustc escapes them;
    None when the file does not decode."""
    try:
        with open(path, encoding="utf-8") as fh:
            lines = fh.read().splitlines()
    except UnicodeDecodeError:
        return None
    values = []
    for line in lines:
        if line.startswith("# env-dep:"):
            _, sep, value = line[len("# env-dep:"):].partition("=")
            if sep:
                values.append(re.sub(r"\\(.)", lambda m: {"n": "\n", "r": "\r"}.get(m[1], m[1]),
                                     value))
    return values


def drop_stale_env_units(target, checkout):
    """In `target`, a clone, delete the fingerprint of every unit that baked an absolute path the
    lane cannot reach: under the dir its dep-info says it was built in, or gone. Returns (dropped,
    units).

    rustc records each `env!` value in the unit's dep-info, and cargo keeps a unit fresh across
    the clone, so a test kept from the seed would spawn `CARGO_BIN_EXE_*` in the dir the seed's
    swap renamed away; OUT_DIR and CARGO_MANIFEST_DIR go the same way. A value in the clone or the
    lane's checkout is current, and a live outside path (the registry) is shared. A dep-info that
    does not decode drops its unit: a rebuild is the safe failure. A unit to drop with no single
    fingerprint dir of its own is refused, since then nothing would rebuild it.
    """
    target, checkout = os.path.abspath(target), os.path.abspath(checkout)
    dropped = units = 0
    for profile in _profile_dirs(target):
        deps, prints = os.path.join(profile, "deps"), os.path.join(profile, ".fingerprint")
        owners, gone = {}, set()
        for name in (os.listdir(prints) if os.path.isdir(prints) else ()):
            owners.setdefault(name.rpartition("-")[2], []).append(name)
        for name in sorted(os.listdir(deps)):
            if not name.endswith(".d"):
                continue
            units += 1
            path = os.path.join(deps, name)
            values = _env_deps(path)
            if values is not None:
                with open(path, encoding="utf-8") as fh:
                    built = fh.readline().partition(": ")[0]
                # rustc names the dep-info itself first, at the path it was built at.
                tail = os.sep + os.path.relpath(path, target)
                old = built[:-len(tail)] + os.sep if built.endswith(tail) else None
                stale = [v for v in values if os.path.isabs(v)
                         and not any(v == r or v.startswith(r + os.sep) for r in (target, checkout))
                         and ((old and v.startswith(old)) or not os.path.exists(v))]
                if not stale:
                    continue
            unit = name[:-len(".d")].rpartition("-")[2]
            if unit in gone:
                continue
            mine = owners.get(unit, [])
            if len(mine) != 1:
                raise LaneError(f"{path} names a path the lane cannot reach, but {prints} holds "
                                f"{len(mine)} fingerprint dirs for it, not one; refusing to call "
                                "the clone fresh")
            fingerprint = os.path.join(prints, mine[0])
            reap._confine(fingerprint)
            shutil.rmtree(fingerprint)
            gone.add(unit)
            dropped += 1
    return dropped, units


def _exported_files(output, old_out):
    """Paths, relative to OUT_DIR, of the files a build script's `output` exports as metadata
    (`cargo:KEY=VALUE`, `cargo::metadata=KEY=VALUE`) inside `old_out`."""
    found = []
    with open(output, encoding="utf-8", errors="surrogateescape") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if line.startswith("cargo::metadata="):
                kv = line[len("cargo::metadata="):]
            elif line.startswith("cargo:") and not line.startswith("cargo::"):
                kv = line[len("cargo:"):]
            else:
                continue
            key, _, value = kv.partition("=")
            # Instructions to cargo itself, never metadata a dependant receives.
            if key.startswith("rustc-") or key in ("rerun-if-changed", "rerun-if-env-changed",
                                                   "warning", "error"):
                continue
            rel = os.path.relpath(value, old_out) if value.startswith(old_out + os.sep) else None
            if rel and os.path.isfile(os.path.join(os.path.dirname(output), "out", rel)):
                found.append(rel)
    return found


def materialized_inputs(checkout, paths=None):
    """Hash real bytes; an explicit domain excludes outputs created by build tools."""
    if paths is None:
        paths = _git(checkout, "ls-files", "-z", "--cached", "--others",
                     "--exclude-standard").split("\0")
    result = {}
    for rel in paths:
        if not rel:
            continue
        path = pathlib.Path(checkout, rel)
        # An intermediate symlink must not turn this into a read outside the checkout.
        cursor = pathlib.Path(checkout)
        for part in pathlib.PurePath(rel).parts:
            cursor = cursor / part
            if cursor.is_symlink():
                raise LaneError(f"{cursor}: symlink input identity is uncertain; refusing reuse")
        if path.is_file():
            result[rel] = _sha256(path)
    return result


def prepare_inputs(checkout, target, set_name, preparing=False):
    """Reuse only seed-identical materialized inputs; uncertainty leaves the clone unready.

    Preparation runs at new and real reseed. Git merge writes changed files with current mtimes.
    Direct Cargo trusts later mtimes; manually backdating a later edit is unsupported. Ordinary
    edits and backdated changes present before preparation stay distinct.
    """
    stamp = read_stamp(target, preparing=preparing)
    if not stamp or not stamp.get("inputs"):
        raise LaneError(f"{target}: seed has no materialized input identity; refresh it first")
    commit = _git(checkout, "rev-parse", "--verify", f"{stamp['commit']}^{{commit}}").strip()
    if commit != stamp["commit"]:
        raise LaneError(f"{target}: seed commit is not a resolved commit")
    pending = os.path.join(target, ".hylla-preparing")
    if not os.path.lexists(pending):
        with open(pending, "x", encoding="utf-8") as fh:
            fh.write(commit + "\n")
    now = time.time_ns()
    oldest = now
    for directory, dirs, files in os.walk(target, followlinks=False):
        dirs[:] = [d for d in dirs if not os.path.islink(os.path.join(directory, d))]
        for name in files:
            path = os.path.join(directory, name)
            if os.path.islink(path):
                continue
            mtime = os.stat(path, follow_symlinks=False).st_mtime_ns
            if mtime > now:
                raise LaneError(f"{path}: future cached timestamp; refusing uncertain reuse")
            oldest = min(oldest, mtime)
    changed = set(_git(checkout, "diff", "--no-ext-diff", "--no-textconv", "--name-only",
                       "-z", commit, "--").split("\0"))
    current = materialized_inputs(checkout)
    kept = 0
    for rel, digest in current.items():
        same = rel not in changed and stamp["inputs"].get(rel) == digest
        path = os.path.join(checkout, rel)
        st = os.stat(path, follow_symlinks=False)
        os.utime(path, ns=(st.st_atime_ns, max(0, oldest - 1_000_000_000) if same else now),
                 follow_symlinks=False)
        kept += same
    rewrite_baked(target, set_name)
    dropped, units = drop_stale_env_units(target, checkout)
    os.unlink(pending)
    return kept, len(current) - kept, dropped, units


def clean_local(checkout, target, set_name):
    """`cargo clean -p` every local package in `target`. Returns the names cleaned."""
    names = local_packages(checkout, set_name)
    _clean_packages(checkout, target, set_name, names)
    return names


def _lane_path(repo, job):
    return os.path.join(worktrees.lanes_root(repo), worktrees.PREFIX + job)


def owner_pid(explicit=None):
    """The pid a new lane is stamped with: `explicit`, else the nearest `claude` process above
    this one. Refuses rather than guess: a pid that dies early lets `recover` remove live work."""
    if explicit is not None:
        if explicit <= 1 or not lanetest._alive(explicit):
            raise LaneError(f"--owner-pid {explicit} is not a running process; refusing")
        return explicit
    pid, seen = os.getppid(), set()
    while pid > 1 and pid not in seen:
        seen.add(pid)
        p = subprocess.run([lanetest.PS, "-o", "ppid=,comm=", "-p", str(pid)],
                           capture_output=True, text=True)
        fields = p.stdout.split(None, 1)
        if p.returncode or len(fields) != 2 or not fields[0].isdigit():
            break
        if os.path.basename(fields[1].strip()) == OWNER_COMM:
            return pid
        pid = int(fields[0])
    raise LaneError(f"no `{OWNER_COMM}` process above this one to own the lane; pass --owner-pid "
                    "<pid of the process the lane lives as long as>; refusing")


def check_card(card):
    try:
        worktrees._check_card(card)
    except worktrees.WorktreeError as e:
        raise LaneError(f"--card: {e}") from None


def refuse_unaccounted(repo):
    """Refuse while any lane of `repo` holds unmerged work with no standing lease or keep."""
    try:
        bad = worktrees.unaccounted(repo)
    except worktrees.WorktreeError as e:
        raise LaneError(f"cannot tell whether a lane holds unmerged work nobody accounts for ({e}); "
                        "refusing to mint over it") from None
    if bad:
        raise LaneError(f"{len(bad)} lane(s) hold unmerged work with no standing lease or keep; "
                        "account for each before minting another:\n"
                        + worktrees.format_refusal(bad))


# ------------------------------------------------------------------ lane cap (temporary)

# TEMPORARY until board dispatch replaces it (card lanes-cap-reorder-view-2026-11-07). Its own
# file, never a key in the run policy: an older lanes.py refuses any policy key it does not know.
LANE_CAP_FILE = ".hylla-lane-cap.json"
LANE_CAP_KEYS = ("lane_cap", "lane_cap_floor")
LANE_CAP_SETTER = "lanes.py queue --lane-cap N --lane-cap-floor N"
# A lane with no commits of its own is landed by reaping it; the other ways out need work on it.
REAP_WAY_OUT = "reap it:     python3 -B .claude/tools/land.py {job} --reap"


def lane_cap_path(root):
    return os.path.join(root, LANE_CAP_FILE)


def _lane_cap_problem(value):
    """Why `value` is not a lane cap declaration, or None. A bool is no count, though Python
    calls it an int."""
    if not isinstance(value, dict) or set(value) != set(LANE_CAP_KEYS):
        return 'must be exactly {"lane_cap": N, "lane_cap_floor": N}'
    for key in LANE_CAP_KEYS:
        if type(value[key]) is not int or value[key] <= 0:
            return f"{key} must be a positive integer, not {value[key]!r}"
    if value["lane_cap_floor"] > value["lane_cap"]:
        return (f"lane_cap_floor {value['lane_cap_floor']} is above lane_cap "
                f"{value['lane_cap']}")
    return None


def read_lane_cap(root):
    """The declared {lane_cap, lane_cap_floor}. Refuses a missing, garbled or bad file, naming it
    and its setter: an undeclared cap is never read as no cap."""
    path = lane_cap_path(root)
    try:
        with open(path) as fh:
            value = json.load(fh)
    except FileNotFoundError:
        raise LaneError(f"no lane cap declared: {path} is missing; declare it with "
                        f"`{LANE_CAP_SETTER}`") from None
    except (OSError, ValueError) as e:
        raise LaneError(f"lane cap {path} is unreadable ({e}); redeclare it with "
                        f"`{LANE_CAP_SETTER}`") from None
    problem = _lane_cap_problem(value)
    if problem:
        raise LaneError(f"lane cap {path} {problem}; redeclare it with `{LANE_CAP_SETTER}`")
    return value


@contextlib.contextmanager
def _lane_cap_lock(root):
    # The root dir itself is the lock, so no lock file sits beside the cap for a sweep or a
    # leftover check to meet. Closing the descriptor releases it.
    fd = os.open(root, os.O_RDONLY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        os.close(fd)


def _write_lane_cap(root, value):
    # A crash leaves the old declaration or the new one, never half of either.
    with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".lane-cap-",
                                     delete=False) as fh:
        json.dump(value, fh)
        temporary = fh.name
    os.replace(temporary, lane_cap_path(root))


def lane_cap_change(root, cap=None, floor=None):
    """The declaration `cap` and `floor` make over the current one, checked; None when neither is
    given. One flag keeps the other value; a first declaration, or one over a bad file, needs
    both. Writes nothing."""
    if cap is None and floor is None:
        return None
    path = lane_cap_path(root)
    if cap is None or floor is None:
        try:
            current = read_lane_cap(root)
        except LaneError as e:
            raise LaneError(f"{e}. With no good declaration in force, name both --lane-cap and "
                            "--lane-cap-floor; nothing written") from None
        cap = current["lane_cap"] if cap is None else cap
        floor = current["lane_cap_floor"] if floor is None else floor
    value = {"lane_cap": cap, "lane_cap_floor": floor}
    problem = _lane_cap_problem(value)
    if problem:
        raise LaneError(f"lane cap for {path} refused: {problem}; nothing written")
    return value


def set_lane_cap(root, cap=None, floor=None):
    """Declare the cap, merged with the current one under the cap lock. Returns what was written,
    or None when nothing was asked."""
    with _lane_cap_lock(root):
        value = lane_cap_change(root, cap, floor)
        if value is not None:
            _write_lane_cap(root, value)
    return value


def lower_lane_cap(root):
    """After a landing: the cap drops by one while it is above its floor. Returns (before, after),
    or None when no cap is declared, since a landing never needs a cap. Raises LaneError for a bad
    file."""
    with _lane_cap_lock(root):
        if not os.path.lexists(lane_cap_path(root)):
            return None
        value = read_lane_cap(root)
        before = value["lane_cap"]
        if before > value["lane_cap_floor"]:
            value["lane_cap"] = before - 1
            _write_lane_cap(root, value)
        return before, value["lane_cap"]


def _lane_rows(repo):
    try:
        return worktrees.lane_rows(repo)
    except worktrees.WorktreeError as e:
        raise LaneError(f"cannot tell which lanes are live ({e}); refusing") from None


def refuse_at_lane_cap(repo, root):
    """Refuse a mint while the live lanes already fill the declared cap, naming the oldest first
    as the ones to land. The caller holds the worktrees lock that adds the worktree, so the count
    sees every lane another mint finished."""
    cap = read_lane_cap(root)
    live, _ = _lane_rows(repo)
    if len(live) < cap["lane_cap"]:
        return
    lines = [f"lane cap {cap['lane_cap']} reached: {len(live)} live lanes; declared in "
             f"{lane_cap_path(root)} (raise it with `lanes.py queue --lane-cap N`). Land one, "
             "oldest last commit first; a kept lane does not count:"]
    for it in live:
        lines.append(worktrees.describe(it))
        ways = [REAP_WAY_OUT] if it["ahead"] == 0 else worktrees.WAYS_OUT[:3]
        lines += ["    " + w.format(job=it["job"]) for w in ways]
    raise LaneError("\n".join(lines))


NONE_RECORDED = "none recorded"


def board(repo, root=None, out=_say, now=None):
    """Print every live lane, highest queue priority first, then oldest last commit; then how
    many are kept, and the live count against the cap."""
    root = reap._root(root)
    now = time.time() if now is None else now
    live, kept = _lane_rows(repo)
    priorities = queue_policy(root)["priorities"]
    running, waiting = {}, {}
    # Only a queue that exists is read: a view never creates the queue's files.
    if os.path.exists(os.path.join(root, QUEUE_STATE)):
        with queue_state(root) as state:
            queue_prune(state, root, waiters=False)
            for holder in state["holders"]:
                running[holder["job"]] = running.get(holder["job"], 0) + 1
            for waiter in state["waiters"]:
                waiting[waiter["job"]] = waiting.get(waiter["job"], 0) + 1
    live.sort(key=lambda it: (-priorities.get(it["job"], 0), it["last"]))
    try:
        cap = read_lane_cap(root)
        cap_line = (f"live {len(live)} of cap {cap['lane_cap']} "
                    f"(floor {cap['lane_cap_floor']})")
    except LaneError as e:
        cap_line = f"live {len(live)} of cap: none in force: {e}"
    if not live:
        out("no live lanes")
    for it in live:
        job = it["job"]
        out(f"{job}: {it['branch']}, card {it['card'] or NONE_RECORDED}, priority "
            f"{priorities.get(job, 0)}")
        out(f"    owner {it['owner'] or NONE_RECORDED}; next {it['next'] or NONE_RECORDED}")
        out(f"    ahead {it['ahead']}, behind {it['behind']} {it['base']}; last commit "
            f"{worktrees._age(now - it['last'])} ago; running {running.get(job, 0)}, "
            f"waiting {waiting.get(job, 0)}")
        if it.get("unreadable"):
            # Its counts and age are placeholders; say so rather than show them as facts.
            out(f"    UNREADABLE: {it['detail']}")
    out(f"kept: {len(kept)} lane(s), not counted toward the cap")
    out(cap_line)


def note(repo, job, owner=None, next_step=None):
    """Record a lane's owner and next step; a flag left out keeps what was recorded."""
    if owner is None and next_step is None:
        raise LaneError("note: give --owner, --next or both")
    registered = {os.path.basename(w["worktree"])[len(worktrees.PREFIX):]
                  for w in worktrees.list_lanes(repo)}
    if job not in registered:
        raise LaneError(f"note: no registered lane {job}; nothing recorded")
    for key, value in (("owner", owner), ("next", next_step)):
        if value is not None:
            try:
                worktrees._check_note(key, value)
            except worktrees.WorktreeError as e:
                raise LaneError(f"note: {e}") from None
    for key, value in (("owner", owner), ("next", next_step)):
        if value is not None:
            worktrees._set(repo, job, key, value.strip())


def new(repo, job, sets, root=None, allow_stale=False, pnpm=True, base="main", owner=None,
        free=None, sweep=None, card=None, session=None):
    """Worktree + warm build dirs + node_modules for `job`. Returns (lane path, {set: target}).

    The worktree is locked with `worktrees.lock_reason`, and the volumes must hold the declared
    minimum free space (sweeping finished scratch first, as `worktrees.create` does). Refused while
    any lane is unaccounted, and at the declared lane cap; the new lane records `card`, a day's
    lease and, given one, the `session` that owns it.
    """
    worktrees._check_job(job)
    reap._check_id("lane", job)
    lanetest.check_job(job)
    check_card(card)
    if session is not None:
        try:
            worktrees._check_note("owner", session)
        except worktrees.WorktreeError as e:
            raise LaneError(f"--owner: {e}") from None
    refuse_unaccounted(repo)
    root = reap._root(root)
    pid = owner_pid(owner)
    lane = _lane_path(repo, job)
    targets = {s: lane_target(root, job, s) for s in sets}
    for s, t in targets.items():
        why = reap.protected_refusal(t)
        if why:
            raise LaneError(f"{t}: {why}; pick another job name")
        if os.path.lexists(t):
            raise LaneError(f"{t} already exists: another lane of that name, or one not reaped; "
                            "refusing to clone over it")
    if os.path.lexists(lane):
        raise LaneError(f"{lane} already exists; a job name is never reused while its lane lives")
    with reap.worktrees_lock(repo):
        worktrees._ensure_free(repo, [root, worktrees.common_dir(repo)], None, root,
                               free or reap.free_bytes, sweep)
    install_hooks(repo)
    verdicts = {s: seed_status(root, s, repo, base) for s in sets}
    for s, (state, why) in verdicts.items():
        if state == "stale" and allow_stale:
            _say(f"WARN {s} seed STALE ({why}); cloned anyway: this lane rebuilds what changed")
    ensure_fresh(repo, [s for s, (state, _) in verdicts.items()
                        if state == "missing" or (state == "stale" and not allow_stale)],
                 root, base)
    # Clones first, git second: a clone that cannot take the lock leaves no worktree behind, and
    # the dirs it made are removed here because nothing else has seen them yet.
    # Inside the lock the sweep lists lanes under: a build dir with no worktree yet is exactly what
    # the sweep deletes on sight.
    made = []
    try:
        with reap.worktrees_lock(repo):
            # Here and only here: in the section that adds the worktree, so a mint that finished
            # while this one waited is counted, and a refusal comes before any clone or sweep.
            refuse_at_lane_cap(repo, root)
            # Before the clones: the sweep deletes a build dir no worktree owns yet. Outside the
            # seed lock, so a slow sweep cannot stall a refresh's swap.
            try:
                worktrees._ensure_free(repo, [root, worktrees.common_dir(repo)], None, root,
                                       free or reap.free_bytes, sweep)
            except OSError as e:
                raise LaneError(f"free-space check: {e}") from e
            with _seed_lock(root, exclusive=False):
                for s, t in targets.items():
                    t0 = time.monotonic()
                    clone(seed_path(root, s), t, preparing=True)
                    made.append(t)
                    _say(f"ok {s}: cloned in {time.monotonic() - t0:.1f}s -> {t}")
                _git(repo, "worktree", "add", "--lock", "--reason", worktrees.lock_reason(job, pid),
                     lane, "-b", worktrees.BRANCH_PREFIX + job, base)
                worktrees.record_mint(repo, job, card, owner=session)
    except BaseException:
        for t in made:
            reap._confine(t)
            shutil.rmtree(t, ignore_errors=True)
        raise
    if "tauri" in targets:
        # The app's `.cargo/config.toml` includes this, so a tauri build in the lane that names
        # no target dir still lands in the lane's own dir.
        _say(f"ok tauri: pinned in {reap.write_cargo_pin(lane, targets['tauri'])}")
    for s, t in targets.items():
        kept, changed, dropped, units = prepare_inputs(lane, t, s, preparing=True)
        _say(f"ok {s}: {kept} seed-identical inputs; {changed} changed inputs current; "
             f"dropped {dropped} stale-path units of {units}")
    if pnpm:
        for sub, needed in (("app", "tauri" in sets or "workspace" in sets),
                            ("mobile", "mobile" in sets)):
            if needed and os.path.isfile(os.path.join(lane, sub, "package.json")):
                secs = _run(["pnpm", "install", "--frozen-lockfile"], os.path.join(lane, sub),
                            cargo_env(os.devnull))
                _say(f"ok pnpm install {sub} ({secs:.1f}s)")
    # Before anyone launches in the lane: an uninstalled one starts every session NOT LOADED.
    # A lane with no build set has no dir to build the hook in; its sessions warn NOT LOADED.
    if targets:
        install_constitution(lane, targets.get("workspace") or next(iter(targets.values())))
    build_graph(lane, job)
    return lane, targets


def _same_seed(a, b):
    """True when two stamps are one seed build: a clone carries its seed's stamp verbatim."""
    keys = ("built_at", "commit", "lock_sha256")
    return a is not None and b is not None and all(a.get(k) == b.get(k) for k in keys)


def running_apps(job, root):
    """Pids of the job's recorded lane apps that still run as the process recorded."""
    path = lanetest.testdir(job, root)
    if not os.path.isdir(path):
        return []
    pids = []
    for rec in lanetest.records(path):
        pid = rec.get("pid")
        if rec.get("role") == "app" and isinstance(pid, int) \
                and lanetest.identity(pid) == (rec.get("start"), rec.get("comm")):
            pids.append(pid)
    return pids


def reseed(repo, job, sets=None, root=None, base="main"):
    """Swap each of the lane's build dirs whose checkout moved for the current seed. Returns
    {set: (outcome, why)}, outcome one of "current", "kept", "reseeded".

    "current": the dir's stamp matches the lane's lock, toolchain, `[profile]` tables and profile
    env. "kept": it does not, but the dir already came from the current seed, so the difference is
    the lane's own change and cargo rebuilds it. Every refusal comes before the first delete.
    """
    worktrees._check_job(job)
    reap._check_id("lane", job)
    lanetest.check_job(job)
    root = reap._root(root)
    lane = _lane_path(repo, job)
    if not os.path.isdir(lane):
        raise LaneError(f"no lane at {lane}")
    sets = sets or [s for s in sorted(SETS) if os.path.isdir(lane_target(root, job, s))]
    if not sets:
        raise LaneError(f"lane {job} has no build dir under {root}: nothing to reseed")
    plan = {}
    for s in sets:
        target = lane_target(root, job, s)
        if os.path.islink(target) or not os.path.isdir(target):
            raise LaneError(f"{target} is not lane {job}'s {s} build dir; refusing")
        had = read_stamp(target)
        state = checkout_state(lane, s)
        moved = [k for k in STATE_KEYS if (had or {}).get(k) != state[k]]
        if not moved:
            plan[s] = ("current", "matches the lane's checkout")
            continue
        verdict, why = seed_status(root, s, repo, base)
        if verdict != "fresh":
            raise LaneError(f"{s}: the lane's {', '.join(moved)} moved, but the seed is {verdict} "
                            f"({why}): run `lanes.py seed refresh --set {s}` first; nothing touched")
        if _same_seed(had, read_stamp(seed_path(root, s))):
            plan[s] = ("kept", f"already the current seed's clone; its {', '.join(moved)} differ by "
                               "the lane's own change, which cargo rebuilds")
            continue
        plan[s] = ("reseed", ", ".join(moved))
    todo = [s for s, (what, _) in plan.items() if what == "reseed"]
    if todo:
        apps = running_apps(job, root)
        if apps:
            raise LaneError(f"lane {job}'s app still runs (pid {', '.join(map(str, apps))}): "
                            f"`lanes.py release {job}` first; nothing touched")
    for s in todo:
        why = reap.cargo_lock_refusal(lane_target(root, job, s))
        if why:
            raise LaneError(f"{lane_target(root, job, s)}: {why}; refusing to reseed while the "
                            "lane builds; nothing touched")
    for s in todo:
        target = lane_target(root, job, s)
        status, detail = reap.cargo_clean(target, lane)
        if status != "cleaned":
            raise LaneError(f"cargo clean {target}: {status}: {detail}")
        if os.path.lexists(target):
            raise LaneError(f"cargo clean left {target} in place; refusing to clone over it")
        with _seed_lock(root, exclusive=False):
            clone(seed_path(root, s), target, preparing=True)
        kept, changed, dropped, units = prepare_inputs(lane, target, s, preparing=True)
        plan[s] = ("reseeded", f"{plan[s][1]} moved; cloned the current seed; "
                               f"{kept} identical inputs, {changed} changed inputs current; "
                               f"dropped {dropped} stale-path units of {units}")
    _clear_owed(root, job, plan)
    return plan


def ensure_fresh(repo, sets, root=None, base="main"):
    """Refresh each of `sets` whose seed is missing or stale against `base`, queueing behind a
    running refresh. What `new` and `after-merge` call, so a moved lock or toolchain rebuilds the
    seed at the first lane that needs it and nobody has to remember to."""
    root = reap._root(root)
    todo = [s for s in sets if seed_status(root, s, repo, base)[0] != "fresh"]
    if not todo:
        return {}
    _say(f"seed(s) {', '.join(todo)} not fresh against {base}: refreshing now, every step cold")
    return refresh(repo, todo, root, base=base, wait=True)


# ------------------------------------------------------------------ after a merge

# The hooks live in the repository's ONE hooks dir (`git rev-parse --git-path hooks`), which every
# worktree runs, so one install covers every lane; `new` installs them each time, so a lane is
# never minted without them. Blocks, never a whole file: other tools own the rest.
HOOK_MARK = "hylla-lanes-after-merge"
# The interpreter that installs the hooks, by absolute path: these tools need 3.11, and a hook's
# bare `python3` can resolve to macOS's 3.9, which fails every block on import.
HOOK_PY = shlex.quote(sys.executable)
HOOK_RUN = ('top=$(git rev-parse --show-toplevel) && ' + HOOK_PY + ' -B "$top/.claude/tools/lanes.py" '
            'after-merge --checkout "$top" || echo "lanes after-merge FAILED: this checkout\'s '
            'build dirs were NOT reseeded yet; the next lanes.py env, cli, app or graph on this '
            'lane finishes it first" >&2')
# A commit is a lane at work: it renews the lane's lease (worktrees.unlanded).
LEASE_MARK = "hylla-lanes-lease"
LEASE_RUN = ('top=$(git rev-parse --show-toplevel) && ' + HOOK_PY + ' -B "$top/.claude/tools/worktrees.py" '
             'lease --checkout "$top" 2>/dev/null || echo "lane lease NOT renewed for $top (its '
             'worktrees.py predates \\`lease\\`: merge main into it, or run lanes.py renew)" >&2')
# Every move of HEAD rebuilds the checkout's graph in the background (lanegraph.rebuild_bg).
# GRAPHIFY_SKIP_HOOK=1 is land.py's: it rebuilds main itself and deletes the lane. A rebase
# checks out its base, then commits once per picked commit; post-checkout and post-commit stay out
# while its state dir exists, and post-rewrite rebuilds once at its end instead. `rebase --apply`
# shows no state dir to its first post-checkout, so it costs one extra build.
GRAPH_MARK = "hylla-lanegraph-rebuild"
GRAPH_RUN = ('top=$(git rev-parse --show-toplevel) && { ' + HOOK_PY + ' -B "$top/.claude/tools/lanegraph.py" '
             'rebuild-bg "$top" >/dev/null || echo "graph rebuild NOT started for $top: run '
             'python3 -B .claude/tools/lanegraph.py rebuild-bg $top" >&2; }')
GRAPH_SKIP = '[ "${GRAPHIFY_SKIP_HOOK:-0}" != "1" ]'
GRAPH_NO_REBASE = ('[ ! -d "$(git rev-parse --git-path rebase-merge)" ] && '
                   '[ ! -d "$(git rev-parse --git-path rebase-apply)" ]')
# post-checkout: only a branch switch ($3 = 1) that moved HEAD, and never a new worktree's first
# checkout ($1 all zeros): `lanes.py new` builds that graph itself, waited for.
GRAPH_CHECKOUT = ('[ "$3" = "1" ] && [ "$1" != "$2" ] && [ -n "$(printf %s "$1" | tr -d 0)" ]')
# post-merge runs after every merge that needs no commit of its own. A merge that stopped on a
# conflict ends in `git commit`, which runs post-commit and no post-merge: HEAD^2 tells it apart.
HOOK_BLOCKS = (
    (HOOK_MARK, "post-merge", HOOK_RUN),
    (HOOK_MARK, "post-commit", f"if git rev-parse -q --verify HEAD^2 >/dev/null; then\n  {HOOK_RUN}\nfi"),
    (LEASE_MARK, "post-commit", LEASE_RUN),
    (GRAPH_MARK, "post-commit", f"if {GRAPH_SKIP} && {GRAPH_NO_REBASE}; then\n  {GRAPH_RUN}\nfi"),
    (GRAPH_MARK, "post-merge", f"if {GRAPH_SKIP}; then\n  {GRAPH_RUN}\nfi"),
    (GRAPH_MARK, "post-rewrite", f"if {GRAPH_SKIP}; then\n  {GRAPH_RUN}\nfi"),
    (GRAPH_MARK, "post-checkout",
     f"if {GRAPH_SKIP} && {GRAPH_NO_REBASE} && {GRAPH_CHECKOUT}; then\n  {GRAPH_RUN}\nfi"),
)
HOOK_WHY = {HOOK_MARK: "a lane's build dirs follow every merge (DL-591)",
            LEASE_MARK: "a commit renews the lane's lease",
            GRAPH_MARK: "the checkout's graph is rebuilt, in the background, whenever HEAD moves"}
# graphify's own blocks: the post-commit one rebuilt only the files a commit changed, and its
# current template skips every linked worktree, which in this layout is every checkout, main too.
# Ours replace them; one left in place rebuilds a second time, racing ours on the same graph.
GRAPHIFY_BLOCKS = (("# graphify-hook-start", "# graphify-hook-end"),
                   ("# graphify-checkout-hook-start", "# graphify-checkout-hook-end"))


def hooks_dir(repo):
    d = _git(repo, "rev-parse", "--git-path", "hooks").strip()
    return os.path.realpath(d if os.path.isabs(d) else os.path.join(repo, d))


def hook_block(name, mark=HOOK_MARK):
    """The block `mark` puts in hook `name`."""
    body = next(b for m, n, b in HOOK_BLOCKS if m == mark and n == name)
    return (f"# {mark}-start\n# Installed by .claude/tools/lanes.py: {HOOK_WHY[mark]}.\n"
            f"{body}\n# {mark}-end\n")


def _hook_names():
    return sorted({n for _, n, _ in HOOK_BLOCKS})


def hooks_problems(repo):
    """Each hook that is missing one of our blocks, stale, not executable, or still carrying one
    of graphify's own blocks. Empty when installed."""
    out = []
    for name in _hook_names():
        path = os.path.join(hooks_dir(repo), name)
        try:
            with open(path, encoding="utf-8") as fh:
                text = fh.read()
        except FileNotFoundError:
            out.append(f"{path} missing")
            continue
        for mark, n, _ in HOOK_BLOCKS:
            if n == name and hook_block(name, mark) not in text:
                out.append(f"{path} lacks the current {mark} block")
        for start, _ in GRAPHIFY_BLOCKS:
            if start in text:
                out.append(f"{path} still holds graphify's own block ({start}): it races ours, and "
                           "its current template stops every rebuild here; `lanes.py hooks "
                           "install` removes it. Never run `graphify hook install`")
        if not os.access(path, os.X_OK):
            out.append(f"{path} is not executable")
    return out


def _cut(text, start, end):
    """`text` without the block from line `start` through line `end`, both included."""
    if start not in text or end not in text:
        return text
    head, rest = text.split(start, 1)
    tail = rest.split(end, 1)[1]
    return head + (tail[1:] if tail.startswith("\n") else tail)


def install_hooks(repo):
    """Put each of our blocks at the top of its hook, replacing an older copy, and take graphify's
    own blocks out. Returns the hooks changed. Refuses a hook with no `#!` line: where its body
    starts is unknowable."""
    changed = []
    for name in _hook_names():
        path = os.path.join(hooks_dir(repo), name)
        blocks = "".join(hook_block(name, m) for m, n, _ in HOOK_BLOCKS if n == name)
        try:
            with open(path, encoding="utf-8") as fh:
                text = fh.read()
        except FileNotFoundError:
            text = "#!/bin/sh\n"
        old = text
        for mark in HOOK_WHY:
            text = _cut(text, f"# {mark}-start\n", f"# {mark}-end\n")
        for start, end in GRAPHIFY_BLOCKS:
            text = _cut(text, start, end)
        if not text.startswith("#!"):
            raise LaneError(f"{path} has no #! line; refusing to edit a hook whose shape is "
                            "unknown. Add the blocks by hand:\n" + blocks)
        shebang, _, body = text.partition("\n")
        new_text = f"{shebang}\n{blocks}{body}"
        if new_text != old or not os.access(path, os.X_OK):
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as fh:
                fh.write(new_text)
            os.chmod(path, 0o755)
            changed.append(path)
    return changed


def lane_job(repo, checkout):
    """The job whose lane `checkout` is, or None for any other checkout (main, a seed source)."""
    real = os.path.realpath(checkout)
    name = os.path.basename(real)
    if os.path.dirname(real) != os.path.realpath(worktrees.lanes_root(repo)) \
            or not name.startswith(worktrees.PREFIX):
        return None
    return name[len(worktrees.PREFIX):]


def after_merge(repo, checkout, root=None, base="main"):
    """What the hooks run after a merge into `checkout`. Returns {set: (outcome, why)}.

    A lane whose lock, toolchain, `[profile]` tables or profile env moved gets its seed refreshed
    when stale, then `reseed`, which refuses loudly while cargo builds in the dir or the lane's
    app runs. Any other checkout has no build dir of its own here, so nothing is built; one that
    declares a constitution is told to install it again.
    """
    job = lane_job(repo, checkout)
    if job is None:
        # No lane dir to build the hook in, and a hook never builds cargo: the merge may have
        # brought a new document, so the developer is told what to run.
        if os.path.isfile(os.path.join(checkout, CONSTITUTION)):
            _say(f"the constitution install in {checkout} may be stale after this merge: run "
                 f"cargo xtask constitution install --root {checkout}")
        return {}
    root = reap._root(root)
    sets = [s for s in sorted(SETS) if os.path.isdir(lane_target(root, job, s))]
    if sets:
        # A merge may bring a new document; an install older than it starts sessions NOT LOADED.
        install_constitution(checkout, lane_target(root, job, "workspace" if "workspace" in sets
                                                   else sets[0]))
    moved = [s for s in sets
             if any((read_stamp(lane_target(root, job, s)) or {}).get(k) != v
                    for k, v in checkout_state(checkout, s).items())]
    if not moved:
        _clear_owed(root, job, sets)
        return {s: ("current", "matches the lane's checkout") for s in sets}
    # Before any step that can refuse, so a refusal leaves the debt where `settle_owed` finds it.
    for s in moved:
        with open(os.path.join(lane_target(root, job, s), OWED), "w", encoding="utf-8") as fh:
            json.dump({"at": time.time(), "head": _git(checkout, "rev-parse", "HEAD").strip()}, fh)
    ensure_fresh(repo, moved, root, base)
    return reseed(repo, job, moved, root, base)


# A merge whose after-merge refused (cargo was building, the app ran, the refresh failed) leaves
# this in each build dir it could not reseed. The hook cannot retry: it runs once, at the merge.
OWED = ".hylla-reseed-owed"


def owed_sets(root, job):
    return [s for s in sorted(SETS) if os.path.isfile(os.path.join(lane_target(root, job, s), OWED))]


def _clear_owed(root, job, sets):
    for s in sets:
        with contextlib.suppress(FileNotFoundError):
            os.remove(os.path.join(lane_target(root, job, s), OWED))


def settle_owed(repo, job, root=None):
    """Finish a reseed an earlier merge owes this lane before a lane command does its own work.
    Refuses while it still cannot run, naming the debt; a lane that owes nothing is not touched,
    even where its own change makes its state differ from its dirs'. Says what it did on stderr,
    so `env`'s stdout stays its env line."""
    root = reap._root(root)
    for set_name in sorted(SETS):
        target = lane_target(root, job, set_name)
        if os.path.lexists(os.path.join(target, ".hylla-preparing")):
            raise LaneError(f"{target}: interrupted input preparation; refusing reuse")
    owed = owed_sets(root, job)
    if not owed:
        return {}
    print(f"lane {job} owes a reseed of {', '.join(owed)} from a merge whose after-merge refused: "
          "finishing it first", file=sys.stderr, flush=True)
    try:
        got = after_merge(repo, _lane_path(repo, job), root)
    except LaneError as e:
        raise LaneError(f"lane {job} owes a reseed of {', '.join(owed)} from an earlier merge, and "
                        f"it still cannot run: {e}") from None
    for s, (outcome, why) in got.items():
        print(f"owed reseed: {outcome} {s}: {why}", file=sys.stderr, flush=True)
    return got


def foreign_target(root, job, repo):
    """Another repository's lane build dir: `<root>/<name>-gate-lane-<job>`."""
    try:
        return os.path.join(root, reap.foreign_lane_prefix(repo) + job)
    except reap.ReapError as e:
        raise LaneError(str(e)) from None


def mint_build_dir(root, target, repo, job):
    """An empty build dir, cargo-tagged and owner-stamped, appearing at `target` by ONE rename.

    WHY ONE RENAME: an unstamped `<name>-gate-lane-*` dir falls to the sweep's idle arm, which at
    idle 0 deletes it on sight; built under a dot name no arm deletes, it is never seen unstamped.
    """
    tmp = tempfile.mkdtemp(dir=root, prefix=MINT_PREFIX)
    try:
        reap._confine(tmp)
        reap.write_cargo_tag(tmp)
        reap.write_lane_owner(tmp, repo, job)
        if os.path.lexists(target):
            raise LaneError(f"{target} appeared while minting; refusing to replace it")
        os.rename(tmp, target)
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    return target


def new_foreign(repo, job, root=None, base=FOREIGN_BASE, owner=None, home=None, free=None,
                sweep=None, card=None, session=None):
    """Another repository's lane (module docstring): worktree on `work/<job>` from `base`, and one
    empty build dir that builds cold. Returns (lane path, {"workspace": target}). Never capped:
    the lane cap counts this repository's lanes only.

    `home` is the repository whose lanes a short-disk sweep judges, this one by default: a sweep
    handed `repo` reads every live Hylla lane's build dir as unowned. It is also the repository
    whose unaccounted lanes refuse the mint: another repository's local `main` lags its remote, so
    its own branches cannot be judged merged from here.
    """
    worktrees._check_job(job)
    reap._check_id("lane", job)
    lanetest.check_job(job)
    check_card(card)
    if session is not None:
        try:
            worktrees._check_note("owner", session)
        except worktrees.WorktreeError as e:
            raise LaneError(f"--owner: {e}") from None
    home = home or reap.REPO
    refuse_unaccounted(home)
    root = reap._root(root)
    pid = owner_pid(owner)
    target = foreign_target(root, job, repo)
    _check_sets(repo, base, ["workspace"])
    lane = _lane_path(repo, job)
    why = reap.protected_refusal(target)
    if why:
        raise LaneError(f"{target}: {why}; pick another job name")
    if os.path.lexists(target):
        raise LaneError(f"{target} already exists: another lane of that name, or one not reaped; "
                        "refusing")
    if os.path.lexists(lane):
        raise LaneError(f"{lane} already exists; a job name is never reused while its lane lives")
    sha = _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}").strip()

    def home_sweep(**kw):
        return (sweep or reap.sweep_all)(**{**kw, "repo": home, "hold_worktrees_lock": True})

    with reap.worktrees_lock(repo):
        try:
            worktrees._ensure_free(repo, [root, worktrees.common_dir(repo)], None, root,
                                   free or reap.free_bytes, home_sweep)
        except OSError as e:
            raise LaneError(f"free-space check: {e}") from e
        # From a SHA: a remote-tracking start point would write tracking config.
        _git(repo, "worktree", "add", "--lock", "--reason", worktrees.lock_reason(job, pid),
             "--no-track", "-b", worktrees.BRANCH_PREFIX + job, lane, sha)
        try:
            worktrees.record_mint(repo, job, card, owner=session)
            mint_build_dir(root, target, repo, job)
        except BaseException:
            # Minted a moment ago by this call, holding no work.
            subprocess.run(["git", "-C", repo, "worktree", "remove", "-f", "-f", lane],
                           capture_output=True)
            subprocess.run(["git", "-C", repo, "branch", "-D", worktrees.BRANCH_PREFIX + job],
                           capture_output=True)
            with contextlib.suppress(worktrees.WorktreeError):
                worktrees.forget(repo, job)
            raise
    _say(f"ok workspace: {target} from {base} ({sha[:12]}); no seed, builds cold under "
         f"{JOBS_VAR}={build_jobs()}")
    build_graph(lane, job)
    return lane, {"workspace": target}


def build_graph(lane, job):
    """The lane's own graphify graph of its own branch, built before any agent works in it.

    Without it an agent's query reaches main's graph, or a partial one the post-commit hook made
    from a single commit's files. Last in `new`, so a failure here leaves a lane that is complete
    except for the graph, and the error names the one command that finishes it.
    """
    try:
        nodes, secs = lanegraph.rebuild(lane)
    except lanegraph.GraphError as e:
        raise LaneError(f"lane {lane} minted WITHOUT a graph: {e}\n"
                        f"finish it with `lanes.py graph {job}`") from None
    _say(f"ok graph: {nodes} nodes in {secs:.0f}s")


def tool_path(path, home=None):
    """Keep caller tool precedence while supplying local CI's required tool directories."""
    home = os.path.expanduser("~") if home is None else home
    entries = path.split(os.pathsep)
    entries = [CARGO_BIN] + [entry for entry in entries if entry != CARGO_BIN]
    required = [os.path.join(home, *relative)
                for relative in (("go", "bin"), (".govm", "shim"), (".local", "bin"))]
    required.extend(("/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"))
    for directory in required:
        if directory not in entries:
            entries.append(directory)
    return os.pathsep.join(entries)


def env_lines(job, root=None, repo=None, foreign=False):
    root = reap._root(root)
    path = shlex.quote(tool_path(os.environ.get("PATH", "")))
    shared = " ".join(f"{k}={v}" for k, v in PROFILE_ENV.items())
    if foreign:
        return [f"export PATH={path} CARGO_TARGET_DIR={foreign_target(root, job, repo)} "
                f"{shared}",
                "# cold build: no seed for another repository; lanes.py run sets the job budget",
                "# " + lanegraph.query_line(_lane_path(repo, job))]
    def pairs(set_name):
        return " ".join(f"{k}={v}" for k, v in
                        lane_vars(job, set_name, root, repo, jobs=False).items())
    lines = [f"export PATH={path} {pairs('workspace')}"]
    for s in ("tauri", "mobile"):
        lines.append(f"# {s}: {pairs(s)}")
    lines.append("# lanes.py run sets the job budget at admission")
    lines.append(f"# test data: HYLLA_DATA_DIR={os.path.join(lanetest.testdir(job, root), lanetest.DATA)}")
    lines.append("# " + lanegraph.query_line(_lane_path(repo or reap.REPO, job)))
    lines.append("# merging main into this lane reseeds its build dirs by itself (the after-merge "
                 "hooks); `lanes.py hooks check` says whether they are installed")
    # The §2.1 recipe names its dirs `<GATE_NAME>`, `-tauri`, `-mobile`: these are this lane's.
    lines.append(f"# gate: GATE_NAME={reap.LANE_PREFIX}{job} GATE_BASE=main, then the recipe in "
                 "docs/constitution/gate.md §2.1; `cargo xtask gate-plan --base main` lists what "
                 "it will run")
    return lines


# ------------------------------------------------------------------ lane binaries


def _step(set_name, name):
    for n, argv in STEPS[set_name]:
        if n == name:
            return argv
    raise LaneError(f"no {set_name} step {name}")


def app_identity(job, root=None):
    """(identifier, product name) of `job`'s lane app: its SLOT's (`lanetest.app_slot`), taken
    when the lane has none. No other live lane, stable (`app.hylla`) or dev shares it, and a
    released lane's slot is the next lane's, so the Dock keeps one tile per slot, never one per
    job ever run.
    """
    lanetest.check_job(job)
    ident, product = lanetest.slot_identity(lanetest.app_slot(job, root))
    if not lanetest.TEST_ID.fullmatch(ident):
        raise LaneError(f"slot identity {ident!r} is not a valid test identifier; refusing")
    return ident, product


def desktop_identity(job, root=None):
    """(identifier, product name, data dir) of `job`'s lane desktop, its slot taken and the
    identifier recorded so `release` clears what macOS keeps under it. Every desktop `declare` and
    `pair` must accept, `app`'s and self-pair.sh's alike, is named through here: a desktop named any
    other way answers an identity those verbs refuse."""
    root = reap._root(root)
    _, data = lanetest.ensure(job, root)
    ident, product = app_identity(job, root)
    lanetest.record_identifier(job, ident, root)
    return ident, product, data


def lane_identity(job, root):
    """`job`'s lane app identifier, read only: None when its test dir holds no slot."""
    slot = lanetest.recorded_slot(job, root)
    return None if slot is None else lanetest.slot_identity(slot)[0]


def _free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def write_override(job, root=None, platform="desktop"):
    """The Tauri `--config` file for this lane, in its test dir: identity, name, and a free port."""
    root = reap._root(root)
    path, data = lanetest.ensure(job, root)
    if platform == "mobile":
        ident, product = app_identity(job, root)
        ident = ident.replace("app.hylla.test.", "io.hylla.mobile.test.")
        lanetest.record_identifier(job, ident, root)
    else:
        ident, product, data = desktop_identity(job, root)
    port = _free_port()
    conf = {"identifier": ident, "productName": product, "mainBinaryName": product,
            "build": {"devUrl": f"http://localhost:{port}" + ("/mobile.html" if platform == "mobile"
                                                              else "")}}
    out = os.path.join(path, f"tauri.{platform}.lane.json")
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(conf, fh, indent=1)
    return out, conf, data, port


def build_cli(repo, job, root=None):
    root = reap._root(root)
    lane = _lane_path(repo, job)
    target = lane_target(root, job, "workspace")
    secs = _run(_step("workspace", "cli"), lane, cargo_env(target))
    _, data = lanetest.ensure(job, root)
    return os.path.join(target, "debug", "hylla"), data, secs


def build_app(repo, job, root=None, wdio=False):
    """`tauri build --debug --bundles app` under the lane's override. Returns (.app, conf, data).

    `wdio` adds the in-app WebDriver server (off by default, never in a shipped build), which is
    how an agent drives the real window while it stays in the background.
    """
    root = reap._root(root)
    lane = _lane_path(repo, job)
    target = lane_target(root, job, "tauri")
    override, conf, data, port = write_override(job, root)
    bundle, secs = build_desktop(lane, target, override, conf["productName"], wdio, port,
                                 os.path.join(os.path.dirname(override), "app-build.log"))
    return bundle, conf, data, secs


def build_desktop(checkout, target, override, product, wdio=False, port=None, log=None):
    """`tauri build --debug --bundles app` of `checkout`'s desktop into `target`, under the
    `--config` file `override` (identity, name), as `app` builds a lane's. Returns (.app, seconds).
    """
    # The seed's own argv, so the dependency build is Fresh; only the bundle step is added.
    argv, rel = _argv("tauri", _step("tauri", "app-wdio" if wdio else "app"), override)
    argv = [x for a in argv for x in (["--bundles", "app"] if a == "--no-bundle" else [a])]
    secs = _run(argv, os.path.join(checkout, rel),
                cargo_env(target, {"HYLLA_VITE_PORT": str(port or _free_port())}), log=log)
    bundle = os.path.join(target, "debug", "bundle", "macos", product + ".app")
    if not os.path.isdir(bundle):
        raise LaneError(f"tauri build reported success but left no bundle at {bundle}")
    return bundle, secs


# The cargo target dir, inside a checkout's tauri build dir, where `desktop_builds` compiles the
# desktop once per identity. Its own dir, because the identity is compiled into the binary
# (`tauri::generate_context!` embeds the config), so each identity rebuilds the app crate, and in
# the tauri dir itself that would also rebuild every unit the gate's plain-cargo tiers share with
# the CLI's build (STEPS). Inside the tauri dir, so `cargo clean` of it, `land` and the sweep
# take it with the rest.
DESKTOPS = "desktops"


def desktops_target(tauri_target):
    return os.path.join(tauri_target, DESKTOPS)


def _seed_desktops(tauri_target, target):
    """First use: `target` starts as an APFS clone of the tauri dir's `debug`, taken under cargo's
    own build lock so no build is writing it, with its baked paths moved (`rewrite_baked`). With no
    tauri build to clone, cargo builds it cold."""
    os.makedirs(tauri_target, exist_ok=True)
    reap.write_cargo_tag(tauri_target)
    src = os.path.join(tauri_target, "debug")
    if not os.path.isdir(src):
        os.makedirs(target)
        reap.write_cargo_tag(target)
        return
    tmp = f"{target}.tmp-{os.getpid()}"
    os.makedirs(tmp)
    try:
        with open(os.path.join(src, ".cargo-lock"), "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            p = subprocess.run(["cp", "-c", "-p", "-R", src, os.path.join(tmp, "debug")],
                               capture_output=True, text=True)
        if p.returncode:
            raise LaneError(f"cp -c -p -R {src}: {(p.stderr or p.stdout).strip()}")
        info = os.path.join(tauri_target, ".rustc_info.json")
        if os.path.isfile(info):
            shutil.copy2(info, tmp)
        reap.write_cargo_tag(tmp)
        os.rename(tmp, target)
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    # Only a dir that holds a tauri build script run has paths to move.
    if any(True for _ in _baked_units(target, "tauri")):
        rewrite_baked(target, "tauri")


def desktop_builds(checkout, tauri_target, identities, wdio=True, log_dir=None):
    """`checkout`'s desktop built once per identity, each its own bundle, in `tauri_target`'s
    DESKTOPS dir. `identities` is [(bundle identifier, product name)]; each product name must be
    its own, since it names the bundle. The front end is built once and every build embeds it.
    The caller holds `_dir_lock(desktops_target(...), exclusive=True)` while it builds and while it
    runs what it built: a second caller would rebuild under it. Returns {identifier: .app}."""
    target = desktops_target(tauri_target)
    products = [p for _, p in identities]
    if len(set(products)) != len(products):
        raise LaneError(f"two identities share a product name, so one bundle: {identities}")
    if not os.path.isdir(target):
        _seed_desktops(tauri_target, target)
    log_dir = log_dir or target
    log = os.path.join(log_dir, "desktop-builds.log")
    app_dir = os.path.join(checkout, TOOL_DIR["tauri"])
    _run(["pnpm", "build"], app_dir, cargo_env(os.devnull), log=log)
    out = {}
    for ident, product in identities:
        override = os.path.join(log_dir, f"tauri.{ident}.json")
        # The front end was built above, so the config's own build of it does nothing (as a seed's).
        conf = {"identifier": ident, "productName": product, "mainBinaryName": product,
                "build": {"beforeBuildCommand": "true"}}
        with open(override, "w", encoding="utf-8") as fh:
            json.dump(conf, fh, indent=1)
        out[ident], secs = build_desktop(checkout, target, override, product, wdio, log=log)
        _say(f"ok desktop {ident} built in {secs:.0f}s -> {out[ident]}")
    return out


# ------------------------------------------------------------------ the shared desktop build

# One dev build of <base>'s desktop app, shared by every front-end-only lane (DL-591 item 3). A dev
# build (no `tauri/custom-protocol`) embeds no front end: it loads `lane.dev_url`, so each lane
# points it at its own server and compiles no Rust. Each variant keeps its own binary name, since
# cargo uplifts both to `debug/hylla-app`; `wdio` changes behaviour (a WebDriver server, a private
# pasteboard), so it is never the plain variant. The crate's second bin, the terminal daemon's own
# program, is kept per variant for the same reason: the app opens no terminal without it beside
# its executable, and cargo's one `debug/hylla-sessions` holds whichever variant built last.
SHARED_APP = "hylla-shared-app"
SHARED_STAMP = ".hylla-shared.json"
SHARED_IDENTITY = {"identifier": "app.hylla.test.shared", "productName": "Hylla Test shared"}
SHARED_VARIANTS = {False: ("hylla-app-plain", []), True: ("hylla-app-wdio", ["--features", "wdio"])}
# The daemon's program as cargo and the app name it (`DAEMON_PROGRAM` in the Tauri crate's
# tests/background/mod.rs), and each variant's kept copy in the shared `debug/`.
DAEMON_PROGRAM = "hylla-sessions"
SHARED_DAEMONS = {False: "hylla-sessions-plain", True: "hylla-sessions-wdio"}
DEV_URL_VAR = "HYLLA_LANE__DEV_URL"
SERVER_WAIT_S = 60.0


def shared_app_dir(root):
    return os.path.join(root, SHARED_APP)


def map_backend(checkout, paths, target):
    """(True, why) when the gate map (DL-440) calls every one of `paths` prose or front end, else
    (False, the first path that may reach a binary and the map's reason). `target` is the cargo
    target dir the checkout's xtask builds in. The map is the one answer the gate's tier plan
    also gives, so a file a crate compiles in can never be front end here and Rust there."""
    if not target:
        raise LaneError("asking the gate map needs a cargo target dir: set CARGO_TARGET_DIR")
    argv = ["cargo", "xtask", "gate-plan", "--backend"]
    for p in paths:
        argv += ["--path", p]
    out = subprocess.run(argv, cwd=checkout, env=cargo_env(target), capture_output=True, text=True)
    answer, _, why = out.stdout.strip().partition("\t")
    if out.returncode or answer not in ("shared", "lane") or not why:
        tail = "\n".join((out.stderr or out.stdout).strip().splitlines()[-15:])
        raise LaneError(f"`cargo xtask gate-plan --backend` in {checkout} (target {target}) gave "
                        f"no answer (exit {out.returncode}):\n{tail}")
    return answer == "shared", why


# (checkout, target dir) whose xtask answers the gate map for every lane, or None for each lane's
# own. A checkout with no xtask, such as a test's toy repository, asks a real one through it.
MAP_AT = None


def front_end_only(lane, base="main", target=None):
    """(True, why) when the lane's tree differs from `base`'s TIP only in paths the gate map calls
    prose or front end, so `base`'s build is byte for byte this lane's backend; else (False, why).
    Against the tip, not the merge-base: Rust main gained since the fork is Rust the lane lacks.
    The lane's own xtask answers, building in `target` (default $CARGO_TARGET_DIR), unless
    `MAP_AT` names another checkout."""
    changed = set(_git(lane, "diff", "--name-only", base).splitlines())
    changed |= set(_git(lane, "ls-files", "--others", "--exclude-standard").splitlines())
    changed.discard("")
    if not changed:
        return True, f"nothing differs from {base}"
    checkout, target = MAP_AT or (lane, target or os.environ.get("CARGO_TARGET_DIR"))
    fe, why = map_backend(checkout, sorted(changed), target)
    return fe, f"against {base}'s tip: {why}"


@contextlib.contextmanager
def _dir_lock(target, exclusive):
    with open(target + ".lock", "a") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def _shared_lock(root, exclusive):
    return _dir_lock(shared_app_dir(root), exclusive)


def _replace_with_clone(src, dest):
    """`dest` becomes an APFS clone of `src`, by one rename, so no reader sees half a file."""
    tmp = f"{dest}.tmp-{os.getpid()}"
    subprocess.run(["cp", "-c", "-p", src, tmp], check=True)
    os.replace(tmp, dest)


class SharedNotBuilt(LaneError):
    """A shared build asked for with `build=False` is not current, so using it would build: what
    a test raises instead of rebuilding real shared state, the reason named."""


def _shared_build(repo, root, base, set_name, target, products, may_build=True):
    """Bring each of `products`, `(stamp key, output paths, build(src))`, up to `base`'s commit in
    the shared build dir `target`. Built only when `base` moved past its stamp or an output is
    missing, from a throwaway worktree of `base`. A first build, or one whose seed moved, starts
    from a clone of the set's seed, so it compiles only local packages and keeps no old generation.
    With `may_build=False` nothing is built or refreshed: a product that would be raises
    SharedNotBuilt, naming it, why, and the state of the seed a build would start from.
    Returns `base`'s commit."""
    commit = _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}").strip()
    with _dir_lock(target, exclusive=may_build):
        stamp = read_stamp_file(os.path.join(target, SHARED_STAMP))
        todo = [(key, build) for key, outs, build in products
                if stamp.get(key) != commit or not all(os.path.isfile(o) for o in outs)]
        if not todo:
            return commit
        if not may_build:
            raise SharedNotBuilt(_not_built(repo, root, base, set_name, target, products, stamp,
                                            commit))
        ensure_fresh(repo, [set_name], root, base)
        seed = read_stamp(seed_path(root, set_name))
        reclone = not os.path.isdir(target) or stamp.get("seed") != seed.get("built_at")
        if reclone and os.path.isdir(target):
            status, detail = reap.cargo_clean(target, repo)
            if status != "cleaned" or os.path.lexists(target):
                raise LaneError(f"cargo clean {target}: {status}: {detail}; refusing to reclone")
        src = os.path.join(seeds_dir(root), f"src-{os.getpid()}")
        _git(repo, "worktree", "add", "--detach", src, commit)
        try:
            if reclone:
                with _seed_lock(root, exclusive=False):
                    clone(seed_path(root, set_name), target)
                clean_local(src, target, set_name)
                rewrite_baked(target, set_name)
                dropped, units = drop_stale_env_units(target, src)
                _say(f"ok shared {set_name}: dropped {dropped} stale-path units of {units}")
                stamp = {"seed": seed.get("built_at")}
                todo = [(key, build) for key, _, build in products]
            for key, build in todo:
                t0 = time.monotonic()
                build(src)
                stamp[key] = commit
                _say(f"ok shared {key}: {base} {commit[:12]} built in "
                     f"{time.monotonic() - t0:.0f}s -> {target}")
        finally:
            _git(repo, "worktree", "remove", "--force", src)
            # What did build is recorded even when a later product failed; a failed one keeps
            # its old stamp and is built on the next ask.
            if os.path.isdir(target):
                with open(os.path.join(target, SHARED_STAMP), "w", encoding="utf-8") as fh:
                    json.dump(stamp, fh, indent=1)
    return commit


def _not_built(repo, root, base, set_name, target, products, stamp, commit):
    """Why using `target` now would build: each product not current and why, then the seed a
    build would start from and whether it would be refreshed first."""
    lacking = []
    for key, outs, _ in products:
        missing = [o for o in outs if not os.path.isfile(o)]
        if stamp.get(key) != commit:
            built = stamp.get(key)
            lacking.append(f"{key} is built for {built[:12]}, {base} is {commit[:12]}" if built
                           else f"{key} is not built")
        elif missing:
            lacking.append(f"{key} lacks {', '.join(missing)}")
    state, why = seed_status(root, set_name, repo, base)
    seed = (f"the {set_name} seed is {state} ({why}), so a build would first refresh it"
            if state != "fresh" else f"a build would start from the fresh {set_name} seed")
    return f"shared build {target}: {'; '.join(lacking)}; {seed}; nothing was built"


# The real-app tier's tests, compiled once per <base> commit beside the wdio build and run from the
# archive on a front-end-only checkout (`gate-tier real-app`). Same features as the wdio variant,
# so the two share every dependency unit.
REALAPP_KEY = "realapp-archive"
REALAPP_ARCHIVE = "realapp.tar.zst"


def shared_app(repo, wdio, root=None, base="main", realapp=False, build=True):
    """`base`'s shared dev build for the variant, built only when `base` moved. Returns (target dir,
    binary name in its `debug/`); the variant's daemon program is `SHARED_DAEMONS[wdio]` beside
    it. `realapp` also brings the real-app test archive up to `base`. `build=False` builds
    nothing, raising SharedNotBuilt where it would (a test on the real root)."""
    root = reap._root(root)
    target = shared_app_dir(root)
    name, features = SHARED_VARIANTS[wdio]
    env = cargo_env(target, {"TAURI_CONFIG": json.dumps(SHARED_IDENTITY)})
    out = os.path.join(target, "debug", name)
    daemon = os.path.join(target, "debug", SHARED_DAEMONS[wdio])

    def app(src):
        _run(_argv("tauri", ["cargo", "build", "--locked", *features])[0], src, env)
        _replace_with_clone(os.path.join(target, "debug", "hylla-app"), out)
        _replace_with_clone(os.path.join(target, "debug", DAEMON_PROGRAM), daemon)

    archive = os.path.join(target, REALAPP_ARCHIVE)

    def tests(src):
        tmp = f"{archive}.tmp-{os.getpid()}.tar.zst"
        _run(_argv("tauri", ["cargo", "nextest", "archive", "--locked", *SHARED_VARIANTS[True][1],
                             "--archive-file", tmp])[0], src, env)
        os.replace(tmp, archive)

    products = [(name, [out, daemon], app)]
    if realapp:
        products.append((REALAPP_KEY, [archive], tests))
    _shared_build(repo, root, base, "tauri", target, products, may_build=build)
    return target, name


# The e2e tier's binaries (`app/tests/e2e-bins.ts`, `PINNED_BINARIES`, whose buildArgs these are
# and lanes_test holds them to), built once per <base> commit for `gate-tier e2e`.
SHARED_E2E = "hylla-shared-e2e"
E2E_BINS = (
    ("devserver", ["build", "-p", "hylla-fe-api", "--features", "devserver", "--bin", "devserver"],
     "debug/devserver"),
    ("kanban_demo", ["build", "-p", "hylla-workflow", "--example", "kanban_demo"],
     "debug/examples/kanban_demo"),
    ("hylla", ["build", "-p", "hylla-cli", "--bin", "hylla"], "debug/hylla"),
)
E2E_PREBUILT_VAR = "HYLLA_E2E_PREBUILT_DIR"


def shared_e2e(repo, root=None, base="main", build=True):
    """`base`'s e2e binaries, built only when `base` moved or one is missing. Returns the dir
    holding them by name. `build=False` builds nothing, raising SharedNotBuilt where it would."""
    root = reap._root(root)
    target = os.path.join(root, SHARED_E2E)
    bins = os.path.join(target, "bins")

    def make(src):
        os.makedirs(bins, exist_ok=True)
        for name, args, rel in E2E_BINS:
            _run(["cargo", args[0], "--locked", *args[1:]], src, cargo_env(target))
            _replace_with_clone(os.path.join(target, rel), os.path.join(bins, name))

    _shared_build(repo, root, base, "workspace", target,
                  [("e2e-bins", [os.path.join(bins, n) for n, _, _ in E2E_BINS], make)],
                  may_build=build)
    return bins


def gate_backend(checkout, base="main"):
    """("shared" | "lane", why) for the gate's real-app and e2e tiers: a checkout that differs
    from `base`'s tip only in front-end paths runs them on `base`'s prebuilt binaries."""
    fe, why = front_end_only(checkout, base)
    return ("shared" if fe else "lane"), why


def _serve_front_end(app_dir, log):
    """The checkout's built front end on a free port. Returns (process, dev URL)."""
    if not os.path.isfile(os.path.join(app_dir, "dist", "index.html")):
        raise LaneError(f"{app_dir}/dist holds no build: run `pnpm build` in {app_dir} first")
    port = _free_port()
    server = subprocess.Popen(server_argv(app_dir, port), cwd=app_dir, stdout=log,
                              stderr=subprocess.STDOUT)
    deadline = time.monotonic() + SERVER_WAIT_S
    while True:
        if server.poll() is not None:
            raise LaneError(f"the front-end server exited ({server.returncode}) before serving")
        try:
            socket.create_connection(("localhost", port), timeout=1).close()
            return server, f"http://localhost:{port}"
        except OSError:
            if time.monotonic() > deadline:
                server.kill()
                server.wait()
                raise LaneError(f"the front-end server did not serve on {port} within "
                                f"{SERVER_WAIT_S:g}s") from None
            time.sleep(0.2)


E2E_ARGV = ["pnpm", "test:e2e"]


def realapp_junit(crate):
    """Where nextest writes the `gate-flakes` profile's JUnit report for a run of the real-app
    archive remapped onto `crate`: its store, `target/nextest` under the workspace root, which is
    the remapped crate whatever the target dir (measured on nextest 0.9.146)."""
    return os.path.join(crate, "target", "nextest", "gate-flakes", "junit.xml")


def shared_realapp_filter(argv, crate, env, filter_expr, embedded_tests, out=None, skip_report=None):
    """Keep every selected test except declared checks the HTTP origin cannot prove."""
    try:
        requirements = json.loads(embedded_tests)
    except (TypeError, ValueError) as e:
        raise LaneError(f"embedded test requirements are not JSON: {e}") from e
    if not isinstance(requirements, list) or any(
            not isinstance(row, list) or len(row) != 2 or
            not all(isinstance(value, str) and value for value in row) or
            not re.fullmatch(r"[A-Za-z0-9_:]+", row[0]) for row in requirements):
        raise LaneError("embedded test requirements must be [exact Rust test name, reason] pairs")
    if len({name for name, _ in requirements}) != len(requirements):
        raise LaneError("embedded test requirements contain duplicate names")

    def selected(expression):
        listing = [arg for arg in argv if arg != "--no-fail-fast"]
        listing[2] = "list"
        listing.extend(["--message-format", "json", "-E", expression])
        result = subprocess.run(listing, cwd=crate, env=env, capture_output=True, text=True)
        if result.returncode:
            raise LaneError(f"cannot list shared real-app selection: {result.stderr}")
        try:
            suites = json.loads(result.stdout)["rust-suites"]
            if not isinstance(suites, dict):
                raise ValueError("rust-suites must be an object")
            matches = set()
            for binary, suite in suites.items():
                if not isinstance(suite, dict) or not isinstance(suite.get("testcases"), dict):
                    raise ValueError(f"{binary}: testcases must be an object")
                for name, case in suite["testcases"].items():
                    if not isinstance(case, dict) or type(case.get("ignored")) is not bool:
                        raise ValueError(f"{binary}::{name}: ignored must be a boolean")
                    match = case.get("filter-match")
                    if not isinstance(match, dict) or match.get("status") not in (
                            "matches", "mismatch"):
                        raise ValueError(f"{binary}::{name}: unknown filter-match status")
                    if match["status"] == "mismatch" and not isinstance(match.get("reason"), str):
                        raise ValueError(f"{binary}::{name}: mismatch needs a reason")
                    if match["status"] == "matches" and case["ignored"]:
                        matches.add((binary, name))
            return matches
        except (ValueError, KeyError, TypeError, AttributeError) as e:
            raise LaneError(f"cannot read shared real-app inventory: {e}") from e

    before = selected(filter_expr)
    if not before:
        raise LaneError("shared real-app filter selected no ignored tests")
    reasons = dict(requirements)
    skipped = {(binary, name) for binary, name in before if name in reasons}
    excluded = " | ".join(f"test(={name})" for name in sorted({name for _, name in skipped}))
    routed = f"({filter_expr}) & !({excluded})" if excluded else filter_expr
    after = selected(routed)
    if after != before - skipped:
        raise LaneError("shared real-app routing lost or added selected tests")
    for name in sorted(set(reasons) - {name for _, name in before}):
        print(f"WARNING embedded declaration matches no selected test: {name}",
              file=out or sys.stdout, flush=True)
    lines = [f"SKIPPED {binary}::{name}: {reasons[name]}" for binary, name in sorted(skipped)]
    if skip_report is not None:
        with open(skip_report, "w", encoding="utf-8") as report:
            report.write("".join(f"{line}\n" for line in lines))
    for line in lines:
        print(line, file=out or sys.stdout, flush=True)
    print(f"shared real-app selection: {len(before)} selected = {len(after)} run + "
          f"{len(skipped)} SKIPPED", file=out or sys.stdout, flush=True)
    if not after:
        raise LaneError("all selected real-app tests require the embedded origin; no tests ran")
    return routed, len(after)


def gate_tier(repo, checkout, tier, root=None, base="main", filter_expr=None, out=None,
              command=None, embedded_tests="[]", skip_report=None):
    """Run the gate's `real-app` or `e2e` tier for `checkout` on `base`'s shared prebuilt binaries,
    compiling no Rust. Refuses a checkout whose Rust differs from `base`'s tip. Returns the tier's
    exit code; each run works on its own clones of the shared outputs, so a rebuild for a newer
    commit never changes a binary under it. `command` is the recipe's load-flake runner, which
    must re-run a test on the same binaries: for e2e it replaces `pnpm test:e2e`; for real-app it
    is given the filter, where the archive run's JUnit report lands, and the nextest command, and
    runs that command itself."""
    root = reap._root(root)
    checkout = os.path.realpath(checkout)
    backend, why = gate_backend(checkout, base)
    if backend != "shared":
        raise LaneError(f"{why}: only a front-end-only change runs on {base}'s prebuilt binaries; "
                        "the gate compiles this one")
    run = tempfile.mkdtemp(dir=root, prefix="hylla-prebuilt-run-")
    server = None
    try:
        if tier == "real-app":
            if not filter_expr:
                raise LaneError("gate-tier real-app needs --filter, the recipe's test filter")
            target, name = shared_app(repo, True, root, base, realapp=True)
            with _shared_lock(root, exclusive=False):
                _replace_with_clone(os.path.join(target, "debug", name), os.path.join(run, name))
                # Beside the app, by the name the app and the suites' wrapper look it up by.
                _replace_with_clone(os.path.join(target, "debug", SHARED_DAEMONS[True]),
                                    os.path.join(run, DAEMON_PROGRAM))
                _replace_with_clone(os.path.join(target, REALAPP_ARCHIVE),
                                    os.path.join(run, REALAPP_ARCHIVE))
            app_dir = os.path.join(checkout, TOOL_DIR["tauri"])
            server, url = _serve_front_end(app_dir, out)
            crate = os.path.join(checkout, "app", "src-tauri")
            extracted = os.path.join(run, "extracted")
            os.mkdir(extracted)
            argv = ["cargo", "nextest", "run", "--archive-file", os.path.join(run, REALAPP_ARCHIVE),
                    "--workspace-remap", crate, "--extract-to", extracted,
                    "--run-ignored", "only", "--no-fail-fast"]
            if command:
                # The runner runs this once, then once per re-run, on the one archive: each run
                # after the first extracts over the first's files, which nextest refuses unasked.
                argv.insert(argv.index("--extract-to") + 2, "--extract-overwrite")
            env = cargo_env(run, {"HYLLA_REALAPP_BIN": os.path.join(run, name), DEV_URL_VAR: url})
            if "--extract-overwrite" not in argv:
                argv.insert(argv.index("--extract-to") + 2, "--extract-overwrite")
            filter_expr, _count = shared_realapp_filter(
                argv, crate, env, filter_expr, embedded_tests, out, skip_report)
            if command:
                argv = [*command, "--filter", filter_expr, "--junit",
                        realapp_junit(crate), "--", *argv]
            else:
                argv = [*argv, "-E", filter_expr]
            _say(f"real-app on {base}'s prebuilt wdio build and tests ({why}); front end at {url}")
            return subprocess.run(argv, cwd=crate, env=env, stdout=out,
                                  stderr=subprocess.STDOUT if out else None).returncode
        if tier == "e2e":
            bins = shared_e2e(repo, root, base)
            with _dir_lock(os.path.join(root, SHARED_E2E), exclusive=False):
                for name, _, _ in E2E_BINS:
                    _replace_with_clone(os.path.join(bins, name), os.path.join(run, name))
            _say(f"e2e on {base}'s prebuilt binaries ({why}): {E2E_PREBUILT_VAR}={run}")
            return subprocess.run(list(command or E2E_ARGV), cwd=os.path.join(checkout, "app"),
                                  env=cargo_env(run, {E2E_PREBUILT_VAR: run}), stdout=out,
                                  stderr=subprocess.STDOUT if out else None).returncode
        raise LaneError(f"no gate tier {tier!r}: real-app or e2e")
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
        shutil.rmtree(run, ignore_errors=True)


def read_stamp_file(path):
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except FileNotFoundError:
        return {}
    except (OSError, ValueError) as e:
        raise LaneError(f"{path} unreadable ({e})") from None


def _wait_port(port, pid, wait_s=SERVER_WAIT_S):
    deadline = time.monotonic() + wait_s
    while time.monotonic() < deadline:
        if not lanetest._alive(pid):
            raise LaneError(f"the lane's front-end server (pid {pid}) exited before serving")
        # `localhost`, as the dev URL names it: vite may bind ::1 alone.
        try:
            socket.create_connection(("localhost", port), timeout=1).close()
            return
        except OSError:
            time.sleep(0.2)
    raise LaneError(f"the lane's front-end server did not serve on {port} within {wait_s:g}s")


def server_argv(app_dir, port):
    """`vite preview` of the lane's own production build, run by node itself. Never through
    `node_modules/.bin/vite`: that shim is a shell that execs node, so the recorded process changes
    name under `release`, which then refuses to stop it as a reused pid. Measured: it leaked."""
    node = shutil.which("node")
    if not node:
        raise LaneError("no `node` on PATH to serve the lane's front end; refusing")
    return [node, os.path.join(app_dir, "node_modules", "vite", "bin", "vite.js"), "preview",
            "--port", str(port), "--strictPort"]


def shared_bundle(repo, job, root=None, wdio=False, base="main"):
    """The job's app on `base`'s shared build: its own bundle (identity, name) made by
    `tauri bundle` from the shared binary, no compile, moved into its test dir; and its own front
    end, built and served on the override's port. Returns (.app, conf, data, env for the app)."""
    root = reap._root(root)
    lane = _lane_path(repo, job)
    target, name = shared_app(repo, wdio, root, base)
    override, conf, data, port = write_override(job, root)
    app_dir = os.path.join(lane, TOOL_DIR["tauri"])
    _run(["pnpm", "build"], app_dir, cargo_env(os.devnull))
    dest = bundle_shared(app_dir, target, name, override, conf, wdio, os.path.dirname(override))
    pid = lanetest.spawn(job, server_argv(app_dir, port), "frontend", root, cwd=app_dir)
    _wait_port(port, pid)
    return dest, conf, data, {DEV_URL_VAR: conf["build"]["devUrl"]}


def bundle_shared(app_dir, target, name, override, conf, wdio, dest_dir):
    """The shared binary `name` in `target` bundled by `tauri bundle`, no compile, under `conf`'s
    identity (written to `override`, its binary named), then moved into `dest_dir`. The binary
    keeps the identity it was compiled with (SHARED_IDENTITY); the bundle's is `conf`'s. The
    daemon program beside it is the same variant's (`SHARED_DAEMONS`). Returns the .app."""
    conf["mainBinaryName"] = name
    with open(override, "w", encoding="utf-8") as fh:
        json.dump(conf, fh, indent=1)
    dest = os.path.join(dest_dir, conf["productName"] + ".app")
    with _dir_lock(target, exclusive=False):
        _run(["pnpm", "tauri", "bundle", "--debug", "--bundles", "app", "--config", override,
              *SHARED_VARIANTS[wdio][1]], app_dir, cargo_env(target))
        built = os.path.join(target, "debug", "bundle", "macos", conf["productName"] + ".app")
        if os.path.lexists(dest):
            shutil.rmtree(dest)
        os.rename(built, dest)
        # tauri bundle took cargo's one `debug/hylla-sessions`, of whichever variant built last.
        _replace_with_clone(os.path.join(target, "debug", SHARED_DAEMONS[wdio]),
                            os.path.join(dest, "Contents", "MacOS", DAEMON_PROGRAM))
    return dest


def app_backend(repo, job, choice="auto", base="main"):
    """(shared?, why) for `app`: a front-end-only lane never builds Rust (DL-591 item 3)."""
    fe, why = front_end_only(_lane_path(repo, job), base,
                             lane_target(reap._root(None), job, "workspace"))
    if choice == "lane":
        return False, f"--backend lane; {why}"
    if choice == "main" and not fe:
        _say(f"WARN --backend main over a lane whose Rust differs: {why}. The app runs {base}'s "
             "backend, NOT this lane's")
        return True, f"--backend main; {why}"
    return fe, why


VAR_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def env_from(names, given=(), environ=None):
    """{NAME: value} copied from the caller's environment for `app --env-from NAME`. Refuses a
    name that is not a variable name, is unset or empty, is named twice, is also given by --env,
    or is one the lane sets itself. No message carries a value."""
    environ = os.environ if environ is None else environ
    own = set(focus.HOME_VARS) | {"HYLLA_DATA_DIR", "TAURI_WEBDRIVER_PORT"}
    out = {}
    for name in names or ():
        if not VAR_NAME.fullmatch(name):
            raise LaneError(f"--env-from {name!r} is not a variable name; refusing")
        if name in own:
            raise LaneError(f"--env-from {name}: the lane sets {name} itself; refusing")
        if name in given:
            raise LaneError(f"--env-from {name}: also given by --env; refusing")
        if name in out:
            raise LaneError(f"--env-from {name} is named twice; refusing")
        if not environ.get(name):
            raise LaneError(f"--env-from {name}: not set (or empty) in this environment; export "
                            "it in the shell that runs lanes.py; refusing")
        out[name] = environ[name]
    return out


def launch_app(job, bundle, conf, data, root=None, env=None, watch_s=focus.WATCH_S,
               launch=focus.launch, park=focus.park, sleep=time.sleep, watch=focus.Watch,
               keep=focus.spawn_parker, inherit=None, owner=None, tie=focus.spawn_owner_watch):
    """Launch the lane app in the BACKGROUND, start the lane's watcher that keeps every test
    window parked (`focus.spawn_parker`), park the app's first window (`focus.park`, which says so
    only once the park is confirmed and fails loudly when the app exits first), and prove it did
    not take the front. The watcher starts before the park, so a window that appears after a park
    gave up is still parked. With no window hook declared there is no watcher, and `park`
    says once that nothing is parked.

    Returns (pid, verdict, parked). The app gets HYLLA_DATA_DIR, `env`, and the job's own HOME,
    ZDOTDIR, HISTFILE and XDG dirs, and opens on a folder inside that HOME (`focus.lane_env`); never
    the developer's home, and never this shell's environment, which may carry a session's tokens.
    `inherit` (`env_from`) reaches it through the launcher's environment alone, never argv
    (`focus.launch`). It is recorded before the watch, so a launch that took focus, or a window
    that could not be parked, is still stopped by `release`; the watcher is recorded too, and
    `release` stops it.

    `owner` is the process the app lives as long as: the watch `tie` starts quits the app once it
    ends (`focus.quit_with_owner`, releasing the whole job), recorded as `owner`, before the park,
    so an app whose park fails is still quit with its owner. A launch with no owner is refused
    before it runs; one whose watch fails or never arms raises with the app quit
    (`focus.tie_or_quit`).
    """
    if isinstance(owner, bool) or not isinstance(owner, int) or owner <= 1:
        raise LaneError(f"owner {owner!r} is not a single process: a lane app lives only as long "
                        "as its owner; refusing to launch")
    root = reap._root(root)
    lanetest.run_guards(root)
    path, _ = lanetest.ensure(job, root)
    app_env, args = focus.lane_env(job, {"HYLLA_DATA_DIR": data, **(env or {})}, root)
    extra = {"inherit": inherit} if inherit else {}
    w = watch([conf["identifier"]]).start()
    try:
        pid = launch(bundle, app_env, os.path.join(path, "app.log"), args=args, **extra)
        port = (env or {}).get("TAURI_WEBDRIVER_PORT")
        lanetest.record(job, pid, "app", root, port=int(port) if port else None)
        w.pids.add(pid)
        focus.tie_or_quit(job, pid, owner, root, tie=tie)
        parker = keep(job, root)
        parked = park(pid, conf["identifier"])
        if parker is not None:
            parked += f"; later windows kept parked by watcher pid {parker}"
        sleep(watch_s)
    finally:
        verdict = w.stop()
    return pid, verdict, parked


def sim_viewer(runner=None):
    """The simulator viewer app bundle of the selected Xcode: Simulator.app, or Device Hub."""
    code, out, err = _run_capture(["xcode-select", "-p"], runner)
    if code:
        raise LaneError(f"xcode-select -p: {(err or out).strip()}")
    dev = out.strip()
    for app in (os.path.join(dev, "Applications", "Simulator.app"),
                os.path.join(os.path.dirname(dev), "Applications", "DeviceHub.app")):
        if os.path.isdir(app):
            return app
    raise LaneError(f"no Simulator.app or DeviceHub.app under {dev}; drop --show")


def _run_capture(argv, runner=None):
    if runner is not None:
        return runner(argv)
    p = subprocess.run(argv, capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


def sim_boot_look(root, load1):
    """(may a boot start, the words for it): the queue's memory guards and the boot's own load1
    limit, read on every look so a declaration made during a wait counts. What cannot be read means
    no boot on that look, and says so."""
    _levels, clear, said, _trouble = memory_look(root, load1)
    try:
        limit = lanetest.read_sim_boot_limit(root)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        return False, f"load1 {load1:.1f}, boot limit unreadable, so no boot: {e}; {said}"
    return clear and load1 < limit, f"load1 {load1:.1f}, boot limit {limit:g}; {said}"


@contextlib.contextmanager
def sim_boot_slot(job, root=None, load=os.getloadavg, wait_s=SIM_BOOT_WAIT_S,
                  poll_s=SIM_BOOT_POLL_S, sleep=time.sleep, clock=time.monotonic):
    """Hold the machine's one simulator boot slot, entered only under the load limit.

    WHY ONE SLOT: two lane simulators booting at once took the 1-minute load to ~700. The slot is
    an flock on SIM_BOOT_LOCK under the scratch root, so every checkout on this host shares it and
    a killed holder frees it with its last descriptor; nothing is left to clean. The holder writes
    its pid and job into the file, so a waiter can name it.
    WHY A BOUNDED WAIT: a boot that cannot start is a wait the agent sees, never a retry loop; when
    `wait_s` runs out it raises, naming what it waited on, with nothing created.
    """
    root = reap._root(root)
    path = os.path.join(root, SIM_BOOT_LOCK)
    deadline = clock() + wait_s
    next_note = 0.0
    fh = open(path, "a+")
    try:
        while True:
            try:
                fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                fh.seek(0)
                holder = fh.read().strip() or "an unnamed holder"
                if clock() >= deadline:
                    raise LaneError(f"no simulator boot slot after waiting {wait_s:g}s: {holder} "
                                    f"still holds {path}; one simulator boots at a time on this "
                                    "host, so retry once it has booted") from None
                if clock() >= next_note:
                    print(f"sim: waiting for the boot slot ({holder} is booting); up to "
                          f"{wait_s:g}s", flush=True)
                    next_note = clock() + 60
                sleep(poll_s)
        fh.seek(0)
        fh.truncate()
        fh.write(f"pid {os.getpid()} job {job}\n")
        fh.flush()
        next_note = 0.0
        while True:
            clear, said = sim_boot_look(root, load()[0])
            if clear:
                break
            if clock() >= deadline:
                raise LaneError(f"no simulator boot after waiting {wait_s:g}s: {said}; retry when "
                                "the machine is quieter")
            if clock() >= next_note:
                print(f"sim: waiting to boot: {said}; up to {wait_s:g}s in all", flush=True)
                next_note = clock() + 60
            sleep(poll_s)
        yield
    finally:
        # Closing drops the flock; the file stays, an empty slot for the next boot.
        fh.close()


def _installed(entries):
    return ", ".join(f"{r.get('identifier')} ({r.get('name')})" for r in entries) or "none"


def _sim_runtime_entry(runtimes, runtime=None):
    """The `simctl list runtimes --json` entry to create on: `runtime` by name or identifier, or,
    omitted, the newest available iOS runtime by version. A fixed default goes stale as Xcode
    installs and removes runtimes, so none is kept here."""
    entries = runtimes.get("runtimes") or []
    if runtime is None:
        ios = [r for r in entries
               if r.get("platform") == "iOS" and r.get("isAvailable", False) and r.get("identifier")]
        if not ios:
            raise LaneError(f"no available iOS runtime is installed; installed: "
                            f"{_installed(entries)}. Install one in Xcode, or pass --runtime")
        return max(ios, key=lambda r: tuple(int(n) for n in re.findall(r"\d+",
                                                                        r.get("version") or "")))
    found = [r for r in entries if runtime in (r.get("identifier"), r.get("name"))]
    if not found:
        raise LaneError(f"runtime {runtime} is not installed; installed: {_installed(entries)}")
    rt = found[0]
    if not rt.get("isAvailable", False):
        raise LaneError(f"runtime {runtime} is installed but unavailable: "
                        f"{rt.get('availabilityError') or 'simctl gives no reason'}")
    return rt


def sim_runtime(runtimes, runtime=None):
    """The identifier of the runtime to create on (`_sim_runtime_entry`)."""
    return _sim_runtime_entry(runtimes, runtime)["identifier"]


def sim_pick(runtimes, runtime=None, device_type=None):
    """(runtime identifier, device type identifier) to create a simulator with."""
    rt = _sim_runtime_entry(runtimes, runtime)
    return rt["identifier"], sim_device_type(runtimes, rt["identifier"], device_type)


def sim_device_type(runtimes, runtime, device_type=None):
    """The device type to create on `runtime`, from `simctl list runtimes --json` (`runtimes`).

    A runtime supports only some device types, and a newer one may drop every type a fixed
    default names, so nothing here is fixed: an omitted type is the runtime's own first iPhone
    (or, with none, its first type), and a given name or identifier must be one it supports.
    Every refusal lands before anything is created and names what would have worked.
    """
    rt = _sim_runtime_entry(runtimes, runtime)
    types = rt.get("supportedDeviceTypes") or []
    if not types:
        raise LaneError(f"runtime {runtime} supports no device type")
    if device_type is None:
        phones = [t for t in types if t.get("productFamily") == "iPhone"]
        return (phones or types)[0]["identifier"]
    for t in types:
        if device_type in (t.get("name"), t.get("identifier")):
            return t["identifier"]
    names = ", ".join(t.get("name") or t.get("identifier") for t in types)
    raise LaneError(f"runtime {runtime} does not support device type {device_type!r}; "
                    f"it supports: {names}. Pass one with --device-type, or omit it")


def sim_runtimes(runner=None):
    """`xcrun simctl list runtimes --json`, parsed; fails loud on an error or unreadable output."""
    code, out, err = _run_capture(["xcrun", "simctl", "list", "runtimes", "--json"], runner)
    if code:
        raise LaneError(f"xcrun simctl list runtimes --json: {(err or out).strip()}")
    try:
        return json.loads(out)
    except ValueError as e:
        raise LaneError(f"xcrun simctl list runtimes --json printed no JSON: {e}") from None


def booted_sims_of(job, runner=None, root=None):
    """A name alone cannot prove a device belongs to this job."""
    import devices
    root = reap._root(root)
    return [d for d in devices.list_devices(runner)
            if d["state"].lower() == "booted" and sim_owned(job, d, root)]


def sim_run(job, app, bundle_id, device_type, runtime, ttl_s, root=None, runner=None, show=False,
            watch_s=focus.WATCH_S, focus_runner=None, sleep=time.sleep, load=os.getloadavg,
            boot_wait_s=SIM_BOOT_WAIT_S, boot_poll_s=SIM_BOOT_POLL_S):
    """Create an owned simulator, install `app`, launch it; with `show`, make it visible without
    taking the front.

    The create, boot, install and launch run inside the machine's one boot slot (`sim_boot_slot`),
    and a job with a simulator already booted is refused: one job, one booted device, which
    `release` deletes.

    `simctl boot` starts no viewer, and screenshots need none. `show` reuses a running viewer, or
    opens one with `open -g` and records it so `release` closes it. Returns (udid, keeper pid,
    launch line, verdict, viewer) where viewer is None or (pid, opened by this call).
    """
    import devices
    # Before the slot, the keeper and the watch: a type the runtime cannot take refuses here,
    # having started nothing, instead of as simctl's bare "Incompatible device" after a keeper.
    runtime, device_type = sim_pick(sim_runtimes(runner), runtime, device_type)
    root = reap._root(root)
    sim_reconcile(root, runner, job=job)
    w = focus.Watch(focus.SIM_VIEWERS, runner=focus_runner).start()
    viewer = None
    try:
        # `sleep` here is the caller's focus-watch pause; the slot's poll is a real wait.
        with sim_boot_slot(job, root, load=load, wait_s=boot_wait_s, poll_s=boot_poll_s):
            booted = booted_sims_of(job, runner, root)
            if booted:
                names = ", ".join(f"{d['name']} ({d['udid']})" for d in booted)
                raise LaneError(f"job {job} already has a booted simulator: {names}; one per job. "
                                f"Use it, or `lanes.py release {job}` first")
            keeper = lanetest.spawn_keeper(job, ttl_s, root)
            udid = None
            reserved = False
            try:
                sim_reserve(job, keeper, root, runner)
                reserved = True
                udid = devices.sim_create(job, device_type, runtime, boot=False, runner=runner,
                                          pid=keeper)
                sim_bind(job, keeper, udid, root, runner)
                for argv in (["xcrun", "simctl", "boot", udid],
                             ["xcrun", "simctl", "bootstatus", udid],
                             ["xcrun", "simctl", "install", udid, app],
                             ["xcrun", "simctl", "launch", udid, bundle_id]):
                    code, out, err = devices._run(argv, runner)
                    if code:
                        raise LaneError(f"{' '.join(argv)}: {(err or out).strip()}")
                with queue_state(root) as state:
                    for sim in state["simulators"]:
                        if sim["job"] == job and sim["udid"] == udid:
                            sim["booting"] = False
            except BaseException as error:
                cleanup = []
                report = {"killed": [], "gone": [], "kept": [], "failed": []}
                for rec in lanetest.records(lanetest.testdir(job, reap._root(root))):
                    if rec.get("role") == "keeper" and rec.get("pid") == keeper:
                        lanetest._stop(rec, report, False)
                cleanup.extend(str(item) for item in report["failed"] + report["kept"])
                try:
                    name = devices.sim_name(job, keeper)
                    for device in devices.list_devices(runner):
                        if device["name"] == name and sim_owned(job, device, root):
                            devices._delete_device(device["udid"], runner)
                    if reserved and udid is not None:
                        with queue_state(root) as state:
                            for sim in state["simulators"]:
                                if sim["job"] == job and sim["udid"] == udid:
                                    sim["booting"] = False
                    _sim_reconcile_locked(root, runner, job=job)
                except (devices.DeviceError, LaneError) as failure:
                    cleanup.append(str(failure))
                if cleanup:
                    raise LaneError(f"{error}; failed mint cleanup: {'; '.join(cleanup)}") from error
                raise
        line = out.strip()
        if show:
            viewer = focus.open_shared(sim_viewer(runner), runner=runner, sleep=sleep)
            if viewer[1]:
                lanetest.record(job, viewer[0], "viewer", root)
        sleep(watch_s)
    finally:
        verdict = w.stop()
    return udid, keeper, line, verdict, viewer


def focus_targets(job, root=None):
    """(bundle ids, app pids) this job launched, from its test dir's records."""
    root = reap._root(root)
    path = lanetest.testdir(job, root)
    why = lanetest.refusal(path, job, root) if os.path.lexists(path) else "no test dir"
    if why:
        raise LaneError(f"{path}: {why}; nothing of {job} to watch")
    pids = [r["pid"] for r in lanetest.records(path)
            if r.get("role") == "app" and isinstance(r.get("pid"), int)]
    return lanetest.identifiers(path), pids


def focus_check(job, seconds, sim=False, root=None, sleep=time.sleep, runner=None, environ=None):
    """Watch `seconds`; exit 1 if the front moved to this job's app (or, with `sim`, a simulator
    viewer), or the focused workspace moved to the parking workspace (`focus.Watch`); other
    workspace changes are printed, not failed. For an agent to run around any step that might
    raise its window. `runner` stands in for lsappinfo; `environ` declares the window hook."""
    bundles, pids = focus_targets(job, root)
    verdict = focus.watch_for(seconds, list(bundles) + (list(focus.SIM_VIEWERS) if sim else []),
                              pids, runner=runner, sleep=sleep, environ=environ)
    print(focus.describe(verdict))
    return 1 if focus.failed(verdict) else 0


# ------------------------------------------------------------------ declared phone lists

# The phone command lists `declare` may put on a lane test desktop: each one a file the LANE ships,
# which the running app's own list must equal. The app is built from the lane's worktree, so a
# lane that adds a phone command ships a longer list than the checkout running this tool.
SHIPPED_LISTS = {"full-app": os.path.join("crates", "hylla-settings", "seed",
                                          "phone_link_full_app.json")}
# Every WebDriver request is bounded: a desktop that stops answering fails the declaration.
WD_TIMEOUT_S = 30
LSOF_TIMEOUT_S = 60
# Calls a Tauri command through the page's own IPC bridge: {view} with its answer, or {error}.
WD_INVOKE = ("const d=arguments[arguments.length-1];window.__TAURI_INTERNALS__.invoke(arguments[0],"
             "arguments[1]).then(v=>d({view:v})).catch(e=>d({error:e}));")
# The files SQLite keeps beside a database: holding any of them is holding the database.
SETTINGS_DB = re.compile(r"settings\.db(?:-wal|-shm|-journal)?")


class DeclareRefused(LaneError):
    """The desktop on the port is not provably the job's lane test app; nothing was saved."""


def lane_checkout(repo, job, named=None):
    """The checkout whose shipped lists `declare` reads: `named` (`--lane`), else the job's
    worktree, the one `app` builds from. Never the checkout running this tool."""
    return os.path.realpath(named) if named else _lane_path(repo, job)


def shipped_list(checkout, name):
    """(path, commands) of the shipped list `name` in `checkout`; a name that does not ship, and a
    checkout that is not there, are refused."""
    rel = SHIPPED_LISTS.get(name)
    if rel is None:
        raise DeclareRefused(f"no shipped command list is named {name!r}; the one that ships is "
                             + ", ".join(sorted(SHIPPED_LISTS)))
    if not os.path.isdir(checkout):
        raise DeclareRefused(f"no lane checkout at {checkout}: the app is built from the job's "
                             "worktree and its list is read there; name another with --lane")
    path = os.path.join(checkout, rel)
    try:
        with open(path, encoding="utf-8") as fh:
            commands = json.load(fh)
    except (OSError, ValueError) as e:
        raise LaneError(f"{path} unreadable ({e})") from None
    if not isinstance(commands, list) or not commands \
            or not all(isinstance(c, str) and c for c in commands):
        raise LaneError(f"{path} is not a non-empty list of command names")
    return path, commands


def _lsof(argv, what, refused=DeclareRefused):
    """The finished `lsof` run; one that could not run, or failed (`lanetest.lsof_failure`), is
    refused naming lsof and `what` it was asked."""
    result, why = lanetest.lsof_run(argv, timeout=LSOF_TIMEOUT_S)
    why = why or lanetest.lsof_failure(result)
    if why:
        raise refused(f"cannot say {what}: {lanetest.LSOF}: {why}")
    return result


def port_listener(port, refused=DeclareRefused):
    """The one pid listening on TCP `port`; none, or more than one, is refused, and so is an
    answer that is not lsof's pid list (`lanetest.lsof_pids`)."""
    what = f"what listens on webdriver port {port}"
    result = _lsof([lanetest.LSOF, "-nP", "-t", f"-iTCP:{port}", "-sTCP:LISTEN"], what, refused)
    pids, why = lanetest.lsof_pids(result)
    if why:
        raise refused(f"cannot say {what}: {lanetest.LSOF}: {why}")
    if not pids:
        raise refused(f"no process listens on webdriver port {port}")
    if len(pids) > 1:
        raise refused(f"more than one process listens on webdriver port {port}: "
                      + " ".join(map(str, pids)))
    return pids[0]


def held_settings(pid, refused=DeclareRefused):
    """Every settings.db file (and its SQLite siblings) `pid` holds open, as lsof names them. An
    answer that is not lsof's `-Ffn` record of `pid` (`lanetest.fn_record_failure`) is refused:
    read as "holds none" or as another process's files, it would judge the wrong app."""
    what = f"which files pid {pid} holds"
    result = _lsof([lanetest.LSOF, "-nP", "-a", "-p", str(pid), "-Ffn"], what, refused)
    why = lanetest.fn_record_failure(result.stdout, pid)
    if why:
        raise refused(f"cannot say {what}: {lanetest.LSOF}: {why}")
    return sorted({line[1:] for line in lanetest.lsof_lines(result.stdout)
                   if line.startswith("n") and SETTINGS_DB.fullmatch(os.path.basename(line[1:]))})


class WebDriver:
    """One W3C WebDriver session on the app serving at 127.0.0.1:`port`, never through a proxy."""

    def __init__(self, port):
        self.base = f"http://127.0.0.1:{port}"
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.sid = None

    def call(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(self.base + path, data=data, method=method,
                                     headers={"content-type": "application/json"})
        try:
            with self.opener.open(req, timeout=WD_TIMEOUT_S) as r:
                text = r.read()
        except urllib.error.HTTPError as e:
            raise LaneError(f"{method} {self.base}{path} -> {e.code}: "
                            f"{e.read()[:500].decode(errors='replace')}") from None
        except (urllib.error.URLError, OSError) as e:
            raise LaneError(f"{method} {self.base}{path}: {e}") from None
        try:
            return json.loads(text or b"{}").get("value")
        except (ValueError, AttributeError):
            raise LaneError(f"{method} {self.base}{path}: not a WebDriver reply: "
                            f"{text[:500]!r}") from None

    def open(self):
        value = self.call("POST", "/session",
                          {"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})
        sid = value.get("sessionId") if isinstance(value, dict) else None
        if not isinstance(sid, str) or not sid:
            raise LaneError(f"no session id from {self.base}: {value!r}")
        self.sid = sid
        return sid

    def close(self):
        if self.sid is not None:
            self.call("DELETE", f"/session/{self.sid}")
            self.sid = None

    def window_label(self):
        value = self.call("POST", f"/session/{self.sid}/execute/async", {
            "script": "const done=arguments[arguments.length-1];"
                      "done(window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label);",
            "args": ["__lane_window_label", {}],
        })
        if not isinstance(value, str) or not value:
            raise LaneError("the desktop did not identify the invoking window")
        return value

    def invoke(self, cmd, args=None):
        """The command's answer; a rejection raises naming it."""
        value = self.call("POST", f"/session/{self.sid}/execute/async",
                          {"script": WD_INVOKE, "args": [cmd, args or {}]})
        if not isinstance(value, dict) or "view" not in value:
            raise LaneError(f"{cmd} on {self.base} answered {value!r}")
        return value["view"]


def _lane_data(job, root, refused=DeclareRefused):
    """The real path of `job`'s lane test data dir, refusing a dir lanetest did not mint."""
    path = lanetest.testdir(job, root)
    why = lanetest.refusal(path, job, root) if os.path.lexists(path) else "does not exist"
    if why:
        raise refused(f"no lane test dir {path}: {why}")
    data = os.path.join(path, lanetest.DATA)
    if os.path.islink(data) or not os.path.isdir(data):
        raise refused(f"{data} is not a directory")
    return os.path.realpath(data)


def lane_listener(port, data, refused=DeclareRefused):
    """The one pid on `port`, refused unless every settings.db it holds open is inside `data`."""
    pid = port_listener(port, refused)
    held = held_settings(pid, refused)
    if not held:
        raise refused(f"pid {pid} on webdriver port {port} holds no settings.db open")
    for db in held:
        if os.path.realpath(os.path.dirname(db)) != data:
            raise refused(f"pid {pid} on webdriver port {port} holds {db}, outside {data}")
    return pid


def _end_session(wd, port):
    try:
        wd.close()
    except LaneError as e:
        print(f"lanes: WARN could not end WebDriver session {wd.sid} on port {port}: {e}",
              file=sys.stderr)


def recorded_app(job, root, pid):
    """True if `pid` is the app `lanes.py app <job>` launched and recorded, still running as
    recorded."""
    return any(rec.get("role") == "app" and rec.get("pid") == pid
               and lanetest.identity(pid) == (rec.get("start"), rec.get("comm"))
               for rec in lanetest.records(lanetest.testdir(job, root)))


def lane_identities(job, root, pid, refused=None):
    """The identifiers the job's desktop on `pid` may answer with, its own slot's first. The shared
    build is compiled under one identity for every lane, so it names the job only through the
    process: it is taken from the app `lanes.py app <job>` recorded, never from any other process.
    A lane whose test dir holds no slot never built an app, and is refused."""
    ident = lane_identity(job, root)
    if ident is None:
        raise (refused or DeclareRefused)(
            f"no lane test app was built for {job}: its test dir holds no slot. Run "
            f"`lanes.py app {job}` first")
    if recorded_app(job, root, pid):
        return (ident, SHARED_IDENTITY["identifier"])
    return (ident,)


def lane_session(port, accepted, refused=DeclareRefused):
    """An open WebDriver session on the app at `port`, refused (and ended) unless the app says it
    is one of `accepted`, the first being the lane's own identifier. The caller ends it."""
    wd = WebDriver(port)
    try:
        wd.open()
    except LaneError as e:
        raise refused(f"no WebDriver session on port {port}: {e}") from None
    try:
        said = wd.invoke("plugin:app|identifier")
    except LaneError:
        said = None
    if said not in accepted:
        _end_session(wd, port)
        shown = said if isinstance(said, str) and said else "unknown"
        hint = (" (the shared build is taken only from the app `lanes.py app` launched and "
                "recorded for this job)" if said == SHARED_IDENTITY["identifier"] else "")
        raise refused(f"the desktop on webdriver port {port} says it is '{shown}', "
                      f"not the lane test app {accepted[0]}{hint}")
    return wd


def declare(checkout, job, name, port, root=None):
    """Put the shipped list `name` of `checkout` (`lane_checkout`) on `job`'s running lane test
    desktop (module docstring).

    Returns {"identifier", "pid", "data", "seed", "commands"}. Nothing is asked of the app until
    the process on the port is shown to hold only this lane's settings.db.
    """
    try:
        lanetest.check_job(job)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        raise DeclareRefused(str(e)) from None
    seed, want = shipped_list(checkout, name)
    root = reap._root(root)
    data = _lane_data(job, root)
    pid = lane_listener(port, data)
    accepted = lane_identities(job, root, pid)
    ident = accepted[0]
    wd = lane_session(port, accepted)
    try:
        view = wd.invoke("remote_link_settings_show")
        if not isinstance(view, dict) or view.get("fullAppCommands") != want:
            raise LaneError(f"the desktop's whole-app list is not {seed}; rebuild the app from "
                            f"{checkout}")
        base = view.get("settings") or view.get("shipped")
        if not isinstance(base, dict):
            raise LaneError(f"the desktop shows no phone link row to keep: {view!r}")
        settings = {**base, "commands": want}
        saved = wd.invoke("remote_link_settings_save", {"settings": settings})
        row = saved.get("settings") if isinstance(saved, dict) else None
        if not isinstance(row, dict) or row.get("commands") != want \
                or [row.get("enabled"), row.get("listen")] != [settings.get("enabled"),
                                                               settings.get("listen")]:
            raise LaneError(f"the save did not hold the list: {saved!r}")
        if view.get("listening") is True and saved.get("listening") is not True:
            raise LaneError(f"the list was saved but the phone link stopped listening: {saved!r}")
    finally:
        _end_session(wd, port)
    return {"identifier": ident, "pid": pid, "data": data, "seed": seed, "commands": want}


# ------------------------------------------------------------------ self-pairing

# The phone app the simulator runs, and the labels it shows on the way to a terminal. "More" is a
# fold bar: what a screen reader, and so idb, meets there is its one button, "Show more".
PAIR_LABELS = ("Show more", "No camera? Paste the pairing link")
PAIR_OPTIONAL = "Continue"
PAIR_BUTTON = "Pair"
UNLOCK_BUTTON = "Unlock"
# The simulator answers the Face ID prompt with these notifications: enrolled, then a match.
FACEID_ENROLLED = "com.apple.BiometricKit.enrollmentChanged"
FACEID_MATCH = "com.apple.BiometricKit_Sim.pearl.match"
# How long a label, a pair request or an enrolment may take to appear. Bounded: a step that never
# happens is a failure, never a wait.
PAIR_WAIT_S = 90
# How long `describe-all` may keep saying the display is not settled before `find` fails loud.
# idb_companion 1.7.6 itself waits about 5 s before a failing read returns (measured 5.4-5.6 s
# on an iPhone Duo), so this holds two such reads plus margin; the reproduced window cleared on
# the very next read every time. A display that is still not settled after it is broken, not slow.
SETTLE_WAIT_S = 20
# The gap between two reads: a failing read already waited about 5 s inside idb, and a good one
# after a launch can show a 0-width frame for about 1 s, so a short gap finds the frame soon after
# it is drawn without spinning on a read that fails at once.
SETTLE_POLL_S = 0.5
# What idb says while a simulator's display is still being set up: after a launch, or after an
# iPhone Duo's hinge moves. Any other failure is real and is never retried.
SETTLE_ERRORS = ("still changing", "no active integrated display",
                 "named no frontmost application")
# idb refuses a point outside the display it reads; met inside describe-all's frame, it means that
# frame is wrong (a Duo reports its portrait size for a landscape display, or the cover's size
# while its inner display is lit).
OUT_OF_BOUNDS = "outside the display's point bounds"
# An iPhone Duo draws on its cover display (1) while closed and its inner display (3) once open;
# which display an unnamed `simctl io screenshot` captures has been seen both black and lit on an
# open Duo, so the lit one is named.
DUO_TYPE = "com.apple.CoreSimulator.SimDeviceType.iPhone-Duo"
DUO_COVER_DISPLAY, DUO_INNER_DISPLAY = 1, 3
PHONE_CMD_TIMEOUT_S = 60
# idb's describe-all cannot see WKWebView content; describe-point can, so the centre column is
# walked at this step for an exact label, which survives a layout change fixed coordinates do not.
LABEL_STEP_PX = 12
# `tap` reads web content off a walk of the whole frame instead, since a control may sit anywhere:
# a point every GRID_STEP_X_PX across, half Apple's 44-point minimum hit target, so a control that
# wide is met at least twice; and every LABEL_STEP_PX down, as the centre column steps, since a
# line of text is shorter than that target. GRID_WORKERS describe-points run at once.
# A previously met frame can contain a different element at any later grid point.
GRID_STEP_X_PX = 22
GRID_WORKERS = 8
# The prompt needs a moment after Unlock before a match answers it; the terminal one to attach.
UNLOCK_SETTLE_S = 2
SHOT_SETTLE_S = 6
REDACTED = "<pairing link>"


class PairRefused(LaneError):
    """The desktop or the simulator is not provably this job's; nothing was done."""


def lane_sim(job, root, udid=None, refused=PairRefused, runner=None):
    """The booted simulator `lanes.py sim <job>` minted: named `cas-sim-<job>-<pid>` where pid is a
    keeper recorded in the job's test dir that still runs as recorded. Any other device, the
    developer's own above all, is refused, named or not."""
    import devices
    # Legacy device records keep their recorded-keeper contract until explicit queue migration.
    with queue_state(root) as state:
        accounted = "simulators" in state
    keepers = set()
    for rec in lanetest.records(lanetest.testdir(job, root)):
        pid = rec.get("pid")
        if rec.get("role") == "keeper" and isinstance(pid, int) and not isinstance(pid, bool) \
                and lanetest.identity(pid) == (rec.get("start"), rec.get("comm")):
            keepers.add(pid)
    try:
        listed = devices.list_devices(runner)
    except devices.DeviceError as e:
        raise refused(f"cannot list simulators ({e})") from None

    def why_not(d):
        parsed = devices.parse_sim(d["name"])
        if parsed is None or parsed[0] != job:
            return f"it is named {d['name']!r}, not {devices.SIM_PREFIX}{job}-<pid>"
        if parsed[1] not in keepers:
            return f"its owner pid {parsed[1]} is no live keeper `lanes.py sim {job}` recorded"
        if d["state"] != "Booted":
            return f"it is {d['state'] or 'in no state'}, not booted"
        if accounted and not sim_owned(job, d, root):
            return "its UDID has no minted simulator ownership record"
        return None
    if udid is not None:
        named = [d for d in listed if d["udid"] == udid]
        if not named:
            raise refused(f"no simulator has udid {udid}")
        why = why_not(named[0])
        if why:
            raise refused(f"simulator {udid} is not {job}'s: {why}")
        return named[0]
    mine = [d for d in listed if why_not(d) is None]
    if not mine:
        raise refused(f"no booted simulator `lanes.py sim {job}` minted: run "
                      f"`lanes.py sim {job} --app <phone .app> --bundle-id <id>` first")
    if len(mine) > 1:
        raise refused(f"{len(mine)} booted simulators of {job} ("
                      + ", ".join(d["udid"] for d in mine) + "): name one with --udid")
    return mine[0]


def _point_bounds(refusal):
    """(width, height) an idb refusal names, as in "outside the display's point bounds (951.0 x
    669.0)", or None when it names none."""
    m = re.search(re.escape(OUT_OF_BOUNDS) + r" \(\s*([\d.]+)\s*x\s*([\d.]+)\s*\)", refusal)
    if not m:
        return None
    try:
        w, h = int(float(m.group(1))), int(float(m.group(2)))
    except ValueError:
        return None
    return (w, h) if w > 0 and h > 0 else None


def _centre(el):
    """The middle of an element's frame, as idb taps it."""
    f = el.get("frame") or {}
    return (int(f["x"] + f["width"] / 2), int(f["y"] + f["height"] / 2))


def _holds(listed, met):
    """Whether a listed element holds a hit of the same label and kind.

    Frames can differ, but a same-label child of another kind is a distinct element.
    """
    box = _box(listed)
    if box is None or listed.get("AXLabel") != met.get("AXLabel") or not met.get("frame"):
        return False
    kind = listed.get("type") or listed.get("role") or listed.get("role_description")
    return bool(kind and _is_role(met, kind)) and _inside(_centre(met), box)


def _inside(point, box):
    return box[0] <= point[0] < box[2] and box[1] <= point[1] < box[3]


# What idb's type, AX role or role description reads for a web view, lower case.
WEB_VIEW_KINDS = frozenset({"webview", "web view", "axwebarea", "web area"})


def _is_web_view(el):
    """Whether idb names `el` a web view: the container web content is drawn in."""
    return any(str(el.get(k) or "").strip().lower() in WEB_VIEW_KINDS
               for k in ("type", "role", "role_description"))


def _box(el):
    """(x0, y0, x1, y1) of an element's frame, or None when it has no area."""
    f = el.get("frame") or {}
    try:
        x, y, w, h = (float(f[k]) for k in ("x", "y", "width", "height"))
    except (KeyError, TypeError, ValueError):
        return None
    return (x, y, x + w, y + h) if w > 0 and h > 0 else None


def _frame_key(el):
    f = el.get("frame") or {}
    return tuple(round(float(f.get(k) or 0), 1) for k in ("x", "y", "width", "height"))


def _is_role(el, role):
    """`role` names the element's kind as idb gives it: its type ("Button"), its AX role
    ("AXButton") or its role description ("button"), in any case."""
    want = role.strip().lower()
    return any(want == str(el.get(k) or "").strip().lower()
               for k in ("type", "role", "role_description"))


def _described(el):
    f = el.get("frame") or {}
    kind = el.get("type") or el.get("role") or "?"
    return (f"'{el.get('AXLabel')}' {kind} at "
            + ",".join(f"{float(f.get(k) or 0):g}" for k in ("x", "y"))
            + f" {float(f.get('width') or 0):g}x{float(f.get('height') or 0):g}"
            + (f" ({el['source']})" if el.get("source") else ""))


def _redact(text, link):
    """`text` with the pairing link, and each value in its fragment, replaced."""
    secrets = [link] + [v for kv in link.partition("#")[2].split("&")
                        for v in [kv.partition("=")[2]] if len(v) >= 6]
    for s in sorted(secrets, key=len, reverse=True):
        text = text.replace(s, REDACTED)
    return text


class Phone:
    """idb and simctl on ONE simulator: every call names its udid."""

    def __init__(self, udid, sleep=time.sleep, clock=time.monotonic, say=None):
        self.udid, self.sleep, self.clock = udid, sleep, clock
        self.say = say or (lambda msg: print(f"lanes: {msg}", file=sys.stderr))
        # What the last `find` walked, for a wait that ends without its label to name it.
        self.last_walk = None
        self.last_seen = []

    def _run(self, argv, shown=None):
        """stdout of `argv`; a failure raises naming `shown` (default argv), never the argv."""
        shown = shown or " ".join(argv)
        try:
            p = subprocess.run(argv, capture_output=True, text=True, timeout=PHONE_CMD_TIMEOUT_S)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise LaneError(f"`{shown}` could not run ({e})") from None
        if p.returncode:
            raise LaneError(f"`{shown}` failed (exit {p.returncode}): "
                            f"{(p.stderr or p.stdout).strip()[-500:]}")
        return p.stdout

    def idb(self, *args):
        return self._run(["idb", "ui", args[0], "--udid", self.udid, *args[1:]])

    def simctl(self, *args):
        return self._run(["xcrun", "simctl", args[0], self.udid, *args[1:]])

    def describe_all(self):
        """describe-all's list, the screen first, read again while idb says the display is still
        settling or the screen's frame is empty, within SETTLE_WAIT_S; then fails loud."""
        start = self.clock()
        reads, why = 0, None
        while True:
            reads += 1
            try:
                out = self.idb("describe-all")
            except LaneError as e:
                if not any(s in str(e) for s in SETTLE_ERRORS):
                    raise
                why = str(e)
            else:
                try:
                    listed = json.loads(out)
                    frame = listed[0]["frame"]
                    w, h = int(frame["width"]), int(frame["height"])
                except (ValueError, LookupError, TypeError) as e:
                    raise LaneError(f"idb describe-all on {self.udid} gave no screen frame "
                                    f"({e})") from None
                if w > 0 and h > 0:
                    if reads > 1:
                        self.say(f"{self.udid}'s display settled after {reads - 1} retried "
                                 f"read(s), {self.clock() - start:.1f}s; the last said: {why}")
                    return listed
                why = f"describe-all exited 0 with a {w}x{h} frame"
            if self.clock() - start >= SETTLE_WAIT_S:
                raise LaneError(f"the display of {self.udid} did not settle within "
                                f"{SETTLE_WAIT_S}s ({reads} reads); the last said: {why}")
            self.sleep(SETTLE_POLL_S)

    def frame(self, listed=None):
        """(width, height) of the screen describe-all reports (`describe_all`)."""
        frame = (listed or self.describe_all())[0]["frame"]
        return int(frame["width"]), int(frame["height"])

    def find(self, label, expected=False):
        """(x, y) of the element labelled exactly `label`, or None, which is said unless the
        caller `expected` it."""
        for el in self._column():
            if el.get("AXLabel") == label:
                return _centre(el)
        if not expected:
            self.say(f"'{label}' is not on {self.udid}: walked {self.last_walk}")
        return None

    def matches(self, label, role=None):
        """Every element labelled exactly `label`, and of `role` when it is named, that
        describe-all lists or the whole frame's walk (`_grid`) meets. One element both meet is
        one match. describe-all reads only the frontmost app's native views and never web
        content; the walk's hit test meets whatever is drawn, web content anywhere (the iPad's
        Sidebar is at the left of its bottom rail) and also native views describe-all left out,
        as the Home screen's icons are while SpringBoard takes the front. So an element is "web"
        only when the walk alone meets it inside a web view (`_is_web_view`) that describe-all
        lists or the walk meets; every other element is "native"."""
        listed = self.describe_all()
        native = [el for el in listed[1:] if isinstance(el, dict) and el.get("AXLabel")]
        walked = self._grid(listed)
        views = [b for el in [*listed[1:], *walked] if isinstance(el, dict) and _is_web_view(el)
                 for b in [_box(el)] if b]
        found, seen = {}, set()
        for el in [*native, *walked]:
            if not isinstance(el, dict) or not el.get("AXLabel"):
                continue
            seen.add(str(el["AXLabel"]))
            if el in native:
                source = "native"
            elif any(_holds(n, el) for n in native):
                # describe-point meets iOS views too: this is a listed element, met again.
                continue
            elif el.get("frame") and any(_inside(_centre(el), b) for b in views):
                source = "web"
            else:
                source = "native"
            if el["AXLabel"] == label and (role is None or _is_role(el, role)):
                kind = tuple(str(el.get(k) or "").strip().lower()
                             for k in ("type", "role", "role_description"))
                found.setdefault((_frame_key(el), kind), {**el, "source": source})
        # For a refusal to name what is there instead.
        self.last_seen = sorted(seen)
        return list(found.values())

    def _column(self, listed=None):
        """Each element describe-point names down the screen's centre column, every
        LABEL_STEP_PX, the frame corrected once when idb proves it wrong; once walked whole,
        `last_walk` says what was walked."""
        w, h = self.frame(listed)
        wrong = None
        while True:
            x, refused = w // 2, None
            for y in range(0, h, LABEL_STEP_PX):
                try:
                    el = json.loads(self.idb("describe-point", str(x), str(y)))
                except LaneError as e:
                    if OUT_OF_BOUNDS in str(e):
                        refused = str(e)
                        break
                    continue
                except ValueError:
                    continue
                if isinstance(el, dict):
                    yield el
            if refused is None:
                break
            bounds = _point_bounds(refused)
            if wrong is not None or (bounds or (h, w)) == (w, h):
                raise LaneError(f"idb refused a point inside the frame it gave for {self.udid} "
                                f"({w}x{h}" + (f", corrected from {wrong}" if wrong else "")
                                + f"), and no other frame fits: {refused}")
            wrong = f"{w}x{h}"
            w, h = bounds or (h, w)
            self.say(f"describe-all's frame {wrong} for {self.udid} is wrong: idb's display is "
                     f"{w}x{h} (" + ("the bounds its refusal names" if bounds
                                     else "swapped, as its refusal names none") + ")")
        self.last_walk = (f"frame {w}x{h}" + (f" (corrected from {wrong})" if wrong else "")
                          + f", {len(range(0, h, LABEL_STEP_PX))} points down x={w // 2} every "
                          f"{LABEL_STEP_PX}px")

    def _point(self, x, y):
        """What describe-point names at (x, y): the element, None for nothing there, or the
        refusal's text when idb says the point is outside its display."""
        try:
            el = json.loads(self.idb("describe-point", str(x), str(y)))
        except LaneError as e:
            return str(e) if OUT_OF_BOUNDS in str(e) else None
        except ValueError:
            return None
        return el if isinstance(el, dict) else None

    def _grid(self, listed=None):
        """Each element describe-point names at a point every GRID_STEP_X_PX across and
        LABEL_STEP_PX down the whole frame, read GRID_WORKERS at a time, row by row.
        Every grid point matters: even a small frame can contain a different child element.
        The frame is corrected once when idb proves it wrong, as `_column` does.
        Once walked, `last_walk` says the frame, the step and how many points were read."""
        w, h = self.frame(listed)
        wrong = None
        while True:
            met, refused, read = [], None, 0
            with concurrent.futures.ThreadPoolExecutor(GRID_WORKERS) as pool:
                for y in range(0, h, LABEL_STEP_PX):
                    row = range(0, w, GRID_STEP_X_PX)
                    got = list(pool.map(lambda x, y=y: self._point(x, y), row))
                    read += len(row)
                    refused = next((g for g in got if isinstance(g, str)), None)
                    if refused is not None:
                        break
                    for el in got:
                        if el is None:
                            continue
                        met.append(el)
            if refused is None:
                break
            bounds = _point_bounds(refused)
            if wrong is not None or (bounds or (h, w)) == (w, h):
                raise LaneError(f"idb refused a point inside the frame it gave for {self.udid} "
                                f"({w}x{h}" + (f", corrected from {wrong}" if wrong else "")
                                + f"), and no other frame fits: {refused}")
            wrong = f"{w}x{h}"
            w, h = bounds or (h, w)
            self.say(f"describe-all's frame {wrong} for {self.udid} is wrong: idb's display is "
                     f"{w}x{h} (" + ("the bounds its refusal names" if bounds
                                     else "swapped, as its refusal names none") + ")")
        self.last_walk = (f"frame {w}x{h}" + (f" (corrected from {wrong})" if wrong else "")
                          + f", every {GRID_STEP_X_PX}px across and {LABEL_STEP_PX}px down: "
                          f"{read} points read")
        return met

    def hinge(self):
        """An iPhone Duo's fold angle, 0 closed to 180 flat."""
        out = self._run(["idb", "hinge", "--udid", self.udid, "--json"])
        try:
            return float(json.loads(out)["angle"])
        except (ValueError, LookupError, TypeError) as e:
            raise LaneError(f"idb hinge on {self.udid} gave no angle ({e}): {out.strip()!r}") \
                from None

    def screenshot(self, path, device_type):
        """Capture the lit display to `path`; returns how it was chosen, or None for a phone with
        one display."""
        if device_type != DUO_TYPE:
            self.simctl("io", "screenshot", path)
            return None
        angle = self.hinge()
        display = DUO_COVER_DISPLAY if angle == 0 else DUO_INNER_DISPLAY
        self.simctl("io", "screenshot", f"--display={display}", path)
        return f"display {display}, hinge {angle:g}"

    def tap(self, at):
        self.idb("tap", str(at[0]), str(at[1]))

    def wait_tap(self, label):
        # Each miss is said: a label that is late (a launch) reads differently from one that is
        # hidden for good (the lock screen), and only the lines show which.
        deadline = self.clock() + PAIR_WAIT_S
        while True:
            at = self.find(label)
            if at is not None:
                return self.tap(at)
            if self.clock() >= deadline:
                raise LaneError(f"'{label}' never appeared on {self.udid} within {PAIR_WAIT_S}s "
                                f"(last walked {self.last_walk})")
            self.sleep(1)

    def text(self, secret):
        """Type `secret` into the focused field; its argv is never shown."""
        self._run(["idb", "ui", "text", "--udid", self.udid, secret],
                  shown=f"idb ui text --udid {self.udid} {REDACTED}")

    def notify(self, flag, name, *value):
        self.simctl("spawn", "notifyutil", flag, name, *value)


def _poll(what, fetch, done, sleep=time.sleep, clock=time.monotonic):
    """`fetch()` until `done(value)` holds, within PAIR_WAIT_S; returns that value."""
    deadline = clock() + PAIR_WAIT_S
    while True:
        value = fetch()
        if done(value):
            return value
        if clock() >= deadline:
            raise LaneError(f"{what} within {PAIR_WAIT_S}s")
        sleep(1)


def _device_ids(view):
    return {d.get("id") for d in (view.get("devices") or []) if isinstance(d, dict)}


def _unlock_at(wd, phone, new_ids, sleep=time.sleep, clock=time.monotonic):
    """Where the phone's Unlock button is, or None when a phone in `new_ids` is already on the
    link. The app asks for its unlock once a launch, so a phone paired again in a launch that was
    unlocked draws no Unlock and dials at once; waiting for the button would fail a pairing that
    worked. Bounded by PAIR_WAIT_S: neither is a failure, never a wait."""
    deadline = clock() + PAIR_WAIT_S
    while True:
        live = wd.invoke("remote_connections")
        if not isinstance(live, list):
            raise LaneError(f"remote_connections answered {live!r}, not a list")
        if any(isinstance(c, dict) and c.get("deviceId") in new_ids for c in live):
            return None
        # No Unlock is expected while the phone may already be dialling; the timeout names it.
        at = phone.find(UNLOCK_BUTTON, expected=True)
        if at is not None:
            return at
        if clock() >= deadline:
            raise LaneError(f"the paired phone neither showed '{UNLOCK_BUTTON}' nor connected "
                            f"within {PAIR_WAIT_S}s (last walked {phone.last_walk})")
        sleep(1)


class TapRefused(LaneError):
    """Nothing was tapped: the simulator is not provably the job's, or the label names no one
    element."""


def tap(job, label, role=None, udid=None, root=None, out=_say, source=None):
    """Tap the one element labelled exactly `label` (of `role`, and from `source`, when named)
    on `job`'s lane simulator, at its centre, and say what was tapped. `source` is "web", what
    only the walk meets inside a web view, or "native", every other element (`Phone.matches`).
    Zero or several matches tap nothing: a tap is verifiable only when its target is one named
    element."""
    try:
        lanetest.check_job(job)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        raise TapRefused(str(e)) from None
    root = reap._root(root)
    sim = lane_sim(job, root, udid, refused=TapRefused)
    phone = Phone(sim["udid"])
    every = phone.matches(label, role)
    got = [el for el in every if source is None or el["source"] == source]
    which = (f"'{label}'" + (f" of role {role}" if role else "")
             + (f" from source {source}" if source else ""))
    if not got and every:
        raise TapRefused(f"no element {which} on {sim['udid']}; the other source has "
                         + "; ".join(_described(el) for el in every))
    if not got:
        raise TapRefused(f"no element {which} on {sim['udid']}: describe-all and the walk "
                         f"({phone.last_walk}) saw " + (", ".join(repr(s) for s in phone.last_seen)
                                                        or "no labelled element"))
    if len(got) > 1:
        hints = ([] if role else ["--role"]) + (
            ["--source native|web"] if source is None and len({el["source"] for el in got}) > 1
            else [])
        raise TapRefused(f"{len(got)} elements match {which} on {sim['udid']}: "
                         + "; ".join(_described(el) for el in got)
                         + (f"; name one with {' or '.join(hints)}" if hints else ""))
    at = _centre(got[0])
    phone.tap(at)
    out(f"tapped {_described(got[0])} at ({at[0]}, {at[1]}) on {sim['udid']} ({sim['name']}); "
        f"walked {phone.last_walk}")
    return {"udid": sim["udid"], "at": at, "element": got[0]}


class MemoryWatchRefused(LaneError):
    """Nothing was started or watched, or what was started is ended again, and the words say so."""


# Roles a release, an owner watch or a simulator verb reads from a job's records: a child recorded
# under one would change what they do.
RESERVED_ROLES = ("app", "owner", "keeper", "parker", "frontend", "viewer")


def _start_recorded(job, command, role, root):
    """The started command's Popen, recorded unless it already ended. A child it cannot record is
    ended by that Popen: a release finds what it ends by record, so it would outlive everyone."""
    proc = lanetest.start(job, list(command), role, root)
    try:
        lanetest.record(job, proc.pid, role, root)
    except (lanetest.LaneTestError, reap.ReapError, OSError) as e:
        if proc.poll() is not None:
            return proc
        proc.terminate()
        try:
            code = proc.wait(timeout=lanetest.TERM_GRACE_S)
        except subprocess.TimeoutExpired:
            proc.kill()
            code = proc.wait(timeout=lanetest.TERM_GRACE_S)
        if code >= 0:
            return proc  # It ended by itself, before that signal could reach it.
        raise MemoryWatchRefused(f"its command started and was ended again, since it could not be "
                                 f"recorded: {e}") from None
    return proc


def memory_watch(job, pid=None, role=None, command=(), root=None):
    """Hold one process of `job` to the declared memory limit (module docstring). Returns its exit:
    the command's own when this started it, 0 for a --pid that ended, focus.MEMORY_STOPPED_EXIT when
    stopped."""
    if pid is None and not (role and command):
        raise MemoryWatchRefused("name a recorded --pid, or start one with --role R -- <argv>")
    if pid is not None and (role or command):
        raise MemoryWatchRefused("--pid watches what is recorded: it takes no --role or command")
    if role and not lanetest.valid_job(role):
        raise MemoryWatchRefused(f"--role {role!r} names its log file: lowercase [a-z0-9] words")
    if role in RESERVED_ROLES:
        raise MemoryWatchRefused(f"--role {role!r} is a name the lane tools read from a job's "
                                 f"records; take another. Reserved: {', '.join(RESERVED_ROLES)}")
    child = None
    try:
        lanetest.check_job(job)
        root = reap._root(root)
        # A limit that cannot be read refuses before anything starts: it would watch nothing.
        lanetest.run_guards(root)
        if role:
            child = _start_recorded(job, command, role, root)
            pid = child.pid
        path = lanetest.testdir(job, root)
        recs = [r for r in lanetest.records(path) if r.get("pid") == pid]
        now = lanetest.identity(pid)
    except (lanetest.LaneTestError, reap.ReapError, OSError) as e:
        raise MemoryWatchRefused(str(e)) from None
    if child is not None and (now is None or child.poll() is not None):
        code = focus.exit_as_a_shell_says(child.wait(timeout=lanetest.PS_TIMEOUT_S))
        print(f"memory-watch {job}: pid {pid} ({role}) ended before any watch, exit {code}",
              flush=True)
        return code
    if not recs:
        raise MemoryWatchRefused(f"pid {pid} is not recorded under {job}; start it with "
                                 f"`lanes.py memory-watch {job} --role R -- <argv>`")
    rec = recs[-1]
    if rec.get("role") == "app":
        raise MemoryWatchRefused(f"pid {pid} is {job}'s app, which its owner watch already holds "
                                 "to the limit")
    recorded = (rec.get("start"), rec.get("comm"))
    # A child's Popen holds its pid, so only a --pid can have become another process; a child that
    # re-executed since its record is found moved by the watch's first look (`watch_recorded`).
    if child is None and now != recorded:
        raise MemoryWatchRefused(f"pid {pid} is not the process recorded under {job}: now {now}, "
                                 f"recorded {recorded}")
    print(f"memory-watch {job}: holding pid {pid} ({rec.get('role')}) to the declared limit, by "
          "that pid's footprint alone", flush=True)
    return focus.watch_recorded(pid, recorded, rec.get("role"), job, root, child=child)


class ClickRefused(LaneError):
    """Nothing was clicked: the desktop is not provably the job's own lane test app on the port
    its launch minted, or the selector names no one element a click there would reach."""


# The elements `selector` matches that have a box, kept to those whose words are `words` when
# given; for exactly one, scrolled into view as a WebDriver click scrolls it, its centre, the
# pixel ratio, and whether the element there is it or inside it.
CLICK_FIND = """
const sel = arguments[0], words = arguments[1];
let all;
try { all = [...document.querySelectorAll(sel)]; } catch (e) { return { error: String(e) }; }
const box = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
const shown = all.filter(box);
const named = shown.filter((e) => words === null || (e.textContent || "").trim() === words);
const say = (e) => {
  const r = e.getBoundingClientRect();
  return { tag: e.tagName.toLowerCase(), label: e.getAttribute("aria-label"),
           text: (e.textContent || "").trim().slice(0, 60),
           x: r.left + r.width / 2, y: r.top + r.height / 2 };
};
const out = { matched: all.length, shown: shown.length };
if (named.length !== 1) return { ...out, found: named.map(say) };
named[0].scrollIntoView({ block: "center", inline: "center" });
const at = say(named[0]);
const hit = document.elementFromPoint(at.x, at.y);
return { ...out, found: [at], dpr: window.devicePixelRatio,
         on: hit !== null && named[0].contains(hit), hit: hit ? say(hit) : null };
"""
# The event `src-tauri/src/wdio_native.rs` listens for: AppKit's own mouse, which a page event is
# not. A press-driven control (a Radix menu trigger) never sees a WebDriver click.
NATIVE_INPUT_EVENT = "wdio-native-input"
# How long AppKit's report of one mouse step may take: the app writes it on its main thread.
NATIVE_WAIT_S = 20
CLICK_REPORT = "click-report.json"


def _said(el):
    words = el.get("label") or el.get("text") or ""
    return f"<{el.get('tag')}>" + (f" '{words}'" if words else "")


def lane_app_port(job, root, refused=ClickRefused):
    """(pid, port) of the one app `lanes.py app <job> --wdio` launched and recorded with the port
    it minted, still running as recorded. None, or several, is refused."""
    path = lanetest.testdir(job, root)
    live = [r for r in lanetest.records(path)
            if r.get("role") == "app" and isinstance(r.get("port"), int)
            and lanetest.identity(r.get("pid")) == (r.get("start"), r.get("comm"))]
    if not live:
        raise refused(f"no app of {job} recorded with a WebDriver port runs: start it with "
                      f"`lanes.py app {job} --wdio`")
    if len(live) > 1:
        raise refused(f"{len(live)} apps of {job} run with a WebDriver port: "
                      + ", ".join(f"pid {r['pid']} port {r['port']}" for r in live))
    return live[0]["pid"], live[0]["port"]


def _native_mouse(wd, report, phase, at, dpr, sleep=time.sleep, clock=time.monotonic):
    """One primary-button step through AppKit (`wdio_native.rs`), waited on until its report."""
    with contextlib.suppress(FileNotFoundError):
        os.remove(report)
    wd.invoke("plugin:event|emit", {"event": NATIVE_INPUT_EVENT, "payload": {
        "input": {"kind": "left_mouse", "phase": phase, "x": at[0], "y": at[1],
                  "device_pixel_ratio": dpr},
        "report": report}})
    deadline = clock() + NATIVE_WAIT_S
    while not os.path.exists(report):
        if clock() >= deadline:
            raise LaneError(f"AppKit wrote no report for the mouse {phase} within "
                            f"{NATIVE_WAIT_S}s: is this a `--wdio` build?")
        sleep(0.1)
    with open(report, encoding="utf-8") as fh:
        try:
            answer = json.load(fh)
        except ValueError as e:
            raise LaneError(f"AppKit's report for the mouse {phase} is not JSON ({e})") from None
    os.remove(report)
    if isinstance(answer, dict) and answer.get("error"):
        raise LaneError(f"AppKit refused the mouse {phase}: {answer['error']}")


def click(job, selector, words=None, port=None, root=None, out=_say):
    """Click the one element `selector` matches (whose words are `words`, when given) in `job`'s
    own lane test app, by AppKit's own mouse at its centre, and say what was clicked on which
    app. The app is the one `lanes.py app <job> --wdio` launched and recorded with the WebDriver
    port it minted; `port`, when given, must be that port. Nothing is clicked until the process
    on the port is that recorded app, holding only this lane's settings.db and answering with
    the lane's identity; zero or several matches, or a match something else covers, click
    nothing."""
    try:
        lanetest.check_job(job)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        raise ClickRefused(str(e)) from None
    root = reap._root(root)
    data = _lane_data(job, root, ClickRefused)
    pid, minted = lane_app_port(job, root)
    if port is not None and port != minted:
        raise ClickRefused(f"port {port} is not the WebDriver port `lanes.py app {job}` minted "
                           f"for its app (pid {pid} serves {minted})")
    listener = lane_listener(minted, data, ClickRefused)
    if listener != pid:
        raise ClickRefused(f"pid {listener} listens on port {minted}, not the recorded app, pid "
                           f"{pid}")
    accepted = lane_identities(job, root, pid, ClickRefused)
    wd = lane_session(minted, accepted, ClickRefused)
    try:
        got = wd.call("POST", f"/session/{wd.sid}/execute/sync",
                      {"script": CLICK_FIND, "args": [selector, words]})
        if not isinstance(got, dict) or got.get("error"):
            raise ClickRefused(f"selector {selector!r}: "
                               f"{got.get('error') if isinstance(got, dict) else got!r}")
        which = f"{selector!r}" + (f" with words {words!r}" if words is not None else "")
        found = got.get("found") or []
        if not found:
            raise ClickRefused(f"no shown element matches {which}: {got.get('matched')} "
                               f"matched, {got.get('shown')} with a box")
        if len(found) > 1:
            raise ClickRefused(f"{len(found)} shown elements match {which}: "
                               + "; ".join(_said(el) for el in found)
                               + ("" if words is not None else "; name one with --words"))
        el = found[0]
        if not got.get("on"):
            hit = got.get("hit")
            raise ClickRefused(f"{_said(el)} is covered at its centre by "
                               + (_said(hit) if hit else "nothing the page draws"))
        at = (el["x"], el["y"])
        report = os.path.join(lanetest.testdir(job, root), CLICK_REPORT)
        for phase in ("down", "up"):
            _native_mouse(wd, report, phase, at, got["dpr"])
    finally:
        _end_session(wd, minted)
    out(f"clicked {_said(el)} ({which}) at ({at[0]:.0f}, {at[1]:.0f}) on {accepted[0]} "
        f"(pid {pid}, port {minted}, {data})")
    return {"pid": pid, "port": minted, "identifier": accepted[0], "element": el, "at": at}


def pair(checkout, job, port, declare_list=None, udid=None, shot=None, root=None, out=_say,
         sleep=time.sleep):
    """Pair `job`'s lane simulator to `job`'s lane test desktop (module docstring), then, with
    `declare_list`, run `declare` on it with `checkout`'s list. Returns {"udid", "pid",
    "link_port", "declared"}."""
    try:
        lanetest.check_job(job)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        raise PairRefused(str(e)) from None
    if declare_list is not None:
        try:
            shipped_list(checkout, declare_list)
        except DeclareRefused as e:
            raise PairRefused(str(e)) from None
    root = reap._root(root)
    data = _lane_data(job, root, PairRefused)
    sim = lane_sim(job, root, udid)
    pid = lane_listener(port, data, PairRefused)
    accepted = lane_identities(job, root, pid, PairRefused)
    ident = accepted[0]
    declared = None
    wd = lane_session(port, accepted, PairRefused)
    out(f"ok desktop {ident} (pid {pid}, {data}); simulator {sim['udid']} ({sim['name']})")
    phone = Phone(sim["udid"], sleep=sleep)
    link = None
    # Whether the desktop was told a code is shown and not yet told it stopped: left set, it
    # listens on the pairing networks for as long as the app runs.
    offered = False
    prior_offering = False
    prior = None
    changed = False
    try:
        view = wd.invoke("remote_link_settings_show")
        prior = view.get("settings") if isinstance(view, dict) else None
        if not isinstance(prior, dict) or view.get("unreadable"):
            raise PairRefused(
                "a restorable phone-link declaration is required; create it with "
                f"python3 -B {checkout}/.claude/tools/lanes.py declare {job} full-app "
                f"--port {port} --lane {checkout}")
        window_label = wd.window_label()
        # Opening the paste form proves pairing is available before any desktop write.
        for label in PAIR_LABELS:
            phone.wait_tap(label)
        if declare_list is not None:
            changed = True
            declared = declare(checkout, job, declare_list, port, root)
            out(f"declared {declare_list} on {declared['identifier']}: "
                f"{len(declared['commands'])} commands")
        base = {**prior, **({"commands": declared["commands"]} if declared else {})}
        link_port = _free_port()
        listen = f"127.0.0.1:{link_port}"
        changed = True
        saved = wd.invoke("remote_link_settings_save",
                          {"settings": {**base, "enabled": True, "listen": listen}})
        row = saved.get("settings") if isinstance(saved, dict) else None
        if not isinstance(row, dict) or [row.get("enabled"), row.get("listen")] != [True, listen] \
                or saved.get("listening") is not True:
            raise LaneError(f"the phone link was saved but is not listening at {listen}: "
                            f"{saved!r}")
        if declared is not None and row.get("commands") != declared["commands"]:
            raise LaneError(f"the phone link was turned on without the {declare_list} list: "
                            f"{row.get('commands')!r}")
        out(f"ok link on at {listen}")

        shown = wd.invoke("remote_pairing_show")
        shown = shown if isinstance(shown, dict) else {}
        link = shown.get("link")
        if shown.get("state") != "on" or not isinstance(link, str) or not link:
            link = None
            raise LaneError(f"the desktop minted no pairing link (state {shown.get('state')!r})")
        before = _device_ids(shown)
        out(f"ok pairing link minted (fingerprint {shown.get('fingerprint')})")
        # The desktop listens on the next pairing's networks only while a code is on screen, as
        # the Pairing panel says once it draws one; nothing else opens them.
        try:
            prior_offering = wd.invoke("remote_pairing_offering", {"shown": True})
            if not isinstance(prior_offering, bool):
                raise LaneError("the desktop returned no boolean prior state")
        except LaneError as offering_error:
            raise LaneError(
                f"unresolved cleanup: offering state for window `{window_label}` unknown; "
                f"it may still be on: {offering_error}") from None
        offered = True
        out("ok the code counts as shown: the desktop listens for the phone")

        # The field masks the link and it is a one-time secret, so nothing else on the phone holds
        # it, and nothing here prints it.
        phone.text(link)
        # The first tap can land in iOS's own keyboard tutorial; one tap dismisses it. Usually it
        # is not there, so its absence is expected and not said.
        at = phone.find(PAIR_OPTIONAL, expected=True)
        if at is not None:
            phone.tap(at)
        phone.wait_tap(PAIR_BUTTON)
        out(f"ok link entered on {sim['udid']}; tapped {PAIR_BUTTON}")

        asked = _poll("the phone never asked the desktop",
                      lambda: wd.invoke("remote_pairing_show"),
                      lambda v: isinstance(v, dict) and bool(v.get("requests")), sleep)
        req = asked["requests"][0].get("id") if isinstance(asked["requests"][0], dict) else None
        if not isinstance(req, str) or not req:
            raise LaneError("the pair request carries no id")
        wd.invoke("remote_pairing_decide", {"id": req, "allow": True})
        out(f"ok allowed request {req} on the desktop")
        paired = _poll("no new phone enrolled on the desktop",
                       lambda: wd.invoke("remote_pairing_show"),
                       lambda v: isinstance(v, dict) and bool(_device_ids(v) - before), sleep)
        out(f"ok paired: {len(_device_ids(paired) - before)} new device(s) on the desktop")
        # Another pairing panel's listener lifetime must survive this helper.
        wd.invoke("remote_pairing_offering", {"shown": prior_offering})
        offered = False
        out("ok the prior pairing-offering state is restored")

        phone.notify("-s", FACEID_ENROLLED, "1")
        phone.notify("-p", FACEID_ENROLLED)
        at = _unlock_at(wd, phone, _device_ids(paired) - before, sleep, phone.clock)
        if at is None:
            out("ok already unlocked: the phone is on the link with no Unlock to tap")
        else:
            phone.tap(at)
            sleep(UNLOCK_SETTLE_S)
            phone.notify("-p", FACEID_MATCH)
            out("ok unlocked (simulated Face ID: enrolled, then a match)")
        if shot:
            sleep(SHOT_SETTLE_S)
            shot = os.path.abspath(shot)
            how = phone.screenshot(shot, sim.get("type"))
            out(f"READ THIS SCREENSHOT: {shot}" + (f" ({how})" if how else ""))
    except LaneError as e:
        reason = _redact(str(e), link) if link else str(e)
        if changed:
            cleanup = []
            if offered:
                try:
                    wd.invoke("remote_pairing_offering", {"shown": prior_offering})
                    offered = False
                except LaneError as clear_error:
                    cleanup.append(f"clearing the shown code failed: {clear_error}")
            try:
                restored = wd.invoke("remote_link_settings_save", {"settings": prior})
                if not isinstance(restored, dict) or restored.get("settings") != prior:
                    raise LaneError("the restore did not return the prior declaration")
                cleanup.append("prior phone-link declaration restored")
            except LaneError as restore_error:
                cleanup.append(f"restoring the prior phone-link declaration failed: {restore_error}")
            reason = reason + "; " + "; ".join(cleanup)
        raise LaneError(_redact(reason, link) if link else reason) from None
    finally:
        try:
            if offered:
                try:
                    wd.invoke("remote_pairing_offering", {"shown": prior_offering})
                except LaneError as e:
                    print(f"lanes: WARN the desktop on port {port} may still listen for a "
                          f"pairing: clearing the shown code failed: {e}", file=sys.stderr)
        finally:
            _end_session(wd, port)
    return {"udid": sim["udid"], "pid": pid, "link_port": link_port, "declared": declared}


# ------------------------------------------------------------------ board seed

# The board tools take board-state writes only from the orchestrator; a seed stands in for it on a
# throwaway board.
SEED_AUTHOR = "orchestrator"
# A serve that has not answered by then is hung, which is a failure, never a wait.
SERVE_TIMEOUT_S = 120
# The only variables the lane CLI inherits. Anything else, above all a caller's HYLLA_*, could
# point it at real state or hand it a session's tokens.
SERVE_ENV_KEEP = ("PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "USER", "LOGNAME")
DATA_DIR_VAR = "HYLLA_DATA_DIR"
# Makes the CLI refuse the real data root outright, so a data dir that somehow failed to apply is
# a loud error rather than the developer's board.
NO_REAL_DATA_VAR = "HYLLA_TEST_NO_REAL_DATA_DIR"
MCP_PROTOCOL = "2025-11-25"
# `hylla serve` refuses data that declares no embedding model (crates/hylla-cli/src/cmd/serve.rs,
# `build_server`: CorpusWidthUnresolved, "corpus was opened vector-less"). These are the rows the
# Rust suites declare before a serve (hylla-test-support `embed_content_rows`, written through
# `hylla settings set` by crates/hylla-cli/tests/settings_rows/mod.rs `declare_embedding`): serve
# RESOLVES the route and never dials it, and a board write embeds nothing. The provider is
# unreachable on purpose, so anything in the lane that does embed fails loud instead of quietly
# reaching a real endpoint. Written only into a lane test dir's data, and only when it declares
# no embedding model of its own.
UNREACHABLE_EMBED_ROWS = (
    ("models.embed_content", {"model": "fixture/text-embedding-fixture", "embedding_dim": 8,
                              "max_input_tokens": 32768, "margin": 0, "tokenizer": "cl100k_base",
                              "fallback_policy": "split"}),
    ("providers.fixture", {"base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
                           "timeout_ms": 30000, "connect_timeout_ms": 5000}),
)
EMBED_DIM_KEY = "models.embed_content.embedding_dim"
SETTINGS_TIMEOUT_S = 120
# The project `hylla serve` runs in, inside the lane test dir. A file from outside the project is
# copied into the project's attachments folder, and the shipped default folder lives inside a git
# repository, so this folder is one; the copies go wherever the test dir goes when `release` runs.
SEED_PROJECT = "project"
GIT_TIMEOUT_S = 60


class BoardSeedRefused(LaneError):
    """The job has no lane test dir lanetest minted for it; nothing was run."""


def lane_cli(job, root):
    """The lane's own `hylla`, where `lanes.py cli <job>` builds it."""
    exe = os.path.join(lane_target(root, job, "workspace"), "debug", "hylla")
    if not (os.path.isfile(exe) and os.access(exe, os.X_OK)):
        raise LaneError(f"no lane CLI at {exe}: build it with `lanes.py cli {job}`")
    return exe


def read_batch(path):
    """The items of a batch file: a JSON list of board items, or {"items": [...]}."""
    try:
        with open(path, encoding="utf-8") as fh:
            raw = fh.read()
    except OSError as e:
        raise LaneError(f"batch file {path} unreadable ({e})") from None
    try:
        doc = json.loads(raw)
    except ValueError as e:
        raise LaneError(f"batch file {path} is not JSON ({e})") from None
    if isinstance(doc, dict):
        extra = sorted(set(doc) - {"items"})
        if extra:
            raise LaneError(f"batch file {path} may hold only `items`, not {extra}: every item is "
                            f"written by the author {SEED_AUTHOR!r}")
        doc = doc.get("items")
    if not isinstance(doc, list):
        raise LaneError(f"batch file {path} must be a list of items, or {{\"items\": [...]}}")
    if not doc:
        raise LaneError(f"batch file {path} has no items")
    for i, item in enumerate(doc):
        if not isinstance(item, dict) or not isinstance(item.get("op"), str):
            raise LaneError(f"batch file {path}: item {i} is not an object with an `op`: {item!r}")
    return doc


def with_attach(items, attach, card=None):
    """`items` plus one attach item for `attach`, paths made absolute, onto `card` or else the one
    keyed card the batch creates."""
    if not attach:
        return items
    if card is None:
        made = [it.get("card_key") for it in items if it.get("op") == "create"]
        if len(made) != 1 or not isinstance(made[0], str) or not made[0]:
            raise LaneError(f"--attach needs --attach-card <key>: the batch creates {len(made)} "
                            "card(s), and only one card with a `card_key` names its own target")
        card = made[0]
    return items + [{"op": "attach", "card_key": card,
                     "paths": [os.path.abspath(p) for p in attach]}]


def serve_env(data):
    env = {k: os.environ[k] for k in SERVE_ENV_KEEP if k in os.environ}
    env[DATA_DIR_VAR] = data
    env[NO_REAL_DATA_VAR] = "1"
    return env


# hylla-settings' UnsupportedSchemaVersion: the lane CLI was built before a settings migration the
# lane app (or a newer CLI) already ran on this data.
SCHEMA_REFUSAL = re.compile(r"settings\.db schema version (\d+); this Hylla reads up to (\d+)")


def _stale_cli(job, exe, data, text):
    """BoardSeedRefused naming the fix when `text` holds the schema refusal, else None."""
    m = SCHEMA_REFUSAL.search(text or "")
    if not m:
        return None
    return BoardSeedRefused(
        f"the lane CLI {exe} is older than the lane data: {data}/settings.db is schema version "
        f"{m.group(1)} and it reads up to {m.group(2)}: run `lanes.py cli {job}` first, then "
        "board-seed again. Nothing was written")


def _settings(job, exe, data, argv):
    """stdout of the lane CLI's `argv` on the lane data, under the serve's scrubbed env."""
    shown = f"`{exe} {' '.join(a for a in argv if not a.startswith('{'))}`"
    try:
        p = subprocess.run([exe, *argv], capture_output=True, text=True, stdin=subprocess.DEVNULL,
                           timeout=SETTINGS_TIMEOUT_S, env=serve_env(data),
                           cwd=os.path.dirname(data))
    except subprocess.TimeoutExpired:
        raise LaneError(f"{shown} did not finish within {SETTINGS_TIMEOUT_S}s") from None
    except OSError as e:
        raise LaneError(f"{shown} could not run ({e})") from None
    if p.returncode:
        tail = "\n".join(p.stderr.strip().splitlines()[-25:])
        raise (_stale_cli(job, exe, data, p.stderr)
               or LaneError(f"{shown} failed (exit {p.returncode}); nothing was seeded:\n{tail}"))
    return p.stdout


def ensure_embedding_route(job, exe, data):
    """Declare UNREACHABLE_EMBED_ROWS in the lane data when it declares no embedding model.
    Returns the keys declared, empty when the lane already declares its own."""
    raw = _settings(job, exe, data, ["--json", "settings", "get", "models.embed_content"])
    try:
        fields = json.loads(raw).get("fields") or []
    except (ValueError, AttributeError):
        raise LaneError(f"`{exe} --json settings get models.embed_content` answered "
                        f"{raw[:500]!r}") from None
    if any(isinstance(f, dict) and f.get("key") == EMBED_DIM_KEY and f.get("value") is not None
           for f in fields):
        return []
    for key, row in UNREACHABLE_EMBED_ROWS:
        _settings(job, exe, data, ["settings", "set", key, json.dumps(row)])
    return [key for key, _ in UNREACHABLE_EMBED_ROWS]


def seed_project(data):
    """The lane test dir's project folder, a git repository, minted when absent."""
    path = os.path.join(os.path.dirname(data), SEED_PROJECT)
    if os.path.islink(path) or (os.path.lexists(path) and not os.path.isdir(path)):
        raise LaneError(f"{path} is not a directory; nothing was seeded")
    if os.path.isdir(os.path.join(path, ".git")):
        return path
    os.makedirs(path, exist_ok=True)
    # A caller's GIT_DIR or GIT_WORK_TREE (a git hook sets them) would make `git init` act on
    # that repository instead of this folder.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    try:
        p = subprocess.run(["git", "init", "-q", path], capture_output=True, text=True, env=env,
                           stdin=subprocess.DEVNULL, timeout=GIT_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise LaneError(f"`git init {path}` could not run ({e}); nothing was seeded") from None
    if p.returncode:
        raise LaneError(f"`git init {path}` failed (exit {p.returncode}); nothing was seeded:\n"
                        f"{p.stderr.strip()}")
    return path


def _rpc_failure(what, error):
    data = error.get("data") if isinstance(error.get("data"), dict) else {}
    tag = data.get("hylla_error")
    return LaneError(f"{what} refused: {error.get('message', error)}"
                     + (f" [{tag}]" if tag else "")
                     + (f" (item {data['batch_index']})" if "batch_index" in data else ""))


def board_seed(job, batch_path, attach=(), attach_card=None, root=None):
    """Land the batch file's items on `job`'s lane test board through the lane's own CLI.

    Returns {"data", "exe", "batch", "declared", "cards", "outcomes"}. Refuses before reading
    anything else unless the job's lane test dir is lanetest's. A relative `batch_path` is read
    from that dir, where the seed file lives and `release` deletes it.
    """
    try:
        lanetest.check_job(job)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        raise BoardSeedRefused(str(e)) from None
    root = reap._root(root)
    data = _lane_data(job, root, BoardSeedRefused)
    batch_path = os.path.join(os.path.dirname(data), batch_path)
    items = with_attach(read_batch(batch_path), list(attach), attach_card)
    exe = lane_cli(job, root)
    declared = ensure_embedding_route(job, exe, data)
    if declared:
        model, provider = (row for _, row in UNREACHABLE_EMBED_ROWS)
        print(f"declared models.embed_content ({model['model']}, dim {model['embedding_dim']}) "
              f"and providers.fixture ({provider['base_url']}, never dialled by a board write) "
              f"in {data}/settings.db: `hylla serve` refuses data with no embedding model. An "
              "embed in this lane fails loud against it; `hylla settings set "
              "models.embed_content ...` there replaces it", flush=True)
    project = seed_project(data)
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": MCP_PROTOCOL, "capabilities": {},
                    "clientInfo": {"name": "lanes-board-seed", "version": "0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
         "params": {"name": "hylla_board_batch",
                    "arguments": {"author": SEED_AUTHOR, "items": items}}},
    ]
    try:
        p = subprocess.run([exe, "serve"], input="".join(json.dumps(m) + "\n" for m in messages),
                           capture_output=True, text=True, timeout=SERVE_TIMEOUT_S,
                           env=serve_env(data), cwd=project)
    except subprocess.TimeoutExpired:
        raise LaneError(f"`{exe} serve` did not finish within {SERVE_TIMEOUT_S}s") from None
    except OSError as e:
        raise LaneError(f"`{exe} serve` could not run ({e})") from None
    answers = {}
    for line in p.stdout.splitlines():
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if isinstance(msg, dict) and "id" in msg:
            answers[msg["id"]] = msg
    tail = "\n".join(p.stderr.strip().splitlines()[-25:])
    for rid, what in ((1, "initialize"), (2, "hylla_board_batch")):
        reply = answers.get(rid)
        if reply is None:
            raise (_stale_cli(job, exe, data, p.stderr)
                   or LaneError(f"`{exe} serve` never answered {what} (exit {p.returncode}):\n"
                                f"{tail}"))
        if isinstance(reply.get("error"), dict):
            raise (_stale_cli(job, exe, data, str(reply["error"].get("message")))
                   or _rpc_failure(what, reply["error"]))
    result = answers[2].get("result") or {}
    if result.get("isError"):
        text = " ".join(c.get("text", "") for c in result.get("content") or []
                        if isinstance(c, dict))
        raise LaneError(f"hylla_board_batch failed: {text or result}")
    outcomes = (result.get("structuredContent") or {}).get("items")
    if not isinstance(outcomes, list) or len(outcomes) != len(items):
        raise LaneError(f"hylla_board_batch answered {len(items)} item(s) with: {result}")
    bad = [o for o in outcomes if not isinstance(o, dict) or o.get("status") != "landed"]
    if bad:
        raise LaneError(f"hylla_board_batch did not land every item: {bad}")
    cards = [(o.get("result") or {}).get("card_id") for o in outcomes
             if o.get("tool") == "hylla_card_create"]
    return {"data": data, "exe": exe, "batch": batch_path, "declared": declared, "cards": cards,
            "outcomes": outcomes}


# ------------------------------------------------------------------ CLI


def refuse_unnamed_other_repo(cwd):
    """A `new` that names no --repo mints in the repository this tool lives in, wherever it runs.
    Run from inside another repository, that is a lane of the wrong one, so it is refused, naming
    the repository and the flag that mints there. A cwd outside any repository decides nothing."""
    try:
        here = reap._common_dir(cwd)
    except reap.ReapError:
        return
    if os.path.basename(here) == ".git":
        here = os.path.dirname(here)
    if not reap.is_home(cwd):
        raise LaneError(
            f"`new` was run inside {here}, which is not {reap.REPO}'s repository, and names no "
            f"--repo: it would mint a lane of {reap.REPO}. For a lane of {here}, run "
            f"`lanes.py --repo {here} new <job> --card <key>` (cut from {FOREIGN_BASE}); for a "
            f"lane of {reap.REPO}, run it from a checkout of that repository.")


QUEUE_STATE = ".hylla-run-queue.json"
QUEUE_LOCK = ".hylla-run-queue.lock"
# How many times a run reads its own identity before a `ps` that keeps timing out refuses it.
RUN_IDENTITY_TRIES = 3
QUEUE_DEFAULTS = {"load_limit": 36.0, "slots": 2, "wait_s": 7200.0, "poll_s": 5.0}
QUEUE_POLICY = ".hylla-run-policy.json"
# Its own file and lock: the state file's schema is read by older runners that refuse any field
# they do not know, and a holder entry carries no budget for the same reason.
QUEUE_HISTORY = ".hylla-run-history.json"
QUEUE_HISTORY_LOCK = ".hylla-run-history.lock"
# Rows kept, newest last. Older rows are dropped oldest first, and the file counts every drop, so
# `queue --history` says how many it no longer holds.
HISTORY_BOUND = 500
# How often a held run's load and process count are sampled.
SAMPLE_S = 5.0
# A free slot waits this long after the newest holder's admission. load5 is a 5-minute average,
# so waiters polling a few seconds apart all found it low and started together (7 runs in 40 s,
# load1 444-918). After 60 s a started run has moved load5 by about a fifth of its load
# (1 - e^(-60/300)), which is enough for the limit to see a heavy one.
ADMIT_GAP_S = 60
# How long an interrupted wrapper waits for its child before it records the child as still running.
INTERRUPT_GRACE_S = 2.0
# Each variable is how one tool reads its parallelism; the run sets each to its budget.
# CARGO_BUILD_JOBS, NEXTEST_TEST_THREADS and libtest's RUST_TEST_THREADS (plain `cargo test` and
# doctests run one test thread per core without it) are the tools' own; Playwright and Stryker
# read no env var, so app/playwright.config.ts and app/stryker.config.mjs read these two.
BUDGET_VARS = ("CARGO_BUILD_JOBS", "NEXTEST_TEST_THREADS", "PLAYWRIGHT_WORKERS",
               "STRYKER_CONCURRENCY", "RUST_TEST_THREADS")
# A tool whose own default is under the cores: the budget may only lower it, never raise it, so a
# run alone keeps the load the tool had before it was queued. Playwright's default is half the
# logical cores (TestConfig.workers); Stryker's is the 4 app/stryker.config.mjs falls back to.
TOOL_DEFAULTS = {"PLAYWRIGHT_WORKERS": lambda cores: max(1, cores // 2),
                 "STRYKER_CONCURRENCY": lambda cores: 4}


QUEUE_BUDGET = ".hylla-run-budget.json"
SYSCTL = "/usr/sbin/sysctl"
PRESSURE_SYSCTL = "kern.memorystatus_vm_pressure_level"
FREE_SYSCTL = "kern.memorystatus_level"
SWAP_SYSCTL = "vm.swapusage"
SWAP_USAGE = re.compile(r"total = (?P<total>[0-9.]+)M\s+used = (?P<used>[0-9.]+)M")
# A hung sysctl costs its look this long, then the look is said as failed.
SYSCTL_TIMEOUT_S = 10.0
# This domain is UNVERIFIED: no header in the macOS SDK declares this sysctl's values (no
# kVMPressure, no NOTE_MEMORYSTATUS_PRESSURE, no sys/kern_memorystatus.h). The nearest is
# dispatch/source.h, whose DISPATCH_MEMORYPRESSURE_NORMAL, _WARN and _CRITICAL are 1, 2 and 4, but
# those name a dispatch source's flags, not this sysctl. The range holds them and 0; a value outside
# it is taken as no reading, so a read that surprises us holds admission and says so.
PRESSURE_LEVELS = range(0, 5)


def read_memory_levels():
    """(memory pressure level, free memory percent), or a raise: on a non-zero exit, a timeout, or
    a value that is no reading. Never a healthy default, which would admit exactly when the machine
    cannot answer.

    "Free" is `kern.memorystatus_level`, not free RAM. Over 56 samples on normal load it tracked
    100 - (wired + compressor) percent within about a point, from that fit and not a kernel source,
    so anonymous pages count as free until they compress. A big app not yet compressed does not
    lower it; the owner watch's footprint limit covers that."""
    done = subprocess.run([SYSCTL, PRESSURE_SYSCTL, FREE_SYSCTL], capture_output=True, text=True,
                          timeout=SYSCTL_TIMEOUT_S)
    if done.returncode:
        raise LaneError(f"{SYSCTL} exited {done.returncode}: {done.stderr.strip()}")
    said = {key.strip(): value.strip() for key, _, value in
            (line.partition(":") for line in done.stdout.splitlines())}
    try:
        pressure, free = int(said[PRESSURE_SYSCTL]), int(said[FREE_SYSCTL])
    except (KeyError, ValueError) as e:
        raise LaneError(f"{SYSCTL} printed {done.stdout!r}: {e}") from None
    if pressure not in PRESSURE_LEVELS or not 0 <= free <= 100:
        raise LaneError(f"{SYSCTL} printed {done.stdout!r}: out of range")
    return pressure, free


def read_swap_usage():
    """(swap used, swap total) in MiB as `vm.swapusage` says them, or a raise. Never a zero for a
    reading it could not make, which would read as a calm machine in a freeze's log."""
    done = subprocess.run([SYSCTL, SWAP_SYSCTL], capture_output=True, text=True,
                          timeout=SYSCTL_TIMEOUT_S)
    if done.returncode:
        raise LaneError(f"{SYSCTL} exited {done.returncode}: {done.stderr.strip()}")
    found = SWAP_USAGE.search(done.stdout)
    if found is None:
        raise LaneError(f"{SYSCTL} printed {done.stdout!r}: no swap total and used")
    return float(found.group("used")), float(found.group("total"))


def swap_words():
    """Swap for the queue's lines, decided on by nothing: normal load leaves it flat, so no limit
    can be set from what has been measured, and this leaves the next freeze a reading to set one
    from."""
    try:
        used, total = read_swap_usage()
    except (LaneError, OSError, ValueError, subprocess.SubprocessError) as e:
        return f"swap unread: {e!r}"
    return f"swap used {used:g} of {total:g} M"


def memory_look(root, load1, memory=None):
    """One look's reading of the guards and the machine: (levels or None, every guard clear, the
    words for it, whether something could not be read). Holds no queue lock, so a hung sysctl costs
    this run a look and never stops every run on the machine."""
    guards, levels, said, trouble = None, None, [], False
    try:
        guards = lanetest.run_guards(root)
    except (lanetest.LaneTestError, reap.ReapError) as e:
        said.append(f"memory guards unreadable, so no admission: {e}")
        trouble = True
    try:
        levels = (memory or read_memory_levels)()
    except (LaneError, OSError, ValueError, subprocess.SubprocessError) as e:
        said.append(f"memory read failed, so no admission: {e!r}")
        trouble = True
    swap = swap_words()
    if trouble:
        return levels, False, "; ".join([*said, swap]), True
    pressure, free = levels
    clear = (load1 < guards["load1_limit"] and pressure <= guards["pressure_max"]
             and free >= guards["free_memory_min_pct"])
    return levels, clear, (f"load1 limit {guards['load1_limit']:g}, pressure {pressure:g} (maximum "
                           f"{guards['pressure_max']:g}), free memory {free:g}% (minimum "
                           f"{guards['free_memory_min_pct']:g}%), {swap}"), False


def write_sim_boot_limit(root, limit):
    """Declare the load1 a boot holds at; its reader takes it on the next look."""
    problem = lanetest.guard_problem(lanetest.SIM_BOOT_KEY, limit)
    if problem:
        raise LaneError(f"{lanetest.SIM_BOOT_FLAG}: {problem}")
    with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".sim-boot-guard-",
                                     delete=False) as target:
        json.dump({lanetest.SIM_BOOT_KEY: limit}, target)
        temporary = target.name
    os.replace(temporary, os.path.join(root, lanetest.SIM_BOOT_FILE))


def write_run_guards(root, guards):
    # Legacy state and policy readers never see this file, so it changes while jobs hold and wait.
    with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-guards-",
                                     delete=False) as target:
        json.dump(guards, target)
        temporary = target.name
    os.replace(temporary, os.path.join(root, lanetest.GUARDS_FILE))


def _positive_capacity(value):
    if type(value) is not int or value <= 0:
        raise LaneError("run queue budget_capacity must be a positive integer")
    return value


def budget_capacity(root, cores=None):
    # Separate data keeps strict legacy state and policy readers usable during long runs.
    try:
        with open(os.path.join(root, QUEUE_BUDGET)) as source:
            data = json.load(source)
    except FileNotFoundError:
        return _positive_capacity(cores if cores is not None else os.cpu_count() or 1)
    except (OSError, ValueError) as error:
        raise LaneError(f"cannot read run budget capacity: {error}") from None
    if not isinstance(data, dict) or set(data) != {"budget_capacity"}:
        raise LaneError("invalid run budget capacity data")
    return _positive_capacity(data["budget_capacity"])


def run_budget(holders, cores=None, *, capacity=None):
    """Admission fixes a run's environment; earlier holders keep their larger shares.

    Capacity bounds parallelism, not load average. Load and slot admission stay independent.
    """
    capacity = _positive_capacity(capacity if capacity is not None else
                                  cores if cores is not None else os.cpu_count() or 1)
    return max(1, capacity // max(1, holders))


def apply_budget(env, budget, job, out, cores=None):
    """Set every BUDGET_VARS name in `env` to `budget`, or to the tool's own lower default
    (TOOL_DEFAULTS), which is said. A caller's value within the budget stands and is said; a
    higher one is capped and said; one that is no count is refused."""
    cores = cores or os.cpu_count() or 1
    for name in BUDGET_VARS:
        raw = (env.get(name) or "").strip()
        if not raw:
            own = TOOL_DEFAULTS[name](cores) if name in TOOL_DEFAULTS else budget
            if own < budget:
                out(f"run {job}: {name}={own}, the tool's own default, under the budget {budget}")
            env[name] = str(min(own, budget))
            continue
        # nextest reads `num-cpus` as every core.
        asked = cores if name == "NEXTEST_TEST_THREADS" and raw == "num-cpus" else (
            int(raw) if raw.isdigit() and int(raw) >= 1 else None)
        if asked is None:
            raise LaneError(f"run {job}: {name}={raw!r} is not a whole number of 1 or more; "
                            "refusing before the command starts")
        if asked > budget:
            out(f"run {job}: {name}={raw} asked, capped to this run's budget {budget}")
            env[name] = str(budget)
        else:
            out(f"run {job}: {name}={raw} kept, the caller's own (budget {budget})")
            env[name] = str(asked)


def run_set(job, cwd, repo=None):
    """The build set whose target dir a command started in `cwd` uses: `tauri` under the lane's
    app/src-tauri, `mobile` under mobile/src-tauri, else `workspace` (SETS' manifests)."""
    lane = os.path.realpath(_lane_path(repo or reap.REPO, job))
    real = os.path.realpath(cwd)
    for name in ("tauri", "mobile"):
        crate = os.path.join(lane, os.path.dirname(SETS[name]["manifest"]))
        if os.path.commonpath([crate, real]) == crate:
            return name
    return "workspace"


def lane_vars(job, set_name, root, repo=None, jobs=True):
    """The variables `lanes.py env <job>` exports for `set_name`, as a dict: the first line for
    the workspace, a `# tauri:` / `# mobile:` line for those sets (`env_lines` prints these).
    `jobs=False` leaves the job bound out: a queued run's CARGO_BUILD_JOBS is its budget."""
    # The scratch root goes with the lane env: a local run without it falls back to shared
    # temp dirs (the Tauri suites' test-app wrappers land in $TMPDIR), which only hosted CI wants.
    out = {"CARGO_TARGET_DIR": lane_target(root, job, set_name), reap.SCRATCH_VAR: root,
           **(lane_env() if jobs else PROFILE_ENV)}
    if set_name == "workspace":
        out.update({**pdfium_env(repo or reap.REPO), **file_modes_env()})
    return out


def run_env(job, cwd, root, main=False, environ=None, out=_say, repo=None):
    """The env a queued command starts with: the caller's, with the lane's env line applied.

    A caller's target dir inside the scratch root stands, and the run says so; one outside it is
    refused, since a build there is invisible to the sweep. Any other lane variable the caller set
    differently is replaced, and said. `--main` has no lane, so nothing is applied there: the
    standing gate dirs belong to the gate (one configuration each, DL-167), so a main run names its
    own target dir and the cargo check refuses it when it names none.
    """
    guard = _hook("cargo_target_guard")
    env = dict(os.environ if environ is None else environ)
    real_root = os.path.realpath(root)
    for name in guard.TARGET_VARS:
        value = env.get(name)
        if value and not (os.path.isabs(value) and guard._inside(value, real_root)):
            raise LaneError(f"run {job}: {name}={value!r} is outside the scratch root {real_root}; "
                            "a build there is invisible to `reap.py sweep`. Unset it or point it "
                            "under the root; refusing before the command starts")
    env["PATH"] = tool_path(env.get("PATH", ""))
    if main:
        env[reap.SCRATCH_VAR] = root
        out(f"run --main {job}: no lane env applied (main has none) beyond the scratch root; a "
            "cargo command must name its target dir under the scratch root")
        return env
    set_name = run_set(job, cwd, repo)
    wanted = lane_vars(job, set_name, root, repo, jobs=False)
    for name, value in wanted.items():
        have = env.get(name)
        if name == "CARGO_TARGET_DIR" and have:
            if have != value:
                out(f"run {job}: CARGO_TARGET_DIR={have} kept, the caller's own, inside the "
                    f"scratch root (the lane's {set_name} dir is {value})")
            continue
        if name in BUDGET_VARS:
            continue
        if have is not None and have != value:
            out(f"run {job}: {name}={have} replaced by the lane's {value}")
        env[name] = value
    out(f"run {job}: lane env applied ({set_name} set, `lanes.py env {job}`)")
    return env


@contextlib.contextmanager
def _environ(env):
    """`os.environ` as `env` for the block: the cargo rule reads the process environment, and the
    child's is what it must judge."""
    saved = dict(os.environ)
    os.environ.clear()
    os.environ.update(env)
    try:
        yield
    finally:
        os.environ.clear()
        os.environ.update(saved)


def cargo_refusal(command, cwd, env, root, expected_baseline=None):
    """(why the command's cargo would build outside the scratch root or None, its cargo
    invocations), judged by cargo_target_guard's whole rule (the target dir and the job bound)
    against the child's env and the root this queue runs under.

    The child's CARGO_BUILD_JOBS is always the run's own, at most its budget, so the job rule is
    judged with a bound in place; what it then refuses is the command's own doing: an unset, a
    value it cannot read, a job flag that is no bound.
    """
    guard = _hook("cargo_target_guard")
    # Every budget variable is set in the child before it starts, so a read of one is a read of
    # a known value; judged without them, `echo $PLAYWRIGHT_WORKERS` reads as a value it cannot
    # evaluate.
    bounds = {name: env.get(name) or "1" for name in BUDGET_VARS}
    with _environ({**env, **bounds, reap.SCRATCH_VAR: root, guard.JOBS_VAR: "1"}):
        why, invocations, found, assigned = guard._target_refusal(
            shlex.join(command), cwd, expected_baseline=expected_baseline)
        if not why and invocations:
            why = guard.jobs_refusal(invocations, found, assigned)
    return why, invocations


def _count(raw, cores, cpus=False, percent=False):
    """The parallelism `raw` asks for, or None when it is no count of 1 or more. `cpus`: nextest's
    `num-cpus` and a negative count (every core less that many); `percent`: Playwright's and
    Stryker's share of the cores, floored, at least 1."""
    raw = raw.strip()
    if cpus and raw == "num-cpus":
        return cores
    if cpus and raw[:1] == "-" and raw[1:].isdigit() and int(raw[1:]) >= 1:
        return max(1, cores - int(raw[1:]))
    if percent and raw[-1:] == "%" and raw[:-1].isdigit() and int(raw[:-1]) >= 1:
        return max(1, cores * int(raw[:-1]) // 100)
    return int(raw) if raw.isdigit() and int(raw) >= 1 else None


def _flag_values(words, longs, shorts, past_dashes=False):
    """[(flag, value)] for each of the flags in `words`, spelled `--flag v`, `--flag=v`, `-f v`
    or `-fv`, up to a `--` unless `past_dashes`."""
    out = []
    for i, a in enumerate(words):
        if a == "--" and not past_dashes:
            break
        nxt = words[i + 1] if i + 1 < len(words) else ""
        flag, eq, glued = a.partition("=")
        if a in longs or a in shorts:
            out.append((a, nxt))
        elif eq and flag in longs:
            out.append((flag, glued))
        else:
            out.extend((a[:2], a[2:]) for s in shorts if a.startswith(s) and len(a) > 2)
    return out


# Each tool's own parallelism flags, read after the word that names the tool. A flag outranks the
# env var the run sets (Context7: nextest `-j`/`--jobs`/`--test-threads`; Playwright `--workers`/`-j`;
# Stryker `--concurrency`/`-c`), so a value over the budget cannot be capped from outside.
TOOL_FLAGS = {"playwright": (("--workers",), ("-j",)),
              "stryker": (("--concurrency",), ("-c",))}
NEXTEST_FLAGS = (("--jobs", "--test-threads"), ("-j",))
# libtest's own flag, read in the words cargo hands the test binary after `--` (Context7
# /websites/doc_rust-lang_stable_cargo cargo-test: `cargo test -- --test-threads=2`; it outranks
# RUST_TEST_THREADS).
LIBTEST_FLAGS = (("--test-threads",), ())
TOOL_WORD = re.compile(r"(?:^|[^\w-])(?:playwright|stryker(?:-mutator)?|nextest)(?![\w-])"
                       r"|--(?:workers|concurrency|test-threads)\b")
# A word is a tool when its last path part, less a `.js`/`.mjs`/`.cjs`, is the tool's name
# (`playwright`, `/abs/bin/playwright`, `…/bin/stryker.js`), or when the word is a path through
# the tool's npm package (`@playwright/test`, `node_modules/playwright/cli.js`,
# `@stryker-mutator/core`). A folder that is merely named `playwright` is not one.
TOOL_SCOPES = {"playwright": ("@playwright",), "stryker": ("@stryker-mutator",)}
TOOL_PACKAGES = {"playwright": ("playwright", "playwright-core"), "stryker": ()}
# A package runner hands every word after a script's name to the script, which this does not
# read; so it reads the tools' long parallelism flags in all of them, past a `--` too.
PACKAGE_RUNNERS = frozenset({"pnpm", "npm", "yarn", "bun", "npx", "pnpx", "bunx"})
SCRIPT_FLAGS = ("--workers", "--concurrency")


def _tool_of(word):
    """The TOOL_FLAGS tool `word` runs, or None."""
    parts = [p for p in word.split("/") if p]
    if not parts:
        return None
    stem = re.sub(r"\.[cm]?js$", "", parts[-1])
    for tool in TOOL_FLAGS:
        if stem == tool or any(p in TOOL_SCOPES[tool] for p in parts) \
                or any(a == "node_modules" and b in TOOL_PACKAGES[tool]
                       for a, b in zip(parts, parts[1:])):
            return tool
    return None


def _name_unread(view, name):
    """Whether `view` names `name` anywhere a plain assignment (`NAME=v`) or a plain read (`$NAME`,
    `${NAME}`) does not account for: `+=`, `printf -v`, `read`, a `${NAME:=v}` default, an
    indirect `export $n=`."""
    named = len(re.findall(rf"(?<![A-Za-z0-9_]){name}(?![A-Za-z0-9_])", view))
    if not named:
        return False
    guard = _hook("cargo_target_guard")
    plain = sum(1 for m in guard.ASSIGN.finditer(view) if m.group(1) == name)
    plain += len(re.findall(rf"\$(?:\{{{name}\}}|{name}(?![A-Za-z0-9_]))", view))
    return named > plain


def budget_asks(command, invocations, cores):
    """([(where, raw value, count or None)] for every parallelism value `command` sets itself, why
    the command cannot be read for them or None).

    Read: an assignment of a BUDGET_VARS name (`env X=n`, `X=n cmd`, `export X=n`, with
    cargo_target_guard's own assignment pattern) in the command's text and in every command the
    guard's shell reader finds in it (`bash -c`, `eval`, an alias body, each with its quotes
    read); cargo's job flags in `invocations` (its expanded cargo invocations); nextest's test
    thread flags there, and libtest's after `--`; Playwright's and Stryker's flags after any word
    that runs them, and their long flags after a package runner. Every one is the command's own
    value, set after the run's env, so it is judged, never capped.

    Refused: an unset or `env -i` of a budget variable (the guard's own `unset` and
    `env_cleared` reading), and a budget variable's name in a form none of this reads.
    """
    guard = _hook("cargo_target_guard")
    text = shlex.join(command)
    seen = []

    def visit(argv):
        seen.append(argv)
        return False

    found = guard.Analysis()
    found.visitor = visit
    try:
        guard._analyze(text, guard._assignments(text), found, 0)
        unreadable = found.undecidable[0] if found.undecidable else None
    except guard.Undecidable as e:
        unreadable = str(e)
    removed = [name for name in BUDGET_VARS if name in found.unset]
    if removed:
        return [], (f"this command unsets {', '.join(removed)}, so the run's budget does not "
                    "reach what it runs")
    if found.env_cleared:
        return [], ("`env -i` clears every budget variable, so the run's budget does not reach "
                    "what it runs")
    asks = []
    views = list(dict.fromkeys([text] + [shlex.join(argv) for argv in seen]))
    for view in views:
        assigned = guard._assignments(view)
        for m in guard.ASSIGN.finditer(view):
            name = m.group(1)
            if name in BUDGET_VARS:
                raw = guard._unquote(m.group(2))
                try:
                    value = guard._expand(raw, assigned)
                except guard.Undecidable:
                    value = None
                asks.append((f"{name} set in the command to", raw if value is None else value,
                             None if value is None else _count(
                                 value, cores, cpus=name == "NEXTEST_TEST_THREADS")))
        unread = [name for name in BUDGET_VARS if _name_unread(view, name)]
        if unread:
            return asks, (f"the command names {', '.join(unread)} in a form the run cannot read "
                          "as an assignment (only `NAME=n` and a plain `$NAME` read are)")
    for name, args in invocations:
        values, unreadable_jobs = guard._job_flags(name, args)
        if unreadable_jobs:
            return asks, unreadable_jobs
        asks.extend((f"`{name}` job flag", v, _count(v, cores)) for v in values)
        start, _ = guard._nextest_at(name, args)
        if start is not None:
            asks.extend((f"nextest `{flag}`", v, _count(v, cores, cpus=True))
                        for flag, v in _flag_values(args[start:], *NEXTEST_FLAGS))
        if "--" in args:
            asks.extend((f"libtest `{flag}`", v, _count(v, cores))
                        for flag, v in _flag_values(args[args.index("--") + 1:], *LIBTEST_FLAGS))
    if unreadable and TOOL_WORD.search(text):
        return asks, (f"the command names a tool whose parallelism flags it cannot read "
                      f"({unreadable})")
    for argv in seen:
        tools = [(k, _tool_of(word)) for k, word in enumerate(argv)]
        for k, tool in tools:
            if tool:
                asks.extend((f"{tool} `{flag}`", v, _count(v, cores, percent=True))
                            for flag, v in _flag_values(argv[k + 1:], *TOOL_FLAGS[tool]))
        if os.path.basename(argv[0]) in PACKAGE_RUNNERS and not any(t for _, t in tools):
            asks.extend((f"`{os.path.basename(argv[0])}` script `{flag}`", v,
                         _count(v, cores, percent=True))
                        for flag, v in _flag_values(argv[1:], SCRIPT_FLAGS, (), past_dashes=True))
    # A wrapper and the command it wraps are both visited; one line per value.
    return list(dict.fromkeys(asks)), None


def asks_over(asks, unreadable, limit, phrase):
    """Why the command's own parallelism values refuse the run at `limit`, or None."""
    fix = (f"the command's own value cannot be capped from outside, so drop it (the run sets "
           f"{' '.join(BUDGET_VARS)}) or ask at most the budget")
    if unreadable:
        return f"{unreadable}; {fix}"
    for where, raw, count in asks:
        if count is None:
            return f"{where} {raw!r} cannot be read as a count of 1 or more; {fix}"
        if count > limit:
            return f"{where} {raw!r} ({count}) is over {phrase}; {fix}"
    return None


# Only these reviewed executable bytes have a known, literal filesystem policy.
STRYKER_CONFIG_SHA256 = "c12398aa18dc3ccf92561fd5ffb7089735f3e113bcf455179f15eb7c16733408"
STRYKER_CHANGED_SHA256 = "d98d25c0c663754710b2bf9c54492c21ca9d0e04ef8b4a3432683f90a133ea55"


def _stryker_options(args, cwd):
    fix = "use the reviewed app/stryker.config.mjs or JSON config plus supported CLI options"
    overrides, config, i = {}, None, 0
    values = {"--tempDirName": "tempDirName", "--mutate": "mutate",
              "--concurrency": "concurrency", "-c": "concurrency",
              "--htmlReporter.fileName": "htmlReporter.fileName",
              "--jsonReporter.fileName": "jsonReporter.fileName",
              "--incrementalFile": "incrementalFile"}
    while i < len(args):
        word = args[i]
        flag, eq, value = word.partition("=")
        if flag == "--inPlace" and not eq:
            overrides["inPlace"] = True
        elif flag in ("--incremental", "--no-incremental"):
            # Stryker's switch has no off form, and it reads the next word as its config file.
            raise LaneError(f"Stryker: {word} cannot turn incremental off and is not supported; "
                            "for a full run, use --incrementalFile <new file>, "
                            "which also keeps the existing baseline")
        elif flag in values:
            if not eq:
                i += 1
                value = args[i] if i < len(args) else ""
            if not value or value.startswith("--"):
                raise LaneError(f"Stryker: missing CLI value for {flag}; {fix}")
            overrides[values[flag]] = value
        elif not word.startswith("-") and config is None:
            config = word
        else:
            raise LaneError(f"Stryker: unsupported CLI argument {word!r}; {fix}")
        i += 1
    if config is None:
        # Installed Stryker 10 config-file-formats.ts orders prefix, suffix, extension.
        for prefix in ("", "."):
            for suffix in (".conf", ".config"):
                for extension in ("json", "js", "mjs", "cjs"):
                    candidate = os.path.join(cwd, f"{prefix}stryker{suffix}.{extension}")
                    try:
                        os.stat(candidate)
                    except FileNotFoundError:
                        if os.path.lexists(candidate):
                            raise LaneError(f"Stryker: dangling config {candidate}; {fix}")
                    else:
                        config = candidate
                        break
                if config is not None:
                    break
            if config is not None:
                break
    options = {"inPlace": False, "tempDirName": ".stryker-tmp"}
    if config is not None:
        path = os.path.join(cwd, config)
        with open(path, "rb") as source:
            content = source.read()
        if path.lower().endswith(".json"):
            declared = json.loads(content)
            if not isinstance(declared, dict):
                raise LaneError(f"Stryker: config {path} must be a JSON object")
            options.update(declared)
        elif os.path.basename(path) == "stryker.config.mjs" \
                and hashlib.sha256(content).hexdigest() == STRYKER_CONFIG_SHA256:
            # Concurrency reads the environment; inPlace and tempDirName are literals.
            options.update(inPlace=True, tempDirName=".stryker/tmp")
        else:
            raise LaneError(f"Stryker: unreviewed executable config {path}; {fix}; "
                            "the queue never evaluates JavaScript config")
    options.update(overrides)
    if type(options["inPlace"]) is not bool or not isinstance(options["tempDirName"], str) \
            or not options["tempDirName"] or "\x00" in options["tempDirName"]:
        raise LaneError("Stryker: unknown or invalid inPlace/tempDirName configuration")
    return options


def _stryker_device(cwd, temp):
    path = os.path.join(cwd, temp)
    try:
        current = os.stat(cwd)
        if not stat.S_ISDIR(current.st_mode):
            raise LaneError(f"Stryker: process cwd is not a directory: {cwd}")
        ancestor = path
        while True:
            try:
                metadata = os.stat(ancestor)
            except FileNotFoundError:
                # lstat distinguishes a missing component from a dangling symlink.
                try:
                    os.lstat(ancestor)
                except FileNotFoundError:
                    parent = os.path.dirname(ancestor)
                    if parent == ancestor:
                        raise LaneError(f"Stryker: no known directory ancestor for temp {path}")
                    ancestor = parent
                    continue
                raise LaneError(f"Stryker: dangling temp directory ancestor {ancestor} for {path}")
            if not stat.S_ISDIR(metadata.st_mode):
                raise LaneError(f"Stryker: temp {path} has a non-directory ancestor {ancestor}")
            if metadata.st_dev != current.st_dev:
                raise LaneError(f"Stryker: inPlace temp {path} (ancestor {ancestor}) and cwd "
                                f"{cwd} are on different devices; rename would fail EXDEV; "
                                "set --tempDirName to a directory on the cwd device")
            return
    except OSError as error:
        raise LaneError(f"Stryker: cannot establish temp directory device for {path}: {error}") from None


def stryker_left_backup_refusal(cwd):
    """Refuse a run in a checkout holding an in-place Stryker backup.

    WHY EVERY COMMAND: while a backup exists, the checkout may hold instrumented files, so any
    command there reads mutated code and a test run's result is simply wrong. An in-place run
    removes its backup when it ends, and a new one never removes an old one's, so the backup marks
    a run that is live or was stopped. Putting the files back is a person's call: a later edit may
    sit on top of them, and no marker tells an instrumented file from an edited one on every type.

    Sees `.stryker` and `.stryker-tmp`, here and under `app/`; a `tempDirName` declared elsewhere is
    not seen."""
    left = []

    def unreadable(error):
        raise LaneError(f"Stryker: cannot read {error.filename} to look for a left backup: "
                        f"{error}")
    for base in (cwd, os.path.join(cwd, "app")):
        for name in (".stryker", ".stryker-tmp"):
            top = os.path.join(base, name)
            if not os.path.lexists(top):
                continue
            for folder, dirs, _files in os.walk(top, onerror=unreadable):
                found = [d for d in dirs if d.startswith("backup-")
                         and not os.path.islink(os.path.join(folder, d))]
                left += [os.path.join(folder, d) for d in found]
                # Below these lie a copy of the checkout, which holds nothing to find.
                dirs[:] = [d for d in dirs if d not in found and not d.startswith("sandbox-")]
    if left:
        raise LaneError(f"Stryker: a backup is left at {', '.join(sorted(left))}, so an in-place "
                        "run is live or was stopped and this checkout may hold instrumented "
                        "files. Nothing runs here until a person decides: no restore is automatic, "
                        "and the dir goes only by their hand")


def stryker_refusal(command, cwd):
    """Check effective launch policy without executing config, scripts or filesystem writes."""
    guard = _hook("cargo_target_guard")
    def names_launch(argv):
        return any(_tool_of(word) == "stryker" or word in ("mutate", "mutate:changed")
                   or os.path.basename(word) == "mutate-changed.mjs" for word in argv)

    text = shlex.join(command)
    launches = []
    probe = guard.Analysis()
    probe.visitor = lambda argv: launches.append(argv) or False
    try:
        guard._analyze(text, guard._assignments(text), probe, 0)
    except guard.Undecidable:
        # An unreadable launch must not become permission to run it.
        if re.search(r"(?<![\w-])(?:stryker|mutate)(?![\w-])", text, re.I):
            raise LaneError("Stryker: dynamic command wrapper cannot be resolved") from None
        return
    if not any(names_launch(argv) for argv in launches):
        if probe.undecidable and re.search(
                r"(?<![\w-])(?:stryker|mutate)(?![\w-])", text, re.I):
            raise LaneError("Stryker: dynamic command wrapper cannot be resolved")
        return
    if probe.undecidable or probe.defines or probe.stdin_shell:
        raise LaneError("Stryker: dynamic command wrapper cannot be resolved; use repo config + CLI")

    def analyze(text, directory, depth=0):
        if depth > 12:
            raise LaneError("Stryker: recursive command wrapper cannot be resolved")
        tokens = guard.lex(text)
        # Only a literal builtin false followed by one simple command is known not to launch.
        # Budget inspection still reads the original command, including this dead branch.
        if all(isinstance(t, str) and t in ("&&", ";")
               or isinstance(t, guard.Word) and guard._plain(t) and not t.subs for t in tokens):
            parts, operators, part = [], [], []
            for token in tokens:
                if isinstance(token, str):
                    parts.append(part)
                    operators.append(token)
                    part = []
                else:
                    part.append(token)
            parts.append(part)
            for i in range(len(operators)):
                if operators[i] == "&&" and len(parts[i]) == 1 \
                        and guard._keyword(parts[i][0], "false") \
                        and (i + 1 == len(operators) or operators[i + 1] == ";"):
                    parts[i + 1] = []
                    operators[i] = ";"
            text = " ".join(shlex.join([word.text for word in part])
                            + (" " + operators[i] if i < len(operators) else "")
                            for i, part in enumerate(parts))
        found = guard.Analysis()
        location = directory
        relevant = bool(re.search(
            r"(?<![\w-])(?:stryker|mutate|mutate-changed\.mjs)(?![\w-])", text, re.I))
        if not relevant:
            return

        def visit(argv):
            nonlocal location, relevant
            base, args = os.path.basename(argv[0]), argv[1:]
            if guard.UNKNOWN in " ".join(argv):
                raise LaneError("Stryker: dynamic command wrapper cannot be resolved")
            if base == "cd":
                # The existing lexer defines the shell grammar; only a linear && chain has
                # one unambiguous cwd for every visited command.
                if any(isinstance(t, str) and t != "&&" for t in guard.lex(text)) \
                        or len(args) != 1 or args[0].startswith("-"):
                    raise LaneError("Stryker: cannot resolve shell cd; use a plain cd path && command")
                location = os.path.join(location, args[0])
                return True
            if base in guard.SHELLS:
                if len(args) != 2 or args[0] != "-c":
                    raise LaneError("Stryker: unreadable shell wrapper; use plain shell -c or CLI")
                analyze(args[1], location, depth + 1)
                return True
            if base == "env":
                rest, opts, unknown = guard._split_wrapper(base, args)
                if unknown or any(f in ("-S", "--split-string") for f, _ in opts):
                    raise LaneError("Stryker: unreadable env wrapper")
                target = location
                for flag, value in opts:
                    if flag in ("-C", "--chdir"):
                        target = os.path.join(target, value)
                analyze(shlex.join(rest), target, depth + 1)
                return True
            if base == "pnpm":
                target, words = location, list(args)
                while words and (words[0] in ("--dir", "-C")
                                 or words[0].startswith("--dir=")):
                    option = words.pop(0)
                    value = option.split("=", 1)[1] if "=" in option else words.pop(0)
                    target = os.path.join(target, value)
                if words[:1] in (["exec"], ["run"]):
                    words.pop(0)
                if words and words[0] in ("mutate", "mutate:changed"):
                    relevant = True
                    with open(os.path.join(target, "package.json"), encoding="utf-8") as source:
                        package = json.load(source)
                    name, extra = words[0], words[1:]
                    scripts = package.get("scripts", {})
                    if any(scripts.get(prefix + name) for prefix in ("pre", "post")):
                        raise LaneError("Stryker: mutation lifecycle wrappers are not supported")
                    script = scripts.get(name)
                    if not isinstance(script, str):
                        raise LaneError(f"Stryker: cannot resolve package script {name}")
                    if extra[:1] == ["--"]:
                        extra = extra[1:]
                    analyze(script + " " + shlex.join(extra), target, depth + 1)
                    return True
                if words and _tool_of(words[0]) == "stryker":
                    analyze(shlex.join(words), target, depth + 1)
                    return True
                if relevant:
                    raise LaneError("Stryker: unknown pnpm wrapper; use repo config + CLI")
            if base in ("npx", "pnpx") and args and _tool_of(args[0]) == "stryker":
                analyze(shlex.join(args), location, depth + 1)
                return True
            if base == "node" and args and args[0].endswith("mutate-changed.mjs"):
                relevant = True
                path = os.path.join(location, args[0])
                with open(path, "rb") as source:
                    digest = hashlib.sha256(source.read()).hexdigest()
                if digest != STRYKER_CHANGED_SHA256:
                    raise LaneError("Stryker: unreviewed mutate:changed wrapper; use repo config + CLI")
                extra = args[1:]
                if extra[:1] == ["--"]:
                    extra = extra[1:]
                analyze(shlex.join(["stryker", "run", *extra]),
                        os.path.dirname(os.path.dirname(path)), depth + 1)
                return True
            start = 1 if base == "node" and args and _tool_of(args[0]) == "stryker" else 0
            tool = argv[start]
            if _tool_of(tool) == "stryker":
                relevant = True
                words = argv[start + 1:]
                if words[:1] != ["run"]:
                    raise LaneError("Stryker: only the run command is supported by the launch guard")
                options = _stryker_options(words[1:], location)
                if options["inPlace"]:
                    _stryker_device(location, options["tempDirName"])
                return True
            if relevant and base not in guard.WRAPPERS \
                    and base not in ("export", "cd", "false", "unset"):
                raise LaneError(f"Stryker: unknown command wrapper {base!r}; use repo config + CLI")
            return False

        found.visitor = visit
        guard._analyze(text, guard._assignments(text), found, depth)
        if relevant and (found.undecidable or found.defines or found.stdin_shell):
            raise LaneError("Stryker: dynamic command wrapper cannot be resolved; use repo config + CLI")

    try:
        analyze(shlex.join(command), cwd)
    except (OSError, ValueError, IndexError, guard.Undecidable) as error:
        raise LaneError(f"Stryker: cannot resolve effective config/cwd/CLI: {error}") from None


def boots_simulator(command):
    """Whether the command boots a simulator: `xcrun simctl boot`, or `simctl bootstatus -b`,
    found where cargo_target_guard's shell reader finds commands (`bash -c` included). A command it
    cannot read counts when its text names simctl."""
    guard, queue_guard = _hook("cargo_target_guard"), _hook("queue_guard")
    found = []

    def visit(argv):
        if os.path.basename(argv[0]) in ("xcrun", "simctl") and queue_guard.boots_simulator(argv):
            found.append(argv)
        return False

    out = guard.Analysis()
    out.visitor = visit
    text = shlex.join(command)
    try:
        guard._analyze(text, {}, out, 0)
    except guard.Undecidable:
        return "simctl" in text
    return bool(found) or (bool(out.undecidable) and "simctl" in text)


def run_procs(pid, runner=None):
    """How many processes the run is: `pid` and every descendant, from one `ps` read."""
    if runner is not None:
        return runner(pid)
    try:
        listed = subprocess.run([lanetest.PS, "-A", "-o", "pid=,ppid="], capture_output=True,
                                text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    children = {}
    for line in listed.stdout.splitlines():
        parts = line.split()
        if len(parts) == 2 and all(p.isdecimal() for p in parts):
            children.setdefault(int(parts[1]), []).append(int(parts[0]))
    seen, todo = {pid}, [pid]
    while todo:
        for kid in children.get(todo.pop(), []):
            if kid not in seen:
                seen.add(kid)
                todo.append(kid)
    return len(seen)


@contextlib.contextmanager
def queue_history(root, write=True):
    """The history file, read and written under its own lock; a crash leaves either version.
    `write=False` only reads: a waiter reads it on every poll, and a rewrite each time is a file
    event each time."""
    with open(os.path.join(root, QUEUE_HISTORY_LOCK), "a+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        path = os.path.join(root, QUEUE_HISTORY)
        try:
            with open(path) as fh:
                history = json.load(fh)
        except FileNotFoundError:
            history = {"bound": HISTORY_BOUND, "dropped": 0, "rows": []}
        except (ValueError, OSError) as e:
            raise LaneError(f"cannot read run history {path}: {e}") from None
        if not isinstance(history, dict) or set(history) != {"bound", "dropped", "rows"} \
                or not isinstance(history["rows"], list) or type(history["dropped"]) is not int:
            raise LaneError(f"invalid run history in {path}")
        yield history
        if not write:
            return
        history["bound"] = HISTORY_BOUND
        extra = len(history["rows"]) - HISTORY_BOUND
        if extra > 0:
            del history["rows"][:extra]
            history["dropped"] += extra
        with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-history-",
                                         delete=False) as fh:
            json.dump(history, fh)
            temporary = fh.name
        os.replace(temporary, path)


HISTORY_FIELDS = ("token", "job", "program", "slot", "holders", "budget", "admitted_at",
                  "load_at_admission", "pressure_at_admission", "free_memory_at_admission",
                  "blocked_s", "peak_load1", "peak_load5", "peak_procs", "samples",
                  "ended_at", "exit")


def history_write(root, row):
    """Add `row`, or replace the row with its token."""
    with queue_history(root) as history:
        for i, old in enumerate(history["rows"]):
            if old.get("token") == row["token"]:
                history["rows"][i] = dict(row)
                return
        history["rows"].append(dict(row))


def _stamp(seconds):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(seconds))


def admit_gap_left(root, holders, now):
    """Seconds until a waiter may take a free slot: ADMIT_GAP_S after the newest holder's
    admission, as its history row says. A holder with no row (its wrapper predates the history)
    keeps no one out."""
    tokens = {h["token"] for h in holders}
    with queue_history(root, write=False) as history:
        stamps = [r["admitted_at"] for r in history["rows"]
                  if r.get("token") in tokens and r.get("admitted_at")]
    if not stamps:
        return 0
    newest = max(calendar.timegm(time.strptime(s, "%Y-%m-%dT%H:%M:%SZ")) for s in stamps)
    return max(0, ADMIT_GAP_S - (now - newest))


def show_history(root=None, count=20, out=_say):
    root = reap._root(root)
    with queue_history(root, write=False) as history:
        rows = list(history["rows"])
        dropped = history["dropped"]
    shown = rows[-count:] if count else rows
    out(f"history: {len(rows)} rows kept (bound {HISTORY_BOUND}, oldest dropped first); "
        f"{dropped} older rows dropped; showing the last {len(shown)}")
    for r in shown:
        load = r.get("load_at_admission") or [None, None, None]
        # A row an older wrapper wrote carries none of these.
        memory = (f"; pressure {r['pressure_at_admission']} free memory "
                  f"{r['free_memory_at_admission']}% blocked {r['blocked_s']}s"
                  if "blocked_s" in r else "")
        out(f"{r['admitted_at']} job {r['job']} ({r['program']}) slot {r['slot']} "
            f"holders {r['holders']} budget {r['budget']}; at admission load1 {load[0]} "
            f"load5 {load[1]}{memory}; peak load1 {r['peak_load1']} load5 {r['peak_load5']} "
            f"procs {r['peak_procs']} over {r['samples']} samples; ended "
            f"{r['ended_at'] or 'not recorded (running, or its wrapper was killed)'} "
            f"exit {r['exit']}")
    for line in stop_lines(root):
        out(line)


def stop_lines(root):
    """What `queue` and its history say of the memory stops. A record kept for a person to read,
    so a bad one, or a folder that cannot be listed, is said and never fails the command."""
    try:
        stops, unread = lanetest.read_stops(root)
    except OSError as e:
        return [f"memory stop records not read: {e}"]
    return [lanetest.stop_line(record) for _, record in stops] + [
        f"memory stop record unreadable: {line}" for line in unread]


def queue_policy(root):
    try:
        with open(os.path.join(root, QUEUE_POLICY)) as source:
            policy = json.load(source)
    except FileNotFoundError:
        return {"priorities": {}, "no_deadline": False}
    except (OSError, ValueError) as error:
        raise LaneError(f"cannot read run policy: {error}") from None
    if not isinstance(policy, dict) or set(policy) != {"priorities", "no_deadline"} \
            or type(policy["no_deadline"]) is not bool \
            or not isinstance(policy["priorities"], dict):
        raise LaneError("invalid run policy")
    for job, value in policy["priorities"].items():
        lanetest.check_stored_job(job)
        if type(value) is not int:
            raise LaneError("run queue priorities must be integers")
    return policy


def write_queue_policy(root, policy):
    # The caller holds QUEUE_LOCK; legacy readers see only their unchanged state schema.
    with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-policy-",
                                     delete=False) as target:
        json.dump(policy, target)
        temporary = target.name
    os.replace(temporary, os.path.join(root, QUEUE_POLICY))


def legacy_sim_owned(device, root):
    import devices
    parsed = devices.parse_sim(device["name"])
    if parsed is None:
        return False
    job, pid = parsed
    path = lanetest.testdir(job, root)
    if lanetest.refusal(path, job, root):
        return False
    stored = lanetest.records(path)
    if any(not isinstance(r, dict) for r in stored):
        raise LaneError("legacy simulator keeper records are invalid")
    records = [r for r in stored
               if r.get("role") == "keeper" and type(r.get("pid")) is int
               and r["pid"] == pid and pid > 1]
    return len(records) == 1 and all(isinstance(records[0].get(k), str) and records[0][k]
                                     for k in ("start", "comm"))


def simulator_schema(state, weight=1, root=None, runner=None):
    # Incompatible old readers intentionally refuse rather than misaccount simulator occupancy.
    if "schema" not in state:
        import devices
        listed = devices.list_devices(runner)
        if any(d["state"] != "Shutdown" and legacy_sim_owned(d, root) for d in listed):
            raise LaneError("legacy owned simulator remains; release its job before schema upgrade")
        state.update(schema=2, simulators=[], simulator_weight=weight)


def validate_simulators(state):
    if type(state["schema"]) is not int or state["schema"] != 2 \
            or type(state["simulator_weight"]) is not int or state["simulator_weight"] <= 0 \
            or not isinstance(state["simulators"], list):
        raise LaneError("invalid simulator queue schema or weight")
    jobs, udids = set(), set()
    for rec in state["simulators"]:
        if not isinstance(rec, dict) or set(rec) != {"job", "pid", "identity", "udid", "booting"} \
                or type(rec["booting"]) is not bool \
                or type(rec["pid"]) is not int or rec["pid"] <= 1 \
                or not isinstance(rec["identity"], list) or len(rec["identity"]) != 2 \
                or not all(isinstance(v, str) and v for v in rec["identity"]) \
                or not isinstance(rec["job"], str) \
                or (rec["udid"] is not None and
                    (not isinstance(rec["udid"], str) or not rec["udid"])):
            raise LaneError("invalid simulator queue record")
        lanetest.check_stored_job(rec["job"])
        if rec["job"] in jobs or (rec["udid"] is not None and rec["udid"] in udids):
            raise LaneError("duplicate simulator queue job or UDID")
        jobs.add(rec["job"])
        udids.add(rec["udid"])


def queue_occupancy(state, candidate=None):
    holders = [h["job"] for h in state["holders"]]
    if candidate is not None:
        holders.append(candidate)
    slots = budget = len(holders)
    for sim in state.get("simulators", []):
        shared = int(sim["job"] in holders)
        slots += 1 - shared
        budget += state["simulator_weight"] - shared
    return slots, budget


def sim_reserve(job, keeper, root, runner=None):
    path = lanetest.testdir(job, root)
    why = lanetest.refusal(path, job, root)
    if why:
        raise LaneError(f"simulator ownership: {why}")
    with queue_state(root) as state:
        if any(s["job"] == job for s in state.get("simulators", [])):
            raise LaneError(f"job {job} already has a simulator reservation; release it first")
        records = [r for r in lanetest.records(path)
                   if r.get("role") == "keeper" and r.get("pid") == keeper]
        ident = lanetest.identity(keeper)
        if len(records) != 1 or ident is None or ident != (
                records[0].get("start"), records[0].get("comm")):
            raise LaneError(f"simulator keeper {keeper} is not the recorded live owner")
        queue_prune(state, root, waiters=False)
        proposed = {**state, "simulators": state.get("simulators", []) + [{"job": job}],
                    "simulator_weight": state.get("simulator_weight", 1)}
        slots, _ = queue_occupancy(proposed)
        if slots > state["settings"]["slots"]:
            raise LaneError(f"simulator {job}: no queue slot; retry through lanes.py run {job}")
        if "schema" not in state:
            simulator_schema(state, root=root, runner=runner)
        state["simulators"].append({"job": job, "pid": keeper,
                                    "identity": list(ident), "udid": None, "booting": True})


def sim_bind(job, keeper, udid, root, runner=None):
    import devices
    with queue_state(root) as state:
        found = [s for s in state.get("simulators", []) if s["job"] == job
                 and s["pid"] == keeper]
        if len(found) != 1 or not isinstance(udid, str) or not udid:
            raise LaneError(f"simulator ownership could not bind minted UDID {udid!r}")
        if found[0]["udid"] not in (None, udid):
            raise LaneError("simulator ownership already bound to another UDID")
        if any(s is not found[0] and s["udid"] == udid
               for s in state.get("simulators", [])):
            raise LaneError(f"simulator ownership refuses duplicate UDID {udid!r}")
        # The returned identity must survive an unavailable external listing.
        found[0]["udid"] = udid
    listed = devices.list_devices(runner)
    matching = [d for d in listed if d["udid"] == udid
                and d["name"] == devices.sim_name(job, keeper)]
    if len(matching) != 1:
        raise LaneError(f"simulator ownership could not bind minted UDID {udid!r}")


def sim_owned(job, device, root):
    import devices
    with queue_state(root) as state:
        found = [s for s in state.get("simulators", [])
                 if s["job"] == job and s["udid"] == device["udid"]
                 and device["name"] == devices.sim_name(job, s["pid"])]
        if not found:
            return False
        path = lanetest.testdir(job, root)
        if lanetest.refusal(path, job, root):
            return False
        return any(r.get("role") == "keeper" and r.get("pid") == found[0]["pid"]
                   and [r.get("start"), r.get("comm")] == found[0]["identity"]
                   for r in lanetest.records(path))


def sim_recover_operator(job, udid, root=None):
    """An operator attests mint provenance that an interrupted create cannot prove."""
    root = reap._root(root)
    lanetest.check_job(job)
    with queue_state(root) as state:
        found = [s for s in state.get("simulators", []) if s["job"] == job and s["udid"] is None]
        if len(found) != 1:
            raise LaneError("simulator ownership recovery requires one unbound reservation")
        expected = {**found[0], "identity": list(found[0]["identity"])}

    def confirm(record, device):
        if record != expected:
            raise LaneError("simulator ownership changed before operator confirmation")
        print("Listing, reservation and keeper records agree. They cannot prove who minted this UDID.")
        print("Confirm only if you independently know this exact device came from this job's interrupted mint.")
        print(json.dumps({"testdir": lanetest.testdir(job, root), "reservation": record,
                          "device": device}, sort_keys=True))
        token = f'confirm mint {job} {record["pid"]} {udid} {json.dumps(record["identity"])}'
        try:
            answer = input(f"Operator attestation (recorded). Type exactly {token!r}: ")
        except (EOFError, KeyboardInterrupt):
            raise LaneError("simulator ownership operator confirmation unavailable") from None
        if answer != token:
            return False
        path = lanetest.testdir(job, root)
        why = lanetest.refusal(path, job, root)
        if why:
            raise LaneError(f"simulator ownership: {why}")
        journal = os.path.join(path, "sim-recovery.jsonl")
        # Never follow a substituted journal into someone else's state.
        fd = os.open(journal, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "a", encoding="utf-8") as target:
            target.write(json.dumps({"reservation": record, "udid": udid,
                                     "confirmation": answer, "testdir": path,
                                     "scope": "operator attests interrupted mint provenance; not machine-proven"}) + "\n")
            target.flush()
            os.fsync(target.fileno())
        return True

    sim_recover(job, expected["pid"], udid, root, verify_ownership=confirm)


def sim_recover(job, keeper, udid, root, *, verify_ownership=None, runner=None):
    """Bind an interrupted mint only with independent ownership evidence.

    The caller supplies a verifier(record, listed_device) backed by its declared recovery
    evidence. A supplied UDID, matching name, or keeper record alone is not that evidence.
    Only literal True authorizes binding. This API never boots, stops or deletes a device.
    """
    import devices
    if not callable(verify_ownership) or not isinstance(udid, str) or not udid:
        raise LaneError("simulator recovery requires declared ownership verification")
    with open(os.path.join(root, SIM_BOOT_LOCK), "a+") as boot:
        try:
            fcntl.flock(boot, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise LaneError("simulator ownership recovery waits for the active boot") from None
        with queue_state(root) as state:
            found = [s for s in state.get("simulators", [])
                     if s["job"] == job and s["pid"] == keeper and s["udid"] is None]
            if len(found) != 1:
                raise LaneError("simulator ownership recovery requires one unbound reservation")
            observed = {**found[0], "identity": list(found[0]["identity"])}
        listed = devices.list_devices(runner)
        matching = [d for d in listed if d["udid"] == udid
                    and d["name"] == devices.sim_name(job, keeper)]
        path = lanetest.testdir(job, root)
        if len(matching) != 1 or lanetest.refusal(path, job, root):
            raise LaneError("simulator ownership recovery identity is not verified")
        records = [r for r in lanetest.records(path)
                   if r.get("role") == "keeper" and r.get("pid") == keeper]
        if len(records) != 1 or [records[0].get("start"), records[0].get("comm")] != observed["identity"]:
            raise LaneError("simulator ownership recovery keeper evidence differs")
        if verify_ownership({**observed, "identity": list(observed["identity"])},
                            dict(matching[0])) is not True:
            raise LaneError("simulator ownership verification refused recovery")
        records = [r for r in lanetest.records(path)
                   if isinstance(r, dict) and r.get("role") == "keeper" and r.get("pid") == keeper]
        if lanetest.refusal(path, job, root) or len(records) != 1 or [
                records[0].get("start"), records[0].get("comm")] != observed["identity"]:
            raise LaneError("simulator ownership keeper evidence changed during recovery")
        with queue_state(root) as state:
            if observed not in state["simulators"] or any(s["udid"] == udid for s in state["simulators"]):
                raise LaneError("simulator ownership changed during recovery")
            state["simulators"][state["simulators"].index(observed)]["udid"] = udid


def sim_reconcile(root, runner=None, job=None):
    with open(os.path.join(root, SIM_BOOT_LOCK), "a+") as boot:
        try:
            fcntl.flock(boot, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        _sim_reconcile_locked(root, runner, job)


def _sim_reconcile_locked(root, runner=None, job=None):
    # Caller holds SIM_BOOT_LOCK through the complete listing and the absence decision.
    import devices
    with queue_state(root) as state:
        if not state.get("simulators"):
            return
        observed = [dict(s) for s in state["simulators"]]
    listed = devices.list_devices(runner)
    uncertain = []
    with queue_state(root) as state:
        kept = []
        for sim in state["simulators"]:
            if sim not in observed or (job is not None and sim["job"] != job):
                kept.append(sim)
                continue
            name = devices.sim_name(sim["job"], sim["pid"])
            if sim["udid"] is None:
                if any(d["name"] == name for d in listed):
                    kept.append(sim)
                    uncertain.append(sim["job"])
                continue
            found = [d for d in listed if d["udid"] == sim["udid"]]
            if found and (len(found) != 1 or found[0]["name"] != name or
                          found[0]["state"] != "Shutdown"):
                kept.append(sim)
        state["simulators"] = kept
    if uncertain and job is not None:
        raise LaneError(f"simulator reservation retained for {', '.join(uncertain)}; "
                        "explicit recovery requires declared ownership verification")


def validate_queue_state(state, path):
    """Keep read-only ownership checks on the same contract as queue writers."""
    legacy = {"settings", "holders", "waiters"}
    current = legacy | {"schema", "simulators", "simulator_weight"}
    if isinstance(state, dict) and set(state) == current:
        validate_simulators(state)
    if not isinstance(state, dict) or set(state) not in (legacy, current) \
            or not isinstance(state["settings"], dict) \
            or not isinstance(state["holders"], list) or not isinstance(state["waiters"], list):
        raise LaneError(f"invalid run queue state in {path}")
    queue_settings(state["settings"])
    for kind in ("holders", "waiters"):
        for entry in state[kind]:
            fields = {"pid", "identity", "job", "token"} | ({"slot"} if kind == "holders" else set())
            if not isinstance(entry, dict) or set(entry) != fields \
                    or type(entry["pid"]) is not int or entry["pid"] <= 0 \
                    or not isinstance(entry["identity"], list) or len(entry["identity"]) != 2 \
                    or not all(isinstance(v, str) and v for v in entry["identity"]) \
                    or not isinstance(entry["job"], str) \
                    or not isinstance(entry["token"], str) or not entry["token"]:
                raise LaneError(f"invalid run queue {kind} entry in {path}")
            lanetest.check_stored_job(entry["job"])
            if kind == "holders" and (type(entry["slot"]) is not int
                                       or entry["slot"] < 0):
                raise LaneError(f"invalid run queue slot in {path}")


@contextlib.contextmanager
def queue_state(root):
    # One stable inode guards the state even when a writer replaces the JSON file.
    with open(os.path.join(root, QUEUE_LOCK), "a+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        path = os.path.join(root, QUEUE_STATE)
        try:
            with open(path) as fh:
                state = json.load(fh)
        except FileNotFoundError:
            state = {"settings": dict(QUEUE_DEFAULTS), "holders": [], "waiters": []}
            write_queue_policy(root, {"priorities": {}, "no_deadline": True})
        except (ValueError, OSError) as e:
            raise LaneError(f"cannot read run queue {path}: {e}") from None
        validate_queue_state(state, path)
        yield state
        # A crash must leave either complete version, never a half-written queue.
        with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-queue-",
                                         delete=False) as fh:
            json.dump(state, fh)
            temporary = fh.name
        os.replace(temporary, path)


def queue_slot(root, slot):
    fh = open(os.path.join(root, f".hylla-run-slot-{slot}.lock"), "a+")
    try:
        fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        fh.close()
        return None
    return fh


def queue_prune(state, root, waiters=True, first=None, policy=None):
    """Drop the holders whose slot is free and, with `waiters`, the waiters that are no longer the
    process that queued. Returns the waiters kept unread because `ps` timed out, the one whose
    read timed out first, then those not read after it.

    The waiter whose token is `first` is read first, then the rest in queue order (`policy`).
    WHY: a waiting run can be held back only by itself and the waiters ranked above it. Read in
    that order, a waiter `ps` can never read stops the reading only where it ranks, so it keeps
    its place and holds back the runs it outranks, but never a run that outranks it.

    WHY no waiter is read after one timeout: this runs under the queue's lock, so a `ps` that
    hangs costs one `identity` bound per prune, never one per waiter. A waiter kept unread keeps
    its place for this look only; the wait that meets it says so and looks again (`queued_run`)."""
    kept = []
    for holder in state["holders"]:
        probe = queue_slot(root, holder["slot"])
        if probe is None:
            kept.append(holder)
        else:
            probe.close()
    state["holders"] = kept
    if not waiters:
        return []
    ranked = sorted(queue_order(state, policy), key=lambda w: w["token"] != first)
    gone, unread = set(), []
    for waiter in ranked:
        if unread:
            unread.append(waiter)
            continue
        try:
            if lanetest.identity(waiter["pid"]) != tuple(waiter["identity"]):
                gone.add(id(waiter))
        except lanetest.PsTimeout:
            unread.append(waiter)
    state["waiters"] = [w for w in state["waiters"] if id(w) not in gone]
    return unread


def queue_holder(root, holder):
    # Descendants can outlive both the command and its wrapper; the open file is the lease.
    path = os.path.join(root, f".hylla-run-slot-{holder['slot']}.lock")
    result, why = lanetest.lsof_run([lanetest.LSOF, "-t", path])
    if why:
        raise LaneError(f"cannot identify run queue slot holders: {lanetest.LSOF}: {why}")
    # The orphan pass reads the same lock with the same rule, so the two never disagree.
    pids, why = lanetest.lsof_pids(result)
    if why:
        raise LaneError(f"cannot identify run queue slot holders: {lanetest.LSOF}: {why}")
    return f"job {holder['job']} slot {holder['slot']} pids " + (
        ",".join(map(str, pids)) if pids else "none (lease ended during inspection)")


def _holder_said(root, holder):
    """`queue_holder`'s line, or the failed read said on it. WHY not raised: a waiting run only
    reports its holders, so a failed look at them must never end its wait."""
    try:
        return queue_holder(root, holder)
    except LaneError as e:
        return f"job {holder['job']} slot {holder['slot']} pids unknown: {e}"


def queue_settings(settings):
    if set(settings) != set(QUEUE_DEFAULTS):
        raise LaneError("run queue settings must declare load_limit, slots, wait_s and poll_s")
    for key, value in settings.items():
        if isinstance(value, bool) or not isinstance(value, (int, float)) \
                or not math.isfinite(value) or value <= 0:
            raise LaneError(f"run queue {key} must be a finite positive number")
    if not isinstance(settings["slots"], int):
        raise LaneError("run queue slots must be an integer")


def queue_priority(job, priority, root=None, out=_say):
    """Keep declarations separate so an already-running legacy reader cannot crash.

    Priority waits until every waiter can apply it, so legacy FIFO readers cannot deadlock.
    """
    lanetest.check_job(job)
    if type(priority) is not int:
        raise LaneError("run queue priority must be an integer")
    root = reap._root(root)
    with queue_state(root):
        policy = queue_policy(root)
        policy["priorities"][job] = priority
        write_queue_policy(root, policy)
    out(f"queue priority: {job} = {priority}; every waiter applies it at its next admission look; "
        "a holder is never preempted; all waiters stay FIFO while any legacy (non priority-v1) "
        "ticket waits")


def queue_cwd(job, caller=None, repo=None, main=False):
    """The folder a queued command starts in: the job's lane, or with `main` the main checkout.
    Either keeps the caller's subfolder when the caller is already inside it. `job` is only ever a
    lane's name here, so no spelling of it can start a command in main."""
    repo = repo or reap.REPO
    lanetest.check_job(job)
    caller = os.path.realpath(caller or os.getcwd())
    if main:
        return _main_queue_cwd(job, caller, repo)
    lane = os.path.realpath(_lane_path(repo, job))
    # A lane path that resolves anywhere else is an alias (a link to main, say), never a lane.
    if lane != os.path.join(os.path.realpath(worktrees.lanes_root(repo)), worktrees.PREFIX + job):
        raise LaneError(f"run {job}: {_lane_path(repo, job)} resolves to {lane}, not a lane "
                        f"folder; a run in the main checkout is `run --main {job}`")
    registered = {os.path.realpath(w['worktree']) for w in worktrees.list_worktrees(repo)}
    if lane not in registered or not os.path.isdir(lane):
        raise LaneError(f"run {job}: no registered lane at {lane}")
    return caller if os.path.commonpath([lane, caller]) == lane else lane


def _main_queue_cwd(job, caller, repo):
    main = worktrees.primary_checkout(repo)
    inside = [p for p in (os.path.realpath(w['worktree']) for w in worktrees.list_worktrees(repo)
                          if "bare" not in w)
              if os.path.commonpath([p, caller]) == p]
    # The deepest: a worktree may sit inside another's folder.
    holder = max(inside, key=len, default=None)
    if holder is not None and holder != main:
        raise LaneError(f"run --main {job}: the caller is inside lane {holder}, not the main "
                        f"checkout {main}; from a lane, run it there without --main")
    return caller if holder == main else main


def queue_order(state, policy=None):
    # Legacy runners only admit the FIFO head; every reader must agree while one waits.
    if any(not waiter["token"].startswith("priority-v1:") for waiter in state["waiters"]):
        return list(state["waiters"])
    priorities = (policy or {}).get("priorities", {})
    return sorted(state["waiters"], key=lambda w: -priorities.get(w["job"], 0))


def show_queue(root=None, changes=None, out=_say, guards=None, sim_boot_limit=None, cores=None,
               lane_cap=(None, None)):
    """Apply `changes` to the queue's settings and policy, `guards` to the run guards,
    `sim_boot_limit` to a boot's load1 limit and `lane_cap` (cap, floor) to the lane cap, then
    print the queue. Guards, the limit and the cap are checked before anything is touched, and
    the cap is checked again under its lock and written before any other file, so a refused flag
    beside them leaves every file as it was.

    WHY every line is printed only after the state is saved: a reader that closes stdout early
    (`| head`) makes the next print raise, and a raise inside `queue_state` skips its write, so
    the change would be lost while the screen shows it. The holders' lookup (`queue_holder`,
    `lsof`) runs after the save for the same reason: its failure is said and exits non-zero, and
    never undoes a change."""
    root = reap._root(root)
    lines = []
    lanetest.check_guard_changes(guards or {})
    if sim_boot_limit is not None:
        problem = lanetest.guard_problem(lanetest.SIM_BOOT_KEY, sim_boot_limit)
        if problem:
            raise LaneError(f"{lanetest.SIM_BOOT_FLAG}: {problem}")
    cap_asked = lane_cap_change(root, *lane_cap) is not None
    with queue_state(root) as state:
        queue_prune(state, root)
        declared = lanetest.merged_guards(root, guards) if guards else None
        changes = dict(changes or {})
        weight_change = "simulator_weight" in changes
        weight = changes.pop("simulator_weight", None)
        if weight_change:
            if type(weight) is not int or weight <= 0:
                raise LaneError("simulator_weight must be a positive integer")
            default_migration = "schema" not in state and weight == 1
            if (state["holders"] or state["waiters"] or state.get("simulators")) \
                    and not default_migration:
                raise LaneError("simulator_weight can change only while the queue is idle")
            simulator_schema(state, weight, root=root)
            state["simulator_weight"] = weight
        capacity_change = "budget_capacity" in changes
        capacity = (_positive_capacity(changes.pop("budget_capacity")) if capacity_change else
                    budget_capacity(root))
        all_cores = cores or os.cpu_count() or 1
        if capacity_change and capacity > all_cores:
            raise LaneError(f"budget_capacity {capacity} is more than this host's {all_cores} "
                            f"cores; declare 1 to {all_cores}")
        if capacity_change and (state["holders"] or state["waiters"] or state.get("simulators")):
            raise LaneError("budget_capacity can change only while the queue is idle")
        no_deadline = changes.get("wait_s", False) is None
        if no_deadline:
            changes.pop("wait_s")
        settings = {**state["settings"], **changes}
        queue_settings(settings)
        if capacity_change or "slots" in changes:
            max_slots = min(all_cores, capacity) // 3
            if settings["slots"] > max_slots:
                raise LaneError(f"slots {settings['slots']} exceed {max_slots} for "
                                f"{all_cores} cores and budget_capacity {capacity}; "
                                "each slot requires at least 3 cores")
        if (no_deadline or set(changes) - {"slots", "load_limit"}) and (state["holders"] or state["waiters"]):
            raise LaneError("only slots and load_limit can change while jobs hold or wait for slots")
        # First of the writes: the check above ran outside the cap lock, so the file may have
        # moved since, and set_lane_cap re-checks under it. A refusal here leaves the policy,
        # guards and boot limit as they were.
        if cap_asked:
            set_lane_cap(root, *lane_cap)
        policy = queue_policy(root)
        if no_deadline or "wait_s" in changes:
            policy["no_deadline"] = no_deadline
            write_queue_policy(root, policy)
        if capacity_change:
            with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-budget-",
                                             delete=False) as target:
                json.dump({"budget_capacity": capacity}, target)
                temporary = target.name
            os.replace(temporary, os.path.join(root, QUEUE_BUDGET))
        if declared:
            write_run_guards(root, declared)
        if sim_boot_limit is not None:
            write_sim_boot_limit(root, sim_boot_limit)
        state["settings"] = settings
        lines.append("queue budget: " + json.dumps({"budget_capacity": capacity}))
        lines.append("Old runners ignore budget capacity and keep their cores-based budgets.")
        if "schema" in state:
            lines.append(f"queue schema {state['schema']}: old runners refuse this state; "
                         f"simulator_weight {state['simulator_weight']}; "
                         f"simulators {json.dumps(state['simulators'])}")
        lines.append("queue settings: " + json.dumps(settings, sort_keys=True))
        lines.append("queue policy: " + json.dumps(policy, sort_keys=True))
        lines.append("Old runners ignore policy: FIFO and captured finite deadline remain in force.")
        try:
            lines.append("queue guards: " + json.dumps(lanetest.read_guards(root), sort_keys=True))
        except lanetest.LaneTestError as e:
            lines.append(f"queue guards: none in force: {e}; run and app refuse until "
                         f"{lanetest.GUARDS_COMMAND}")
        try:
            lines.append(f"queue sim boot: load1 limit {lanetest.read_sim_boot_limit(root):g}")
        except lanetest.LaneTestError as e:
            lines.append(f"queue sim boot: none in force, so no boot: {e}")
        try:
            cap = read_lane_cap(root)
            lines.append(f"queue lane cap: {cap['lane_cap']} live lanes, floor "
                         f"{cap['lane_cap_floor']}; each landing lowers it by one to the floor")
        except LaneError as e:
            lines.append(f"queue lane cap: none in force, so `new` refuses: {e}")
        lines.extend(stop_lines(root))
        for kind in ("holders", "waiters"):
            entries = queue_order(state, policy) if kind == "waiters" else state[kind]
            for position, entry in enumerate(entries, 1):
                detail = dict(entry) if kind == "holders" else (
                    f"job {entry['job']} pid {entry['pid']}")
                lines.append((f"{kind} {position}: ", detail))
        if not state["holders"] and not state["waiters"]:
            lines.append("queue empty")
    failed = None
    for line in lines:
        if isinstance(line, tuple):
            head, detail = line
            if isinstance(detail, dict):
                try:
                    detail = queue_holder(root, detail)
                except LaneError as e:
                    failed = failed or e
                    detail = f"job {detail['job']} slot {detail['slot']} pids unknown: {e}"
            line = head + detail
        out(line)
    if failed:
        raise failed


def queued_run(job, command, root=None, load=os.getloadavg, sleep=time.sleep,
               clock=time.monotonic, out=_say, main=False, cores=None, procs=None,
               wall=time.time, sample_s=SAMPLE_S, environ=None, memory=None):
    """Wait for a slot, the load and the declared memory guards, then run `command` with the lane's
    env and a parallelism budget, recording the run in the history.

    WHY LOAD1 AND LOAD5: load 520 froze the Mac, so load1 counts again. A simulator boot does spike
    load1 into the hundreds for a minute with little CPU work (measured: 652 / 288 / 146 from one
    iPad boot), but that spike only delays an admission. load5 lags a burst of admissions, and the
    per-run budget did not bound one, so admissions are spaced by ADMIT_GAP_S.

    `memory` replaces the memory reader. A read that fails, or a guards file gone bad during the
    wait, means no admission on that look and is said on it: only the run's own deadline ends a
    wait.
    """
    lanetest.check_job(job)
    if not command:
        raise LaneError("run needs a command after --")
    cwd = queue_cwd(job, main=main)
    out(f"run {'--main ' if main else ''}{job}: command folder {cwd}")
    root = reap._root(root)
    # Before any ticket or state write, so a refusal leaves the queue as it was.
    lanetest.run_guards(root)
    env = run_env(job, cwd, root, main=main, environ=environ, out=out)
    why, invocations = cargo_refusal(
        command, cwd, env, root, expected_baseline=lane_target(root, job, "workspace"))
    if why:
        raise LaneError(f"run {job}: refused before it starts, by cargo_target_guard's rule: {why}")
    # Budget errors keep their precedence without touching queue state before Stryker safety.
    all_cores = cores or os.cpu_count() or 1
    asks, unreadable = budget_asks(command, invocations, all_cores)
    capacity = budget_capacity(root, cores)
    why = asks_over(asks, unreadable, capacity,
                    f"the most any run's budget can be, {capacity} (budget capacity)")
    if why:
        raise LaneError(f"run {job}: refused before the wait: {why}")
    stryker_left_backup_refusal(cwd)
    stryker_refusal(command, cwd)
    # A value that is no count refuses now, before the wait, not at admission.
    with queue_state(root):
        capacity = budget_capacity(root, cores)
    apply_budget(dict(env), capacity, job, lambda _: None, cores)
    all_cores = cores or os.cpu_count() or 1
    asks, unreadable = budget_asks(command, invocations, all_cores)
    why = asks_over(asks, unreadable, capacity,
                    f"the most any run's budget can be, {capacity} (budget capacity)")
    if why:
        raise LaneError(f"run {job}: refused before the wait: {why}")
    boots = boots_simulator(command)
    pid = os.getpid()
    for attempt in range(RUN_IDENTITY_TRIES):
        try:
            identity = lanetest.identity(pid)
            break
        except lanetest.PsTimeout:
            # A slow `ps` once is load, not a fault; only every try timing out refuses the run.
            if attempt == RUN_IDENTITY_TRIES - 1:
                raise
    if identity is None:
        raise LaneError(f"cannot identify run queue owner pid {pid}")
    ticket = {"pid": pid, "identity": list(identity), "job": job,
              "token": "priority-v1:" + os.urandom(16).hex()}
    slot = None
    witness_owner = contextlib.ExitStack()
    began = clock()
    next_note = began
    try:
        with queue_state(root) as state:
            queue_settings(state["settings"])
            queue_prune(state, root)
            state["waiters"].append(ticket)
            settings = dict(state["settings"])
            if queue_policy(root)["no_deadline"]:
                settings["wait_s"] = None
        out("Queue priority is read at each waiter's next admission look; a holder is never "
            "preempted; FIFO holds while a legacy (non priority-v1) ticket waits, and old runners "
            "keep finite waits.")
        slow_looks = 0
        while slot is None:
            import devices
            try:
                sim_reconcile(root)
            except devices.DeviceError as error:
                out(f"run {job}: {error}; all simulator slots and weights retained; "
                    "admission uses conservative occupancy; listing rechecked next admission")
            now = clock()
            loads = tuple(load())
            current_load = loads[1]
            levels, memory_clear, memory_said, memory_trouble = memory_look(root, loads[0], memory)
            with queue_state(root) as state:
                policy = queue_policy(root)
                unread = queue_prune(state, root, first=ticket["token"], policy=policy)
                # WHY loud at once: this run is alive, so `ps` answering that its own pid is no
                # process, or another one, is a defect no later look answers. A `ps` that times
                # out on it is load: that look is slow, and the run keeps waiting.
                if all(w["token"] != ticket["token"] for w in state["waiters"]):
                    raise LaneError(f"run {job}: ps reads this run's own pid {pid} as absent or "
                                    "another process; it stops here, before admission")
                self_unread = any(w["token"] == ticket["token"] for w in unread)
                settings["slots"] = state["settings"]["slots"]
                settings["load_limit"] = state["settings"]["load_limit"]
                ordered = queue_order(state, policy)
                if state.get("simulators"):
                    # A full simulator slot must still admit its own proof or release command.
                    eligible = [w for w in ordered
                                if queue_occupancy(state, w["job"])[0] <= settings["slots"]
                                and not (any(h["job"] == w["job"] for h in state["holders"])
                                         and any(s["job"] == w["job"]
                                                 for s in state["simulators"]))]
                    ordered = eligible + [w for w in ordered if w not in eligible]
                position = next(i for i, w in enumerate(ordered, 1)
                                if w["token"] == ticket["token"])
                expired = settings["wait_s"] is not None and now - began >= settings["wait_s"]
                at = wall()
                gap = admit_gap_left(root, state["holders"], at)
                occupied, _ = queue_occupancy(state, job)
                same_job_running = any(h["job"] == job for h in state["holders"]) \
                    and any(s["job"] == job for s in state.get("simulators", []))
                if not expired and position == 1 and not self_unread and not same_job_running \
                        and occupied <= settings["slots"] and memory_clear \
                        and current_load < settings["load_limit"] and not gap:
                    for number in range(settings["slots"]):
                        slot = queue_slot(root, number)
                        if slot is not None:
                            state["waiters"].remove(ticket)
                            state["holders"].append({**ticket, "slot": number})
                            break
                holder_rows = list(state["holders"])
                if slot is not None:
                    # Written under the queue lock, so the next waiter's gap already counts it.
                    _, weighted_holders = queue_occupancy(state)
                    budget = run_budget(weighted_holders, capacity=budget_capacity(root, cores))
                    row = {"token": ticket["token"], "job": job,
                           "program": os.path.basename(command[0]), "slot": number,
                           "holders": len(holder_rows), "budget": budget,
                           "admitted_at": _stamp(at),
                           "load_at_admission": [round(v, 2) for v in loads],
                           "pressure_at_admission": levels[0],
                           "free_memory_at_admission": levels[1],
                           "blocked_s": round(now - began),
                           "peak_load1": round(loads[0], 2), "peak_load5": round(loads[1], 2),
                           "peak_procs": 0, "samples": 0, "ended_at": None, "exit": None}
                    history_write(root, row)
            if slot is not None:
                break
            # WHY a slow look never ends the wait: under load that would turn slowness into failed
            # runs. Only the run's own deadline ends it, and under no-deadline nothing does.
            slow_looks = slow_looks + 1 if unread else 0
            if unread:
                # This run's own ticket is read first, so it is unread only when its own read
                # timed out; the waiters after the one that timed out were not read at all.
                timed_out, after = unread[0], unread[1:]
                which = (f"this run's own pid {pid}" if self_unread else
                         f"waiter pid {timed_out['pid']} (job {timed_out['job']})")
                rest = (f"; {len(after)} waiter(s) after it not read (jobs "
                        f"{', '.join(sorted({w['job'] for w in after}))})" if after else "")
                out(f"run {job}: ps timed out reading {which}{rest}; they keep their places; "
                    f"slow look {slow_looks} in a row, still waiting")
            seen = (f"load1 {loads[0]:.2f}, load5 {loads[1]:.2f}, load5 limit "
                    f"{settings['load_limit']:g}; {memory_said}"
                    + (f"; the newest holder started under {ADMIT_GAP_S}s ago, next admission in "
                       f"{gap:.0f}s" if gap else ""))
            if expired or now >= next_note:
                holders = "; ".join(_holder_said(root, h) for h in holder_rows) or "none"
            if expired:
                raise LaneError(f"run {job} waited {settings['wait_s']:g}s; holders: {holders}; "
                                f"queue place {position}; {seen}")
            if now >= next_note:
                out(f"run {job}: waiting, queue place {position}; {seen}; holders: {holders}")
                next_note = now + 60
            elif memory_trouble:
                # A failed read is said on every look: said once, it reads like a machine gone
                # quiet. The holders stay at their minute: naming them runs lsof per holder, which
                # a machine this short of memory can least afford on every look.
                out(f"run {job}: waiting, queue place {position}; {seen}")
            sleep(settings["poll_s"] if settings["wait_s"] is None else
                  min(settings["poll_s"], max(0, settings["wait_s"] - (now - began))))
        out(f"run {job}: admitted; load1 {loads[0]:.2f}, load5 {loads[1]:.2f}; {memory_said}; "
            f"holder {len(holder_rows)} of {settings['slots']}; budget {budget} "
            f"({' '.join(BUDGET_VARS)})")
        apply_budget(env, budget, job, out, cores)
        why = asks_over(asks, unreadable, budget, f"this run's budget {budget}")
        if why:
            row.update(ended_at=_stamp(wall()), exit="not started: over its budget")
            history_write(root, row)
            raise LaneError(f"run {job}: refused before it starts: {why}")
        for where, raw, _ in asks:
            out(f"run {job}: {where} {raw} stands, the command's own (budget {budget})")
        try:
            result = _held_run(job, command, cwd, env, root, slot, row, boots, load, sleep,
                               clock, out, procs, sample_s, wall, witness_owner)
        except BaseException as e:
            # A refused boot, a failed start or an interrupt: the row says so, never "running".
            # An exit already written (not started; a child still running) is the truer one.
            if row["exit"] is None:
                row.update(ended_at=_stamp(wall()), exit=f"not completed: {type(e).__name__}")
                history_write(root, row)
            raise
        result = result if result >= 0 else 128 - result
        row.update(ended_at=_stamp(wall()), exit=result)
        history_write(root, row)
        # After the row: the command's exit is recorded and returned whatever ending them meets.
        end_leftovers(job, slot.name, root, out)
        return result
    finally:
        witness_owner.close()
        if slot is not None:
            slot.close()
        with queue_state(root) as state:
            state["waiters"] = [w for w in state["waiters"] if w["token"] != ticket["token"]]
            queue_prune(state, root)


def end_leftovers(job, lock, root, out):
    """End what the job's own build dirs left holding run-slot lock `lock` after its run, saying
    each one ended or kept (`lanetest.stop_lease_leftovers`); the report. A failure is said and
    reported, never raised: the run's own exit stands."""
    report = {"killed": [], "kept": [], "failed": []}
    try:
        lanetest.stop_lease_leftovers(job, lock, root, report)
    except Exception as e:  # noqa: BLE001 - see the docstring; an interrupt still propagates
        report["failed"].append((lock, f"{type(e).__name__}: {e}"))
    for label in report["killed"]:
        out(f"run {job}: ended {label}")
    for label, why in report["kept"]:
        out(f"run {job}: kept {label}: {why}")
    for label, why in report["failed"]:
        out(f"run {job}: could not end {label}: {why}")
    return report


def slot_command_path(root, slot):
    """Where a run records the command it started in `slot`: beside the slot's lock, never in the
    queue state, whose strict entries every older runner still checks."""
    return os.path.join(root, f".hylla-run-slot-{slot}.command")


def record_slot_command(root, slot, pid, token, job=None, witness=None):
    """Write which process is the command `slot`'s run (queue `token`) started, by pid and
    identity. The token ties the record to that run: a slot outlives its runs, and a record a
    later run leaves unwritten must never stand for it."""
    now = lanetest.identity(pid)
    if now is None:
        raise lanetest.LaneTestError(f"cannot identify queued command pid {pid}")
    record = {"pid": pid, "identity": list(now), "token": token,
              "job": job, "slot": slot, "children": []}
    if witness is not None:
        record["witness"] = witness
        record["session"] = witness['session']
    _write_slot_command(root, slot, record)


def _write_slot_command(root, slot, command):
    with tempfile.NamedTemporaryFile(mode="w", dir=root, prefix=".run-command-",
                                     delete=False) as fh:
        json.dump(command, fh)
        temporary = fh.name
    os.replace(temporary, slot_command_path(root, slot))


RUN_CHILD_ENV = "HYLLA_RUN_CHILD_CONTEXT"


def launch_slot_child(argv, **kwargs):
    """Launch an explicitly owned child from the queued command, not from a process scan.

    A launch before its atomic record can survive a launcher crash. No handshake closes
    that window; such an unbound external holder stays kept, never adopted later.
    """
    try:
        context = json.loads(os.environ[RUN_CHILD_ENV])
        root, job, slot, token, fd = (context[k] for k in
                                      ("root", "job", "slot", "token", "fd"))
    except (KeyError, ValueError, TypeError) as error:
        raise LaneError(f"external child: missing or malformed run context: {error}") from None
    if not isinstance(root, str) or not os.path.isabs(root) \
            or not isinstance(job, str) or not lanetest.valid_job(job) \
            or type(slot) is not int or slot < 0 or not isinstance(token, str) or not token:
        raise LaneError("external child: malformed run binding")
    lock = os.path.join(root, f".hylla-run-slot-{slot}.lock")
    with _queue_held(root) as state:
        holder = lanetest.bound_run(state, job, slot, token)
        command = lanetest.read_bound_command(root, holder)
        # The start alone, as in `_gone`: the record may hold the name from before a re-exec.
        if command["pid"] != os.getpid() or \
                command["identity"][0] != (lanetest.identity(os.getpid()) or (None,))[0]:
            raise LaneError("external child: only the recorded queued command may launch it")
        if type(fd) is not int:
            raise LaneError("external child: malformed slot descriptor")
        opened, named = os.fstat(fd), os.stat(lock)
        if (opened.st_dev, opened.st_ino) != (named.st_dev, named.st_ino):
            raise LaneError("external child: slot descriptor does not name its lease")
        if not argv or not os.path.isabs(argv[0]):
            raise LaneError("external child: an absolute executable is required")
        expected = os.path.realpath(argv[0])
        if "pass_fds" in kwargs or kwargs.get("close_fds") is False:
            raise LaneError("external child: lease inheritance is owned by this launch API")
        child = subprocess.Popen(argv, pass_fds=(fd,), **kwargs)
        now = lanetest.identity(child.pid)
        exe = lanetest.executable(child.pid)
        if now is None or exe != expected or lanetest.identity(child.pid) != now:
            raise LaneError(f"external child pid {child.pid}: launch identity/executable not proven; "
                            "not registered, child may remain running")
        command["children"].append({"job": job, "slot": slot, "token": token,
                                    "pid": child.pid, "identity": list(now), "exe": exe})
        _write_slot_command(root, slot, command)
        return child


def _gone(pid, identity):
    """Whether the process recorded as `pid` with `identity` has ended. A process that exists but
    cannot be read counts as running: a wrong "gone" would end a live run's processes. The start
    alone decides, since exec keeps it and changes the name: an interpreter that re-execs itself
    at start can be recorded under the name it had before."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    except PermissionError:
        return False
    now = lanetest.identity(pid)
    return now is not None and now[0] != identity[0]


def _run_gone(root, holder):
    """Whether the run holding `holder`'s slot has ended: its wrapper AND the command it started.
    A killed wrapper's command keeps its slot on purpose. Only a command record carrying this
    holder's token speaks for it: one missing (an older runner's run, a wrapper that died before
    writing it) or left by an earlier run in the slot means not gone."""
    if not _gone(holder["pid"], holder["identity"]):
        return False
    try:
        with open(slot_command_path(root, holder["slot"])) as fh:
            command = json.load(fh)
    except (OSError, ValueError):
        return False
    if not isinstance(command, dict) or command.get("token") != holder["token"] \
            or type(command.get("pid")) is not int \
            or not isinstance(command.get("identity"), list):
        return False
    return _gone(command["pid"], command["identity"])


@contextlib.contextmanager
def _queue_held(root):
    """The run queue's state under its lock, or None, still under the lock, when no queue was
    ever written: then nothing holds a slot, and no run is admitted until the lock is let go."""
    if os.path.exists(os.path.join(root, QUEUE_STATE)):
        with queue_state(root) as state:
            yield state
        return
    with open(os.path.join(root, QUEUE_LOCK), "a+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield None


def _slot_run(root, holder, report):
    """The state of `holder`'s slot: "free" when nothing holds it, else whether its run is "live"
    or "ended" (`_run_gone`). A run `ps` cannot read is taken as live, and said in `report["failed"]`: a
    wrong "ended" would end a live run's processes."""
    probe = queue_slot(root, holder["slot"])
    if probe is not None:
        probe.close()
        return "free"
    try:
        return "ended" if _run_gone(root, holder) else "live"
    except lanetest.LaneTestError as e:
        report["failed"].append((f"run slot {holder['slot']} of {holder['job']}",
                                 f"cannot tell whether its run ended, so it is taken as live: {e}"))
        return "live"


def end_dead_runs_leftovers(job, root, out, orphans=False):
    """End what the job's own build dirs left holding the slots of its ended runs (`_run_gone`),
    then drop the free slots; with `orphans`, and no run of the job live, end its build dirs'
    orphans too (`lanetest.build_dir_orphans`). Returns {"killed", "kept", "failed", "live"}:
    `live` when a run of the job still holds a slot.

    WHY under the queue lock throughout, the live check, the listing and the TERM alike: no run
    is admitted meanwhile, so none can take a slot this pass frees, or launch an app the listing
    then finds, and lose its own processes to the same pass. A slot free already is skipped.
    Every leftover is signalled first and waited for together (`lanetest._term_all`), so the
    lock is held about one grace, never one per leftover.
    WHY one bound for the whole pass (`lanetest.PassBound`, LEFTOVER_PASS_S): every admission
    waits on the lock. It is checked before every step that reads a process: each run slot (an
    older name's too), each candidate, and each TERM. Past it nothing more is judged or
    signalled; what is left is reported, once. Each read is bounded on its own: an `identity` is
    three `ps` of PS_TIMEOUT_S, an `lsof` 10 s. So the lock is held at most LEFTOVER_PASS_S plus
    70 s: either the costliest step under way when the bound passed (a slot whose run is read as
    ended, two `identity`, then its lease listed, one `lsof`), after which nothing is signalled;
    or, every step done before it, the last `identity` before a TERM (30 s), one TERM_GRACE_S,
    and one `identity` under way when that grace ends (30 s). The waiters are not read here: the
    queue's own wait prunes them."""
    report = {"killed": [], "kept": [], "failed": [], "live": False}
    if not orphans and not os.path.exists(os.path.join(root, QUEUE_STATE)):
        return report
    with _queue_held(root) as state:
        bound = lanetest.PassBound(job, report)
        targets = []
        stored = (state or {"holders": []})["holders"]
        holders = [h for h in stored if h["job"] == job]
        # An older runner's stored name such as `<job>-rel` builds into this job's `-rel` dir, so
        # its live run counts as this job's: its apps look like this job's orphans.
        aliases = {job + s for s in lanetest.BUILD_SUFFIXES}
        aliased = [h for h in stored if h["job"] in aliases]
        for i, holder in enumerate(aliased):
            if bound.past(f"{len(aliased) - i} run slot(s) of an older name of {job} not judged"):
                break
            if _slot_run(root, holder, report) == "live":
                report["live"] = True
        for i, holder in enumerate(holders):
            if bound.past(f"{len(holders) - i} run slot(s) of {job} not judged"):
                break
            run = _slot_run(root, holder, report)
            if run == "live":
                report["live"] = True
            if run != "ended":
                continue
            lock = os.path.join(root, f".hylla-run-slot-{holder['slot']}.lock")
            try:
                targets += lanetest.lease_leftovers(job, lock, root, report, bound)
            except Exception as e:  # noqa: BLE001 - one unreadable slot never stops the rest
                report["failed"].append((lock, f"{type(e).__name__}: {e}"))
        if orphans and not report["live"] and not bound.past("every build-dir orphan not judged"):
            try:
                targets += lanetest.build_dir_orphans(job, root, report, bound)
            except Exception as e:  # noqa: BLE001 - the slots' leftovers are still ended
                report["failed"].append((f"orphans of {job}'s build dirs",
                                         f"{type(e).__name__}: {e}"))
        lanetest._term_all(targets, report, bound)
        if state is not None:
            queue_prune(state, root, waiters=False)
    for label in report["killed"]:
        out(f"run {job}: ended {label}")
    for label, why in report["kept"]:
        out(f"run {job}: kept {label}: {why}")
    for label, why in report["failed"]:
        out(f"run {job}: could not end {label}: {why}")
    return report


class WitnessCommand:
    """Wait for the exact command through its session leader's private channel."""

    def __init__(self, command, slot, cwd, env, owner, root, row, job, out):
        import socket
        self.channel, peer = socket.socketpair()
        self.channel.settimeout(lanetest.PS_TIMEOUT_S)
        self.buffer = b''
        self.status = None
        try:
            self.keeper = subprocess.Popen(
                [sys.executable, '-B', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'queued_run_witness.py'),
                 str(peer.fileno()), str(slot.fileno()), *command],
                pass_fds=(peer.fileno(), slot.fileno()), start_new_session=True, cwd=cwd, env=env)
        except BaseException:
            self.channel.close()
            raise
        finally:
            peer.close()
        owner.callback(self.close)
        if self.receive(lanetest.PS_TIMEOUT_S) != {'ready': self.keeper.pid}:
            raise LaneError('queued run witness handshake failed')
        # No command may launch until a complete live witness record is verified.
        for attempt in range(RUN_IDENTITY_TRIES):
            try:
                now = lanetest.identity(self.keeper.pid)
                exe = lanetest.executable(self.keeper.pid)
                if now is None or os.getsid(self.keeper.pid) != self.keeper.pid:
                    raise LaneError('queued run witness is not a live session leader')
                self.witness = {'pid': self.keeper.pid, 'identity': list(now),
                                'exe': exe, 'session': self.keeper.pid}
                record_slot_command(root, row['slot'], self.keeper.pid, row['token'], job,
                                    witness=self.witness)
                with open(slot_command_path(root, row['slot'])) as fh:
                    recorded = json.load(fh)
                if recorded.get('witness') != self.witness or any(
                        recorded.get(key) != value for key, value in
                        (('job', job), ('slot', row['slot']), ('token', row['token']))):
                    raise LaneError('queued run witness record proof failed')
                lanetest._witness_valid(recorded)
                break
            except lanetest.PsTimeout as error:
                out(f'run {job}: cannot record witness pid {self.keeper.pid}: {error}; '
                    f'identity verification attempt {attempt + 1} of {RUN_IDENTITY_TRIES}')
                if attempt == RUN_IDENTITY_TRIES - 1:
                    raise
        self.channel.sendall(b'launch\n')
        launched = self.receive(lanetest.PS_TIMEOUT_S)
        if type(launched.get('pid')) is not int or launched['pid'] <= 1:
            raise LaneError(f'run {job}: cannot start command: {launched}')
        self.pid = launched['pid']

    def receive(self, timeout):
        import select
        deadline = time.monotonic() + timeout
        while b'\n' not in self.buffer:
            if not select.select([self.channel], [], [], max(0, deadline - time.monotonic()))[0]:
                raise subprocess.TimeoutExpired('queued command witness', timeout)
            part = self.channel.recv(4096)
            if not part:
                raise LaneError('queued run witness ended without command status')
            self.buffer += part
        line, self.buffer = self.buffer.split(b'\n', 1)
        try:
            message = json.loads(line)
        except ValueError as error:
            raise LaneError(f'malformed queued witness response: {error}') from None
        if not isinstance(message, dict):
            raise LaneError('malformed queued witness response')
        return message

    def wait(self, timeout):
        if self.status is None:
            message = self.receive(timeout)
            if type(message.get('exit')) is not int:
                raise LaneError(f'queued witness returned no exit status: {message}')
            self.status = message['exit']
        return self.status

    def poll(self):
        try:
            return self.wait(0)
        except subprocess.TimeoutExpired:
            return None

    def close(self):
        try:
            self.channel.shutdown(1)
        except OSError:
            pass  # The keeper may already have ended; it is never signalled here.
        self.channel.close()
        try:
            self.keeper.wait(timeout=lanetest.PS_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            # A live command still owns its keeper and lease. Never claim it was cleaned up.
            _say(f'queued witness pid {self.keeper.pid} still owns a live command; kept')


def _held_run(job, command, cwd, env, root, slot, row, boots, load, sleep, clock, out, procs,
              sample_s, wall, witness_owner):
    """Start the command holding `slot` (and the boot slot when it boots a simulator), sampling
    load and process count into `row` until it ends; its raw wait status."""
    with contextlib.ExitStack() as boot:
        if boots:
            # One simulator boots at a time on this host: the boot holds the machine's boot slot
            # as well as its queue slot.
            out(f"run {job}: the command boots a simulator; taking the one boot slot")
            boot.enter_context(sim_boot_slot(job, root, load=load, wait_s=SIM_BOOT_WAIT_S,
                                             poll_s=SIM_BOOT_POLL_S, sleep=sleep, clock=clock))
        # The child inherits the lease: killing this wrapper cannot free a running child's slot.
        try:
            env = dict(env)
            env[RUN_CHILD_ENV] = json.dumps({"root": root, "job": job, "slot": row["slot"],
                                               "token": row["token"], "fd": slot.fileno()})
            with _queue_held(root):
                child = WitnessCommand(command, slot, cwd, env, witness_owner, root, row, job, out)
                try:
                    record_slot_command(root, row["slot"], child.pid, row["token"], job,
                                        witness=child.witness)
                except (lanetest.LaneTestError, OSError) as error:
                    out(f"run {job}: cannot record command pid {child.pid}: {error}; "
                        "external launch binding unavailable; release takes the run as live")
        except OSError as e:
            row.update(ended_at=_stamp(wall()), exit=f"not started: {e.strerror}")
            history_write(root, row)
            raise LaneError(f"run {job}: cannot start command ({e.strerror})") from None
        try:
            while True:
                peaks = (row["peak_load1"], row["peak_load5"], row["peak_procs"])
                now_load = tuple(round(v, 2) for v in load())
                count = run_procs(child.pid, procs)
                row["samples"] += 1
                row["peak_load1"] = max(row["peak_load1"], now_load[0])
                row["peak_load5"] = max(row["peak_load5"], now_load[1])
                row["peak_procs"] = max(row["peak_procs"], count or 0)
                # Written when a peak rises, so a killed wrapper's row still holds its worst moment.
                if (row["peak_load1"], row["peak_load5"], row["peak_procs"]) != peaks:
                    history_write(root, row)
                try:
                    return child.wait(timeout=sample_s)
                except subprocess.TimeoutExpired:
                    continue
        except BaseException:
            # WHY RECORD, NOT WAIT: the person who interrupted wants the wrapper gone, and a child
            # that ignores the interrupt could hold it for hours. A short grace lets a child that
            # honours it end first, so its row says it ended; one still alive keeps its slot (it
            # holds the lease), so its row must not say it ended.
            # Whether the grace runs out or a second interrupt comes, the poll below says what is
            # true, and the first error is the one raised.
            try:
                child.wait(timeout=INTERRUPT_GRACE_S)
            except BaseException:  # noqa: BLE001 - see above
                pass
            if child.poll() is None:
                row["exit"] = f"wrapper interrupted; child {child.pid} still running"
                history_write(root, row)
            raise


def main(argv):
    ap = argparse.ArgumentParser(prog="lanes.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("--repo", help="the repository to act on; default the one this tool lives in "
                                   "(another repository's lane needs it named: `--repo <bage>`)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    run = sub.add_parser("run", help="wait for machine load and a FIFO heavy-run slot")
    run.add_argument("--main", action="store_true",
                     help="start the command in the main checkout; <job> is then only the "
                          "queue label (refused from inside a lane)")
    run.add_argument("job")
    run.add_argument("command", nargs=argparse.REMAINDER)
    queue = sub.add_parser("queue", help="show heavy-run holders, waiters and settings")
    queue.add_argument("--load-limit", type=float)
    queue.add_argument("--slots", type=int)
    queue.add_argument("--simulator-weight", type=int,
                       help="budget holders per owned simulator; positive integer; idle only")
    queue.add_argument("--budget-capacity", type=int,
                       help="positive parallelism capacity; default logical cores; idle queue only")
    queue.add_argument("--wait-s", type=float)
    queue.add_argument("--no-deadline", action="store_true",
                       help="explicitly remove an idle queue's finite deadline")
    queue.add_argument("--poll-s", type=float)
    queue.add_argument("--load1-limit", type=float,
                       help="admit only with load1 under this; any time, read on every look")
    queue.add_argument("--pressure-max", type=int,
                       help="admit only with memory pressure at most this; 0 is valid")
    queue.add_argument("--free-memory-min-pct", type=float,
                       help="admit only with at least this percent of memory free; over 0, to 100")
    queue.add_argument("--app-memory-limit-bytes", type=int,
                       help="stop a test app whose footprint goes over this")
    queue.add_argument("--sim-boot-load1-limit", type=float,
                       help="boot a simulator only with load1 under this; any time, read on every "
                            "look")
    queue.add_argument("--lane-cap", type=int, metavar="N",
                       help="the most live lanes `new` mints; each landing lowers it by one to "
                            "the floor; any time")
    queue.add_argument("--lane-cap-floor", type=int, metavar="N",
                       help="the lowest the lane cap falls to by landings; at most the cap")
    queue.add_argument("--history", type=int, nargs="?", const=20, metavar="N",
                       help="show the last N runs (default 20, 0 for every kept row): job, "
                            "admission load, memory pressure, free memory and block time, budget, "
                            "peak load and process count, end and exit; then the memory stops")
    priority = sub.add_parser("priority", help="set a job's priority for the next admission")
    priority.add_argument("job")
    priority.add_argument("value", type=int, help="higher goes first; equal priorities stay FIFO")
    seed = sub.add_parser("seed")
    seed.add_argument("action", choices=("status", "refresh"))
    seed.add_argument("--set", action="append", choices=sorted(SETS), dest="sets")
    seed.add_argument("--steps")
    seed.add_argument("--base", default="main")
    # No abbreviations: a prefix of `--owner-pid` must never pass a session name as a pid.
    n = sub.add_parser("new", allow_abbrev=False)
    n.add_argument("job")
    n.add_argument("--owner", dest="session",
                   help="the session that owns the lane (orch, b-d1, ...); `lanes.py note` "
                        "changes it")
    n.add_argument("--set", action="append", choices=sorted(SETS), dest="sets")
    n.add_argument("--allow-stale-seed", action="store_true")
    n.add_argument("--no-pnpm", action="store_true")
    n.add_argument("--docs", action="store_true",
                   help="a lane that builds nothing: no build dirs, no seed, no node_modules")
    n.add_argument("--base", help=f"default main; {FOREIGN_BASE} for another repository's lane "
                                  "(`--repo <path>`)")
    n.add_argument("--owner-pid", type=int)
    n.add_argument("--card", required=True,
                   help="the board card this lane serves; recorded with a day's lease")
    k = sub.add_parser("keep", help="keep an unmerged lane past its lease, by a ruling, until a date")
    k.add_argument("job")
    k.add_argument("--card", required=True, help="the card that holds the keep")
    k.add_argument("--ruling", required=True, help="the DL entry or card that rules it be kept")
    k.add_argument("--until", help="YYYY-MM-DD (end of that day, UTC); default seven days")
    rn = sub.add_parser("renew", help="lease the lane another day: its work goes on")
    rn.add_argument("job")
    rn.add_argument("--card", help="the card it serves; required when none is recorded")
    nt = sub.add_parser("note", allow_abbrev=False,
                        help="record a lane's owner session and its next step")
    nt.add_argument("job")
    nt.add_argument("--owner", help="the session that owns the lane")
    nt.add_argument("--next", dest="next_step", help="the lane's next step, one line")
    sub.add_parser("board", help="every live lane, by queue priority then oldest last commit")
    for verb in ("env", "cli", "graph"):
        sub.add_parser(verb).add_argument("job")
    rl = sub.add_parser("release", help="end the job's apps and simulators and delete its test dir")
    rl.add_argument("job")
    rl.add_argument("--keep-sims", action="store_true",
                    help="end only the desktop and its daemon; keep the simulators and the test dir")
    rs = sub.add_parser("reseed", help="after merging main into a lane: swap each build dir whose "
                                       "checkout moved for the current seed")
    rs.add_argument("job")
    rs.add_argument("--set", action="append", choices=sorted(SETS), dest="sets")
    rs.add_argument("--base", default="main", help="what the seed must be fresh against")
    am = sub.add_parser("after-merge", help="what the git hooks run: reseed a lane whose build "
                                            "state moved, refreshing a stale seed first")
    am.add_argument("--checkout", required=True)
    gb = sub.add_parser("gate-backend", help="print `shared` when <checkout> differs from <base>'s "
                                             "tip only in what the gate map calls prose or front "
                                             "end, else `lane`; why on stderr")
    gb.add_argument("--checkout", required=True)
    gb.add_argument("--base", default="main")
    gt = sub.add_parser("gate-tier", help="run the gate's real-app or e2e tier for a front-end-only "
                                          "<checkout> on <base>'s prebuilt binaries, no Rust built")
    gt.add_argument("tier", choices=("real-app", "e2e"))
    gt.add_argument("--checkout", required=True)
    gt.add_argument("--base", default="main")
    gt.add_argument("--filter", help="real-app: the nextest filter the recipe runs")
    gt.add_argument("--skip-report", help="real-app: write named skips for the gate verdict")
    gt.add_argument("--embedded-tests", default="[]",
                    help="real-app: JSON test-name/reason pairs from the gate map")
    gt.add_argument("command", nargs="*", help="after `--`, the load-flake runner: e2e runs it "
                                               "in place of `pnpm test:e2e`; real-app hands it "
                                               "--filter, --junit and the nextest command")
    se = sub.add_parser("shared-e2e", help="build <base>'s shared e2e binaries when <base> moved "
                                           "or one is missing, then print the dir holding them "
                                           f"(what {E2E_PREBUILT_VAR} names)")
    se.add_argument("--base", default="main")
    sa = sub.add_parser("shared-app", help="build <base>'s shared wdio desktop when <base> moved "
                                           "or a product is missing, then print its dir (what "
                                           "lanes_pair_test's shared tier runs on)")
    sa.add_argument("--base", default="main")
    pd = sub.add_parser("pdfium-dir", help="print the pdfium dir the gate hands its tests: the "
                                           "integration checkout's vendor/pdfium/lib")
    pd.add_argument("--checkout", help="default the checkout this tool lives in")
    hk = sub.add_parser("hooks", help="install (or check) the after-merge git hooks")
    hk.add_argument("action", choices=("install", "check"))
    a = sub.add_parser("app")
    a.add_argument("job")
    a.add_argument("--no-launch", action="store_true")
    a.add_argument("--env", action="append", metavar="K=V",
                   help="extra env for the app; it rides in argv, so never a secret")
    a.add_argument("--env-from", action="append", metavar="NAME", default=[],
                   help="copy NAME's value from this environment into the app's, outside argv "
                        "(an API key); refused when NAME is unset")
    a.add_argument("--wdio", action="store_true",
                   help="build with the in-app WebDriver and serve it on a free port")
    a.add_argument("--backend", choices=("auto", "main", "lane"), default="auto",
                   help="auto: main's shared build when the lane changed only front end, else "
                        "the lane's own; main forces the shared build, loudly, even over Rust "
                        "changes it then lacks")
    a.add_argument("--owner-pid", type=int,
                   help="the process the app lives as long as: it quits when that ends; default "
                        "the nearest `claude` process above this one")
    s = sub.add_parser("sim")
    s.add_argument("job")
    s.add_argument("--app", required=True)
    s.add_argument("--bundle-id", required=True)
    s.add_argument("--ttl-minutes", type=float, default=SIM_KEEPER_TTL_MIN)
    s.add_argument("--show", action="store_true",
                   help="also show the device in the simulator viewer (reused if one runs; "
                        "`release` closes one this lane opened)")
    sr = sub.add_parser("sim-recover", help="bind one interrupted mint after recorded operator "
                        "attestation; never boot, stop or delete a device")
    sr.add_argument("job")
    sr.add_argument("--udid", required=True, help="exact device identity independently verified by the operator")
    sp = sub.add_parser("sim-pick", help="print `<runtime> <device type>` that `sim` would create")
    for p in (s, sp):
        p.add_argument("--device-type", default=None,
                       help="name or identifier; omitted, the runtime's own first iPhone")
        p.add_argument("--runtime", default=None,
                       help="name or identifier; omitted, the newest available iOS runtime")
    f = sub.add_parser("focus-check")
    f.add_argument("job")
    f.add_argument("--seconds", type=float, default=focus.WATCH_S)
    f.add_argument("--sim", action="store_true", help="also watch the simulator viewer")
    d = sub.add_parser("declare", help="let a phone paired to the job's lane test desktop start "
                                       "a shipped command list")
    d.add_argument("job")
    d.add_argument("list", help="the shipped list: " + ", ".join(sorted(SHIPPED_LISTS)))
    d.add_argument("--port", type=int, help="the desktop's WebDriver port (`app --wdio` prints it)")
    d.add_argument("--check", action="store_true",
                   help="only say whether the job and list are valid; touch nothing")
    d.add_argument("--lane", metavar="CHECKOUT",
                   help="the checkout the app was built from; default the job's worktree")
    pp = sub.add_parser("pair", help="pair the job's lane simulator to its lane test desktop")
    pp.add_argument("job")
    pp.add_argument("--port", type=int, required=True,
                    help="the desktop's WebDriver port (`app --wdio` prints it)")
    pp.add_argument("--declare", metavar="LIST", dest="declare_list",
                    help="then declare this shipped list: " + ", ".join(sorted(SHIPPED_LISTS)))
    pp.add_argument("--udid", help="the lane simulator, when the job has more than one")
    pp.add_argument("--shot", metavar="PNG", help="screenshot the phone here once unlocked")
    pp.add_argument("--lane", metavar="CHECKOUT",
                    help="with --declare: the checkout the app was built from; default the job's "
                         "worktree")
    t = sub.add_parser("tap", help="tap the one element of the job's lane simulator that has "
                                   "this accessibility label")
    t.add_argument("job")
    t.add_argument("--label", required=True, help="the element's accessibility label, exactly")
    t.add_argument("--role", help="its kind, e.g. button: idb's type, AX role or role description")
    t.add_argument("--udid", help="the lane simulator, when the job has more than one")
    t.add_argument("--source", choices=("native", "web"),
                   help="web: what only the walk meets, inside a web view; native: every "
                        "other element (a keyboard key, a system prompt, a Home-screen icon)")
    w = sub.add_parser("memory-watch", help="hold one process recorded under the job to the "
                                            "declared memory limit, by exact pid")
    w.add_argument("job")
    w.add_argument("--pid", type=int, help="a process already recorded under the job")
    w.add_argument("--role", help="starts the command after -- under this name, recorded")
    w.add_argument("command", nargs="*")
    c = sub.add_parser("click", help="click the one element a CSS selector matches in the job's "
                                     "own lane test app, by AppKit's own mouse")
    c.add_argument("job")
    c.add_argument("selector", help="a CSS selector; it must match one shown element")
    c.add_argument("--words", help="keep only matches whose trimmed text is exactly this")
    c.add_argument("--port", type=int,
                   help="the app's WebDriver port; refused unless it is the one `app --wdio` "
                        "minted for this job (default: that one)")
    b = sub.add_parser("board-seed", help="put test cards on the job's lane test app's board")
    b.add_argument("job")
    b.add_argument("batch", help="JSON list of hylla_board_batch items, or {\"items\": [...]}; "
                                 "a relative path is read from <root>/hylla-lanetest-<job>/")
    b.add_argument("--attach", action="append", default=[], metavar="FILE",
                   help="a file to attach, landing in the same batch")
    b.add_argument("--attach-card", metavar="KEY",
                   help="the card the files go on; default the one card the batch creates")
    args = ap.parse_args(argv)
    if args.cmd == "run":
        _say("Use Bash run_in_background:true; subagents: run this in the foreground of a "
             "session that outlives the wait, or return it to your parent. "
             "Do not return while owning a pending background run.")
        command = args.command[1:] if args.command[:1] == ["--"] else args.command
        if args.command[:1] == ["--main"]:
            run.error("--main goes before the job: run --main <job> -- <command>")
        return queued_run(args.job, command, main=args.main)
    if args.cmd == "priority":
        queue_priority(args.job, args.value)
        return 0
    if args.cmd == "queue":
        changes = {key: getattr(args, key) for key in (*QUEUE_DEFAULTS, "budget_capacity", "simulator_weight")
                   if getattr(args, key) is not None}
        if args.no_deadline:
            if args.wait_s is not None:
                queue.error("--no-deadline and --wait-s conflict")
            changes["wait_s"] = None
        guards = {key: getattr(args, key) for key in lanetest.GUARD_FLAGS
                  if getattr(args, key) is not None}
        show_queue(changes=changes, guards=guards, sim_boot_limit=args.sim_boot_load1_limit,
                   lane_cap=(args.lane_cap, args.lane_cap_floor))
        if args.history is not None:
            if args.history < 0:
                queue.error("--history takes 0 or more")
            show_history(count=args.history)
        return 0
    if args.cmd == "board-seed" and args.attach_card and not args.attach:
        b.error("--attach-card names where --attach files go; give at least one --attach")
    if args.cmd == "declare" and not args.check and not (args.port and 0 < args.port < 65536):
        d.error("--port <webdriver port> is required: `lanes.py app <job> --wdio` and "
                "self-pair.sh print it, and nothing records it")
    if args.cmd == "pair" and not 0 < args.port < 65536:
        pp.error(f"--port {args.port} is not a TCP port")
    if args.cmd == "pdfium-dir":
        print(pdfium_dir(args.checkout))
        return 0
    if args.repo is None and args.cmd == "new":
        refuse_unnamed_other_repo(os.getcwd())
    repo = os.path.realpath(args.repo or reap.REPO)
    try:
        foreign = repo != os.path.realpath(reap.REPO) and not reap.is_home(repo)
    except reap.ReapError as e:
        raise LaneError(f"--repo {repo}: {e}") from None

    if foreign and args.cmd not in ("new", "env", "graph"):
        raise LaneError(f"`{args.cmd}` is this repository's; a lane of another repository ({repo}) "
                        "takes only new, env and graph, and builds cold with no seed")
    if args.cmd == "sim-recover":
        sim_recover_operator(args.job, args.udid)
        return 0
    if args.cmd == "app":
        # Before the settle and the build: a missing key or guard is known now, not after minutes
        # of cargo. The key first, since only its owner's shell can fix it.
        env = focus._kv(args.env)
        inherit = env_from(args.env_from, given=env)
        if not args.no_launch:
            lanetest.run_guards()
    # The commands a lane's work starts from: none builds on a dir an earlier merge left owing.
    if not foreign and args.cmd in ("env", "cli", "app", "graph"):
        settle_owed(repo, args.job)
    # A lane being worked keeps its lease (worktrees.unlanded).
    if args.cmd in ("env", "cli", "app") and os.path.isdir(_lane_path(repo, args.job)):
        worktrees.lease_from_checkout(_lane_path(repo, args.job))
    if args.cmd == "keep":
        until = worktrees.keep(repo, args.job, args.card, args.ruling, args.until)
        print(f"kept work/{args.job} until {worktrees._iso(until)} by card {args.card}, ruling "
              f"{args.ruling}")
        return 0
    if args.cmd == "renew":
        until = worktrees.renew(repo, args.job, args.card)
        print(f"leased work/{args.job} until {worktrees._iso(until)}")
        return 0
    if args.cmd == "note":
        note(repo, args.job, owner=args.owner, next_step=args.next_step)
        conf = worktrees.lane_config(repo).get(args.job, {})
        print(f"lane {args.job}: owner {conf.get('owner') or NONE_RECORDED}; next "
              f"{conf.get('next') or NONE_RECORDED}")
        return 0
    if args.cmd == "board":
        board(repo)
        return 0
    if args.cmd == "seed":
        sets = args.sets or available_sets(repo, args.base)
        _check_sets(repo, args.base, sets)
    if args.cmd == "seed" and args.action == "status":
        for set_name in sets:
            state, why = seed_status(reap._root(None), set_name, repo, args.base)
            print(f"{set_name:<9} {state:<7} {why}")
        return 0
    if args.cmd == "seed":
        steps = set(args.steps.split(",")) if args.steps else None
        times = refresh(repo, sets, steps=steps, base=args.base)
        for set_name, t in times.items():
            print(f"seed {set_name} refreshed: " + ", ".join(f"{k} {v:.0f}s" for k, v in t.items()))
        return 0
    if args.cmd == "new" and foreign:
        if args.sets or args.docs or args.allow_stale_seed:
            raise LaneError("--set, --docs and --allow-stale-seed do not apply to a lane of "
                            "another repository: it takes the root workspace, built cold")
        lane, _ = new_foreign(repo, args.job, base=args.base or FOREIGN_BASE,
                              owner=args.owner_pid, card=args.card, session=args.session)
        print(f"lane {lane}")
        print("\n".join(env_lines(args.job, repo=repo, foreign=True)))
        return 0
    if args.cmd == "new":
        base = args.base or "main"
        if args.docs:
            # A lane that compiles nothing shares nothing with a seed, so a seed's state cannot
            # make it slower or fill the volume; the stale-seed refusal has nothing to protect.
            if args.sets or args.allow_stale_seed:
                ap.error("--docs takes no --set and no --allow-stale-seed")
            lane, _ = new(repo, args.job, [], pnpm=False, base=base, owner=args.owner_pid,
                          card=args.card, session=args.session)
            print(f"lane {lane}")
            print("# docs lane: no build dir; run no cargo and no pnpm here")
            return 0
        sets = args.sets or available_sets(repo, base)
        _check_sets(repo, base, sets)
        lane, _ = new(repo, args.job, sets, allow_stale=args.allow_stale_seed,
                      pnpm=not args.no_pnpm, base=base, owner=args.owner_pid, card=args.card,
                      session=args.session)
        print(f"lane {lane}")
        print("\n".join(env_lines(args.job, repo=repo)))
        return 0
    if args.cmd == "env":
        print("\n".join(env_lines(args.job, repo=repo, foreign=foreign)))
        return 0
    if args.cmd == "reseed":
        for set_name, (outcome, why) in reseed(repo, args.job, args.sets, base=args.base).items():
            print(f"{outcome} {set_name}: {why}")
        return 0
    if args.cmd == "after-merge":
        # git exports these to hooks; inherited, they would point every `git -C` below at the
        # hook's own checkout.
        for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX", "GIT_COMMON_DIR"):
            os.environ.pop(k, None)
        got = after_merge(repo, args.checkout)
        for set_name, (outcome, why) in got.items():
            print(f"after-merge: {outcome} {set_name}: {why}")
        return 0
    if args.cmd == "gate-backend":
        backend, why = gate_backend(args.checkout, args.base)
        print(f"gate backend: {backend} ({why})", file=sys.stderr)
        print(backend)
        return 0
    if args.cmd == "gate-tier":
        return gate_tier(repo, args.checkout, args.tier, base=args.base, filter_expr=args.filter,
                         command=args.command, embedded_tests=args.embedded_tests,
                         skip_report=args.skip_report)
    if args.cmd == "shared-e2e":
        print(shared_e2e(repo, base=args.base))
        return 0
    if args.cmd == "shared-app":
        print(shared_app(repo, True, base=args.base)[0])
        return 0
    if args.cmd == "hooks" and args.action == "check":
        problems = hooks_problems(repo)
        print("\n".join(problems) or "lane hooks installed (after-merge, lease, graph rebuild)")
        return 1 if problems else 0
    if args.cmd == "hooks":
        changed = install_hooks(repo)
        print("\n".join(f"installed {p}" for p in changed) or "lane hooks already current")
        return 0
    if args.cmd == "graph":
        lane = _lane_path(repo, args.job)
        if not os.path.isdir(lane):
            raise LaneError(f"no lane at {lane}")
        build_graph(lane, args.job)
        print(lanegraph.query_line(lane))
        return 0
    if args.cmd == "cli":
        exe, data, secs = build_cli(repo, args.job)
        print(f"built in {secs:.0f}s\nHYLLA_DATA_DIR={data} {exe}")
        return 0
    if args.cmd == "app":
        owner = None if args.no_launch else owner_pid(args.owner_pid)
        shared, why = app_backend(repo, args.job, args.backend)
        print(f"backend: {'main' if shared else 'lane'} ({why})")
        if shared:
            bundle, conf, data, dev = shared_bundle(repo, args.job, wdio=args.wdio)
            env.update(dev)
            print(f"bundled {bundle} from the shared build, no Rust compiled "
                  f"({conf['identifier']}); front end served at {dev[DEV_URL_VAR]}")
        else:
            bundle, conf, data, secs = build_app(repo, args.job, wdio=args.wdio)
            print(f"built {bundle} in {secs:.0f}s ({conf['identifier']})")
        if not args.no_launch:
            if args.wdio:
                env.setdefault("TAURI_WEBDRIVER_PORT", str(_free_port()))
            pid, verdict, parked = launch_app(args.job, bundle, conf, data, env=env,
                                              inherit=inherit, owner=owner)
            if inherit:
                print("passed outside argv: " + ", ".join(sorted(inherit)))
            print(f"launched pid {pid} in the background, HYLLA_DATA_DIR={data}; it quits when "
                  f"owner pid {owner} ends, or at `lanes.py release {args.job}`")
            print(parked)
            if args.wdio:
                print(f"WebDriver: http://127.0.0.1:{env['TAURI_WEBDRIVER_PORT']}")
            print(focus.describe(verdict))
            return 1 if focus.failed(verdict) else 0
        return 0
    if args.cmd == "sim-pick":
        print(" ".join(sim_pick(sim_runtimes(), args.runtime, args.device_type)))
        return 0
    if args.cmd == "sim":
        udid, keeper, line, verdict, viewer = sim_run(args.job, args.app, args.bundle_id,
                                                      args.device_type, args.runtime,
                                                      args.ttl_minutes * 60, show=args.show)
        print(f"simulator {udid} owned by keeper pid {keeper}; launched: {line}")
        if viewer:
            print(f"viewer pid {viewer[0]} " + ("opened in the background; `release` closes it"
                                                if viewer[1] else "already ran; reused, not ours"))
        else:
            print(f"headless: `xcrun simctl io {udid} screenshot <file.png>` needs no viewer")
        print(focus.describe(verdict))
        return 1 if focus.failed(verdict) else 0
    if args.cmd == "focus-check":
        return focus_check(args.job, args.seconds, args.sim)
    if args.cmd == "declare" and args.check:
        try:
            lanetest.check_job(args.job)
        except (lanetest.LaneTestError, reap.ReapError) as e:
            raise DeclareRefused(str(e)) from None
        seed, commands = shipped_list(lane_checkout(repo, args.job, args.lane), args.list)
        print(f"{args.list} ships {len(commands)} commands ({seed})")
        return 0
    if args.cmd == "declare":
        got = declare(lane_checkout(repo, args.job, args.lane), args.job, args.list, args.port)
        print(f"declared {args.list} on {got['identifier']}: {len(got['commands'])} commands "
              f"(pid {got['pid']}, {os.path.join(got['data'], 'settings.db')}) from {got['seed']}")
        print("\n".join("  " + c for c in got["commands"]))
        return 0
    if args.cmd == "pair":
        pair(lane_checkout(repo, args.job, args.lane), args.job, args.port,
             declare_list=args.declare_list, udid=args.udid, shot=args.shot)
        return 0
    if args.cmd == "tap":
        tap(args.job, args.label, role=args.role, udid=args.udid, source=args.source)
        return 0
    if args.cmd == "memory-watch":
        return memory_watch(args.job, pid=args.pid, role=args.role, command=args.command)
    if args.cmd == "click":
        click(args.job, args.selector, words=args.words, port=args.port)
        return 0
    if args.cmd == "board-seed":
        got = board_seed(args.job, args.batch, args.attach, args.attach_card)
        for card in got["cards"]:
            print(f"card {card}")
        print(f"landed {len(got['outcomes'])} item(s) from {got['batch']} in {got['data']} with "
              f"{got['exe']}")
        return 0
    if args.cmd == "release":
        report = lanetest.release(args.job, keep_sims=args.keep_sims, leftovers=True)
        print(lanetest.format_release(report) or f"nothing recorded for {args.job}")
        return 1 if report["failed"] else 0
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except DeclareRefused as e:
        print(f"lanes: declare refused: {e}", file=sys.stderr)
        sys.exit(3)
    except BoardSeedRefused as e:
        print(f"lanes: board-seed refused: {e}", file=sys.stderr)
        sys.exit(3)
    except PairRefused as e:
        print(f"lanes: pair refused: {e}", file=sys.stderr)
        sys.exit(3)
    except TapRefused as e:
        print(f"lanes: tap refused: {e}", file=sys.stderr)
        sys.exit(3)
    except ClickRefused as e:
        print(f"lanes: click refused: {e}", file=sys.stderr)
        sys.exit(3)
    except MemoryWatchRefused as e:
        print(f"lanes: memory-watch refused: {e}", file=sys.stderr)
        sys.exit(3)
    except (LaneError, reap.ReapError, lanetest.LaneTestError, worktrees.WorktreeError,
            focus.FocusError, lanegraph.GraphError) as e:
        print(f"lanes: {e}", file=sys.stderr)
        sys.exit(1)
