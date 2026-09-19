"""reap.py against a THROWAWAY scratch root under /private/tmp and a throwaway repository.

The real scratch dirs are never candidates: every call passes the test root, and reap refuses any
root outside /private/tmp. The falsifier section re-runs cases with one guard knocked out and requires
them to go RED, so each guard is shown to be load-bearing on its own.
"""

import os
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

UID = 4242
# Spelled out, not read from reap.STANDING, so a falsifier emptying that set cannot empty the test.
STANDING = ("hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile")
checks = []


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001
        return None, e


def mk(*paths):
    for p in paths:
        os.makedirs(os.path.join(p, "debug", "deps"), exist_ok=True)
        with open(os.path.join(p, "debug", "deps", "x.rlib"), "w") as fh:
            fh.write("x" * 4096)


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout


def fresh_repo(tmp):
    repo = os.path.join(tmp, "proj")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@example.invalid")
    git(repo, "config", "user.name", "t")
    with open(os.path.join(repo, "a.txt"), "w") as fh:
        fh.write("a\n")
    git(repo, "add", "a.txt")
    git(repo, "commit", "-q", "-m", "seed")
    return repo


def unit_world(root):
    """Scratch for U1 plus look-alikes that must survive a reap of U1."""
    c = os.path.join(root, f"claude-{UID}")
    own = [os.path.join(root, "hylla-gate-mut-U1"), os.path.join(root, "hylla-gate-mut-U1-tauri"),
           os.path.join(c, "mut20-U1"), os.path.join(c, "mut3-U1")]
    keep = [os.path.join(root, n) for n in (
        "hylla-gate-mut-U10", "hylla-gate-mut-U1b", "hylla-gate-mut-U10-tauri",
        "hylla-gate","hylla-gate-tauri", "hylla-gate-mobile", "hylla-gate-lane-U1")]
    keep += [os.path.join(c, n) for n in ("mut20-U10", "mut20-U1b", "mut20-XU1", "mutx-U1",
                                          "mut20-U1-base")]
    mk(*own, *keep)
    log = os.path.join(c, "mut20-U1.log")
    with open(log, "w") as fh:
        fh.write("evidence\n")
    return own, keep + [log]


def run_cases(label):
    """Every behavioural case; returns {case: passed}. Used plain and under each falsifier."""
    res = {}
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
        own, keep = unit_world(root)
        rep = reap.reap_unit("U1", root=root, uid=UID)
        res["exact unit match: U1's scratch deleted"] = all(not os.path.exists(p) for p in own)
        res["exact unit match: U10/U1b/logs untouched"] = all(os.path.exists(p) for p in keep)
        res["reap_unit reports exactly what it deleted"] = sorted(rep["deleted"]) == sorted(own)
        res["standing dirs survive a unit reap"] = all(os.path.isdir(os.path.join(root, n))
                                                      for n in STANDING)
        res["a second reap is a no-op, not an error"] = reap.reap_unit(
            "U1", root=root, uid=UID) == {"deleted": [], "refused": []}

    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
        # APFS is case-insensitive: a joined path for u1 would OPEN U1's dir. Names are compared as
        # listed, so reaping u1 must leave U1 alone.
        own, keep = unit_world(root)
        rep = reap.reap_unit("u1", root=root, uid=UID)
        mk(os.path.join(root, "hylla-gate-lane-AB"))
        rep_l = reap.reap_lane("ab", root=root)
        res["case-variant ids never reach each other's dirs"] = (
            not rep["deleted"] and not rep_l["deleted"]
            and all(os.path.exists(p) for p in own + keep)
            and os.path.isdir(os.path.join(root, "hylla-gate-lane-AB")))

    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
        lane = [os.path.join(root, "hylla-gate-lane-ab"), os.path.join(root, "hylla-gate-lane-ab-tauri")]
        other = [os.path.join(root, n) for n in ("hylla-gate-lane-abc", "hylla-gate-lane-a",
                                                 "hylla-gate-lane", "hylla-gate-mut-ab")]
        mk(*lane, *other)
        rep = reap.reap_lane("ab", root=root)
        res["reap_lane deletes the lane and its tauri twin"] = (
            all(not os.path.exists(p) for p in lane) and sorted(rep["deleted"]) == sorted(lane))
        res["reap_lane leaves look-alike lanes"] = all(os.path.isdir(p) for p in other)

    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
        # A standing name handed straight to the deleter, with the pattern guard neutralised, must
        # still be refused: the standing exclusion stands on its own.
        mk(*(os.path.join(root, n) for n in STANDING))
        saved = reap._matches
        reap._matches = lambda name: True
        try:
            rep = reap._new_report()
            for n in STANDING:
                reap._delete(os.path.join(root, n), root, rep)
        finally:
            reap._matches = saved
        res["standing dirs refused even when the pattern guard accepts everything"] = (
            not rep["deleted"] and all(os.path.isdir(os.path.join(root, n)) for n in STANDING))

    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
        victim = os.path.join(root, "victim")
        mk(victim)
        os.symlink(victim, os.path.join(root, "hylla-gate-mut-S1"))
        c = os.path.join(root, f"claude-{UID}")
        os.makedirs(c)
        os.symlink(victim, os.path.join(c, "mut1-S1"))
        rep = reap.reap_unit("S1", root=root, uid=UID)
        res["symlinks are refused, reported, and their targets survive"] = (
            not rep["deleted"] and len(rep["refused"]) == 2
            and all(why == "symlink" for _, why in rep["refused"])
            and os.path.isfile(os.path.join(victim, "debug", "deps", "x.rlib")))

        real_c = os.path.join(root, "elsewhere")
        mk(os.path.join(real_c, "mut1-S2"))
        link_root = os.path.join(root, "linked")
        os.makedirs(link_root)
        os.symlink(real_c, os.path.join(link_root, f"claude-{UID}"))
        rep = reap.reap_unit("S2", root=link_root, uid=UID)
        res["a symlinked reviewer-copy dir is refused"] = (
            not rep["deleted"] and os.path.isdir(os.path.join(real_c, "mut1-S2")))

    for bad_root in ("/", "/Users", "/private/tmp/../../Users", "/private/tmpx", "/private"):
        _, err = attempt(lambda r=bad_root: reap.reap_unit("U1", root=r, uid=UID))
        res[f"root {bad_root} outside /private/tmp is refused"] = isinstance(err, reap.ReapError)
    for bad in ("", "..", ".", "a/b", "U1-tauri", "-x", "U 1"):
        _, err = attempt(lambda b=bad: reap.reap_unit(b, root="/private/tmp/nonexistent-reap", uid=UID))
        res[f"unit id {bad!r} is refused"] = isinstance(err, reap.ReapError)
    return res


baseline = run_cases("baseline")
for name, ok in baseline.items():
    check(name, ok)

# FALSIFIERS: knock out one guard, require the matching case to go RED.


def falsify(name, patch, restore, must_fail):
    patch()
    try:
        res = run_cases(name)
    except Exception as e:  # noqa: BLE001
        res = {"crashed": False, "exc": repr(e)}
    finally:
        restore()
    red = [k for k in must_fail if not res.get(k, False)]
    check(f"FALSIFIER {name} turns RED", red, f"still green: {must_fail}; res={res}")


saved_re = reap._MUT_COPY
saved_reap_unit = reap.reap_unit


def prefix_unit(unit_id, root=None, uid=None):
    """reap_unit with exact equality broken into a prefix match."""
    reap._check_id("unit", unit_id)
    root = reap._root(root)
    rep = reap._new_report()
    for name in sorted(os.listdir(root)):
        if name.startswith(reap.MUT_PREFIX + unit_id):
            reap._delete(os.path.join(root, name), root, rep)
    c = reap._copies_dir(root, uid)
    for name in sorted(os.listdir(c)) if os.path.isdir(c) else []:
        m = reap._MUT_COPY.match(name)
        if m and m.group(2).startswith(unit_id):
            reap._delete(os.path.join(c, name), c, rep)
    return rep


falsify("exact-id match -> prefix match",
        lambda: setattr(reap, "reap_unit", prefix_unit),
        lambda: setattr(reap, "reap_unit", saved_reap_unit),
        ["exact unit match: U10/U1b/logs untouched"])

saved_standing = reap.STANDING
falsify("standing-dir exclusion removed",
        lambda: setattr(reap, "STANDING", frozenset()),
        lambda: setattr(reap, "STANDING", saved_standing),
        ["standing dirs refused even when the pattern guard accepts everything"])

saved_allowed = reap.ALLOWED_ROOT
falsify("/private/tmp confinement removed",
        lambda: setattr(reap, "ALLOWED_ROOT", "/"),
        lambda: setattr(reap, "ALLOWED_ROOT", saved_allowed),
        ["root /Users outside /private/tmp is refused"])

saved_islink = os.path.islink
falsify("symlink refusal removed",
        lambda: setattr(reap.os.path, "islink", lambda p: False),
        lambda: setattr(reap.os.path, "islink", saved_islink),
        ["symlinks are refused, reported, and their targets survive"])

# ORPHANS: report only, every line a safe reap argv
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
    repo = fresh_repo(tmp)
    lanes = os.path.join(tmp, "lanes")
    git(repo, "worktree", "add", "-q", "-b", "cas/u7-live", os.path.join(lanes, "cas-wt-u7-live"))
    c = os.path.join(root, f"claude-{UID}")
    names = ["hylla-gate-lane-u7-live", "hylla-gate-lane-u7-live-tauri", "hylla-gate-lane-gone",
             "hylla-gate-lane-gone-tauri", "hylla-gate-mut-U7", "hylla-gate-mut-U70",
             "hylla-gate-mut-U9-tauri", "hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile",
             "hylla-gate-lane", "hylla-gate-oneoff-proof"]
    mk(*(os.path.join(root, n) for n in names), os.path.join(c, "mut4-U7"), os.path.join(c, "mut4-U5"))
    os.symlink(os.path.join(root, "hylla-gate"), os.path.join(root, "hylla-gate-lane-sneaky"))
    before = sorted(os.listdir(root)) + sorted(os.listdir(c))
    orphans = reap.list_orphans(repo, root=root, uid=UID)
    after = sorted(os.listdir(root)) + sorted(os.listdir(c))
    check("list_orphans deletes nothing", before == after, str(after))
    check("list_orphans reports exactly the dead lanes and units",
          orphans == [("lane", "gone"), ("unit", "U5"), ("unit", "U70"), ("unit", "U9")], str(orphans))
    check("a live lane's dirs and its unit (U7 via lane u7-live) are not orphans",
          ("lane", "u7-live") not in orphans and ("unit", "U7") not in orphans, str(orphans))
    ok = True
    for kind, ident in orphans:
        rep = (reap.reap_lane(ident, root=root) if kind == "lane"
               else reap.reap_unit(ident, root=root, uid=UID))
        ok = ok and rep["deleted"] and not rep["refused"]
    check("every reported orphan reaps cleanly", ok, str(orphans))
    check("after reaping every orphan the standing and live dirs remain",
          all(os.path.isdir(os.path.join(root, n)) for n in
              ("hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile", "hylla-gate-lane-u7-live",
               "hylla-gate-mut-U7", "hylla-gate-oneoff-proof"))
          and os.path.isdir(os.path.join(c, "mut4-U7")), str(sorted(os.listdir(root))))
    git(repo, "worktree", "remove", "--force", os.path.join(lanes, "cas-wt-u7-live"))

# DISK GUARD
_, err = attempt(lambda: reap.min_free_bytes({}))
check("absent declaration refuses and names the variable",
      isinstance(err, reap.DiskGuardError) and reap.MIN_FREE_VAR in str(err), repr(err))
for bad in ("", "  ", "lots", "-1", "nan", "inf"):
    _, err = attempt(lambda b=bad: reap.min_free_bytes({reap.MIN_FREE_VAR: b}))
    check(f"declaration {bad!r} is refused", isinstance(err, reap.DiskGuardError), repr(err))
check("declared GiB converts to bytes", reap.min_free_bytes({reap.MIN_FREE_VAR: "1.5"}) == 3 * 2**29)
with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="reap-test-") as root:
    mk(os.path.join(root, "hylla-gate-lane-fat"))
    _, err = attempt(lambda: reap.check_free([root], env={reap.MIN_FREE_VAR: "10"}, root=root,
                                             uid=UID, free=lambda p: 9 * 2**30))
    check("below the minimum refuses and lists the largest scratch dir",
          isinstance(err, reap.DiskGuardError) and "hylla-gate-lane-fat" in str(err), repr(err))
    _, err = attempt(lambda: reap.check_free([root], env={reap.MIN_FREE_VAR: "10"}, root=root,
                                             uid=UID, free=lambda p: 10 * 2**30))
    check("at the minimum passes", err is None, repr(err))
    check("free_bytes reads the real volume", reap.free_bytes(root) > 0)

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
