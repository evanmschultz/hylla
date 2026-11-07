"""Reap build scratch the moment its lane or unit is finished, and refuse new lanes on a filling disk.

Scratch this owns, by EXACT name and nothing else:
    <root>/hylla-gate-lane-<lane>[<suffix>]    a lane's cargo target dirs, one per LANE_BUILD_SUFFIXES
    <root>/hylla-gate-mut-<unit>[-tauri]       a reviewer's cargo target dirs
    <root>/mut<N>-<unit>                       a reviewer's `cp -c -R` repo copy
    <root>/hylla-gate, -tauri, -mobile         the standing gate dirs, never deleted

WHY DECLARED ROOTS: where build scratch lives is the machine's choice (a capped volume, an external
disk), never a compiled path. `<root>` is CASCADE_SCRATCH_ROOT, required by every command that
creates, lists or deletes scratch; undeclared refuses naming it. CASCADE_SCRATCH_REQUIRE_MOUNT=1
also refuses a root that is not a mounted volume, so an unmounted volume fails loud instead of
filling the boot disk through its empty mount point. Claude's own session dirs,
`claude-<uid>/<project>/<session>`, live where the harness puts them: CASCADE_SESSION_SCRATCH_ROOT,
or `<root>/.hylla-session-scratch-root` written once by `reap.py set-session-root <path>` so that
every session reads the same declaration instead of whichever shell happened to export one. Swept
only when one of the two declares it. `reap.py where` prints the resolved paths.

WHY A MARKER ON TOP OF THE DECLARATION: the sweep's general arm deletes idle `hylla-*` / `cas-*` /
`bage-gate-*` children of the root, so a root declared one directory too high (a projects dir holding
`hylla-planning`) would delete real repositories. A declaration is one typo away from that; the
marker is not. A root is valid only while `<root>/.hylla-scratch-root` is a regular file whose content
is that root's resolved path, written only by `reap.py init-root <path>`. A marker copied or moved
elsewhere names the wrong path and refuses. Every create, sweep and delete re-reads it. `init-root`
refuses `/`, `/Users`, `/Volumes`, $HOME and its ancestors, the repository, its ancestors and anything
inside it, a dir holding `.git`, and a non-empty dir unless every child is a scratch name this owns or
volume metadata (`.Spotlight-V100`, `.fseventsd`, ...): a fresh volume or an existing scratch root
passes, a projects dir never does.

WHY EXACT NAMES: an in-use lane and trash look identical from here (HYLLA §11), so this deletes only
what a finished lane or unit provably owns. Reaping U1 compares the parsed id for equality, so U10,
U1b and `mut20-U1-base.log` never match. The standing dirs are excluded by name as well as by pattern,
so neither guard alone can reach them. Nothing outside the declared roots is ever a candidate,
symlinks are refused rather than followed, and a missing dir is simply not reported.

WHY AN ENV VAR FOR THE DISK MINIMUM: the scratch root is already declared as a variable in the
launching environment, which is read at the moment of the check with no file to locate, parse, or let
drift from the shell that launches lanes. No value is compiled in: an absent declaration refuses and
names the variable.

WHY THE VARIABLES KEEP THE `CASCADE_` NAME: they are declared outside this tree, in the launching
shell and the untracked `.claude/settings.local.json`; renaming them here alone would make every
declared root read as undeclared.

SWEEP deletes without asking, but only what is provably finished, and prints every deletion and
every keep with its reason:
    hylla-gate-lane-<lane>[-<any suffix>]  when no registered `WORKTREE_PREFIX*` worktree owns the
                                           name, re-asked at the moment of the delete — idle-free,
                                           because ownership is DECIDABLE and a decidable question
                                           is never answered by a timer
    hylla-gate-mut-<unit>[-<suffix>], mut<N>-<unit>[<suffix>] (and legacy mut copies under the
    session root's claude-<uid>/)          when the unit is not in the live registry AND idle
    <name>-gate-lane-<job>                 another repository's lane (`lanes.py --repo`), when it
                                           carries the owner stamp `.hylla-lane-owner.json` and no
                                           registered lane worktree of THAT repository owns <job>;
                                           an unreadable stamp or repository keeps; an unstamped
                                           one falls to the idle arm below. <name>-gate- must be
                                           in SWEEP_PREFIXES, or `lanes.py` refuses the lane
    hylla-lanetest-<job>                   when no registered lane worktree owns <job> AND idle, through
                                           `lanetest.release`: recorded processes stopped by exact
                                           pid + identity, `cas-sim-<job>-*` simulators deleted;
                                           one with no marker, or a loose
                                           hylla-lanetest-<job>.log file: NEVER, listed with size
                                           and age, since a card may cite it
    hylla-seeds                            NEVER: lanes.py's warm seeds, idle by design
    hylla-evidence-* (dir or file)         NEVER on any other deleting path: agent evidence. The
                                           sweep deletes an evidence DIR only when its
                                           .hylla-evidence-card names cards and every one has a
                                           marker in hylla-cards-done/; it flags a copied data
                                           dir (hylla.db, lsp-workspaces), report only
    hylla-cards-done                       NEVER: the done-card markers
    hylla-test-apps/<id>.app               idle, its <id>.lock claim free and no process in it:
                                           `lsregister -u`, then deleted; the folder and every
                                           .lock NEVER
    ~/Library/Developer/Xcode/DerivedData/<dir>
                                           when its info.plist's WorkspacePath lies in a lane
                                           that no longer exists (sweep and land.py's reap);
                                           anything else there is never judged
    hylla-* / cas-* / bage-gate-* dirs under the scratch root
                                           when idle
SESSION SCRATCH IS REPORTED, NEVER DELETED: `<session root>/claude-<uid>/<project>/<session-uuid>/`
is listed with its size. A running session holds nothing open there between tool calls and may write
nothing for days, so neither mtime nor `lsof` can say it ended; a person deletes a large one.
LEASED = a `.hylla-lease` inside naming a live pid (`reap.py lease`): kept by every deleting path,
however idle, because an agent's scratch is held by no process between its tool calls. A lease
that cannot be read keeps; a dead owner's lease is no lease.
IDLE = newest mtime in the top two levels older than the declared CASCADE_REAP_IDLE_HOURS AND no
process holds a cwd or open file inside, per ONE `lsof` snapshot. Lane dirs are NOT held to it: a
lane nothing owns can never be owned again, and the window a fresh mtime used to cover — a raw
`git worktree add` landing after the listing — is closed instead by re-asking git immediately before
each lane delete. Every undecidable case KEEPS: no lsof snapshot keeps everything, a failed `git worktree list` keeps every
lane dir, and a path holding a byte lsof
does not print verbatim (anything but printable ASCII, or `\\` / `^`, which its escapes produce) is
never deleted, since lsof's listing of it cannot be matched back. Lane ownership is a PREFIX match
(`qr-phone` owns `qr-phone-mobile`), because a suffix and a longer lane name are indistinguishable
from the dir name.

WHY THE SWEEP HOLDS cas-worktrees.lock from the worktree listing through the last lane-dir deletion:
`worktrees.create` registers lanes under the same lock, so no lane can appear between the listing
that says a lane dir is unowned and the delete. The lsof snapshot is taken BEFORE the listing, so a
lane registered while lsof runs is still seen by the listing. `create` sweeps inside its own hold
and passes `hold_worktrees_lock=False`; flock does not nest across file descriptions.

CASCADE_REAP_CONFINE_ROOT, when set, confines every root and every delete to that dir and raises
otherwise, never recorded as a mere failure: the test suites set it so that a test forgetting to pass
its own root fails loud instead of sweeping the real scratch.

A failed delete is recorded and the sweep continues: one unremovable dir must not strand the rest of
a full disk. The CLI prints every deletion and every failure and exits non-zero on any failure.

WHY A LIVE REGISTRY FOR UNITS: a unit's reviewer scratch has no worktree to prove it live, and a
unit mid-review can sit untouched for hours. The registry lives in the git common dir, beside
`cas-worktrees.lock`: every worktree sees one copy, git never tracks it, and no sweep can reach it.

UNKNOWN top-level names — anything no arm above recognises (`review-*`, `dogfood-*`, `.pnpm-store`,
`*.app`, stray files) — are REPORTED with size, newest mtime and held state, and never deleted: they
are where evidence lives, and the owner decides.

NEVER_CLEAN (`hylla-gate-lane-dev-phone-tauri`, the developer's Dev app) is refused by EVERY
deleting path — sweep, `lane`, clean-targets and land.py — through `protected_refusal`, whether or
not anything holds it: lsof sees the app only while it runs.

CLEAN-TARGETS runs `cargo clean` on every `hylla-gate-lane-*` build dir nothing is using, whether or
not its lane worktree still exists. Dirty source in a lane does not matter: it removes build output
only, so a wrong guess costs a rebuild, never work. It keeps a dir a process holds, a held cargo build
lock, a dir without cargo's own CACHEDIR.TAG (or `lanes.py`'s seed stamp, which it tags first), a
symlink, NEVER_CLEAN, and the standing gate dirs unless --standing.

    python3 -B reap.py sweep [--dry-run] [--trim-standing]
    python3 -B reap.py schedule install|remove|show
                                          the launchd agent that runs `sweep` (never
                                          --trim-standing) hourly from this checkout, with the declared
                                          CASCADE_* names only; log: <root>/hylla-reap-sweep.log
    python3 -B reap.py clean-targets [--dry-run] [--standing]
    python3 -B reap.py live add|rm <unit>  mark a unit under review live / finished
    python3 -B reap.py live ls
    python3 -B reap.py unit <unit_id>     delete one finished unit's reviewer scratch
    python3 -B reap.py lane <lane>        delete a removed lane's build dirs, every suffix in
                                          LANE_BUILD_SUFFIXES; refuses a live lane
    python3 -B reap.py orphans            print `lane <x>` / `unit <y>` lines, each a valid reap argv
    python3 -B reap.py evidence <name> --card <key> [--card <key> ...]
                                          make <root>/hylla-evidence-<name> and record the cards
                                          that cite it; the sweep deletes it once every one of
                                          them is marked done
    python3 -B reap.py evidence-done <key>
                                          mark a card done (the orchestrator, on a move to Done or
                                          Archive); evidence citing only done cards is swept
    python3 -B reap.py evidence-report    list every hylla-evidence-* entry with size and age,
                                          oldest first; REPORT ONLY
    python3 -B reap.py free               check the declared free-space minimum
    python3 -B reap.py where              print the resolved scratch paths for agent briefs
    python3 -B reap.py root               print the resolved, marker-verified scratch root
    python3 -B reap.py lease <name> [--owner-pid P]
                                          make <root>/<name> (a hylla-/cas-/bage-gate- name no
                                          other arm owns) and lease it to P, default the Claude
                                          session above; renewing your own lease is the same call
    python3 -B reap.py cargo-pin [<checkout>]
                                          write <checkout>/.hylla/cargo-tauri.toml, pinning the
                                          app's un-overridden builds to <root>/hylla-gate-tauri
    python3 -B reap.py init-root <path>   write the marker that makes <path> a valid scratch root
    python3 -B reap.py set-session-root <path>
                                          record where Claude's session scratch lives, once, for
                                          every session rather than one exporting shell

Every sweep ends with the `worktrees.py stale` report (report only): merged branches and leftover
worktrees are git trash, and a sweep is where someone is already looking at trash. Then the
`lanetest.py orphans` report (report only): test-app state under ~/Library that no lane, test dir
or process owns, with the command that clears it. Then `devices.py`
sweeps the two resources this module cannot see — orphaned iOS simulators and the containers and
volumes act leaves behind — under its own ownership rule: a name this tooling minted and nothing else.
Last, it reads fseventsd's memory (`pgrep`, `ps`; report only) and prints a WARN naming his fix when
it is over FSEVENTSD_WARN_BYTES; the status line shows the same warning.

--trim-standing also deletes the standing dirs' `*/incremental`, `llvm-cov-target` and `doc`
subtrees when nothing holds the standing dir: cargo rebuilds them, and they are most of its growth.
"""

import contextlib
import fcntl
import glob
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

# The working tree holding this file (`<tree>/.claude/tools/reap.py`). Its parent is not a repository
# in a checkout placed outside the bare root — the pre-push clean checkout, act, hosted CI — and a
# git that cannot run there makes every lane undecidable.
REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

SCRATCH_VAR = "CASCADE_SCRATCH_ROOT"
SESSION_ROOT_VAR = "CASCADE_SESSION_SCRATCH_ROOT"
REQUIRE_MOUNT_VAR = "CASCADE_SCRATCH_REQUIRE_MOUNT"
STANDING = frozenset({"hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile"})
LANE_PREFIX = "hylla-gate-lane-"
MUT_PREFIX = "hylla-gate-mut-"
TAURI = "-tauri"
# Separate package sets and mutation runs need independent caches with the same ownership checks.
LANE_BUILD_SUFFIXES = ("", TAURI, "-mobile", "-rel", "-doclint", "-docwarn", "-mutants")
# Runs the developer's Hylla Dev app. lsof sees that only while the app runs; cleaning it between
# runs deletes the app he launches. Read ONLY through `protected_refusal`.
NEVER_CLEAN = frozenset({"hylla-gate-lane-dev-phone-tauri"})
# Where agents are told to keep evidence: dirs and files of this prefix are kept by every deleting
# path, however idle, because evidence must outlive the job that wrote it. It shares the sweep's
# `hylla-` prefix, so without this the general arm deletes it. Read ONLY through `protected_refusal`;
# the sweep's one exception is a dir every citing card of which is done (`evidence_done_refusal`).
EVIDENCE_PREFIX = "hylla-evidence-"
# Inside an evidence dir: the keys of the cards that cite it, one per line (`reap.py evidence`).
EVIDENCE_CARD_FILE = ".hylla-evidence-card"
# One empty file per card the orchestrator moved to Done or Archive (`reap.py evidence-done`). The
# sweep never reads the board: board data reaches agents through the MCP only, and this marker is
# how the orchestrator, which has it, tells the sweep.
CARDS_DONE_DIR = "hylla-cards-done"
# `worktrees.recover`'s card drafts, one per stranded lane, for the orchestrator to post through the
# MCP (`worktrees.py carded`). Kept by the sweep: a draft lives exactly as long as its lane is stranded.
RECOVER_DRAFTS_DIR = "hylla-recover-drafts"
# The Tauri suites' launch wrappers: one `<id>.app` and one `<id>.lock` claim per test
# (`app/src-tauri/tests/background/mod.rs`). Written on every run, so the folder is never idle;
# the sweep judges each wrapper instead, and never deletes a `.lock`.
TEST_APPS_DIR = "hylla-test-apps"
LSREGISTER = ("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework"
              "/Support/lsregister")
# Names that mean a whole data dir was copied into evidence, where row dumps and logs belong: one
# test ingest's `lsp-workspaces` alone is 3.3 GiB.
DATA_DIR_MARKS = ("hylla.db", "lsp-workspaces")
# `lanes.py`'s warm seeds. Kept by the sweep: a seed is idle BY DESIGN between lane creations, and
# an idle-timer delete would turn the next lane cold. `lanes.py seed refresh` owns its contents.
SEEDS_DIR = "hylla-seeds"
# `lanetest.py`'s per-lane test runtime: data dir + recorded pids. Swept like a lane build dir —
# when no registered lane owns the job — but through `lanetest.release`, which stops the processes
# and simulators first.
TESTDIR_PREFIX = "hylla-lanetest-"
CACHEDIR_TAG = "CACHEDIR.TAG"
CACHEDIR_SIGNATURE = "Signature: 8a477f597d28d172789f06886806bc55"
# Line 2 of the tag cargo writes. The signature alone is every cache tool's, not cargo's.
CARGO_TAG_LINE = "# This file is a cache directory tag created by cargo."
# The whole tag, byte for byte as cargo 1.98 writes it: what `write_cargo_tag` puts in a dir that
# cargo filled but did not create.
CARGO_TAG_BODY = (f"{CACHEDIR_SIGNATURE}\n{CARGO_TAG_LINE}\n"
                  "# For information about cache directory tags see https://bford.info/cachedir/\n")
# The stamp `lanes.py` writes into a seed once cargo has built it; every lane cloned from the seed
# carries it.
SEED_STAMP = ".hylla-seed.json"
# An agent's claim on a scratch dir: `lease pid=<N>`, written by `reap.py lease`.
LEASE_FILE = ".hylla-lease"
# Every lock cargo 1.98 flocks in a profile dir during a build (probed: `.cargo-lock` shared,
# the other two exclusive).
CARGO_LOCK_NAMES = frozenset({".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"})
# Env that can point `cargo clean` at a dir other than the one it was handed.
CARGO_DIR_ENV = ("CARGO_BUILD_BUILD_DIR", "CARGO_BUILD_TARGET_DIR")
# Bounds the unknown-entry report's `du`, so one huge unrecognised dir cannot stall a sweep.
UNKNOWN_DU_TIMEOUT_S = 120
WORKTREE_PREFIX = "wt-"
# `cas-wt-` was the prefix before DL-355; a lane still checked out under it owns its target dir.
LANE_WORKTREE_PREFIXES = (WORKTREE_PREFIX, "cas-" + WORKTREE_PREFIX)
MIN_FREE_VAR = "CASCADE_MIN_FREE_GIB"
IDLE_VAR = "CASCADE_REAP_IDLE_HOURS"
SWEEP_PREFIXES = ("hylla-", "cas-", "bage-gate-")
# A lane of ANOTHER repository (an owned package such as bage) builds into
# `<name>-gate-lane-<job>`, never LANE_PREFIX: the lane arm judges LANE_PREFIX dirs by THIS
# repository's worktrees, and would delete a live foreign lane's build dir on sight.
FOREIGN_LANE_INFIX = "-gate-lane-"
LANE_OWNER_FILE = ".hylla-lane-owner.json"
_REPO_NAME = re.compile(r"^[a-z0-9][a-z0-9.-]{0,40}$")
MARKER = ".hylla-scratch-root"
SESSION_MARKER = ".hylla-session-scratch-root"
# Written by the OS on a volume root; never deleted here, since no sweep pattern matches them.
VOLUME_METADATA = frozenset({".DS_Store", ".Spotlight-V100", ".fseventsd", ".Trashes",
                             ".TemporaryItems", ".DocumentRevisions-V100", ".VolumeIcon.icns"})
FORBIDDEN_ROOTS = ("/", "/Users", "/Volumes")
REGISTRY_NAME = "cas-reap-live.json"
WORKTREES_LOCK = "cas-worktrees.lock"
# Printable ASCII minus `\` and `^`: exactly the paths lsof -Ffn prints as themselves.
_LSOF_VERBATIM = re.compile(r"^[\x20-\x5b\x5d\x5f-\x7e]*$")
_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$")
_MUT_COPY = re.compile(r"^mut(\d+)-(.+)$")
_SESSION = re.compile(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")


class ReapError(RuntimeError):
    pass


class DiskGuardError(ReapError):
    pass


class ConfinementError(ReapError):
    pass


# Set by the test suites to their own scratch dir: every root reap reads and every path it deletes
# must then lie inside it, so no test can sweep or delete the real scratch whatever it forgets to pass.
CONFINE_VAR = "CASCADE_REAP_CONFINE_ROOT"


def _confine(path):
    """Refuse `path` outside the declared confinement dir; a no-op when none is declared."""
    box = (os.environ.get(CONFINE_VAR) or "").strip()
    if not box:
        return
    real, box_real = os.path.realpath(path), os.path.realpath(box)
    if not real.startswith(box_real + os.sep):
        raise ConfinementError(f"{path!r} is outside {CONFINE_VAR}={box!r}; refusing")


def _check_id(kind, ident):
    # A trailing -tauri would make `<x>-tauri`'s main target dir the tauri dir of `<x>`.
    if not isinstance(ident, str) or not _ID.fullmatch(ident) or ident.endswith(TAURI):
        raise ReapError(f"{kind} id {ident!r} is not a safe, unambiguous name component")
    return ident


def _declared_dir(var, env=None):
    """The resolved dir `var` declares. Undeclared, relative, `/`, or not an existing dir refuses."""
    env = os.environ if env is None else env
    raw = (env.get(var) or "").strip()
    if not raw:
        raise ReapError(f"{var} is not declared: set the dir build scratch lives under "
                        f"(e.g. {var}=/Volumes/<your build volume>); refusing")
    if not os.path.isabs(raw):
        raise ReapError(f"{var}={raw!r} is not an absolute path; refusing")
    real = os.path.realpath(raw)
    if real == os.sep:
        raise ReapError(f"{var}={raw!r} resolves to /; refusing")
    if not os.path.isdir(real):
        raise ReapError(f"{var}={raw!r} does not exist or is not a directory; refusing")
    return real


def _mount_required(env=None):
    # Only 0/1: any other spelling would silently fall back to not checking, a fail-open typo.
    env = os.environ if env is None else env
    raw = (env.get(REQUIRE_MOUNT_VAR) or "").strip()
    if raw in ("", "0"):
        return False
    if raw == "1":
        return True
    raise ReapError(f"{REQUIRE_MOUNT_VAR}={raw!r} must be 1 or 0; refusing")


def scratch_root(env=None):
    """The declared build-scratch root, resolved.

    WHY THE MOUNT CHECK: an unmounted external volume leaves its mount point as a plain dir on the boot
    disk (or no dir at all), and cargo would fill the boot disk through it without a word.
    """
    env = os.environ if env is None else env
    real = _declared_dir(SCRATCH_VAR, env)
    if _mount_required(env) and not os.path.ismount(real):
        raise ReapError(f"{SCRATCH_VAR}={real!r} is not a mounted volume root and "
                        f"{REQUIRE_MOUNT_VAR}=1: is the volume mounted? refusing")
    why = _marker_refusal(real)
    if why:
        raise ReapError(f"{SCRATCH_VAR}={real!r}: {why}; refusing")
    return real


def _marker_refusal(real):
    """Why `real` is not an initialised scratch root, or None."""
    marker = os.path.join(real, MARKER)
    if os.path.islink(marker) or not os.path.isfile(marker):
        return (f"no {MARKER} marker file there: a scratch root must be initialised deliberately "
                f"with `reap.py init-root {real}`")
    try:
        with open(marker, encoding="utf-8") as fh:
            recorded = fh.read().strip()
    except (OSError, UnicodeDecodeError) as e:
        return f"{marker} is unreadable ({e})"
    if recorded != real:
        return (f"{marker} names {recorded!r}, not this dir: a moved or copied marker initialises "
                "nothing")
    return None


def _fold(path):
    # APFS is case-insensitive and realpath keeps the caller's case: fold, since over-matching only refuses.
    return os.path.normpath(path).casefold()


def _at_or_above(path, other):
    """True when `path` is `other` or one of its ancestors."""
    p, o = _fold(path), _fold(other)
    return o == p or o.startswith(p.rstrip(os.sep) + os.sep)


def _init_recognised(name):
    return (name in STANDING or name in VOLUME_METADATA or name in (MARKER, SESSION_MARKER)
            or name == SEEDS_DIR or _matches(name)
            or (name.startswith(TESTDIR_PREFIX) and bool(_ID.fullmatch(name[len(TESTDIR_PREFIX):]))))


def init_refusal(path, repo=REPO, home=None):
    """Why `path` must not become a scratch root, or None. Reads only; writes nothing."""
    if not isinstance(path, str) or not os.path.isabs(path):
        return f"{path!r} is not an absolute path"
    real = os.path.realpath(path)
    for forbidden in FORBIDDEN_ROOTS:
        if _fold(real) == _fold(forbidden) or _fold(path) == _fold(forbidden):
            return f"{path!r} is {forbidden}"
    home = os.path.realpath(home or os.path.expanduser("~"))
    if _at_or_above(real, home):
        return f"{path!r} is $HOME ({home}) or one of its ancestors"
    repo_real = os.path.realpath(repo)
    if _at_or_above(real, repo_real) or _at_or_above(repo_real, real):
        return f"{path!r} is the repository ({repo_real}), one of its ancestors, or inside it"
    # A linked worktree's git dir is the bare root beside it: refs, objects, every sibling lane.
    try:
        common = _common_dir(repo_real)
    except (ReapError, OSError) as e:
        print(f"init-root: git dir of {repo_real} unresolved ({e}); refusing the checkout only",
              file=sys.stderr)
    else:
        if _at_or_above(real, common) or _at_or_above(common, real):
            return f"{path!r} is the git dir ({common}), one of its ancestors, or inside it"
    if not os.path.isdir(real) or os.path.islink(path.rstrip(os.sep) or os.sep):
        return f"{path!r} is not an existing directory (or is a symlink)"
    if os.path.lexists(os.path.join(real, ".git")):
        return f"{path!r} holds .git: a repository is never scratch"
    try:
        children = sorted(os.listdir(real))
    except OSError as e:
        return f"{path!r} cannot be listed ({e})"
    foreign = [c for c in children if not _init_recognised(c)]
    if foreign:
        shown = ", ".join(repr(c) for c in foreign[:8]) + (" ..." if len(foreign) > 8 else "")
        return (f"{path!r} is not empty and holds names that are not scratch this owns: {shown}; "
                "initialise an empty dir or a fresh volume")
    return None


def init_root(path, repo=REPO, home=None):
    """Make `path` a valid scratch root by writing its marker; idempotent on a valid marker."""
    why = init_refusal(path, repo, home)
    if why:
        raise ReapError(f"init-root: {why}; refusing")
    real = os.path.realpath(path)
    marker = os.path.join(real, MARKER)
    if os.path.lexists(marker):
        existing = _marker_refusal(real)
        if existing:
            raise ReapError(f"init-root: {existing}; delete that file deliberately first; refusing")
        return real
    _confine(marker)
    fd = os.open(marker, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(real + "\n")
    return real


def session_root(env=None):
    """The declared root holding Claude's `claude-<uid>/<project>/<session>` dirs, or None.

    WHY A FILE UNDER THE SCRATCH ROOT AS WELL AS A VARIABLE: an exported variable lives in one
    shell. Every session launched from anywhere else saw no declaration, so 65 GiB of cargo target
    dirs sat under `/private/tmp` that no sweep could see. The file is written once, beside the root
    marker the sweep already verifies, and every session reads it. The variable still wins, so a run
    can point a sweep elsewhere without touching the machine's declaration.
    """
    env = os.environ if env is None else env
    if (env.get(SESSION_ROOT_VAR) or "").strip():
        return _declared_dir(SESSION_ROOT_VAR, env)
    return _session_marker_dir(env)


def _session_marker_dir(env=None):
    """The session root `<scratch root>/.hylla-session-scratch-root` names, or None when absent.

    An unreadable, relative or missing-target declaration REFUSES: a file that exists and cannot be
    honoured is a machine saying something the sweep must not ignore. A marker that is a SYMLINK or
    is not a regular file is exactly that, so it refuses too rather than reading as absent — this is
    never followed, because a marker pointing somewhere else decides what a sweep may reach.
    ABSENT is the one shape that returns None: nothing was declared, so nothing is ignored.
    """
    try:
        path = os.path.join(scratch_root(env), SESSION_MARKER)
    except ReapError:
        return None
    if not os.path.lexists(path):
        return None
    if os.path.islink(path) or not os.path.isfile(path):
        raise ReapError(f"{path} is not a regular file; refusing")
    try:
        with open(path, encoding="utf-8") as fh:
            declared = fh.read().strip()
    except (OSError, UnicodeDecodeError) as e:
        raise ReapError(f"{path} is unreadable ({e}); refusing") from None
    if not declared:
        raise ReapError(f"{path} is empty: it must name the dir Claude's session scratch lives "
                        "under, or be deleted; refusing")
    return _declared_dir(SESSION_ROOT_VAR, {SESSION_ROOT_VAR: declared})


def set_session_root(path, env=None):
    """Record `path` as this machine's session-scratch root, beside the scratch-root marker."""
    root = scratch_root(env)
    real = _declared_dir(SESSION_ROOT_VAR, {SESSION_ROOT_VAR: path})
    if _fold(real) == _fold(root):
        raise ReapError(f"{path!r} is the scratch root itself: the session root is where the harness "
                        "puts its own tmp dirs, a different place; refusing")
    marker = os.path.join(root, SESSION_MARKER)
    if os.path.islink(marker):
        raise ReapError(f"{marker} is a symlink; delete it deliberately first; refusing")
    _confine(marker)
    fd = os.open(marker, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o644)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(real + "\n")
    return real


def _inside(path, allowed):
    real, allowed = os.path.realpath(path), os.path.realpath(allowed)
    return real == allowed or real.startswith(allowed + os.sep)


# The untracked per-checkout cargo config `app/src-tauri/.cargo/config.toml` includes. The scratch
# root is per host, so the tracked file cannot spell the path; this file carries it.
CARGO_PIN = os.path.join(".hylla", "cargo-tauri.toml")
STANDING_TAURI = "hylla-gate-tauri"


def write_cargo_pin(checkout, target=None, env=None):
    """Pin the app's un-overridden cargo builds in `checkout` to `target` (default: the standing
    Tauri gate dir), which must lie inside the declared scratch root. Returns the file written."""
    root = scratch_root(env)
    target = os.path.join(root, STANDING_TAURI) if target is None else target
    if not os.path.isabs(target) or not _inside(target, root):
        raise ReapError(f"cargo pin {target!r} is not an absolute path inside the scratch root "
                        f"{root}; refusing")
    path = os.path.join(checkout, CARGO_PIN)
    _confine(path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        # A JSON string is a valid TOML basic string, escapes included.
        fh.write(f"[build]\ntarget-dir = {json.dumps(target)}\n")
    return path


def _allowed_root():
    return scratch_root()


def _root(root):
    allowed = _allowed_root()
    root = allowed if root is None else root
    if not _inside(root, allowed):
        raise ReapError(f"scratch root {root!r} resolves outside {SCRATCH_VAR}={allowed}; refusing")
    _confine(root)
    return root


def _copies_dir(root, uid=None):
    return os.path.join(root, f"claude-{os.getuid() if uid is None else uid}")


def where(env=None):
    """(label, path) pairs an agent brief should use; raises when the scratch root is undeclared."""
    root = scratch_root(env)
    sess = session_root(env)
    return [
        ("scratch root", root),
        ("root marker", os.path.join(root, MARKER)),
        ("standing gate dirs", ", ".join(os.path.join(root, n) for n in sorted(STANDING))),
        ("lane target dirs", os.path.join(root, LANE_PREFIX + "<lane>") + "[" + TAURI + "]"),
        ("reviewer target dirs", os.path.join(root, MUT_PREFIX + "<unit>") + "[" + TAURI + "]"),
        ("reviewer copies", os.path.join(root, "mut<N>-<unit>")),
        ("session scratch", os.path.join(sess, f"claude-{os.getuid()}", "<project>", "<session>")
         if sess else f"{SESSION_ROOT_VAR} undeclared and no {SESSION_MARKER} in the scratch root: "
                      "session scratch is not swept"),
        ("require mount", f"{REQUIRE_MOUNT_VAR}={'1' if _mount_required(env) else '0'}"),
    ]


def _matches(name):
    if _foreign_lane(name):
        return True
    if name.startswith(LANE_PREFIX) or name.startswith(MUT_PREFIX):
        ident = name[len(LANE_PREFIX if name.startswith(LANE_PREFIX) else MUT_PREFIX):]
        ident = ident[: -len(TAURI)] if ident.endswith(TAURI) else ident
        return bool(_ID.fullmatch(ident)) and not ident.endswith(TAURI)
    m = _MUT_COPY.fullmatch(name)
    return bool(m and _ID.fullmatch(m.group(2)) and not m.group(2).endswith(TAURI))


def protected_refusal(path):
    """Why no deleting path may touch `path`, or None. THE one reader of NEVER_CLEAN and
    EVIDENCE_PREFIX; only the sweep's `_sweep_guard` passes an evidence dir, and only while
    `evidence_done_refusal` finds every card it names done.

    Asked on the name as given AND as resolved, case-folded: APFS opens `DEV-PHONE` as `dev-phone`,
    and a trailing slash would otherwise leave an empty basename.
    """
    names = {os.path.basename(os.path.normpath(path)).casefold(),
             os.path.basename(os.path.realpath(path)).casefold()}
    if names & {n.casefold() for n in NEVER_CLEAN}:
        return "runs the developer's Hylla Dev app: never cleaned or deleted"
    if any(n.startswith(EVIDENCE_PREFIX.casefold()) for n in names):
        return f"agent evidence ({EVIDENCE_PREFIX}*): never cleaned or deleted"
    return None


def _refusal(path, container):
    """Why `path` must not be deleted, or None. Each guard stands alone, so a bug in one is not a hole."""
    name = os.path.basename(path)
    protected = protected_refusal(path)
    if protected:
        return protected
    allowed = _allowed_root()
    if not _inside(container, allowed) or os.path.islink(container):
        return f"container {container} is a symlink or outside {allowed}"
    if os.path.realpath(os.path.dirname(path)) != os.path.realpath(container):
        return f"not a direct child of {container}"
    if name in STANDING:
        return "standing gate dir"
    if os.path.islink(path):
        return "symlink"
    if not _matches(name):
        return "name matches no scratch pattern"
    if not os.path.isdir(path):
        return "not a directory"
    return None


def _delete(path, container, report, root_real, held):
    if not os.path.lexists(path):
        return
    why = _refusal(path, container)
    if why:
        report["refused"].append((path, why))
        return
    if _in_use(path, report, root_real, held):
        return
    _confine(path)
    shutil.rmtree(path)
    report["deleted"].append(path)


def _new_report():
    return {"deleted": [], "refused": []}


def held_refusal(path, root_real, held):
    """Why `path` cannot be PROVED free, or None. Undecidable KEEPS.

    A DEAD OWNING PID DOES NOT PROVE A TARGET DIR IS FREE. `hylla-gate-lane-dev-phone-tauri` held
    the developer's running Dev app months after its worktree was reaped, so a delete keyed on the
    lane being gone would have killed the app he was using. THE ONLY in-use authority: `sweep` and
    the targeted deleters both come here, so neither can drift from the other.
    """
    if held is None:
        return "lsof unavailable or failed: in-use is undecidable"
    if _lsof_undecidable(path, root_real):
        return "path holds a character lsof prints escaped: in-use undecidable"
    if os.path.realpath(path) in held:
        return "a running process has its cwd or an open file inside"
    return lease_refusal(path) or cargo_lock_refusal(path)


_LEASE_PID = re.compile(r"\bpid=(\d+)\b")


def lease_refusal(path):
    """Why `path`'s lease keeps it, or None when it has none or its owner is gone.

    WHY A LEASE AND NOT lsof ALONE: an agent's scratch dir is held by no process between its tool
    calls, so lsof proves nothing about it, and the idle window alone would let a sweep declared
    with a short one delete a live agent's dir. The owner is a pid, as a lane's lock is: pid reuse
    can only over-keep.
    A lease that cannot be read, or names no pid, keeps.
    """
    pid, why = _lease_owner(path)
    if why:
        return why
    return f"leased to live pid {pid}" if pid is not None else None


def _lease_owner(path):
    """(live owner pid or None, why the lease is undecidable or None) for `path`'s lease."""
    lease = os.path.join(path, LEASE_FILE)
    if os.path.islink(path) or not os.path.isdir(path) or not os.path.lexists(lease):
        return None, None
    if os.path.islink(lease) or not os.path.isfile(lease):
        return None, f"{LEASE_FILE} is not a regular file: lease undecidable"
    try:
        with open(lease, encoding="utf-8", errors="replace") as fh:
            m = _LEASE_PID.search(fh.read(4096))
    except OSError as e:
        return None, f"{LEASE_FILE} unreadable ({e}): lease undecidable"
    if not m or int(m.group(1)) <= 1:
        return None, f"{LEASE_FILE} names no owner pid: lease undecidable"
    import lanetest
    pid = int(m.group(1))
    return (pid if lanetest._alive(pid) else None), None


def _lease_name_refusal(name):
    """Why `name` is not a scratch dir a lease may mint, or None: a sweep-prefix name no other arm
    owns, so a lease can never claim a lane, unit, test runtime, seed or standing dir."""
    if not isinstance(name, str) or not _ID.fullmatch(name):
        return f"{name!r} is not a single safe name component"
    prefix = next((p for p in SWEEP_PREFIXES if name.startswith(p)), None)
    if prefix is None or len(name) == len(prefix):
        return f"{name!r} does not start with one of {SWEEP_PREFIXES} followed by a name"
    if (name in STANDING or name in (SEEDS_DIR, CARDS_DONE_DIR, RECOVER_DRAFTS_DIR)
            or _matches(name)
            or name.startswith(LANE_PREFIX)
            or name.startswith(MUT_PREFIX) or name.startswith(TESTDIR_PREFIX)):
        return f"{name!r} is a name another reap arm owns"
    return protected_refusal(name)


def lease(name, root=None, owner=None):
    """Make `<root>/<name>` (if absent) and lease it to `owner`, default the Claude session above
    this process. Returns its path. Refuses a dir another live pid holds the lease on.

    Renewing an owner's own lease is allowed; taking over a dead owner's is too, since the sweep
    would already treat that dir as unleased.
    """
    why = _lease_name_refusal(name)
    if why:
        raise ReapError(f"lease: {why}; refusing")
    import lanes
    try:
        pid = lanes.owner_pid(owner)
    except lanes.LaneError as e:
        raise ReapError(f"lease: {e}") from None
    root = os.path.realpath(_root(root))
    path = os.path.join(root, name)
    _confine(path)
    if os.path.islink(path) or (os.path.lexists(path) and not os.path.isdir(path)):
        raise ReapError(f"lease: {path} exists and is not a plain directory; refusing")
    current, why = _lease_owner(path)
    if why or current not in (None, pid):
        raise ReapError(f"lease: {path}: {why or f'leased to live pid {current}'}; refusing")
    os.makedirs(path, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=path, prefix=LEASE_FILE + ".")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(f"lease pid={pid}\n")
        os.replace(tmp, os.path.join(path, LEASE_FILE))
    except BaseException:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(tmp)
        raise
    return path


def _check_card(card):
    if not isinstance(card, str) or not _ID.fullmatch(card):
        raise ReapError(f"card key {card!r} is not a single safe name component; refusing")


def evidence(name, cards, root=None):
    """Make `<root>/hylla-evidence-<name>` (if absent) and add `cards` to the cards that cite it;
    returns its path. Every key is checked before anything is made."""
    if not isinstance(name, str) or not _ID.fullmatch(name):
        raise ReapError(f"evidence: {name!r} is not a single safe name component; refusing")
    if not cards:
        raise ReapError("evidence: name at least one citing card with --card; refusing")
    for card in cards:
        _check_card(card)
    root = os.path.realpath(_root(root))
    path = os.path.join(root, EVIDENCE_PREFIX + name)
    _confine(path)
    if os.path.islink(path) or (os.path.lexists(path) and not os.path.isdir(path)):
        raise ReapError(f"evidence: {path} exists and is not a plain directory; refusing")
    os.makedirs(path, exist_ok=True)
    had = evidence_cards(path) if os.path.lexists(os.path.join(path, EVIDENCE_CARD_FILE)) else []
    keys = list(dict.fromkeys(had + list(cards)))
    fd, tmp = tempfile.mkstemp(dir=path, prefix=EVIDENCE_CARD_FILE + ".")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write("".join(f"{k}\n" for k in keys))
        os.replace(tmp, os.path.join(path, EVIDENCE_CARD_FILE))
    except BaseException:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(tmp)
        raise
    return path


def evidence_cards(path):
    """The card keys an evidence dir names; ReapError when its card file is missing, unreadable,
    empty or holds anything but keys."""
    card_file = os.path.join(path, EVIDENCE_CARD_FILE)
    if os.path.islink(card_file) or not os.path.isfile(card_file):
        raise ReapError(f"{card_file} is not a regular file")
    try:
        with open(card_file, encoding="utf-8") as fh:
            keys = [line.strip() for line in fh.read(65536).splitlines() if line.strip()]
    except (OSError, UnicodeDecodeError) as e:
        raise ReapError(f"{card_file} unreadable ({e})") from None
    if not keys:
        raise ReapError(f"{card_file} names no card")
    for key in keys:
        _check_card(key)
    return keys


def evidence_done(card, root=None):
    """Mark `card` done, so evidence citing only done cards is swept; returns the marker's path."""
    _check_card(card)
    root = os.path.realpath(_root(root))
    marks = os.path.join(root, CARDS_DONE_DIR)
    _confine(marks)
    if os.path.islink(marks) or (os.path.lexists(marks) and not os.path.isdir(marks)):
        raise ReapError(f"evidence-done: {marks} is not a plain directory; refusing")
    os.makedirs(marks, exist_ok=True)
    path = os.path.join(marks, card)
    with open(path, "a", encoding="utf-8"):
        pass
    return path


def card_done(card, root=None):
    marker = os.path.join(os.path.realpath(_root(root)), CARDS_DONE_DIR, card)
    return os.path.isfile(marker) and not os.path.islink(marker)


def evidence_done_refusal(path, root):
    """Why the evidence at `path` must stay, or None when every card it names is done. Anything
    undecidable keeps it: a wrong delete loses someone's proof for good."""
    if os.path.islink(path) or not os.path.isdir(path):
        return "not a plain directory: kept"
    if not os.path.lexists(os.path.join(path, EVIDENCE_CARD_FILE)):
        return "no citing card (DL-540): kept until `reap.py evidence` names one"
    try:
        cards = evidence_cards(path)
    except ReapError as e:
        return f"card file undecidable: {e}"
    live = [c for c in cards if not card_done(c, root)]
    if live:
        return f"cited by card(s) not marked done: {', '.join(live)}"
    return None


def _data_dir_copies(path, depth=4):
    """The DATA_DIR_MARKS names found within `depth` levels under `path`; symlinks not followed."""
    found = set()
    top = path.rstrip(os.sep).count(os.sep)
    for here, dirs, files in os.walk(path):
        found.update(n for n in dirs + files if n in DATA_DIR_MARKS)
        if here.count(os.sep) - top >= depth:
            dirs[:] = []
    return sorted(found)


def _cargo_locks(target):
    """Every cargo lock file under `target`, at any depth, symlinks never followed.

    Depth is not fixed: `<profile>/`, `<triple>/<profile>/` and `llvm-cov-target/<triple>/<profile>/`
    all hold one.
    """
    for d, _, files in os.walk(target, onerror=_raise):
        for f in files:
            if f in CARGO_LOCK_NAMES:
                yield os.path.join(d, f)


def _raise(e):
    raise e


@contextlib.contextmanager
def _cargo_locks_held(target):
    """Take LOCK_EX on every cargo lock under `target` and hold it for the block. Yields why that
    failed, or None.

    A build starting inside the block waits on the lock and runs after it (probed, cargo 1.98), so
    nothing is deleted out from under it. A build of a profile `target` has NEVER built makes a lock
    this cannot hold: for that case the race is narrowed, not closed.
    """
    fds, why = [], None
    try:
        try:
            for lock in _cargo_locks(target):
                try:
                    fd = os.open(lock, os.O_RDONLY | os.O_NOFOLLOW)
                except OSError as e:
                    why = f"cargo lock {lock} cannot be opened ({e}): in-use undecidable"
                    break
                fds.append(fd)
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    why = f"cargo build lock {lock} is held: a build is running"
                    break
                except OSError as e:
                    why = f"cargo lock {lock} cannot be taken ({e}): in-use undecidable"
                    break
        except OSError as e:
            why = f"{target} cannot be walked for cargo locks ({e}): in-use undecidable"
        yield why
    finally:
        for fd in fds:
            os.close(fd)


def cargo_lock_refusal(target):
    """Why cargo may be building in `target` right now, or None. Tests and releases.

    The lsof snapshot is older than the delete; this is asked at the delete. `cargo clean` does NOT
    wait on these locks (probed), so nothing else here would.
    """
    if os.path.islink(target) or not os.path.isdir(target):
        return None
    with _cargo_locks_held(target) as why:
        return why


def _delete_exact(container, names, report, root_real, held):
    # Compared against the LISTED name: on case-insensitive APFS a joined `...-u1` path opens `...-U1`.
    wanted = set(names)
    try:
        listed = sorted(os.listdir(container))
    except FileNotFoundError:
        return
    for name in listed:
        if name in wanted:
            _delete(os.path.join(container, name), container, report, root_real, held)


def _in_use(path, report, root_real, held):
    why = ("the declared root did not resolve: in-use is undecidable" if root_real is None
           else held_refusal(path, root_real, held))
    if why:
        report["refused"].append((path, why))
        return True
    return False


def reap_lane(lane, root=None, lsof=None, repo=None, prefix=None):
    """Delete every `<prefix><lane><suffix>` build dir, unless something still holds one.

    `prefix` is LANE_PREFIX (the default) for this repository's lanes, or `lane_prefix(repo)` for
    another repository's. The caller proves the lane's WORKTREE is gone; that is not the same
    question as whether the target dir is free, so the in-use refusal is taken here too, FRESH, at
    the delete. A suffixed name is also a whole lane name (`sib-rel` is `sib`'s `-rel` or a lane of
    its own), so any name a registered lane worktree still owns is refused, and a failed listing
    refuses them all.
    """
    _check_id("lane", lane)
    root = _root(root)
    report = _new_report()
    root_real = os.path.realpath(root)
    held = _held_paths((lsof or lsof_snapshot)(), root_real)
    names = []
    dirs, _ = lane_build_dirs(lane, repo or REPO, prefix, root)
    for name, why in dirs:
        path = os.path.join(root, name)
        if why:
            if os.path.lexists(path):
                report["refused"].append((path, why))
            continue
        names.append(name)
    _delete_exact(root, names, report, root_real, held)
    return report


def lane_build_dirs(lane, repo, prefix=None, root=None):
    """([(name, why it must be kept or None)] per build dir the lane may own, why ownership is
    undecidable or None).

    THE one answer `reap_lane` and land.py both act on. A suffixed name is also a whole lane name
    (`sib-rel` is `sib`'s `-rel` or a lane of its own), so a name any registered lane worktree owns
    is kept, and a listing that cannot be trusted keeps them all. Another repository's lane (a
    foreign `prefix`) owns ONE dir, the one `lanes.py` minted; with `root` given, a dir whose owner
    stamp names another repository or job is kept.
    """
    prefix = prefix or LANE_PREFIX
    foreign = prefix != LANE_PREFIX
    if foreign and _foreign_lane(prefix + lane) is None:
        raise ReapError(f"{prefix!r} is not a lane prefix of another repository; refusing")
    try:
        owners, undecidable = _live_lanes(_registered_worktrees(repo)), None
    except (ReapError, OSError) as e:
        owners, undecidable = None, f"lane ownership undecidable ({e})"
    out = []
    for suffix in ("",) if foreign else LANE_BUILD_SUFFIXES:
        name = prefix + lane + suffix
        why = (protected_refusal(name) or undecidable
               or ("owned by a registered lane worktree" if _owned_by(lane + suffix, owners)
                   else None))
        if not why and foreign and root is not None:
            why = _owner_mismatch(os.path.join(root, name), repo, lane)
        out.append((name, why))
    return out, undecidable


def repo_name(repo):
    """The name a repository's lanes are known by: its git dir's folder, or the one above `.git`."""
    common = _common_dir(repo)
    return os.path.basename(os.path.dirname(common) if os.path.basename(common) == ".git"
                            else common)


def is_home(repo):
    """True when `repo` is the repository these tools live in, whose lanes use LANE_PREFIX.

    A REPO git cannot read (act runs these tools from a plain checkout) is no repository's home.
    """
    try:
        home = _common_dir(REPO)
    except ReapError:
        return False
    return _common_dir(repo) == home


def foreign_lane_prefix(repo):
    """`<name>-gate-lane-` for another repository; refuses a prefix no sweep arm would ever reap."""
    name = repo_name(repo)
    prefix = name + FOREIGN_LANE_INFIX
    if not _REPO_NAME.fullmatch(name) or prefix == LANE_PREFIX \
            or not prefix.startswith(SWEEP_PREFIXES):
        raise ReapError(f"repository {name!r} would build lanes into {prefix}<job>, which no sweep "
                        f"arm reaps (SWEEP_PREFIXES {SWEEP_PREFIXES}, and never {LANE_PREFIX}); "
                        "refusing")
    return prefix


def lane_prefix(repo):
    """THE build-dir prefix of `repo`'s lanes: LANE_PREFIX here, `<name>-gate-lane-` elsewhere."""
    return LANE_PREFIX if is_home(repo) else foreign_lane_prefix(repo)


def _foreign_lane(name):
    """(prefix, job) when `name` is a lane build dir of another repository, else None."""
    head, sep, job = name.partition(FOREIGN_LANE_INFIX)
    prefix = head + sep
    if (not sep or prefix == LANE_PREFIX or not _REPO_NAME.fullmatch(head)
            or not prefix.startswith(SWEEP_PREFIXES) or not _ID.fullmatch(job)):
        return None
    return prefix, job


def write_lane_owner(target, repo, job):
    """Stamp `target` with the repository and job whose lane owns it: what the sweep asks."""
    _check_id("lane", job)
    path = os.path.join(target, LANE_OWNER_FILE)
    _confine(path)
    with open(path, "x", encoding="utf-8") as fh:
        json.dump({"repo": _common_dir(repo), "job": job}, fh)
    return path


def read_lane_owner(target):
    """(owner {"repo", "job"} or None when unstamped, why the stamp is undecidable or None)."""
    path = os.path.join(target, LANE_OWNER_FILE)
    if os.path.islink(target) or not os.path.isdir(target) or not os.path.lexists(path):
        return None, None
    if os.path.islink(path) or not os.path.isfile(path):
        return None, f"{LANE_OWNER_FILE} is not a regular file: owner undecidable"
    try:
        with open(path, encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError) as e:
        return None, f"{LANE_OWNER_FILE} unreadable ({e}): owner undecidable"
    if (not isinstance(data, dict) or set(data) != {"repo", "job"}
            or not isinstance(data["repo"], str) or not os.path.isabs(data["repo"])
            or not isinstance(data["job"], str) or not _ID.fullmatch(data["job"])):
        return None, f"{LANE_OWNER_FILE} is not a repo + job record: owner undecidable"
    return data, None


def _owner_mismatch(path, repo, job):
    """Why the stamp in `path` says it is not `repo`'s lane `job`, or None (also when unstamped:
    cargo recreates a deleted target dir without one)."""
    owner, why = read_lane_owner(path)
    if why:
        return why
    if owner is None:
        return None
    try:
        mine = _common_dir(repo)
    except ReapError as e:
        return f"lane ownership undecidable ({e})"
    if owner["repo"] != mine or owner["job"] != job:
        return f"stamped for another repository or job ({owner['repo']}, {owner['job']})"
    return None


def reap_unit(unit_id, root=None, lsof=None):
    """Delete one finished unit's reviewer target dirs and every `<root>/mut<N>-<unit_id>` copy."""
    _check_id("unit", unit_id)
    root = _root(root)
    report = _new_report()
    root_real = os.path.realpath(root)
    held = _held_paths((lsof or lsof_snapshot)(), root_real)
    _delete_exact(root, (MUT_PREFIX + unit_id, MUT_PREFIX + unit_id + TAURI), report,
                  root_real, held)
    with contextlib.suppress(FileNotFoundError):
        for name in sorted(os.listdir(root)):
            m = _MUT_COPY.fullmatch(name)
            if m and m.group(2) == unit_id:
                _delete(os.path.join(root, name), root, report, root_real, held)
    return report


def _registered_worktrees(repo):
    """Every registered worktree path. Raises unless the listing names `repo` itself.

    Git always lists the worktree it runs in, so a listing without it is broken, not empty, and an
    empty owner set would hand every lane dir to the deleters.
    """
    repo = os.fspath(repo)
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True)
    if out.returncode:
        raise ReapError(f"git worktree list: {(out.stderr or out.stdout).strip()}")
    paths = [line.partition(" ")[2] for line in out.stdout.splitlines() if line.startswith("worktree ")]
    mine = _fold(os.path.realpath(repo))
    if not any(mine == _fold(os.path.realpath(p)) or mine.startswith(_fold(os.path.realpath(p)) + os.sep)
               for p in paths if p):
        raise ReapError(f"git worktree list from {repo} does not name it: listing unusable")
    return paths


def _live_lanes(worktrees):
    """Lane names every registered lane worktree claims, under the current prefix or a legacy one.

    A prefix rename must only ever ADD owners: a lane still checked out under the old spelling owns
    its target dir exactly as it did before, and reading it as unowned would delete a live lane's
    build. Over-matching costs disk; under-matching costs somebody's running build.
    """
    lanes = set()
    for p in worktrees:
        name = os.path.basename(p)
        for prefix in LANE_WORKTREE_PREFIXES:
            if name.startswith(prefix):
                lanes.add(name[len(prefix):])
    return lanes


def _owned_by(ident, owners):
    """`ident` is an owner or an owner plus a `-`/`.` suffix. Case-folded: over-matching only keeps."""
    i = ident.lower()
    return any(i == o or i.startswith(o + "-") or i.startswith(o + ".")
               for o in (o.lower() for o in owners))


def _lane_dir_owner(ident, lanes):
    """The ONE lane that owns the dir named `ident`, or None.

    Only a `-` joins a lane to its suffixed dir, and the LONGEST matching lane name wins, so a
    dir can name exactly one owner: `a-rel` is lane `a`'s `-rel` dir only while no lane `a-rel`
    is registered. The `.` join `_owned_by` also allows is excluded here ON PURPOSE: this answer
    CLEANS, where `_owned_by` only keeps, so over-matching would clean a stranger's build.
    """
    i = ident.lower()
    best = None
    for o in (o.lower() for o in lanes):
        if (i == o or i.startswith(o + "-")) and (best is None or len(o) > len(best)):
            best = o
    if best is None:
        return None
    for lane in lanes:
        if lane.lower() == best:
            return lane
    return None


def _lane_owned_dir_names(lane, lanes, prefix=LANE_PREFIX):
    """The `prefix+lane+suffix` dirs suffixes name, whose one owner is `lane` itself."""
    return [prefix + lane + suffix for suffix in LANE_BUILD_SUFFIXES
            if _lane_dir_owner(lane + suffix, lanes) == lane]


def _lane_idle(paths, now, idle_s, report):
    """(idle, why not) for a lane's worktree and build dirs: idle only when NONE was touched
    within the window.

    A path that provably does not exist cannot change, so it counts idle — proved by an
    `ENOENT` from `lstat` on the path itself with the parent directory listable. Any other
    error, on the path or anywhere inside it, is undecidable, and undecidable keeps. The walk
    stats every entry without following symlinks (`_newest_mtime`), so a link to a fresh file
    outside the lane says nothing about the lane.

    THE COST OF A WRONG GUESS IS A REBUILD, NEVER WORK: a lane whose agent only reads for
    hours looks idle, and its next build is then cold. Nothing here deletes a dir or a
    worktree; the caller cargo-cleans the build dirs, and `cargo clean` removes a build dir
    WHOLE (the next build recreates it). Worktrees and source are never touched.
    """
    for path in paths:
        try:
            os.lstat(path)
        except FileNotFoundError:
            try:
                os.listdir(os.path.dirname(path) or os.sep)
            except OSError as e:
                report["notes"].append(f"lane idleness undecidable at {path} ({e}): keeping")
                return False, "undecidable"
            continue
        except OSError as e:
            report["notes"].append(f"lane idleness undecidable at {path} ({e}): keeping")
            return False, "undecidable"
        try:
            newest = _newest_mtime(path)
        except OSError as e:
            report["notes"].append(f"lane idleness undecidable at {path} ({e}): keeping")
            return False, "undecidable"
        age = now - newest
        if age < idle_s:
            return False, f"touched {age / 3600:.1f}h ago, under {IDLE_VAR}={idle_s / 3600:g}"
    return True, None


def _still_unowned(repo, ident, report=None):
    """Re-ask git, at the moment of the delete, whether any lane worktree claims `ident`.

    WHY THIS EXISTS RATHER THAN AN IDLE WINDOW: "no registered worktree owns this dir" is DECIDABLE,
    and a decidable question must not be answered by a timer. A lane whose worktree was removed, or
    that was never registered at all, can never be owned again, yet an idle window KEEPS its dir for
    hours — ten such dirs survived a sweep minutes after their worktrees went, and 36 GiB came off by
    hand.

    The one thing the listing alone cannot see is a lane registered after it: `worktrees.create`
    takes the same lock the sweep holds, but a raw `git worktree add` does not. So the answer is
    re-read here, collapsing that window to the width of one `git worktree list` instead of paying
    for it in hours of kept disk. A re-read that FAILS is undecidable and therefore keeps.
    """
    try:
        return not _owned_by(ident, _live_lanes(_registered_worktrees(repo)))
    except (ReapError, OSError) as e:
        if report is not None:
            report["notes"].append(f"lane ownership re-check failed, keeping {ident}: {e}")
        return False


def _unit_live(unit, worktrees):
    """Any registered worktree whose name holds the unit id as a whole dash-token run.

    The unit-to-lane link is a naming convention (`u19b-ann` serves U19b), not a record, so this errs
    toward LIVE: an over-matched unit is merely not reported, an under-matched one would be reaped.
    """
    u = unit.lower()
    for p in worktrees:
        name = os.path.basename(p)
        name = name[len(WORKTREE_PREFIX):] if name.startswith(WORKTREE_PREFIX) else name
        toks = name.lower().split("-")
        if any("-".join(toks[i:j]) == u for i in range(len(toks)) for j in range(i + 1, len(toks) + 1)):
            return True
    return False


def _strip_tauri(ident):
    return ident[: -len(TAURI)] if ident.endswith(TAURI) else ident


def list_orphans(repo=REPO, root=None):
    """(kind, id) pairs whose scratch exists and whose lane/unit has no registered worktree.

    Reports only. Every pair passes `_check_id`, is not live, and names at least one dir `_refusal`
    accepts, so `reap.py <kind> <id>` on it is accepted and deletes only that id's exact patterns.
    """
    root = _root(root)
    worktrees = _registered_worktrees(repo)
    lanes, found = _live_lanes(worktrees), set()

    def consider(kind, ident, path, container):
        try:
            _check_id(kind, ident)
        except ReapError:
            return
        if _refusal(path, container) is None:
            found.add((kind, ident))

    for name in sorted(os.listdir(root)):
        path = os.path.join(root, name)
        if name.startswith(LANE_PREFIX):
            lane = _strip_tauri(name[len(LANE_PREFIX):])
            if not _owned_by(name[len(LANE_PREFIX):], lanes):
                consider("lane", lane, path, root)
        elif name.startswith(MUT_PREFIX):
            unit = _strip_tauri(name[len(MUT_PREFIX):])
            if not _unit_live(unit, worktrees):
                consider("unit", unit, path, root)
        elif _MUT_COPY.fullmatch(name):
            unit = _MUT_COPY.fullmatch(name).group(2)
            if not _unit_live(unit, worktrees):
                consider("unit", unit, path, root)
    return sorted(found)


def min_free_bytes(env=None):
    env = os.environ if env is None else env
    raw = (env.get(MIN_FREE_VAR) or "").strip()
    if not raw:
        raise DiskGuardError(f"{MIN_FREE_VAR} is not declared: set the minimum free GiB a new lane "
                             f"requires on the scratch volume (e.g. {MIN_FREE_VAR}=60); refusing")
    try:
        gib = float(raw)
    except ValueError:
        raise DiskGuardError(f"{MIN_FREE_VAR}={raw!r} is not a number of GiB; refusing") from None
    if not math.isfinite(gib) or gib < 0:
        raise DiskGuardError(f"{MIN_FREE_VAR}={raw!r} must be a finite, non-negative GiB count")
    return int(gib * 2**30)


def free_bytes(path):
    st = os.statvfs(path)
    return st.f_bavail * st.f_frsize


def _du_bytes(path, timeout=None):
    """Bytes under `path` per `du -sk`; -1 when unknown, including a `du` that outran `timeout`."""
    try:
        r = subprocess.run(["du", "-sk", path], capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return -1
    try:
        return int(r.stdout.split()[0]) * 1024
    except (IndexError, ValueError):
        return -1


def largest_scratch(root=None, top=15):
    """The biggest dirs directly under the scratch root, largest first."""
    root = _root(root)
    cands = []
    for name in os.listdir(root):
        p = os.path.join(root, name)
        if os.path.isdir(p) and not os.path.islink(p):
            cands.append((_du_bytes(p), p))
    return sorted(cands, reverse=True)[:top]


def check_free(paths, env=None, root=None, free=free_bytes):
    """Raise DiskGuardError, naming the largest scratch, when any path's volume is under the minimum."""
    need = min_free_bytes(env)
    short = [(p, f) for p in paths for f in [free(p)] if f < need]
    if not short:
        return
    lines = [f"  {p}: {f / 2**30:.1f} GiB free < {MIN_FREE_VAR}={need / 2**30:g}" for p, f in short]
    biggest = [f"  {b / 2**30:8.1f} GiB  {p}" for b, p in largest_scratch(root)]
    raise DiskGuardError("disk guard: free space below the declared minimum; refusing a new lane\n"
                         + "\n".join(lines) + "\nlargest scratch dirs:\n"
                         + ("\n".join(biggest) or "  (none found)")
                         + "\nreap finished work: python3 -B reap.py sweep --dry-run, then sweep")


def idle_seconds(env=None):
    env = os.environ if env is None else env
    raw = (env.get(IDLE_VAR) or "").strip()
    if not raw:
        raise ReapError(f"{IDLE_VAR} is not declared: set how many hours untouched scratch must sit "
                        f"before a sweep may delete it (e.g. {IDLE_VAR}=6); refusing")
    try:
        hours = float(raw)
    except ValueError:
        raise ReapError(f"{IDLE_VAR}={raw!r} is not a number of hours; refusing") from None
    if not math.isfinite(hours) or hours < 0:
        raise ReapError(f"{IDLE_VAR}={raw!r} must be a finite, non-negative hour count; refusing")
    return hours * 3600


def _common_dir(repo):
    out = subprocess.run(["git", "-C", repo, "rev-parse", "--git-common-dir"],
                         capture_output=True, text=True)
    if out.returncode:
        raise ReapError(f"git rev-parse --git-common-dir: {(out.stderr or out.stdout).strip()}")
    d = out.stdout.strip()
    return os.path.realpath(d if os.path.isabs(d) else os.path.join(repo, d))


def registry_path(repo=REPO):
    return os.path.join(_common_dir(repo), REGISTRY_NAME)


@contextlib.contextmanager
def _registry_locked(path):
    with open(path + ".lock", "a") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


@contextlib.contextmanager
def worktrees_lock(repo):
    """The lock `worktrees.py` registers and removes lanes under."""
    with open(os.path.join(_common_dir(repo), WORKTREES_LOCK), "a") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def live_units(path):
    """Units under review. Absent file = none; an unreadable one refuses, since it cannot say who is live."""
    try:
        with open(path) as fh:
            units = json.load(fh)
    except FileNotFoundError:
        return []
    except (OSError, ValueError) as e:
        raise ReapError(f"live registry {path} is unreadable ({e}); refusing") from None
    if not isinstance(units, list) or not all(isinstance(u, str) and _ID.fullmatch(u) for u in units):
        raise ReapError(f"live registry {path} is not a list of unit ids; refusing")
    return units


def _write_registry(path, units):
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".cas-reap-live.")
    try:
        with os.fdopen(fd, "w") as fh:
            json.dump(sorted(set(units)), fh)
            fh.write("\n")
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp, path)
    except BaseException:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(tmp)
        raise


def live_add(unit, path=None):
    _check_id("unit", unit)
    path = path or registry_path()
    with _registry_locked(path):
        _write_registry(path, live_units(path) + [unit])


def live_rm(unit, path=None):
    _check_id("unit", unit)
    path = path or registry_path()
    with _registry_locked(path):
        units = live_units(path)
        if unit not in units:
            raise ReapError(f"unit {unit!r} is not in the live registry {path}")
        _write_registry(path, [u for u in units if u != unit])


def lsof_snapshot():
    """One `lsof -Ffn` listing of every open path and cwd, or None when it cannot be taken or is
    not lsof's whole listing (`lanetest.listing_failure`): read as one, garbage or a cut listing
    hides a holder, and a dir in use is deleted. None keeps everything."""
    import lanetest  # lanetest imports this module; read on use
    r, why = lanetest.lsof_run([lanetest.LSOF, "-n", "-P", "-w", "-Ffn"], timeout=600)
    if why or lanetest.listing_failure(r, "n"):
        return None
    return r.stdout


def _held_paths(text, root_real):
    """Every path under `root_real` a process holds, plus its ancestors; None when unusable.

    Text that is not lsof's `-Ffn` listing of every open file (`lanetest.listing_text_failure`),
    whoever passes it, is a failed snapshot: lsof always sees at least the caller, so an empty one
    proves the listing broke, and a reader that skips lines it does not know reads garbage as
    "nothing open there", so a dir in use is deleted.
    """
    import lanetest  # lanetest imports this module; read on use
    if lanetest.listing_text_failure(text, "n"):
        return None
    prefixes = [root_real + os.sep]
    if root_real.startswith("/private/"):
        prefixes.append(root_real[len("/private"):] + os.sep)
    held = set()
    for line in lanetest.lsof_lines(text):
        if not line.startswith("n"):
            continue
        p = line[1:]
        for pre in prefixes:
            if p.startswith(pre):
                # Only the verbatim leading components name real dirs. Whatever an escaped component
                # stands for has a non-verbatim name, which `_lsof_undecidable` already keeps.
                clean = []
                for part in p[len(pre):].split(os.sep):
                    if not _LSOF_VERBATIM.fullmatch(part):
                        break
                    clean.append(part)
                p = os.path.join(root_real, *clean)
                while p.startswith(root_real + os.sep):
                    held.add(p)
                    p = os.path.dirname(p)
                break
    return held


def _lsof_undecidable(path, root_real):
    """True when lsof could list `path` only escaped, so a held path could never match it."""
    return not _LSOF_VERBATIM.fullmatch(os.path.relpath(path, root_real))


def _newest_mtime(path):
    newest = os.lstat(path).st_mtime
    if not os.path.isdir(path) or os.path.islink(path):
        return newest
    for child in os.scandir(path):
        newest = max(newest, child.stat(follow_symlinks=False).st_mtime)
        if child.is_dir(follow_symlinks=False):
            for grand in os.scandir(child.path):
                newest = max(newest, grand.stat(follow_symlinks=False).st_mtime)
    return newest


def _sweep_guard(path, container, allowed, marker_root=None, done_evidence=False):
    """Why `path` must not be deleted by a sweep, or None. Re-checked at the moment of deletion.

    `marker_root` is the declared scratch root whose marker must still be valid; None for the
    session root, which the harness owns and whose arm deletes only session-uuid and mut-copy names.
    `done_evidence` lets an evidence dir through only while every card it names is done.
    """
    protected = protected_refusal(path)
    if protected:
        if not (done_evidence and _is_evidence(path)):
            return protected
        why = evidence_done_refusal(path, allowed)
        if why:
            return f"{protected}; {why}"
    if marker_root is not None:
        why = _marker_refusal(marker_root)
        if why:
            return why
    if not _inside(container, allowed) or os.path.islink(container):
        return f"container {container} is a symlink or outside {allowed}"
    if os.path.realpath(os.path.dirname(path)) != os.path.realpath(container):
        return f"not a direct child of {container}"
    if os.path.basename(path) in STANDING:
        return "standing gate dir"
    if os.path.islink(path):
        return "symlink: refused, its target is never followed"
    if not _inside(path, allowed):
        return f"resolves outside {allowed}"
    return None


def _lsregister(argv):
    try:
        return subprocess.run(argv, capture_output=True, timeout=60).returncode
    except (OSError, subprocess.TimeoutExpired):
        return 127


def _is_evidence(path):
    return os.path.basename(os.path.normpath(path)).casefold().startswith(
        EVIDENCE_PREFIX.casefold())


def _remove(path):
    _confine(path)
    if os.path.isdir(path) and not os.path.islink(path):
        shutil.rmtree(path)
    else:
        os.unlink(path)


def _session_base(sroot):
    """The session-scratch root to sweep, or None when none is declared."""
    allowed = session_root()
    if allowed is None:
        if sroot is not None:
            raise ReapError(f"session scratch root {sroot!r} passed but {SESSION_ROOT_VAR} is not "
                            "declared; refusing")
        return None
    sroot = allowed if sroot is None else sroot
    if not _inside(sroot, allowed):
        raise ReapError(f"session scratch root {sroot!r} resolves outside "
                        f"{SESSION_ROOT_VAR}={allowed}; refusing")
    _confine(sroot)
    return os.path.realpath(sroot)


def sweep(root=None, repo=REPO, uid=None, env=None, now=None, lsof=None, registry=None,
          dry_run=False, trim_standing=False, du=None, hold_worktrees_lock=True,
          session_scratch=None, lsregister=_lsregister):
    """Delete finished scratch; returns {"deleted": [(path, bytes, why)], "kept": [(path, why)],
    "failed": [(path, error)], "leftover_failed": [(label, error)], "notes": [...],
    "dry_run": bool}. `leftover_failed` holds each dead lane's leftover pass that failed, a refused
    claim included: the sweep goes on with everything else, and its exit says so
    (`_print_sweep`). Refuses before touching anything if
    the idle window or the scratch root is undeclared. `hold_worktrees_lock=False` only for a caller
    already holding it. Session dirs are reported, and legacy copies swept, only under a declared
    CASCADE_SESSION_SCRATCH_ROOT."""
    env = os.environ if env is None else env
    idle_s = idle_seconds(env)
    declared = _allowed_root()
    root_real = os.path.realpath(_root(root))
    sess_real = _session_base(session_scratch)
    now = time.time() if now is None else now
    du_unknown = du or (lambda p: _du_bytes(p, UNKNOWN_DU_TIMEOUT_S))
    du = du or _du_bytes
    report = {"deleted": [], "kept": [], "failed": [], "notes": [], "unknown": [], "leftovers": [],
              "leftover_failed": [], "cleaned": [], "dry_run": dry_run}
    units = live_units(registry or registry_path(repo))
    snap = (lsof or lsof_snapshot)()
    held = _held_paths(snap, root_real)
    held_by_base = {root_real: held}
    if sess_real is not None:
        held_by_base[sess_real] = _held_paths(snap, sess_real)
    else:
        report["notes"].append(f"{SESSION_ROOT_VAR} undeclared and no {SESSION_MARKER} in the "
                               "scratch root: session scratch not reported; declare it once with "
                               "`reap.py set-session-root <path>`")
    if held is None:
        report["notes"].append("lsof snapshot unavailable or failed: in-use is undecidable, "
                               "keeping everything")

    def keep(path, why):
        report["kept"].append((path, why))

    def consider(path, container, why, needs_idle, base=root_real, done_evidence=False):
        marker_root = declared if base == root_real else None
        refusal = _sweep_guard(path, container, base, marker_root, done_evidence)
        if refusal:
            return keep(path, refusal)
        held = held_refusal(path, base, held_by_base[base])
        if held:
            return keep(path, held)
        if needs_idle:
            try:
                age = now - _newest_mtime(path)
            except OSError as e:
                return keep(path, f"mtime unreadable: {e}")
            if age < idle_s:
                return keep(path, f"touched {age / 3600:.1f}h ago, under {IDLE_VAR}="
                                  f"{idle_s / 3600:g}")
        size = du(path)
        if not dry_run:
            # The lease again, at the delete: one taken after the snapshot above still counts.
            refusal = (_sweep_guard(path, container, base, marker_root, done_evidence)
                       or lease_refusal(path))
            if refusal:
                return keep(path, refusal)
            try:
                _remove(path)
            except OSError as e:
                report["failed"].append((path, str(e)))
                return None
        report["deleted"].append((path, size, why))
        return None

    def test_apps(apps):
        """Each idle `<id>.app` whose claim is free and that no process runs: unregistered, then
        deleted while this holds its claim, so no launch of that id can start mid-delete."""
        if os.path.islink(apps) or not os.path.isdir(apps):
            return keep(apps, "not a plain directory")
        keep(apps, "test-app wrappers: judged one by one; the folder and its .lock claims stay")
        for entry in sorted(os.listdir(apps)):
            app = os.path.join(apps, entry)
            if not entry.endswith(".app") or os.path.islink(app) or not os.path.isdir(app):
                continue
            why = held_refusal(app, root_real, held)
            if why:
                keep(app, why)
                continue
            try:
                age = now - _newest_mtime(app)
            except OSError as e:
                keep(app, f"mtime unreadable: {e}")
                continue
            if age < idle_s:
                keep(app, f"touched {age / 3600:.1f}h ago, under {IDLE_VAR}={idle_s / 3600:g}")
                continue
            lock = os.path.join(apps, entry[:-len(".app")] + ".lock")
            _confine(lock)
            fd = os.open(lock, os.O_RDWR | os.O_CREAT, 0o644)
            try:
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    keep(app, "its claim is held: a run of this test is starting or running")
                    continue
                size = du(app)
                if not dry_run:
                    code = lsregister([LSREGISTER, "-u", app])
                    if code:
                        keep(app, f"lsregister -u exited {code}: kept registered and in place")
                        continue
                    try:
                        _remove(app)
                    except OSError as e:
                        report["failed"].append((app, str(e)))
                        continue
                report["deleted"].append((app, size, "idle test-app wrapper, its claim free"))
            finally:
                os.close(fd)

    def unit_scratch(path, ident, container, base=root_real):
        if _owned_by(ident, units):
            keep(path, "unit is in the live registry")
        else:
            consider(path, container, "unit not live, idle", True, base)

    def clean_idle_lane_dir(path):
        """`cargo clean` one build dir of an IDLE registered lane, which removes the dir WHOLE
        (the next build recreates it); keep it with its ownership named when anything refuses.
        Runs OUTSIDE the worktrees lock: a clean takes seconds per dir, and `lanes.py new` must
        not wait behind it. A lane minted meanwhile cannot own an old idle lane's dir — a job
        name is not reused while its dir exists — and the worst case is a rebuild, never work.
        Worktrees and source are never touched."""
        why = (protected_refusal(path) or cargo_made_refusal(path)
               or held_refusal(path, root_real, held))
        if why:
            return keep(path, f"owned by a registered {WORKTREE_PREFIX}* lane worktree; {why}")
        size = du(path)
        if dry_run:
            return report["cleaned"].append(
                (path, size, "would cargo clean: its lane is idle past the window"))
        status, detail = cargo_clean(path, repo)
        if status == "cleaned":
            left = du(path) if os.path.lexists(path) else 0
            report["cleaned"].append((path, size - max(left, 0) if size >= 0 else -1,
                                      f"its lane is idle past {IDLE_VAR}"))
        else:
            keep(path, f"owned by a registered {WORKTREE_PREFIX}* lane worktree; {detail}")

    clean_queue: list[str] = []
    with contextlib.ExitStack() as lock:
        try:
            if hold_worktrees_lock:
                lock.enter_context(worktrees_lock(repo))
            worktree_paths = _registered_worktrees(repo)
            lanes = _live_lanes(worktree_paths)
        except (ReapError, OSError) as e:
            lanes = None
            report["notes"].append(f"lane liveness undecidable, keeping every lane dir: {e}")

        # Which registered lanes have gone quiet: the LANE is the unit, its worktree plus every
        # dir it exactly owns. Measured and noted per lane on a dry run, so the walk's cost
        # ships with a number. Undecidable keeps. The CLEANS themselves queue for after the
        # lock: the decision is made here, the seconds-long cargo runs happen outside it.
        idle_lanes = set()
        if lanes:
            lane_worktrees = {}
            for p in worktree_paths:
                base = os.path.basename(p)
                for prefix in LANE_WORKTREE_PREFIXES:
                    if base.startswith(prefix):
                        lane_worktrees[base[len(prefix):]] = p
            for lane in lanes:
                owned = _lane_owned_dir_names(lane, lanes)
                paths = ([lane_worktrees[lane]] if lane in lane_worktrees else []) \
                    + [os.path.join(root_real, n) for n in owned]
                started = time.monotonic()
                idle, why = _lane_idle(paths, now, idle_s, report)
                if dry_run:
                    report["notes"].append(
                        f"lane {lane}: idleness walk over {len(paths)} paths took "
                        f"{(time.monotonic() - started) * 1000:.0f} ms")
                if idle:
                    idle_lanes.add(lane)
        names = sorted(os.listdir(root_real))
        stamped = set()
        for name in names:
            if name.startswith(TESTDIR_PREFIX):
                _sweep_testdir(name, root_real, repo, lanes, lsof, du, dry_run, report, now,
                               idle_s=idle_s)
                continue
            if _foreign_lane(name):
                if _sweep_foreign_lane(name, root_real, keep, consider):
                    stamped.add(name)
                continue
            if not name.startswith(LANE_PREFIX):
                continue
            path = os.path.join(root_real, name)
            if lanes is None:
                keep(path, "git worktree list failed")
            elif _owned_by(name[len(LANE_PREFIX):], lanes):
                ident = name[len(LANE_PREFIX):]
                owner = _lane_dir_owner(ident, lanes)
                if (owner is not None and owner in idle_lanes
                        and any(ident == owner + s for s in LANE_BUILD_SUFFIXES)
                        and os.path.isdir(path) and not os.path.islink(path)):
                    clean_queue.append(path)
                else:
                    keep(path, f"owned by a registered {WORKTREE_PREFIX}* lane worktree")
            elif not _still_unowned(repo, name[len(LANE_PREFIX):], report):
                keep(path, "a lane worktree claimed it between the listing and the delete")
            else:
                consider(path, root_real, "no registered lane worktree owns it", False)
        if lanes is not None:
            _sweep_dispositions(repo, dry_run, report)

    # The cleans run after the worktrees lock is released (see clean_idle_lane_dir).
    for path in clean_queue:
        clean_idle_lane_dir(path)

    for name in names:
        path = os.path.join(root_real, name)
        m = _MUT_COPY.fullmatch(name)
        if name.casefold().startswith(EVIDENCE_PREFIX.casefold()):
            if os.path.isdir(path) and not os.path.islink(path):
                copies = _data_dir_copies(path)
                if copies:
                    report["notes"].append(
                        f"evidence {path} holds a data-dir copy ({', '.join(copies)}), "
                        f"{_gib(du_unknown(path))}: keep row dumps and logs, not whole data dirs")
            why = evidence_done_refusal(path, root_real)
            if why:
                keep(path, f"{protected_refusal(path)}; {why}")
            else:
                consider(path, root_real, "every card citing it is done", False,
                         done_evidence=True)
        elif name == CARDS_DONE_DIR:
            keep(path, "done-card markers: read by the evidence arm, never swept")
        elif name == RECOVER_DRAFTS_DIR:
            keep(path, "stranded-lane card drafts: `worktrees.py recover` keeps them current")
        elif name == TEST_APPS_DIR:
            test_apps(path)
        elif name in STANDING:
            if trim_standing:
                _trim_standing(path, held, report, dry_run, du, declared)
            else:
                keep(path, "standing gate dir")
        elif name.startswith(LANE_PREFIX) or name.startswith(TESTDIR_PREFIX) or name in stamped:
            continue
        elif name == SEEDS_DIR:
            keep(path, "warm lane seeds: refreshed by lanes.py, never swept")
        elif name.startswith(MUT_PREFIX):
            unit_scratch(path, name[len(MUT_PREFIX):], root_real)
        elif m:
            unit_scratch(path, m.group(2), root_real)
        elif name.startswith(SWEEP_PREFIXES) and (os.path.islink(path) or os.path.isdir(path)):
            consider(path, root_real, "idle scratch", True)
        elif name not in VOLUME_METADATA and name not in (MARKER, SESSION_MARKER):
            report["unknown"].append(_unknown_entry(path, root_real, held, du_unknown))

    if sess_real is None:
        return report
    # Reviewer copies once lived here, beside the session dirs; any still here are swept as before.
    copies = _copies_dir(sess_real, uid)
    if os.path.islink(copies):
        keep(copies, "session-scratch dir is a symlink: not entered")
    elif os.path.isdir(copies):
        for name in sorted(os.listdir(copies)):
            path = os.path.join(copies, name)
            m = _MUT_COPY.fullmatch(name)
            if m:
                unit_scratch(path, m.group(2), copies, sess_real)
            elif os.path.isdir(path) and not os.path.islink(path):
                for sid in sorted(s for s in os.listdir(path) if _SESSION.fullmatch(s)):
                    spath = os.path.join(path, sid)
                    size = du_unknown(spath)
                    shown = f"{size / 1024**3:.2f} GiB" if size >= 0 else "size unknown"
                    keep(spath, f"session scratch, {shown}: reported only")
    return report


def _sweep_dispositions(repo, dry_run, report):
    """A lane removed by hand leaves its `lane.<job>.*` disposition in git config; drop each one
    nothing still needs (`worktrees.forget_settled`), under the worktrees lock the caller holds.
    Imported here, not at module top: worktrees imports reap."""
    import worktrees
    try:
        gone = worktrees.forget_settled(repo, dry_run=dry_run)
    except (worktrees.WorktreeError, OSError) as e:
        report["notes"].append(f"leftover lane dispositions not checked: {e}")
        return
    verb = "would drop" if dry_run else "dropped"
    report["notes"] += [f"{verb} the leftover disposition of lane {j} (git config lane.{j}.*): "
                        "its lane is gone and nothing unmerged needs it" for j in gone]


def _sweep_foreign_lane(name, root_real, keep, consider):
    """Decide a stamped `<name>-gate-lane-<job>` dir by the repository its stamp names. Returns
    False for an unstamped one, which the idle arm decides as it always has.

    Ownership is DECIDABLE here as for this repository's lanes, so no timer answers it. One listing
    is enough: `lanes.py` registers the worktree BEFORE the stamped dir appears, and a job name is
    never reused while its dir exists, so an owned dir can only become unowned, never the reverse.
    """
    path = os.path.join(root_real, name)
    owner, why = read_lane_owner(path)
    if owner is None and why is None:
        return False
    job = _foreign_lane(name)[1]
    if why:
        keep(path, why)
    # A lane's `<job>-<suffix>` dirs (`-base`, `-verify`) are clones of its build dir and carry its
    # stamp, so the stamp names the lane, and the dir lives exactly as long as that lane.
    elif not _owned_by(job, [owner["job"]]):
        keep(path, f"{LANE_OWNER_FILE} names job {owner['job']!r}, not {job!r}: owner undecidable")
    else:
        try:
            owned = _owned_by(job, _live_lanes(_registered_worktrees(owner["repo"])))
        except (ReapError, OSError) as e:
            keep(path, f"lane ownership in {owner['repo']} undecidable ({e})")
            return True
        if owned:
            keep(path, f"owned by a registered {WORKTREE_PREFIX}* lane worktree of {owner['repo']}")
        else:
            consider(path, root_real, f"no registered lane worktree of {owner['repo']} owns it",
                     False)
    return True


def _sweep_testdir(name, root_real, repo, lanes, lsof, du, dry_run, report, now=None, *, idle_s):
    """A killed lane's test runtime: stop its recorded processes and simulators, delete its data.

    Same ownership rule as a lane build dir — a registered lane owning the job keeps it, an
    undecidable listing keeps it — then the idle window (`idle_s`, IDLE_VAR), then
    `lanetest.release`, which refuses a dir it did not mint. No lane owning a job does not prove
    its dir dead: a tool's own job, as the real tier's holder, is never a lane, and a sweep without
    the window took such a dir in the middle of a run.

    An UNMARKED dir or a loose `<prefix><job>.log` file that no lane owns is REPORTED in
    `report["leftovers"]` with size and age, and never deleted: agents have kept reference data
    and verify logs there that board cards cite, and that link is not visible from here.
    """
    import lanetest
    path = os.path.join(root_real, name)
    job = name[len(TESTDIR_PREFIX):]
    loose_log = (job.endswith(".log") and os.path.isfile(path) and not os.path.islink(path))
    if loose_log:
        job = job[:-len(".log")]
    if not lanetest.valid_job(job):
        report["kept"].append((path, "name is not a lane test dir this tooling mints"))
        return
    if lanes is None:
        report["kept"].append((path, "git worktree list failed"))
        return
    if _owned_by(job, lanes):
        report["kept"].append((path, f"owned by a registered {WORKTREE_PREFIX}* lane worktree"))
        return
    if not _still_unowned(repo, job, report):
        report["kept"].append((path, "a lane worktree claimed it between the listing and the delete"))
        return
    unmarked = (os.path.isdir(path) and not os.path.islink(path)
                and not os.path.lexists(os.path.join(path, lanetest.MARKER)))
    if loose_log or unmarked:
        try:
            age = (time.time() if now is None else now) - _newest_mtime(path)
        except OSError:
            age = None
        report.setdefault("leftovers", []).append((path, du(path), age))
        return
    try:
        age = (time.time() if now is None else now) - _newest_mtime(path)
    except OSError as e:
        report["kept"].append((path, f"mtime unreadable: {e}"))
        return
    if age < idle_s:
        report["kept"].append((path, f"touched {age / 3600:.1f}h ago, under {IDLE_VAR}="
                                     f"{idle_s / 3600:g}"))
        return
    size = du(path) if os.path.isdir(path) and not os.path.islink(path) else -1
    try:
        # The listing, not the snapshot: the processes release stops held the dir a moment ago.
        # The leftover pass too: the sweep is the backstop for a job killed before its release.
        rel = lanetest.release(job, root_real, dry_run=dry_run, lsof=lsof or lsof_snapshot,
                               leftovers=True)
    except (ReapError, lanetest.LaneTestError, OSError) as e:
        report["failed"].append((path, str(e)))
        return
    for label in rel["killed"]:
        report["notes"].append(f"{'would stop' if dry_run else 'stopped'} {label} of dead lane {job}")
    for label in rel["sims"]:
        report["notes"].append(f"{'would delete' if dry_run else 'deleted'} simulator {label}")
    for p in rel["deleted"]:
        report["deleted"].append((p, size, "no registered lane worktree owns it"))
    report["kept"] += rel["kept"]
    report["failed"] += rel["failed"]
    # What the dead lane's ended runs left: never a reason to keep the dir. A failed pass is not
    # a note: it fails the sweep's exit, so no caller reads a sweep that judged nothing as clean.
    left = rel.get("leftovers", {})
    for label in left.get("killed", []):
        report["notes"].append(f"stopped {label}, left by dead lane {job}'s runs")
    for label, why in left.get("kept", []):
        report["notes"].append(f"left {label} of dead lane {job}: {why}")
    report.setdefault("leftover_failed", []).extend(
        (f"{label} (dead lane {job})", why) for label, why in left.get("failed", []))
    report["notes"] += [f"dead lane {job}: {n}" for n in left.get("notes", [])]


def _unknown_entry(path, root_real, held, du):
    """(path, bytes, newest mtime or None, why it is held or None) for a name no arm owns.

    REPORT ONLY, never a delete: an unrecognised name is where evidence lives (review copies,
    probes, dogfood data), and a reaper widened to it costs evidence silently. A symlink is sized
    as itself and never followed.
    """
    try:
        mtime = _newest_mtime(path)
    except OSError:
        mtime = None
    size = os.lstat(path).st_size if os.path.islink(path) else du(path)
    return (path, size, mtime, held_refusal(path, root_real, held))


def _trim_standing(path, held, report, dry_run, du, declared):
    why = _marker_refusal(declared)
    if why:
        report["kept"].append((path, why))
        return
    if os.path.islink(path) or not os.path.isdir(path):
        report["kept"].append((path, "standing name is not a plain dir: not trimmed"))
        return
    if held is None or os.path.realpath(path) in held:
        report["kept"].append((path, "standing gate dir, in use or undecidable: not trimmed"))
        return
    real = os.path.realpath(path)
    targets = sorted(glob.glob(os.path.join(path, "*", "incremental")))
    targets += [os.path.join(path, "llvm-cov-target"), os.path.join(path, "doc")]
    for t in targets:
        if not os.path.lexists(t):
            continue
        if os.path.islink(t) or not os.path.isdir(t) or not os.path.realpath(t).startswith(real + os.sep):
            report["kept"].append((t, "not a plain dir inside the standing dir"))
            continue
        size = du(t)
        if not dry_run:
            _confine(t)
            try:
                shutil.rmtree(t)
            except OSError as e:
                report["failed"].append((t, str(e)))
                continue
        report["deleted"].append((t, size, "standing-dir cache subtree; cargo rebuilds it"))
    report["kept"].append((path, "standing gate dir (never deleted)"))


def cargo_made_refusal(target):
    """Why `target` is not a dir cargo made, or None.

    `cargo clean` with CARGO_TARGET_DIR set deletes the WHOLE dir, whatever it holds: probed, it
    removed a dir of plain files. Only `--target-dir` makes cargo check CACHEDIR.TAG itself, so the
    tag is checked here as well, and a dir without cargo's signature is never handed to it.
    """
    if os.path.islink(target) or not os.path.isdir(target):
        return "symlink or not a directory"
    tag = os.path.join(target, CACHEDIR_TAG)
    if not os.path.lexists(tag) and _seed_stamped(target):
        return None
    if os.path.islink(tag) or not os.path.isfile(tag):
        return f"no {CACHEDIR_TAG}: not a dir cargo made"
    try:
        with open(tag, encoding="utf-8", errors="replace") as fh:
            first, second = fh.readline().strip(), fh.readline().strip()
    except OSError as e:
        return f"{CACHEDIR_TAG} unreadable ({e})"
    if first != CACHEDIR_SIGNATURE or second != CARGO_TAG_LINE:
        return f"{CACHEDIR_TAG} is not the one cargo writes: not a dir cargo made"
    return None


def _seed_stamped(target):
    """True when `target` holds the stamp `lanes.py` writes only after cargo built the seed.

    WHY THE STAMP STANDS IN FOR THE TAG: cargo tags a target dir only when cargo creates it, and a
    seed's dir existed before its first build, so every lane cloned from a seed lacked the tag and
    no reap could clean it. The stamp is written into the dir after cargo succeeded there, so it
    is the same evidence the tag is. A symlink, or a file that is not the stamp's shape, is not.
    """
    stamp = os.path.join(target, SEED_STAMP)
    if os.path.islink(stamp) or not os.path.isfile(stamp):
        return False
    try:
        with open(stamp, encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError):
        return False
    return (isinstance(data, dict) and isinstance(data.get("lock_sha256"), str)
            and bool(data["lock_sha256"]) and isinstance(data.get("toolchain"), str))


def write_cargo_tag(target):
    """Write cargo's own CACHEDIR.TAG into `target` unless a tag is already there.

    For a dir cargo filled but did not create — a seed, and every clone of one — so `cargo clean
    --target-dir` and `cargo_made_refusal` accept it as cargo's. Never replaces an existing tag,
    cargo's or another tool's: a foreign tag must keep refusing.
    """
    path = os.path.join(target, CACHEDIR_TAG)
    _confine(path)
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    except FileExistsError:
        return path
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(CARGO_TAG_BODY)
    return path


def _canonical(target):
    """`target` with trailing separators and `.` gone and its PARENT resolved; the last component
    stays unresolved so a symlink there is still seen. `islink("x/")` is False."""
    norm = os.path.normpath(os.path.abspath(os.fspath(target)))
    return os.path.join(os.path.realpath(os.path.dirname(norm)), os.path.basename(norm))


def cargo_clean(target, repo=REPO):
    """Run `cargo clean` on `target` from `repo`, which must hold a manifest.

    Returns ("cleaned", cargo's summary), ("kept", why) or ("failed", error). Refuses the Dev app's
    dir, a dir cargo did not make, and one whose build lock is held; the locks are then HELD for the
    whole clean (see `_cargo_locks_held` for the one case that is only narrowed). land.py and
    clean-targets both come here, so neither can drift from the other.

    `build.build-dir` is pinned to `target` on the command line, which outranks env and config
    files: `cargo clean` deletes the build dir too, and a caller's setting would point it at a
    directory none of these checks looked at.
    """
    target = _canonical(target)
    why = protected_refusal(target) or cargo_made_refusal(target)
    if why:
        return "kept", why
    _confine(target)
    root_real = os.path.realpath(os.path.dirname(target))
    why = held_refusal(target, root_real, _held_paths(lsof_snapshot(), root_real))
    if why:
        return "kept", why
    with _cargo_locks_held(target) as why:
        if why:
            return "kept", why
        # A seeded lane dir passes the refusal above untagged; `--target-dir` makes cargo itself
        # refuse a dir without its tag.
        try:
            write_cargo_tag(target)
        except OSError as e:
            return "failed", f"cannot tag {target} for cargo ({e})"
        env = {k: v for k, v in os.environ.items() if k not in CARGO_DIR_ENV}
        env["CARGO_TARGET_DIR"] = target
        done = subprocess.run(["cargo", "clean", "--target-dir", target,
                               "--config", f"build.build-dir={json.dumps(target)}"],
                              cwd=repo, env=env, capture_output=True, text=True)
    if done.returncode:
        return "failed", (done.stderr or done.stdout).strip() or f"exit {done.returncode}"
    return "cleaned", (done.stderr.strip().splitlines() or ["cleaned"])[-1].strip()


def _clean_candidate(name):
    return name in STANDING or (name.startswith(LANE_PREFIX)
                                and bool(_ID.fullmatch(name[len(LANE_PREFIX):])))


def clean_targets(root=None, repo=REPO, lsof=None, dry_run=False, standing=False, du=None):
    """`cargo clean` every lane build dir nothing is using. Returns {"cleaned": [(path, bytes)],
    "kept": [(path, why)], "failed": [(path, error)], "dry_run": bool}.

    Dirty SOURCE in the lane does not matter: this removes build output only, so a wrong guess costs
    a rebuild, never work. What it refuses: a dir a process holds (one lsof snapshot; none keeps
    everything), a held cargo build lock (asked again at the clean), a dir cargo did not make, a
    symlink, the dev app's dir always, and the standing gate dirs unless `standing`.
    """
    root_real = os.path.realpath(_root(root))
    declared = _allowed_root()
    du = du or _du_bytes
    report = {"cleaned": [], "kept": [], "failed": [], "dry_run": dry_run}
    held = _held_paths((lsof or lsof_snapshot)(), root_real)
    for name in sorted(os.listdir(root_real)):
        if not _clean_candidate(name):
            continue
        path = os.path.join(root_real, name)
        protected = protected_refusal(path)
        if protected:
            why = protected
        elif name in STANDING and not standing:
            why = "standing gate dir: pass --standing to clean it"
        else:
            why = (_marker_refusal(declared)
                   or ("symlink: never followed" if os.path.islink(path) else None)
                   or cargo_made_refusal(path) or held_refusal(path, root_real, held))
        if why:
            report["kept"].append((path, why))
            continue
        size = du(path)
        if dry_run:
            report["cleaned"].append((path, size))
            continue
        status, detail = cargo_clean(path, repo)
        if status != "cleaned":
            report[status].append((path, detail))
            continue
        left = du(path) if os.path.lexists(path) else 0
        report["cleaned"].append((path, size - max(left, 0) if size >= 0 else -1))
    return report


def _print_clean(report):
    verb = "would clean" if report["dry_run"] else "cleaned"
    for path, size in report["cleaned"]:
        print(f"{verb} {path} ({_gib(size)})")
    for path, why in report["kept"]:
        print(f"keep {path}: {why}")
    for path, err in report["failed"]:
        print(f"FAILED clean {path}: {err}")
    total = sum(s for _, s in report["cleaned"] if s > 0)
    print(f"{verb} {len(report['cleaned'])} dirs, {_gib(total)}; kept {len(report['kept'])}; "
          f"failed {len(report['failed'])}")
    return 1 if report["failed"] else 0


def _gib(n):
    return "?" if n < 0 else f"{n / 2**30:.2f} GiB"


def _print_sweep(report):
    verb = "would delete" if report["dry_run"] else "deleted"
    clean_verb = "would cargo clean" if report["dry_run"] else "cargo cleaned"
    for note in report["notes"]:
        print(f"NOTE {note}")
    for path, size, why in report["deleted"]:
        print(f"{verb} {path} ({_gib(size)}): {why}")
    for path, size, why in report.get("cleaned", []):
        print(f"{clean_verb} {path} ({_gib(size)}): {why}")
    for path, why in report["kept"]:
        print(f"keep {path}: {why}")
    for path, err in report["failed"]:
        print(f"FAILED delete {path}: {err}")
    for label, err in report.get("leftover_failed", []):
        print(f"FAILED leftover pass {label}: {err}")
    for path, size, age in report.get("leftovers", []):
        days = "?" if age is None else f"{age / 86400:.1f}d"
        mib = "?" if size < 0 else f"{size / 2**20:.1f} MiB"
        print(f"NOTE unmarked lane test leftover {path} ({mib}, {days} old): no lane owns it; "
              "reported, never deleted, since a card may cite it")
    unknown = report.get("unknown", [])
    for path, size, mtime, held in unknown:
        when = "?" if mtime is None else time.strftime("%Y-%m-%d %H:%M", time.localtime(mtime))
        print(f"UNKNOWN {path} ({_gib(size)}, modified {when}, {held or 'not held'}): "
              "no arm recognises it; reported, never deleted")
    total = sum(s for _, s, _ in report["deleted"] if s > 0)
    cleaned = report.get("cleaned", [])
    print(f"{verb} {len(report['deleted'])} paths, {_gib(total)}; "
          f"{clean_verb} {len(cleaned)} dirs, {_gib(sum(s for _, s, _ in cleaned if s > 0))}; "
          f"kept {len(report['kept'])}; "
          f"failed {len(report['failed'])}; leftover passes failed "
          f"{len(report.get('leftover_failed', []))}; unknown {len(unknown)} "
          f"({_gib(sum(s for _, s, _, _ in unknown if s > 0))})")
    return 1 if report["failed"] or report.get("leftover_failed") else 0


def _print_report(report):
    for p in report["deleted"]:
        print(f"deleted {p}")
    for p, why in report["refused"]:
        print(f"REFUSED {p}: {why}", file=sys.stderr)
    if not report["deleted"] and not report["refused"]:
        print("nothing to delete")
    return 1 if report["refused"] else 0


def print_git_trash(repo=None):
    """The `worktrees.py stale` report, local and remote, never a delete: a sweep surfaces git trash,
    a human removes it.

    Imported here, not at module top: worktrees imports reap. A failed report, local or remote, exits
    non-zero rather than letting a sweep look clean over git state nobody read.
    """
    import worktrees
    try:
        print(worktrees.format_recover(worktrees.recover(repo or REPO)))
        report = worktrees.stale(repo or REPO)
        print(worktrees.format_stale(report))
        return 1 if report["remote_error"] else 0
    except (worktrees.WorktreeError, OSError) as e:
        print(f"FAILED git trash report: {e}")
        return 1


def evidence_report(root=None, now=None, du=None):
    """[(path, bytes, age in seconds or None)] for every `hylla-evidence-*` entry, oldest first.

    REPORT ONLY: the sweep deletes an evidence dir once every card it names is marked done
    (`evidence_done_refusal`). A symlink is sized as itself and never followed.
    """
    root_real = os.path.realpath(_root(root))
    now = time.time() if now is None else now
    du = du or (lambda p: _du_bytes(p, UNKNOWN_DU_TIMEOUT_S))
    rows = []
    for name in sorted(os.listdir(root_real)):
        if not name.casefold().startswith(EVIDENCE_PREFIX.casefold()):
            continue
        path = os.path.join(root_real, name)
        try:
            age = now - _newest_mtime(path)
        except OSError:
            age = None
        size = os.lstat(path).st_size if os.path.islink(path) else du(path)
        rows.append((path, size, age))
    return sorted(rows, key=lambda r: (r[2] is None, -(r[2] or 0), r[0]))


def _print_evidence(rows):
    for path, size, age in rows:
        days = "?" if age is None else f"{age / 86400:.1f}d"
        mib = "?" if size < 0 else f"{size / 2**20:.1f} MiB"
        print(f"{mib:>12}  {days:>7}  {path}")
    total = sum(s for _, s, _ in rows if s > 0)
    print(f"{len(rows)} entries, {_gib(total)}. Report only: nothing deleted; the sweep "
          "deletes an evidence dir once every card it names is marked done (DL-540).")
    return 0


def print_library_orphans(root=None, repo=None, lsof=None):
    """The `lanetest.py orphans` listing as sweep report lines, never a delete.

    WHY HERE: test-app state lives under ~/Library, outside every root this sweep reads, and a
    leftover nobody is shown is never cleared. Imported here, not at module top: lanetest imports
    reap. A failed report exits non-zero rather than letting a sweep look clean.
    """
    import lanetest
    try:
        rep = lanetest.orphans(root=root, repo=repo, lsof=lsof)
    except (ReapError, lanetest.LaneTestError, OSError) as e:
        print(f"FAILED lane test app state report: {e}")
        return 1
    by_job = {}
    for path in rep["deleted"]:
        by_job.setdefault(lanetest.library_ident(path), []).append(path)
    for ident, paths in sorted(by_job.items()):
        print(f"NOTE lane test app state nothing owns: {ident} ({len(paths)} paths under "
              f"{lanetest.LIBRARY})")
    if rep["kept"]:
        print(f"NOTE lane test app state kept for {len(rep['kept'])} identifiers; "
              "`lanetest.py orphans` says why")
    if by_job:
        print("NOTE clear it with: python3 -B .claude/tools/lanetest.py orphans --execute")
    return 1 if rep["failed"] else 0


def sweep_devices(dry_run=False):
    """The simulator and act-container arms (`devices.py`).

    Imported here so a host without it still sweeps scratch: the two are independent resources, and
    a missing device tool must not strand a disk-pressure sweep.
    """
    try:
        import devices
    except ImportError as e:
        print(f"NOTE devices sweep unavailable: {e}")
        return 0
    return devices.sweep(dry_run=dry_run)


DERIVED_DATA = os.path.join(os.path.expanduser("~"), "Library", "Developer", "Xcode", "DerivedData")


def _built_workspace(path):
    """The `WorkspacePath` Xcode recorded in `<path>/info.plist`; ReapError when it cannot say."""
    import plistlib
    info = os.path.join(path, "info.plist")
    try:
        with open(info, "rb") as fh:
            workspace = plistlib.load(fh).get("WorkspacePath")
    except (OSError, ValueError, plistlib.InvalidFileException, AttributeError) as e:
        raise ReapError(f"{info} unreadable ({e})") from None
    if not isinstance(workspace, str) or not os.path.isabs(workspace):
        raise ReapError(f"{info} names no absolute WorkspacePath")
    return workspace


def reap_derived_data(lanes, dd_root=None, lsof=None, dry_run=False):
    """Delete each DerivedData dir whose workspace lies inside a lane of `lanes` that no longer
    exists. Returns {"deleted": [(path, why)], "kept": [(path, why)]}.

    Only a workspace inside `lanes` is ever judged: main's, another tool's and Xcode's own caches
    are never touched. A dir whose plist cannot be read, or that a process holds, is kept."""
    dd_root = dd_root or DERIVED_DATA
    report = {"deleted": [], "kept": []}
    if not os.path.isdir(dd_root):
        return report
    lanes_real = os.path.realpath(lanes)
    held = _held_paths((lsof or lsof_snapshot)(), os.path.realpath(dd_root))
    for name in sorted(os.listdir(dd_root)):
        path = os.path.join(dd_root, name)
        if os.path.islink(path) or not os.path.isdir(path) \
                or not os.path.lexists(os.path.join(path, "info.plist")):
            continue
        try:
            workspace = _built_workspace(path)
        except ReapError as e:
            report["kept"].append((path, str(e)))
            continue
        if not _inside(workspace, lanes_real) or os.path.realpath(workspace) == lanes_real:
            continue
        lane = os.path.join(lanes_real, os.path.relpath(os.path.realpath(workspace),
                                                        lanes_real).split(os.sep)[0])
        if os.path.lexists(lane):
            report["kept"].append((path, f"its lane {lane} still exists"))
            continue
        why = held_refusal(path, os.path.realpath(dd_root), held)
        if why:
            report["kept"].append((path, why))
            continue
        if not dry_run:
            _confine(path)
            shutil.rmtree(path)
        report["deleted"].append((path, f"built {workspace}, whose lane {lane} is gone"))
    return report


def print_derived_data(dry_run=False):
    """The DerivedData arm as sweep report lines; a failure exits non-zero, never a clean sweep."""
    import worktrees
    try:
        report = reap_derived_data(worktrees.lanes_root(REPO), dry_run=dry_run)
    except (ReapError, worktrees.WorktreeError, OSError) as e:
        print(f"FAILED DerivedData sweep: {e}")
        return 1
    verb = "would remove" if dry_run else "removed"
    for path, why in report["deleted"]:
        print(f"{verb} DerivedData {path}: {why}")
    for path, why in report["kept"]:
        print(f"kept DerivedData {path}: {why}")
    return 0


def sweep_all(**kw):
    """`sweep`, then the device arm with the same dry run: what an automatic sweep runs, so a lane
    mint short of disk also deletes orphaned simulators and act containers, as the CLI does."""
    report = sweep(**kw)
    if sweep_devices(kw.get("dry_run", False)):
        report["notes"].append("the devices sweep (simulators, act containers) failed; its "
                               "lines above say which")
    return report


# fseventsd's memory over this is said, with its fix: it reached 15-26 GB after 16 days of uptime
# and put the whole machine into swap; 40 minutes after a restart it held 13.6 MB.
FSEVENTSD_WARN_BYTES = 2 * 2**30


def fseventsd_rss_bytes(run=subprocess.run):
    """fseventsd's resident memory in bytes, read with `pgrep` and `ps` (no privilege, nothing
    signalled); None when it is not running. Output `ps` cannot give is a ReapError."""
    found = run(["pgrep", "-x", "fseventsd"], capture_output=True, text=True, timeout=10)
    pids = found.stdout.split()
    if found.returncode or not pids:
        return None
    import lanetest  # lanetest imports this module; read on use
    read = run([lanetest.PS, "-o", "rss=", "-p", pids[0]], capture_output=True, text=True,
               timeout=10)
    raw = read.stdout.strip()
    if read.returncode or not raw.isdigit():
        raise ReapError(f"fseventsd memory unreadable: `ps -o rss= -p {pids[0]}` exited "
                        f"{read.returncode} with {raw or read.stderr.strip()!r}")
    return int(raw) * 1024


def fseventsd_warning(rss):
    """The line that tells him, or None under the limit. Only he can run the fix: it needs sudo,
    and nothing here ever signals fseventsd."""
    if rss is None or rss <= FSEVENTSD_WARN_BYTES:
        return None
    return (f"fseventsd uses {rss / 2**30:.1f} GiB (over {FSEVENTSD_WARN_BYTES // 2**30}): "
            "`sudo killall fseventsd` frees it; his call")


def print_fseventsd(run=subprocess.run):
    """The hourly sweep's WARN line; prints nothing under the limit."""
    warning = fseventsd_warning(fseventsd_rss_bytes(run))
    if warning:
        print(f"WARN {warning}")


SCHEDULE_LABEL = "io.hylla.reap-sweep"
# Hourly: a lane mint sweeps only when free space is already under the floor, so space came back
# only when someone ran `land.py` by hand.
SCHEDULE_INTERVAL_S = 3600
# Under the scratch root, so the log lands on the volume it reports on. Written every hour, so the
# idle arm never takes it.
SCHEDULE_LOG = "hylla-reap-sweep.log"
# What the sweep needs declared: the root and the idle window are required; the rest pass through
# when set. Nothing else from the installing shell's env is copied into the agent.
SCHEDULE_REQUIRED = (SCRATCH_VAR, IDLE_VAR)
SCHEDULE_OPTIONAL = (MIN_FREE_VAR, REQUIRE_MOUNT_VAR, SESSION_ROOT_VAR)
# launchd's own PATH holds neither the device arm's tools (xcrun, docker) nor this python.
SCHEDULE_PATH = ("/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin")


def schedule_plist(env, python=None):
    """The launchd agent that runs `reap.py sweep` from this checkout every hour. Never
    `--trim-standing`: an hourly trim of the standing gate dirs' incremental caches would make every
    gate rebuild the workspace crates; trimming stays a by-hand step when disk is tight."""
    python = python or sys.executable
    missing = [v for v in SCHEDULE_REQUIRED if not (env.get(v) or "").strip()]
    if missing:
        raise ReapError(f"{' and '.join(missing)} not declared: the hourly sweep would refuse "
                        "every run; declare it in the installing shell, then install again")
    declared = {v: env[v] for v in SCHEDULE_REQUIRED + SCHEDULE_OPTIONAL if env.get(v)}
    declared["PATH"] = ":".join(dict.fromkeys((os.path.dirname(python),) + SCHEDULE_PATH))
    log = os.path.join(env[SCRATCH_VAR], SCHEDULE_LOG)
    return {"Label": SCHEDULE_LABEL,
            "ProgramArguments": [python, "-B", os.path.join(REPO, ".claude", "tools", "reap.py"),
                                 "sweep"],
            "WorkingDirectory": REPO, "StartInterval": SCHEDULE_INTERVAL_S,
            "EnvironmentVariables": declared, "StandardOutPath": log, "StandardErrorPath": log}


def _launchctl(argv):
    return subprocess.run(argv, capture_output=True, text=True, timeout=30).returncode


def _agents_dir():
    return os.path.join(os.path.expanduser("~"), "Library", "LaunchAgents")


def schedule_install(env=None, agents_dir=None, uid=None, launchctl=_launchctl, python=None):
    """Write the agent's plist and (re)load it; returns the plist path. Fails loud if launchd
    refuses it."""
    import plistlib
    plist = schedule_plist(os.environ if env is None else env, python)
    agents_dir = agents_dir or _agents_dir()
    uid = os.getuid() if uid is None else uid
    path = os.path.join(agents_dir, SCHEDULE_LABEL + ".plist")
    os.makedirs(agents_dir, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=agents_dir, prefix=".reap-sweep-", delete=False) as fh:
        plistlib.dump(plist, fh)
        temporary = fh.name
    os.replace(temporary, path)
    # Not loaded yet is the usual case: bootout's refusal of an absent agent is not an error.
    launchctl(["launchctl", "bootout", f"gui/{uid}/{SCHEDULE_LABEL}"])
    code = launchctl(["launchctl", "bootstrap", f"gui/{uid}", path])
    if code:
        raise ReapError(f"launchctl bootstrap gui/{uid} {path} exited {code}: the hourly sweep is "
                        "written but not loaded")
    return path


def schedule_remove(agents_dir=None, uid=None, launchctl=_launchctl):
    """Unload the agent and delete its plist; an agent that was never installed is not an error."""
    agents_dir = agents_dir or _agents_dir()
    uid = os.getuid() if uid is None else uid
    launchctl(["launchctl", "bootout", f"gui/{uid}/{SCHEDULE_LABEL}"])
    path = os.path.join(agents_dir, SCHEDULE_LABEL + ".plist")
    if os.path.exists(path):
        os.remove(path)
    return path


def main(argv):
    if argv == ["schedule", "install"]:
        print(f"hourly sweep loaded from {schedule_install()}; log: "
              f"{os.path.join(os.environ[SCRATCH_VAR], SCHEDULE_LOG)}")
        return 0
    if argv == ["schedule", "remove"]:
        print(f"hourly sweep unloaded; removed {schedule_remove()}")
        return 0
    if argv == ["schedule", "show"]:
        import plistlib
        print(plistlib.dumps(schedule_plist(os.environ)).decode())
        return 0
    if len(argv) == 2 and argv[0] == "unit":
        return _print_report(reap_unit(argv[1]))
    if len(argv) == 2 and argv[0] == "lane":
        _check_id("lane", argv[1])
        if _owned_by(argv[1], _live_lanes(_registered_worktrees(REPO))):
            raise ReapError(f"lane {argv[1]!r} is (or is a suffix of) a lane with a registered "
                            "worktree; remove it first")
        return _print_report(reap_lane(argv[1]))
    if argv and argv[0] == "sweep":
        opts, kw = list(argv[1:]), {}
        while opts:
            flag = opts.pop(0)
            if flag == "--dry-run":
                kw["dry_run"] = True
            elif flag == "--trim-standing":
                kw["trim_standing"] = True
            else:
                print(__doc__, file=sys.stderr)
                return 2
        # Recovery must distinguish a new incomplete run from an older healthy summary.
        run_id = uuid.uuid4().hex
        print(f"HYLLA_SWEEP_START {run_id}", flush=True)
        code = _print_sweep(sweep(**kw))
        code = max(code, print_git_trash())
        code = max(code, print_library_orphans())
        code = max(code, sweep_devices(kw.get("dry_run", False)))
        code = max(code, print_derived_data(kw.get("dry_run", False)))
        try:
            print_fseventsd()
        except (ReapError, OSError, subprocess.TimeoutExpired) as e:
            print(f"WARN {e}")
            code = max(code, 1)
        print(f"HYLLA_SWEEP_END {run_id} {code}", flush=True)
        return code
    if argv and argv[0] == "clean-targets":
        kw = {}
        for flag in argv[1:]:
            if flag in ("--dry-run", "--standing"):
                kw[flag[2:].replace("-", "_")] = True
            else:
                print(__doc__, file=sys.stderr)
                return 2
        return _print_clean(clean_targets(**kw))
    if len(argv) == 3 and argv[:2] == ["live", "add"]:
        live_add(argv[2])
        print(f"live {argv[2]}")
        return 0
    if len(argv) == 3 and argv[:2] == ["live", "rm"]:
        live_rm(argv[2])
        print(f"finished {argv[2]}")
        return 0
    if argv == ["live", "ls"]:
        for unit in live_units(registry_path()):
            print(unit)
        return 0
    if argv == ["orphans"]:
        for kind, ident in list_orphans():
            print(f"{kind} {ident}")
        return 0
    if len(argv) >= 4 and argv[0] == "evidence" and len(argv) % 2 == 0 \
            and all(flag == "--card" for flag in argv[2::2]):
        print(f"evidence {evidence(argv[1], argv[3::2])} cited by {', '.join(argv[3::2])}")
        return 0
    if len(argv) == 2 and argv[0] == "evidence-done":
        print(f"card {argv[1]} marked done: {evidence_done(argv[1])}")
        return 0
    if argv == ["evidence-report"]:
        return _print_evidence(evidence_report())
    if argv == ["free"]:
        check_free([_root(None)])
        print("free space above the declared minimum")
        return 0
    if argv == ["where"]:
        for label, path in where():
            print(f"{label}: {path}")
        return 0
    if argv == ["root"]:
        print(scratch_root())
        return 0
    if argv[:1] == ["lease"] and (len(argv) == 2 or (len(argv) == 4 and argv[2] == "--owner-pid"
                                                     and argv[3].isdigit())):
        path = lease(argv[1], owner=int(argv[3]) if len(argv) == 4 else None)
        print(f"leased {path}")
        return 0
    if len(argv) in (1, 2) and argv[0] == "cargo-pin":
        print(f"wrote {write_cargo_pin(argv[1] if len(argv) == 2 else REPO)}")
        return 0
    if len(argv) == 2 and argv[0] == "set-session-root":
        print(f"session scratch root recorded: {set_session_root(argv[1])}")
        return 0
    if len(argv) == 2 and argv[0] == "init-root":
        print(f"initialised scratch root {init_root(argv[1])}")
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except ReapError as e:
        print(f"reap: {e}", file=sys.stderr)
        sys.exit(1)
