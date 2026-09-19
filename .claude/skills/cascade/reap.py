"""Reap build scratch the moment its lane or unit is finished, and refuse new lanes on a filling disk.

Scratch this owns, by EXACT name and nothing else:
    <tmp>/hylla-gate-lane-<lane>[-tauri]       a lane's cargo target dirs
    <tmp>/hylla-gate-mut-<unit>[-tauri]        a reviewer's cargo target dirs
    <tmp>/claude-<uid>/mut<N>-<unit>           a reviewer's `cp -c -R` repo copy

WHY EXACT NAMES: an in-use lane and trash look identical from here (HYLLA §11), so this deletes only
what a finished lane or unit provably owns. Reaping U1 compares the parsed id for equality, so U10,
U1b and `mut20-U1-base.log` never match. The standing dirs are excluded by name as well as by pattern,
so neither guard alone can reach them. Nothing outside /private/tmp is ever a candidate, symlinks are
refused rather than followed, and a missing dir is simply not reported.

WHY AN ENV VAR FOR THE DISK MINIMUM: every cascade knob a run declares is already a `CASCADE_*`
variable in the launching environment (`CASCADE_ROUTE`, `CASCADE_FABLE_SHARE`), which is read at the
moment of the check with no file to locate, parse, or let drift from the shell that launches lanes.
No value is compiled in: an absent declaration refuses and names the variable.

    python3 -B reap.py unit <unit_id>     delete one finished unit's reviewer scratch
    python3 -B reap.py lane <lane>        delete a removed lane's target dirs; refuses a live lane
    python3 -B reap.py orphans            print `lane <x>` / `unit <y>` lines, each a valid reap argv
    python3 -B reap.py free               check the declared free-space minimum
"""

import math
import os
import re
import shutil
import subprocess
import sys

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))

ALLOWED_ROOT = "/private/tmp"
TMP_ROOT = ALLOWED_ROOT
STANDING = frozenset({"hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile"})
LANE_PREFIX = "hylla-gate-lane-"
MUT_PREFIX = "hylla-gate-mut-"
TAURI = "-tauri"
WORKTREE_PREFIX = "cas-wt-"
MIN_FREE_VAR = "CASCADE_MIN_FREE_GIB"
_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$")
_MUT_COPY = re.compile(r"^mut(\d+)-(.+)$")


class ReapError(RuntimeError):
    pass


class DiskGuardError(ReapError):
    pass


def _check_id(kind, ident):
    # A trailing -tauri would make `<x>-tauri`'s main target dir the tauri dir of `<x>`.
    if not isinstance(ident, str) or not _ID.match(ident) or ident.endswith(TAURI):
        raise ReapError(f"{kind} id {ident!r} is not a safe, unambiguous name component")
    return ident


def _inside_allowed(path):
    real, allowed = os.path.realpath(path), os.path.realpath(ALLOWED_ROOT)
    return real == allowed or real.startswith(allowed + os.sep)


def _root(root):
    root = TMP_ROOT if root is None else root
    if not _inside_allowed(root):
        raise ReapError(f"scratch root {root!r} resolves outside {ALLOWED_ROOT}; refusing")
    return root


def _copies_dir(root, uid=None):
    return os.path.join(root, f"claude-{os.getuid() if uid is None else uid}")


def _matches(name):
    if name.startswith(LANE_PREFIX) or name.startswith(MUT_PREFIX):
        ident = name[len(LANE_PREFIX if name.startswith(LANE_PREFIX) else MUT_PREFIX):]
        ident = ident[: -len(TAURI)] if ident.endswith(TAURI) else ident
        return bool(_ID.match(ident)) and not ident.endswith(TAURI)
    m = _MUT_COPY.match(name)
    return bool(m and _ID.match(m.group(2)) and not m.group(2).endswith(TAURI))


def _refusal(path, container):
    """Why `path` must not be deleted, or None. Each guard stands alone, so a bug in one is not a hole."""
    name = os.path.basename(path)
    if not _inside_allowed(container) or os.path.islink(container):
        return f"container {container} is a symlink or outside {ALLOWED_ROOT}"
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


def _delete(path, container, report):
    if not os.path.lexists(path):
        return
    why = _refusal(path, container)
    if why:
        report["refused"].append((path, why))
        return
    shutil.rmtree(path)
    report["deleted"].append(path)


def _new_report():
    return {"deleted": [], "refused": []}


def _delete_exact(container, names, report):
    # Compared against the LISTED name: on case-insensitive APFS a joined `...-u1` path opens `...-U1`.
    wanted = set(names)
    try:
        listed = sorted(os.listdir(container))
    except FileNotFoundError:
        return
    for name in listed:
        if name in wanted:
            _delete(os.path.join(container, name), container, report)


def reap_lane(lane, root=None):
    """Delete `hylla-gate-lane-<lane>` and its `-tauri` twin. The caller proves the lane is gone."""
    _check_id("lane", lane)
    root = _root(root)
    report = _new_report()
    _delete_exact(root, (LANE_PREFIX + lane, LANE_PREFIX + lane + TAURI), report)
    return report


def reap_unit(unit_id, root=None, uid=None):
    """Delete one finished unit's reviewer target dirs and every `mut<N>-<unit_id>` copy."""
    _check_id("unit", unit_id)
    root = _root(root)
    report = _new_report()
    _delete_exact(root, (MUT_PREFIX + unit_id, MUT_PREFIX + unit_id + TAURI), report)
    copies = _copies_dir(root, uid)
    if os.path.isdir(copies):
        for name in sorted(os.listdir(copies)):
            m = _MUT_COPY.match(name)
            if m and m.group(2) == unit_id:
                _delete(os.path.join(copies, name), copies, report)
    return report


def _registered_worktrees(repo):
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True)
    if out.returncode:
        raise ReapError(f"git worktree list: {(out.stderr or out.stdout).strip()}")
    return [line.partition(" ")[2] for line in out.stdout.splitlines() if line.startswith("worktree ")]


def _live_lanes(worktrees):
    return {os.path.basename(p)[len(WORKTREE_PREFIX):] for p in worktrees
            if os.path.basename(p).startswith(WORKTREE_PREFIX)}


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


def list_orphans(repo=REPO, root=None, uid=None):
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
            if lane not in lanes:
                consider("lane", lane, path, root)
        elif name.startswith(MUT_PREFIX):
            unit = _strip_tauri(name[len(MUT_PREFIX):])
            if not _unit_live(unit, worktrees):
                consider("unit", unit, path, root)
    copies = _copies_dir(root, uid)
    if os.path.isdir(copies) and not os.path.islink(copies):
        for name in sorted(os.listdir(copies)):
            m = _MUT_COPY.match(name)
            if m and not _unit_live(m.group(2), worktrees):
                consider("unit", m.group(2), os.path.join(copies, name), copies)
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


def _du_bytes(path):
    r = subprocess.run(["du", "-sk", path], capture_output=True, text=True)
    try:
        return int(r.stdout.split()[0]) * 1024
    except (IndexError, ValueError):
        return -1


def largest_scratch(root=None, uid=None, top=15):
    """The biggest dirs directly under the scratch root and the reviewer-copy dir, largest first."""
    root = _root(root)
    cands = []
    for container in (root, _copies_dir(root, uid)):
        if not os.path.isdir(container) or os.path.islink(container):
            continue
        for name in os.listdir(container):
            p = os.path.join(container, name)
            if os.path.isdir(p) and not os.path.islink(p) and p != _copies_dir(root, uid):
                cands.append((_du_bytes(p), p))
    return sorted(cands, reverse=True)[:top]


def check_free(paths, env=None, root=None, uid=None, free=free_bytes):
    """Raise DiskGuardError, naming the largest scratch, when any path's volume is under the minimum."""
    need = min_free_bytes(env)
    short = [(p, f) for p in paths for f in [free(p)] if f < need]
    if not short:
        return
    lines = [f"  {p}: {f / 2**30:.1f} GiB free < {MIN_FREE_VAR}={need / 2**30:g}" for p, f in short]
    biggest = [f"  {b / 2**30:8.1f} GiB  {p}" for b, p in largest_scratch(root, uid)]
    raise DiskGuardError("disk guard: free space below the declared minimum; refusing a new lane\n"
                         + "\n".join(lines) + "\nlargest scratch dirs:\n"
                         + ("\n".join(biggest) or "  (none found)")
                         + "\nreap finished work: python3 -B reap.py orphans")


def _print_report(report):
    for p in report["deleted"]:
        print(f"deleted {p}")
    for p, why in report["refused"]:
        print(f"REFUSED {p}: {why}", file=sys.stderr)
    if not report["deleted"] and not report["refused"]:
        print("nothing to delete")
    return 1 if report["refused"] else 0


def main(argv):
    if len(argv) == 2 and argv[0] == "unit":
        return _print_report(reap_unit(argv[1]))
    if len(argv) == 2 and argv[0] == "lane":
        _check_id("lane", argv[1])
        if argv[1] in _live_lanes(_registered_worktrees(REPO)):
            raise ReapError(f"lane {argv[1]!r} still has a registered worktree; remove it first")
        return _print_report(reap_lane(argv[1]))
    if argv == ["orphans"]:
        for kind, ident in list_orphans():
            print(f"{kind} {ident}")
        return 0
    if argv == ["free"]:
        check_free([TMP_ROOT])
        print("free space above the declared minimum")
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except ReapError as e:
        print(f"reap: {e}", file=sys.stderr)
        sys.exit(1)
