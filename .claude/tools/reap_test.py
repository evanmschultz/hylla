"""reap.py against a THROWAWAY declared scratch root and a throwaway repository.

The real scratch dirs are never candidates: CASCADE_SCRATCH_ROOT is declared as the test box (and
initialised with its marker), every call passes a root inside it, and reap refuses any root outside
the declared one. init-root is only ever run on dirs inside the box; real paths reach only the
read-only `init_refusal`. The falsifier
section re-runs cases with one guard knocked out and requires them to go RED, so each guard is shown
to be load-bearing on its own.
"""

import atexit
import contextlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402
import worktrees  # noqa: E402

# Lane worktree and branch names are DERIVED, never respelled: the tools' own constants decide them.
WT, BR = reap.WORKTREE_PREFIX, worktrees.BRANCH_PREFIX

# Every scratch root below lives in BOX, and reap refuses any root or delete outside it.
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="reap-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = BOX
for _v in (reap.SESSION_ROOT_VAR, reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)
reap.init_root(BOX)

UID = 4242

# `reap_lane` / `reap_unit` now take their OWN lsof snapshot, and the real one costs ~0.7s a call.
# The default here is a valid listing that holds nothing under any test root; the tests that are
# ABOUT the in-use refusal pass their own, so the stub can never hide the behaviour it speeds up.
NOTHING_HELD = "p1\nf0\nn/dev/null\n"
REAL_LSOF_SNAPSHOT = reap.lsof_snapshot
reap.lsof_snapshot = lambda: NOTHING_HELD


@contextlib.contextmanager
def session_marker(text):
    """`<BOX>/.hylla-session-scratch-root` holding `text` for the block, removed after."""
    path = os.path.join(BOX, reap.SESSION_MARKER)
    with open(path, "w") as fh:
        fh.write(text)
    try:
        yield path
    finally:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(path)


@contextlib.contextmanager
def declared(var, value):
    """`var` set to `value` (None = unset) for the block, restored after."""
    saved = os.environ.get(var)
    if value is None:
        os.environ.pop(var, None)
    else:
        os.environ[var] = value
    try:
        yield
    finally:
        if saved is None:
            os.environ.pop(var, None)
        else:
            os.environ[var] = saved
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


# reap_lane asks a repository which lanes are live. The cases hand it this throwaway one: the
# repository the suite runs in is not the test's to own, and git cannot run in every checkout (act).
_LANE_REPO_TMP = tempfile.mkdtemp(dir="/private/tmp", prefix="reap-test-repo-")
atexit.register(shutil.rmtree, _LANE_REPO_TMP, True)
LANE_REPO = fresh_repo(_LANE_REPO_TMP)

check("REPO is the working tree holding reap.py, which holds the workspace manifest",
      os.path.isfile(os.path.join(reap.REPO, "Cargo.toml"))
      and os.path.samefile(os.path.join(reap.REPO, ".claude", "tools", "reap.py"), reap.__file__),
      reap.REPO)


def mutation_build_dirs():
    name = "hylla-gate-lane-mutfence-mutants"
    dirs, why = reap.lane_build_dirs("mutfence", LANE_REPO, root=BOX)
    check("mutation dirs: unowned -mutants target is enumerated and eligible",
          why is None and name in dict(dirs) and dict(dirs)[name] is None, repr((dirs, why)))
    sibling = os.path.join(_LANE_REPO_TMP, WT + "mutfence-mutants")
    git(LANE_REPO, "worktree", "add", "--detach", sibling, "HEAD")
    try:
        dirs, why = reap.lane_build_dirs("mutfence", LANE_REPO, root=BOX)
        reason = dict(dirs).get(name)
        check("mutation dirs: registered sibling job owns the colliding -mutants target",
              why is None and reason is not None and "registered lane" in reason,
              repr((dirs, why)))
        check("mutation dirs: sibling collision does not keep the parent's baseline",
              "hylla-gate-lane-mutfence" in dict(dirs)
              and dict(dirs)["hylla-gate-lane-mutfence"] is None, repr(dirs))
    finally:
        git(LANE_REPO, "worktree", "remove", sibling)


mutation_build_dirs()


def unit_world(root):
    """Scratch for U1 plus look-alikes that must survive a reap of U1."""
    c = root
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
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        own, keep = unit_world(root)
        rep = reap.reap_unit("U1", root=root)
        res["exact unit match: U1's scratch deleted"] = all(not os.path.exists(p) for p in own)
        res["exact unit match: U10/U1b/logs untouched"] = all(os.path.exists(p) for p in keep)
        res["reap_unit reports exactly what it deleted"] = sorted(rep["deleted"]) == sorted(own)
        res["standing dirs survive a unit reap"] = all(os.path.isdir(os.path.join(root, n))
                                                      for n in STANDING)
        res["a second reap is a no-op, not an error"] = reap.reap_unit(
            "U1", root=root) == {"deleted": [], "refused": []}

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        # APFS is case-insensitive: a joined path for u1 would OPEN U1's dir. Names are compared as
        # listed, so reaping u1 must leave U1 alone.
        own, keep = unit_world(root)
        rep = reap.reap_unit("u1", root=root)
        mk(os.path.join(root, "hylla-gate-lane-AB"))
        rep_l = reap.reap_lane("ab", root=root, repo=LANE_REPO)
        res["case-variant ids never reach each other's dirs"] = (
            not rep["deleted"] and not rep_l["deleted"]
            and all(os.path.exists(p) for p in own + keep)
            and os.path.isdir(os.path.join(root, "hylla-gate-lane-AB")))

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        lane = [os.path.join(root, "hylla-gate-lane-ab"), os.path.join(root, "hylla-gate-lane-ab-tauri")]
        other = [os.path.join(root, n) for n in ("hylla-gate-lane-abc", "hylla-gate-lane-a",
                                                 "hylla-gate-lane", "hylla-gate-mut-ab")]
        mk(*lane, *other)
        rep = reap.reap_lane("ab", root=root, repo=LANE_REPO)
        res["reap_lane deletes the lane and its tauri twin"] = (
            all(not os.path.exists(p) for p in lane) and sorted(rep["deleted"]) == sorted(lane))
        res["reap_lane leaves look-alike lanes"] = all(os.path.isdir(p) for p in other)

    # THE WORKTREE BEING GONE IS NOT THE SAME QUESTION AS THE TARGET DIR BEING FREE.
    # `hylla-gate-lane-dev-phone-tauri` outlived its worktree holding the developer's running Dev
    # app; `sweep` refuses such a dir, and this path must refuse it on the same three grounds.
    for label, snap, want_deleted in (
            ("a process holds a path inside it", None, False),
            ("the lsof snapshot is unusable", "", False),
            ("nothing holds it", NOTHING_HELD, True)):
        with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
            lane = os.path.join(root, "hylla-gate-lane-ab")
            twin = lane + "-tauri"
            mk(lane, twin)
            held_snap = (f"p1\nf3\nn{os.path.realpath(lane)}/deps/libsql.rlib\n"
                         if snap is None else snap)
            rep = reap.reap_lane("ab", root=root, repo=LANE_REPO, lsof=lambda s=held_snap: s)
            gone = not os.path.exists(lane)
            res[f"reap_lane: {label} -> {'deletes' if want_deleted else 'refuses'}"] = (
                gone == want_deleted
                and (want_deleted or any(p == lane for p, _ in rep["refused"])))
        # The twin is judged on its OWN holders, never on the lane's.
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        lane = os.path.join(root, "hylla-gate-lane-ab")
        twin = lane + "-tauri"
        mk(lane, twin)
        rep = reap.reap_lane("ab", root=root, repo=LANE_REPO,
                             lsof=lambda: f"p1\nftxt\nn{os.path.realpath(twin)}/app/Hylla\n")
        # THE REFUSING FUNCTION MAY NOT DEFAULT TO NOT REFUSING. A caller that supplies no in-use
        # evidence has proved nothing about the dir, so the deleter must fail to run at all rather
        # than treat silence as "free".
        blind = reap._new_report()
        blind_lane = os.path.join(root, "hylla-gate-lane-blind")
        mk(blind_lane)
        _, blind_err = attempt(lambda: reap._delete(blind_lane, root, blind))
        res["a delete given no in-use evidence cannot proceed"] = (
            os.path.isdir(blind_lane)
            and (isinstance(blind_err, TypeError)
                 or any(p == blind_lane for p, _ in blind["refused"])))
        res["an unresolved root makes in-use undecidable, and undecidable refuses"] = (
            reap._in_use(blind_lane, reap._new_report(), None, set()) is True)

        res["reap_lane: a held twin is kept while the free lane goes"] = (
            not os.path.exists(lane) and os.path.isdir(twin)
            and rep["deleted"] == [lane] and [p for p, _ in rep["refused"]] == [twin])

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        # A standing name handed straight to the deleter, with the pattern guard neutralised, must
        # still be refused: the standing exclusion stands on its own.
        mk(*(os.path.join(root, n) for n in STANDING))
        saved = reap._matches
        reap._matches = lambda name: True
        try:
            rep = reap._new_report()
            for n in STANDING:
                reap._delete(os.path.join(root, n), root, rep, os.path.realpath(root), set())
        finally:
            reap._matches = saved
        res["standing dirs refused even when the pattern guard accepts everything"] = (
            not rep["deleted"] and all(os.path.isdir(os.path.join(root, n)) for n in STANDING))

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
        victim = os.path.join(root, "victim")
        mk(victim)
        os.symlink(victim, os.path.join(root, "hylla-gate-mut-S1"))
        os.symlink(victim, os.path.join(root, "mut1-S1"))
        rep = reap.reap_unit("S1", root=root)
        res["symlinks are refused, reported, and their targets survive"] = (
            not rep["deleted"] and len(rep["refused"]) == 2
            and all(why == "symlink" for _, why in rep["refused"])
            and os.path.isfile(os.path.join(victim, "debug", "deps", "x.rlib")))

    for label, bad_root in (("/", "/"), ("/Users", "/Users"), ("box/../..", BOX + "/../.."),
                            ("box-sibling", BOX + "x"), ("box parent", os.path.dirname(BOX))):
        _, err = attempt(lambda r=bad_root: reap.reap_unit("U1", root=r))
        # The confinement refusal is excluded, so this still falsifies the declared-root guard alone.
        res[f"root {label} outside the declared scratch root is refused"] = (
            isinstance(err, reap.ReapError) and not isinstance(err, reap.ConfinementError))
    for bad in ("", "..", ".", "a/b", "U1-tauri", "-x", "U 1"):
        _, err = attempt(lambda b=bad: reap.reap_unit(b, root=os.path.join(BOX, "nonexistent-reap")))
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


def prefix_unit(unit_id, root=None):
    """reap_unit with exact equality broken into a prefix match."""
    reap._check_id("unit", unit_id)
    root = reap._root(root)
    rep = reap._new_report()
    for name in sorted(os.listdir(root)):
        m = reap._MUT_COPY.match(name)
        if name.startswith(reap.MUT_PREFIX + unit_id) or (m and m.group(2).startswith(unit_id)):
            reap._delete(os.path.join(root, name), root, rep, os.path.realpath(root), set())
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

saved_allowed = reap._allowed_root
falsify("declared-root confinement removed",
        lambda: setattr(reap, "_allowed_root", lambda: "/"),
        lambda: setattr(reap, "_allowed_root", saved_allowed),
        ["root /Users outside the declared scratch root is refused",
         "root box parent outside the declared scratch root is refused"])

saved_islink = os.path.islink
falsify("symlink refusal removed",
        lambda: setattr(reap.os.path, "islink", lambda p: False),
        lambda: setattr(reap.os.path, "islink", saved_islink),
        ["symlinks are refused, reported, and their targets survive"])

# ORPHANS: report only, every line a safe reap argv
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
    repo = fresh_repo(tmp)
    lanes = os.path.join(tmp, "lanes")
    git(repo, "worktree", "add", "-q", "-b", BR + "u7-live", os.path.join(lanes, WT + "u7-live"))
    c = root
    names = ["hylla-gate-lane-u7-live", "hylla-gate-lane-u7-live-tauri", "hylla-gate-lane-gone",
             "hylla-gate-lane-gone-tauri", "hylla-gate-mut-U7", "hylla-gate-mut-U70",
             "hylla-gate-mut-U9-tauri", "hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile",
             "hylla-gate-lane", "hylla-gate-oneoff-proof"]
    mk(*(os.path.join(root, n) for n in names), os.path.join(c, "mut4-U7"), os.path.join(c, "mut4-U5"))
    os.symlink(os.path.join(root, "hylla-gate"), os.path.join(root, "hylla-gate-lane-sneaky"))
    before = sorted(os.listdir(root))
    orphans = reap.list_orphans(repo, root=root)
    after = sorted(os.listdir(root))
    check("list_orphans deletes nothing", before == after, str(after))
    check("list_orphans reports exactly the dead lanes and units",
          orphans == [("lane", "gone"), ("unit", "U5"), ("unit", "U70"), ("unit", "U9")], str(orphans))
    check("a live lane's dirs and its unit (U7 via lane u7-live) are not orphans",
          ("lane", "u7-live") not in orphans and ("unit", "U7") not in orphans, str(orphans))
    ok = True
    for kind, ident in orphans:
        rep = (reap.reap_lane(ident, root=root, repo=repo) if kind == "lane"
               else reap.reap_unit(ident, root=root))
        ok = ok and rep["deleted"] and not rep["refused"]
    check("every reported orphan reaps cleanly", ok, str(orphans))
    mk(os.path.join(root, "hylla-gate-lane-u7-live-mobile"))
    check("a live lane's suffixed dir (u7-live-mobile) is not misread as lane 'u7-live-mobile'",
          not any(i.startswith("u7-live") for _, i in reap.list_orphans(repo, root=root)),
          str(reap.list_orphans(repo, root=root)))
    check("after reaping every orphan the standing and live dirs remain",
          all(os.path.isdir(os.path.join(root, n)) for n in
              ("hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile", "hylla-gate-lane-u7-live",
               "hylla-gate-mut-U7", "hylla-gate-oneoff-proof"))
          and os.path.isdir(os.path.join(c, "mut4-U7")), str(sorted(os.listdir(root))))
    git(repo, "worktree", "remove", "--force", os.path.join(lanes, WT + "u7-live"))

# DISK GUARD
_, err = attempt(lambda: reap.min_free_bytes({}))
check("absent declaration refuses and names the variable",
      isinstance(err, reap.DiskGuardError) and reap.MIN_FREE_VAR in str(err), repr(err))
for bad in ("", "  ", "lots", "-1", "nan", "inf"):
    _, err = attempt(lambda b=bad: reap.min_free_bytes({reap.MIN_FREE_VAR: b}))
    check(f"declaration {bad!r} is refused", isinstance(err, reap.DiskGuardError), repr(err))
check("declared GiB converts to bytes", reap.min_free_bytes({reap.MIN_FREE_VAR: "1.5"}) == 3 * 2**29)
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
    mk(os.path.join(root, "hylla-gate-lane-fat"))
    _, err = attempt(lambda: reap.check_free([root], env={reap.MIN_FREE_VAR: "10"}, root=root,
                                             free=lambda p: 9 * 2**30))
    check("below the minimum refuses and lists the largest scratch dir",
          isinstance(err, reap.DiskGuardError) and "hylla-gate-lane-fat" in str(err), repr(err))
    _, err = attempt(lambda: reap.check_free([root], env={reap.MIN_FREE_VAR: "10"}, root=root,
                                             free=lambda p: 10 * 2**30))
    check("at the minimum passes", err is None, repr(err))
    check("free_bytes reads the real volume", reap.free_bytes(root) > 0)

# SWEEP: injected root, repo, registry, clock and lsof listing; the real /private/tmp is never swept.
CUR = "11111111-2222-3333-4444-555555555555"
OLD = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
NEW = "99999999-8888-7777-6666-555555555555"
NOW = time.time()


def age(path, hours):
    """Backdate every mtime under `path` so the top-two-levels probe sees it `hours` old."""
    t = NOW - hours * 3600
    if os.path.isdir(path) and not os.path.islink(path):
        for d, subdirs, files in os.walk(path, topdown=False):
            for n in files + subdirs:
                os.utime(os.path.join(d, n), (t, t), follow_symlinks=False)
    os.utime(path, (t, t), follow_symlinks=False)


def age_recently(path):
    """Set every mtime under `path` to one hour ago — freshly touched, but never future."""
    t = NOW - 3600
    if os.path.isdir(path) and not os.path.islink(path):
        for d, subdirs, files in os.walk(path, topdown=False):
            for n in files + subdirs:
                os.utime(os.path.join(d, n), (t, t), follow_symlinks=False)
    os.utime(path, (t, t), follow_symlinks=False)


def listing(*paths):
    return lambda: "p4242\n" + "".join(f"fcwd\nn{p}\n" for p in paths)


def lsof_render(path):
    """How `lsof -Fn` prints a path: control characters become escapes, so it never equals the path."""
    return path.replace("\n", "\\n").replace("\t", "\\t")


# Names lsof cannot print verbatim, or whose printed form an escape could produce.
UNSAFE = ("hylla-nl\nname", "hylla-tab\tname", "hylla-back\\slash", "hylla-caret^Aname", "hylla-é")


def session_root_of(root):
    """The session-scratch root a sweep world uses: inside the box, beside the scratch root's dirs."""
    return os.path.join(root, "session-root")


def sweep_world(root, outside):
    """Returns (repo, registry, {label: path}). Everything is 48h old unless a case says otherwise."""
    repo = fresh_repo(outside)
    git(repo, "worktree", "add", "-q", "-b", BR + "qr-phone",
        os.path.join(outside, "lanes", WT + "qr-phone"))
    # A lane checked out before the prefix rename. Its build is live; reading it as unowned deletes
    # a running lane's target dir, so the rename must only ever ADD owners.
    git(repo, "worktree", "add", "-q", "-b", BR + "legacy-pfx",
        os.path.join(outside, "lanes", "cas-" + WT + "legacy-pfx"))
    c = os.path.join(session_root_of(root), f"claude-{UID}")
    proj = os.path.join(c, "-Users-x-proj")
    p = {n: os.path.join(root, n) for n in (
        "hylla-gate-lane-qr-phone-mobile", "hylla-gate-lane-qr-phone-tauri", "hylla-gate-lane-qr-phone",
        "hylla-gate-lane-gone-mobile", "hylla-gate-lane-gone-anything", "hylla-gate-lane-gone",
        "hylla-gate-lane-legacy-pfx",
        "hylla-gate-mut-LIVE1-mobile", "hylla-gate-mut-DEAD-tauri", "hylla-gate-mut-FRESH",
        "hylla-gate-mut-HELD", "hylla-scratch-fresh", "hylla-busy", "cas-old-target",
        "bage-gate-lane-a", "other-dir", "cas-clean-esc", *UNSAFE, *STANDING,
        "mut1-LIVE1", "mut2-DEAD", "mut3-FRESH", "mut6-ESC\ty")}
    # Reviewer copies from before the declared root, still under the session root's claude-<uid>/.
    p.update({n: os.path.join(c, n) for n in ("mut8-LEGACYDEAD", "mut9-LIVE1")})
    p.update({n: os.path.join(proj, n) for n in (CUR, OLD, NEW)})
    mk(*p.values())
    for s in STANDING:
        for sub in ("debug/incremental", "release/incremental", "llvm-cov-target", "doc"):
            mk(os.path.join(p[s], sub))
    for n, where in (("mut1-LIVE1.log", root), ("mut2-DEAD.clippy.log", root), ("hylla-file.log", root)):
        p[n] = os.path.join(where, n)
        with open(p[n], "w") as fh:
            fh.write("log\n")
    p["hylla-evil"] = os.path.join(root, "hylla-evil")
    p["hylla-gate-lane-evil"] = os.path.join(root, "hylla-gate-lane-evil")
    os.symlink(outside, p["hylla-evil"])
    os.symlink(outside, p["hylla-gate-lane-evil"])
    for path in p.values():
        age(path, 48)
    age(c, 48)
    age(proj, 48)
    for fresh in ("hylla-gate-mut-FRESH", "hylla-scratch-fresh", "mut3-FRESH", NEW,
                  "hylla-gate-lane-gone-anything"):
        age(p[fresh], 0)
    registry = os.path.join(outside, "live.json")
    reap.live_add("LIVE1", registry)
    return repo, registry, p


def run_sweep(root, repo, registry, p, **kw):
    kw.setdefault("env", {reap.IDLE_VAR: "6", "CLAUDE_SESSION_ID": CUR})
    kw.setdefault("lsof", listing(
        os.path.join(p["hylla-busy"], "debug"),
        os.path.join(p["hylla-gate-mut-HELD"], "debug", "deps", "x.rlib"),
        lsof_render(os.path.join(p["hylla-nl\nname"], "debug")),
        lsof_render(os.path.join(p["mut6-ESC\ty"], "debug")),
        os.path.join(p["cas-clean-esc"], "debug", "f\\x01g")))
    sroot = kw.pop("session_root", session_root_of(root))
    with declared(reap.SESSION_ROOT_VAR, sroot):
        return reap.sweep(root=root, repo=repo, uid=UID, now=NOW, registry=registry, **kw)


REAPED = ("hylla-gate-lane-gone-mobile", "hylla-gate-lane-gone", "hylla-gate-lane-gone-anything",
          "hylla-gate-mut-DEAD-tauri", "mut2-DEAD", "mut2-DEAD.clippy.log", "cas-old-target",
          "bage-gate-lane-a", "mut8-LEGACYDEAD")
KEPT = ("hylla-gate-lane-qr-phone-mobile", "hylla-gate-lane-qr-phone-tauri", "hylla-gate-lane-qr-phone",
        "hylla-gate-lane-legacy-pfx", "hylla-gate-mut-LIVE1-mobile", "mut1-LIVE1", "mut1-LIVE1.log",
        "mut9-LIVE1",
        "hylla-gate-mut-FRESH", "mut3-FRESH", "hylla-scratch-fresh", "hylla-busy", "hylla-gate-mut-HELD",
        CUR, OLD, NEW, "other-dir", "hylla-file.log", "cas-clean-esc", "mut6-ESC\ty", *UNSAFE, *STANDING)


def run_sweep_cases():
    res = {}
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        repo, registry, p = sweep_world(root, outside)
        plan = run_sweep(root, repo, registry, p, dry_run=True)
        res["dry run deletes nothing"] = all(os.path.lexists(x) for x in p.values())
        rep = run_sweep(root, repo, registry, p)
        gone = {x for x, _, _ in rep["deleted"]}
        res["dry run plans exactly what the real sweep deletes"] = (
            {x for x, _, _ in plan["deleted"]} == gone)
        res["idle suffixed lane dirs of an unregistered lane are reaped"] = all(
            not os.path.lexists(p[n]) for n in ("hylla-gate-lane-gone-mobile", "hylla-gate-lane-gone"))
        # THE MEASURED DEFECT: ten dirs whose worktrees had just gone survived a sweep because a
        # fresh mtime outranked a settled ownership answer, and 36 GiB came off by hand.
        res["a FRESH lane dir no registered lane owns is reaped: ownership decides, not the timer"] = (
            not os.path.lexists(p["hylla-gate-lane-gone-anything"])
            and any(x == p["hylla-gate-lane-gone-anything"] and reap.IDLE_VAR not in why
                    for x, _, why in rep["deleted"]))
        # And the direction that must never move: a lane a worktree still claims is refused, whether
        # its dir was touched a second ago or never — including under the pre-DL-355 prefix.
        res["a lane dir a registered worktree owns is refused however fresh"] = (
            os.path.isdir(p["hylla-gate-lane-qr-phone"])
            and any(x == p["hylla-gate-lane-qr-phone"] and "owned by a registered" in why
                    for x, why in rep["kept"]))
        res["a lane checked out under the legacy cas-wt- prefix still owns its target dir"] = (
            os.path.isdir(p["hylla-gate-lane-legacy-pfx"])
            and any(x == p["hylla-gate-lane-legacy-pfx"] and "owned by a registered" in why
                    for x, why in rep["kept"]))
        res["a path lsof cannot print verbatim is kept as undecidable, held or not"] = all(
            os.path.isdir(p[n]) and any(x == p[n] and "lsof" in why for x, why in rep["kept"])
            for n in (*UNSAFE, "mut6-ESC\ty"))
        res["an escaped lsof line below a clean dir still holds that dir"] = (
            os.path.isdir(p["cas-clean-esc"]))
        res["a registered lane's suffixed dirs (qr-phone-mobile) are kept"] = all(
            os.path.isdir(p[n]) for n in ("hylla-gate-lane-qr-phone-mobile",
                                          "hylla-gate-lane-qr-phone-tauri", "hylla-gate-lane-qr-phone"))
        res["a live-registry unit's scratch is kept though idle"] = all(
            os.path.lexists(p[n]) for n in ("hylla-gate-mut-LIVE1-mobile", "mut1-LIVE1", "mut1-LIVE1.log"))
        res["an idle unregistered unit's dirs and files are reaped"] = all(
            not os.path.lexists(p[n]) for n in ("hylla-gate-mut-DEAD-tauri", "mut2-DEAD",
                                                "mut2-DEAD.clippy.log"))
        res["recently touched scratch is kept"] = all(
            os.path.isdir(p[n]) for n in ("hylla-gate-mut-FRESH", "mut3-FRESH", "hylla-scratch-fresh", NEW))
        res["a dir holding a process cwd is kept"] = os.path.isdir(p["hylla-busy"])
        res["a dir holding an open file is kept"] = os.path.isdir(p["hylla-gate-mut-HELD"])
        res["idle hylla-/cas-/bage-gate- dirs are reaped"] = all(
            not os.path.lexists(p[n]) for n in ("cas-old-target", "bage-gate-lane-a"))
        res["the current session is kept"] = os.path.isdir(p[CUR])
        # A running session holds nothing open in its scratch between tool calls and may write
        # nothing for days, so an idle dir of another session may be a live one.
        res["a live session that wrote nothing lately keeps its dir, and the sweep says why"] = (
            os.path.isdir(p[OLD])
            and any(x == p[OLD] and "reported only" in why for x, why in rep["kept"]))
        sized = run_sweep(root, repo, registry, p, dry_run=True, du=lambda _path: 3 * 1024 ** 3)
        res["a session dir's line says its size, so a large one shows"] = any(
            x == p[OLD] and "3.00 GiB" in why for x, why in sized["kept"])
        unsized = run_sweep(root, repo, registry, p, dry_run=True, du=lambda _path: -1)
        res["a size that could not be read says so, never a size"] = any(
            x == p[OLD] and "size unknown" in why and "GiB" not in why for x, why in unsized["kept"])
        asked, real_du = [], reap._du_bytes

        def spying_du(path, timeout=None):
            asked.append((path, timeout))
            return 0
        reap._du_bytes = spying_du
        try:
            run_sweep(root, repo, registry, p, dry_run=True)
        finally:
            reap._du_bytes = real_du
        # A hung `du` on a session dir would hold an hourly sweep for ever.
        res["a session dir's size is read under a bound"] = (
            (p[OLD], reap.UNKNOWN_DU_TIMEOUT_S) in asked and (p[OLD], None) not in asked)
        res["names outside every pattern, and files at the root, are untouched"] = (
            os.path.isdir(p["other-dir"]) and os.path.isfile(p["hylla-file.log"]))
        res["symlinks are refused and their outside targets survive"] = (
            os.path.islink(p["hylla-evil"]) and os.path.islink(p["hylla-gate-lane-evil"])
            and os.path.isfile(os.path.join(outside, "live.json"))
            and all(why.startswith("symlink") for x, why in rep["kept"]
                    if x in (p["hylla-evil"], p["hylla-gate-lane-evil"])))
        res["exactly the finished set is deleted"] = gone == {p[n] for n in REAPED}
        res["every kept candidate is reported with a reason"] = all(
            any(x == p[n] and why for x, why in rep["kept"]) for n in KEPT
            if n not in ("other-dir", "hylla-file.log"))
        res["standing dirs and their caches survive a sweep without --trim-standing"] = all(
            os.path.isdir(os.path.join(p[s], sub)) for s in STANDING
            for sub in ("debug/incremental", "llvm-cov-target", "doc", "debug/deps"))

        run_sweep(root, repo, registry, p, trim_standing=True, lsof=listing(
            os.path.join(p["hylla-gate-mobile"], "debug", "deps", "x.rlib")))
        free_std = [s for s in STANDING if s != "hylla-gate-mobile"]
        res["--trim-standing deletes only the named cache subtrees"] = all(
            os.path.isdir(os.path.join(p[s], "debug", "deps"))
            and not any(os.path.lexists(os.path.join(p[s], sub)) for sub in
                        ("debug/incremental", "release/incremental", "llvm-cov-target", "doc"))
            for s in free_std)
        res["--trim-standing never trims a standing dir a process holds"] = os.path.isdir(
            os.path.join(p["hylla-gate-mobile"], "debug", "incremental"))
        res["standing dirs themselves are never deleted"] = all(os.path.isdir(p[s]) for s in STANDING)

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        repo, registry, p = sweep_world(root, outside)
        before = sorted(os.listdir(root))
        for label, fake in (("None", lambda: None), ("empty", lambda: ""),
                            ("no process record", lambda: "n/private/tmp/x\n")):
            rep = run_sweep(root, repo, registry, p, lsof=fake)
            res[f"lsof failure ({label}) keeps everything and says so"] = (
                not rep["deleted"] and sorted(os.listdir(root)) == before
                and any("lsof" in n for n in rep["notes"]))
        rep = run_sweep(root, repo, registry, p, trim_standing=True, lsof=lambda: None)
        res["--trim-standing with lsof failed trims nothing"] = (
            not rep["deleted"] and all(
                os.path.isdir(os.path.join(p[s], sub)) for s in STANDING
                for sub in ("debug/incremental", "release/incremental", "llvm-cov-target", "doc"))
            and any("lsof" in n for n in rep["notes"]))
        rep = run_sweep(root, repo, registry, p, session_root=None, dry_run=True)
        planned = {x for x, _, _ in rep["deleted"]}
        res["an undeclared session root sweeps no session dir or legacy copy, and says so"] = (
            p[OLD] not in planned and p["mut8-LEGACYDEAD"] not in planned
            and p["cas-old-target"] in planned
            and any(reap.SESSION_ROOT_VAR in n for n in rep["notes"]))
        _, err = attempt(lambda: run_sweep(root, repo, registry, p, session_root=outside))
        res["a session root outside the box refuses before deleting anything"] = (
            isinstance(err, reap.ReapError) and sorted(os.listdir(root)) == before)
        with declared(reap.SESSION_ROOT_VAR, session_root_of(root)):
            _, err = attempt(lambda: reap.sweep(
                root=root, repo=repo, uid=UID, now=NOW, registry=registry, lsof=listing("/nowhere"),
                env={reap.IDLE_VAR: "6"}, session_scratch=os.path.join(root, "other-dir")))
        res["a session scratch dir outside the declared session root is refused"] = (
            isinstance(err, reap.ReapError) and not isinstance(err, reap.ConfinementError)
            and sorted(os.listdir(root)) == before)
        # THE DECLARATION THAT SURVIVES A NEW SHELL: the marker file, with no variable set.
        with session_marker(session_root_of(root) + "\n"):
            rep = run_sweep(root, repo, registry, p, session_root=None, dry_run=True)
        planned = {x for x, _, _ in rep["deleted"]}
        res["a session-root marker file sweeps session scratch with no variable declared"] = (
            p["mut8-LEGACYDEAD"] in planned and p[OLD] not in planned and p[CUR] not in planned
            and p[NEW] not in planned)
        with session_marker(session_root_of(root) + "\n"), \
                declared(reap.SESSION_ROOT_VAR, os.path.join(root, "other-dir")):
            res["the variable outranks the marker file"] = (
                reap.session_root() == os.path.realpath(os.path.join(root, "other-dir")))
        for bad, label in ((" \n", "empty"), ("relative/dir", "relative"),
                           (os.path.join(BOX, "no-such-session-root"), "missing")):
            with session_marker(bad):
                _, err = attempt(lambda: run_sweep(root, repo, registry, p, session_root=None))
            res[f"a {label} session-root marker refuses, deleting nothing"] = (
                isinstance(err, reap.ReapError) and sorted(os.listdir(root)) == before)
        # A marker that is a SYMLINK is a declaration that cannot be honoured, so it refuses on the
        # same ground as an empty one. Reading it as absent would silently skip the session arm.
        link = os.path.join(BOX, reap.SESSION_MARKER)
        os.symlink(session_root_of(root), link)
        try:
            _, err = attempt(lambda: run_sweep(root, repo, registry, p, session_root=None))
            res["a symlinked session-root marker refuses, deleting nothing"] = (
                isinstance(err, reap.ReapError) and sorted(os.listdir(root)) == before)
        finally:
            os.unlink(link)
        _, err = attempt(lambda: reap.set_session_root(BOX))
        res["set-session-root refuses the scratch root itself"] = (
            isinstance(err, reap.ReapError)
            and not os.path.exists(os.path.join(BOX, reap.SESSION_MARKER)))
        with declared(reap.SESSION_ROOT_VAR, None):
            try:
                written = reap.set_session_root(session_root_of(root))
                res["set-session-root records the path and session_root reads it back"] = (
                    written == os.path.realpath(session_root_of(root))
                    and reap.session_root() == written)
                res["where reports the recorded session scratch"] = (
                    written in dict(reap.where())["session scratch"])
            finally:
                with contextlib.suppress(FileNotFoundError):
                    os.unlink(os.path.join(BOX, reap.SESSION_MARKER))

        with declared(reap.SCRATCH_VAR, None):
            _, err = attempt(lambda: run_sweep(root, repo, registry, p))
        res[f"an undeclared {reap.SCRATCH_VAR} refuses, naming it, deleting nothing"] = (
            isinstance(err, reap.ReapError) and reap.SCRATCH_VAR in str(err)
            and sorted(os.listdir(root)) == before)
        for bad in ("relative/dir", os.path.join(BOX, "no-such-root"), "/"):
            with declared(reap.SCRATCH_VAR, bad):
                _, err = attempt(lambda: run_sweep(root, repo, registry, p))
            res[f"{reap.SCRATCH_VAR}={bad!r} refuses, deleting nothing"] = (
                isinstance(err, reap.ReapError) and not isinstance(err, reap.ConfinementError)
                and sorted(os.listdir(root)) == before)
        for flag in ("1", "yes", "true"):
            with declared(reap.REQUIRE_MOUNT_VAR, flag):
                _, err = attempt(lambda: run_sweep(root, repo, registry, p))
            res[f"{reap.REQUIRE_MOUNT_VAR}={flag} on an unmounted root refuses, naming it"] = (
                isinstance(err, reap.ReapError) and reap.REQUIRE_MOUNT_VAR in str(err)
                and sorted(os.listdir(root)) == before)
        # POSITIVE CONTROL: the same root passes the mount check once it reads as a mount point.
        saved_ismount = reap.os.path.ismount
        reap.os.path.ismount = lambda path: os.path.realpath(path) == os.path.realpath(BOX)
        try:
            with declared(reap.REQUIRE_MOUNT_VAR, "1"):
                _, err = attempt(lambda: run_sweep(root, repo, registry, p, dry_run=True))
        finally:
            reap.os.path.ismount = saved_ismount
        res["a declared root that is a mount point passes the required mount check"] = err is None
        rep = run_sweep(root, repo, registry, p, env={reap.IDLE_VAR: "6"})
        res["with no session id every session dir stays, reported the same way"] = (
            all(os.path.isdir(p[s]) for s in (CUR, OLD, NEW))
            and any(x == p[OLD] and "reported only" in why for x, why in rep["kept"])
            and not any("session undetermined" in n for n in rep["notes"]))
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        repo, registry, p = sweep_world(root, outside)
        rep = run_sweep(root, os.path.join(outside, "not-a-repo"), registry, p)
        res["a failed git worktree list keeps every lane dir"] = (
            os.path.isdir(p["hylla-gate-lane-gone"]) and os.path.isdir(p["hylla-gate-lane-gone-mobile"])
            and any("lane liveness" in n for n in rep["notes"]))
        before = sorted(os.listdir(root))
        for env in ({}, {reap.IDLE_VAR: ""}, {reap.IDLE_VAR: "soon"}, {reap.IDLE_VAR: "-1"},
                    {reap.IDLE_VAR: "nan"}):
            _, err = attempt(lambda e=env: run_sweep(root, repo, registry, p, env=e))
            res[f"idle declaration {env} refuses, naming {reap.IDLE_VAR}"] = (
                isinstance(err, reap.ReapError) and reap.IDLE_VAR in str(err)
                and sorted(os.listdir(root)) == before)
        with open(registry, "w") as fh:
            fh.write("{not json")
        _, err = attempt(lambda: run_sweep(root, repo, registry, p))
        res["an unreadable live registry refuses and deletes nothing"] = (
            isinstance(err, reap.ReapError) and sorted(os.listdir(root)) == before)
    return res


for name, ok in run_sweep_cases().items():
    check(f"sweep: {name}", ok)


def falsify_sweep(name, patch, restore, must_fail):
    patch()
    try:
        res = run_sweep_cases()
    except Exception as e:  # noqa: BLE001
        res = {"exc": repr(e)}
    finally:
        restore()
    red = [k for k in must_fail if not res.get(k, False)]
    check(f"FALSIFIER {name} turns RED", red, f"still green: {must_fail}; res={res}")


saved_held, saved_newest, saved_owned = reap._held_paths, reap._newest_mtime, reap._owned_by
falsify_sweep("lsof in-use check ignored",
              lambda: setattr(reap, "_held_paths", lambda t, r: set()),
              lambda: setattr(reap, "_held_paths", saved_held),
              ["a dir holding a process cwd is kept", "a dir holding an open file is kept",
               "lsof failure (None) keeps everything and says so",
               "--trim-standing with lsof failed trims nothing"])
falsify_sweep("idle clock ignored",
              lambda: setattr(reap, "_newest_mtime", lambda p: 0.0),
              lambda: setattr(reap, "_newest_mtime", saved_newest),
              ["recently touched scratch is kept"])
falsify_sweep("prefix ownership ignored (exact-name classifier)",
              lambda: setattr(reap, "_owned_by", lambda i, o: i.lower() in {x.lower() for x in o}),
              lambda: setattr(reap, "_owned_by", saved_owned),
              ["a registered lane's suffixed dirs (qr-phone-mobile) are kept",
               "a live-registry unit's scratch is kept though idle"])
saved_standing2 = reap.STANDING
falsify_sweep("standing-dir exclusion removed",
              lambda: setattr(reap, "STANDING", frozenset()),
              lambda: setattr(reap, "STANDING", saved_standing2),
              ["standing dirs and their caches survive a sweep without --trim-standing"])
saved_undecidable = getattr(reap, "_lsof_undecidable", None)
falsify_sweep("lsof-escape undecidability ignored",
              lambda: setattr(reap, "_lsof_undecidable", lambda path, root: False),
              lambda: setattr(reap, "_lsof_undecidable", saved_undecidable),
              ["a path lsof cannot print verbatim is kept as undecidable, held or not"])


# RACE (B2): a lane registered between the worktree listing and the deletions.
def lock_is_free(repo):
    """True when the worktrees lock can be taken right now by another open file description."""
    path = os.path.join(reap._common_dir(repo), reap.WORKTREES_LOCK)
    with open(path, "a") as fh:
        try:
            reap.fcntl.flock(fh, reap.fcntl.LOCK_EX | reap.fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        reap.fcntl.flock(fh, reap.fcntl.LOCK_UN)
        return True


def run_race_cases():
    res = {}
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        repo = fresh_repo(outside)
        old_lane = os.path.join(root, "hylla-gate-lane-gone")
        mk(old_lane)
        age(old_lane, 48)
        new_lane = os.path.join(root, "hylla-gate-lane-newlane")
        seen = {}
        real_list, real_remove = reap._registered_worktrees, reap._remove

        # A RAW `git worktree add` — the one route that does not take the lock the sweep holds, and
        # therefore the only way a lane can appear after the listing. It runs ONCE; the re-check
        # before the delete is what has to see it.
        def listing_then_register(r):
            out = real_list(r)
            if "lock free during listing" not in seen:
                seen["lock free during listing"] = lock_is_free(repo)
                git(repo, "worktree", "add", "-q", "-b", BR + "newlane",
                    os.path.join(outside, "lanes", WT + "newlane"))
                os.makedirs(os.path.join(new_lane, "debug"))
                return out
            return real_list(r)

        def watched_remove(path):
            if os.path.basename(path).startswith(reap.LANE_PREFIX):
                seen.setdefault("lock free at lane deletion", []).append(lock_is_free(repo))
            return real_remove(path)

        reap._registered_worktrees, reap._remove = listing_then_register, watched_remove
        try:
            rep = reap.sweep(root=root, repo=repo, uid=UID, now=NOW, env={reap.IDLE_VAR: "6"},
                             registry=os.path.join(outside, "l.json"), lsof=listing("/nowhere"))
        finally:
            reap._registered_worktrees, reap._remove = real_list, real_remove
        res["a lane registered mid-sweep keeps its target dir: the re-check sees it"] = (
            os.path.isdir(new_lane)
            and any(p == new_lane and "between the listing and the delete" in w
                    for p, w in rep["kept"]))
        res["an unregistered lane dir is still reaped"] = (
            not os.path.lexists(old_lane) and any(x == old_lane for x, _, _ in rep["deleted"]))
        res[f"{reap.WORKTREES_LOCK} is held from the listing"] = (
            seen.get("lock free during listing") is False)
        res[f"{reap.WORKTREES_LOCK} is held through every lane deletion"] = (
            seen.get("lock free at lane deletion") and not any(seen["lock free at lane deletion"]))
        res[f"{reap.WORKTREES_LOCK} is released after the sweep"] = lock_is_free(repo)

    # THE REFUSAL HALF of the re-check that REPLACED the idle window. The accept half above proves
    # it sees a lane registered late; this proves that when it cannot ANSWER, the dir survives —
    # undecidable keeps, and the reason reaches the report instead of a silent delete.
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        repo = fresh_repo(outside)
        orphan = os.path.join(root, "hylla-gate-lane-gone")
        mk(orphan)
        age(orphan, 48)
        real_list = reap._registered_worktrees
        calls = []

        def listing_then_break(r):
            calls.append(r)
            if len(calls) == 1:
                return real_list(r)
            raise reap.ReapError("git worktree list: fatal: not a git repository")

        reap._registered_worktrees = listing_then_break
        try:
            rep = reap.sweep(root=root, repo=repo, uid=UID, now=NOW, env={reap.IDLE_VAR: "6"},
                             registry=os.path.join(outside, "l.json"), lsof=listing("/nowhere"))
        finally:
            reap._registered_worktrees = real_list
        res["a failed ownership re-check keeps the lane dir"] = os.path.isdir(orphan)
        res["the failed re-check is reported, not silent"] = any(
            "ownership re-check failed" in n and "gone" in n for n in rep["notes"])
    return res


for name, ok in run_race_cases().items():
    check(f"sweep race: {name}", ok)

# DELETE FAILURES (N1): a failure is recorded, the sweep continues, and the CLI exits non-zero.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo = fresh_repo(outside)
    stuck, ok_dir = os.path.join(root, "cas-a-ro"), os.path.join(root, "cas-b-ok")
    mk(stuck, ok_dir)
    for d in (stuck, ok_dir):
        age(d, 48)
    ro = os.path.join(stuck, "debug", "deps")
    os.chmod(ro, 0o500)
    err, rep = None, None
    try:
        rep = reap.sweep(root=root, repo=repo, uid=UID, now=NOW, env={reap.IDLE_VAR: "6"},
                         registry=os.path.join(outside, "l.json"), lsof=listing("/nowhere"))
    except Exception as e:  # noqa: BLE001
        err = e
    finally:
        os.chmod(ro, 0o700)
    check("a delete error does not abort the sweep", err is None, repr(err))
    check("the sweep continues past a failed delete", not os.path.lexists(ok_dir), str(rep))
    check("the failed delete is recorded with its error",
          rep and any(x == stuck and e for x, e in rep.get("failed", [])), str(rep))
    if rep:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = reap._print_sweep(rep)
        out = buf.getvalue()
        check("the CLI prints each deletion and each failure, and exits non-zero",
              code != 0 and f"deleted {ok_dir}" in out and "FAILED" in out and stuck in out, out)

# REAL LSOF: the escape hazard is live, and the sweep keeps what real lsof cannot name verbatim.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    root = os.path.realpath(root)
    repo = fresh_repo(outside)
    busy, nl, idle = (os.path.join(root, n) for n in ("hylla-rl-busy", "hylla-rl-nl\nheld", "hylla-rl-idle"))
    mk(busy, nl, idle)
    for d in (busy, nl, idle):
        age(d, 48)
    procs = [subprocess.Popen(["sleep", "120"], cwd=os.path.join(d, "debug")) for d in (busy, nl)]
    try:
        time.sleep(1)
        snap = REAL_LSOF_SNAPSHOT()
        held = reap._held_paths(snap, root) if snap else None
        check("real lsof: snapshot taken and sees the busy dir's cwd", held and busy in held,
              "lsof unavailable" if snap is None else "busy not seen")
        check("real lsof: the newline dir's cwd is listed escaped, so it never matches (the hazard)",
              held is not None and nl not in held and lsof_render(nl) in snap, "")
        rep = reap.sweep(root=root, repo=repo, uid=UID, env={reap.IDLE_VAR: "6"},
                         lsof=REAL_LSOF_SNAPSHOT,
                         registry=os.path.join(outside, "l.json"))
    finally:
        for pr in procs:
            pr.kill()
            pr.wait()
    check("real lsof: the held newline dir is kept", os.path.isdir(nl), str(rep["deleted"]))
    check("real lsof: the busy dir is kept", os.path.isdir(busy), str(rep["deleted"]))
    check("real lsof: the idle dir is deleted (the sweep still reaps)", not os.path.lexists(idle),
          str(rep["kept"]))

# CONFINEMENT: no test can reach the real scratch root, whatever root it forgets to pass.
def run_confine_cases():
    res = {}
    absent = os.path.join(os.path.dirname(BOX), f"reap-confine-probe-{os.getpid()}-absent")
    _, err = attempt(lambda: reap._remove(absent))
    res["_remove outside the box refuses before touching the path"] = isinstance(
        err, reap.ConfinementError)
    _, err = attempt(lambda: reap.reap_lane(f"confine-probe-{os.getpid()}", root=None))
    res["reap_lane on the default (real) root refuses"] = isinstance(err, reap.ConfinementError)
    return res


for name, ok in run_confine_cases().items():
    check(f"confine: {name}", ok)
with tempfile.TemporaryDirectory() as outside:
    removed, real_remove = [], reap._remove
    reap._remove = lambda p: removed.append(p)
    try:
        _, err = attempt(lambda: reap.sweep(root=None, repo=fresh_repo(outside), uid=UID,
                                            env={reap.IDLE_VAR: "0"}, lsof=listing("/nowhere"),
                                            registry=os.path.join(outside, "l.json")))
    finally:
        reap._remove = real_remove
    check("confine: a sweep of the default (real) root refuses before listing or deleting anything",
          isinstance(err, reap.ConfinementError) and removed == [], f"{err!r} {removed}")
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
    outside_box = os.path.join(os.path.dirname(BOX), "reap-confine-probe-elsewhere")
    _, err = attempt(lambda: reap.reap_unit("U1", root=root))
    check("confine: a root inside the box is accepted", err is None, repr(err))
    saved_box = os.environ.pop(reap.CONFINE_VAR)
    try:
        _, err = attempt(lambda: reap._confine(outside_box))
    finally:
        os.environ[reap.CONFINE_VAR] = saved_box
    check("confine: with no declared box the guard is a no-op", err is None, repr(err))
    _, err = attempt(lambda: reap._confine(BOX))
    check("confine: the box itself is not inside the box", isinstance(err, reap.ConfinementError),
          repr(err))

saved_confine = reap._confine
reap._confine = lambda path: None
try:
    confine_res = run_confine_cases()
finally:
    reap._confine = saved_confine
check("FALSIFIER confinement removed turns RED",
      not any(confine_res.values()), str(confine_res))

# DECLARED ROOTS AND `where`
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
    real = os.path.realpath(root)
    reap.init_root(root)
    rows = dict(reap.where({reap.SCRATCH_VAR: root}))
    check("where: every scratch path sits under the declared root",
          rows["scratch root"] == real
          and rows["lane target dirs"].startswith(os.path.join(real, "hylla-gate-lane-"))
          and rows["reviewer target dirs"].startswith(os.path.join(real, "hylla-gate-mut-"))
          and rows["reviewer copies"] == os.path.join(real, "mut<N>-<unit>")
          and all(os.path.join(real, s) in rows["standing gate dirs"] for s in STANDING)
          and reap.SESSION_ROOT_VAR in rows["session scratch"], str(rows))
    rows = dict(reap.where({reap.SCRATCH_VAR: root, reap.SESSION_ROOT_VAR: root}))
    check("where: a declared session root names claude-<uid>/<project>/<session> under it",
          rows["session scratch"].startswith(os.path.join(real, f"claude-{os.getuid()}")), str(rows))
    _, err = attempt(lambda: reap.where({}))
    check("where: an undeclared scratch root refuses, naming the variable",
          isinstance(err, reap.ReapError) and reap.SCRATCH_VAR in str(err), repr(err))
    _, err = attempt(lambda: reap.scratch_root({reap.SCRATCH_VAR: "/dev",
                                                 reap.REQUIRE_MOUNT_VAR: "1"}))
    check("a real mount point (/dev) passes the required mount check, then refuses for no marker",
          isinstance(err, reap.ReapError) and reap.MARKER in str(err)
          and "mounted volume" not in str(err), repr(err))
    _, err = attempt(lambda: reap.scratch_root({reap.SCRATCH_VAR: root, reap.REQUIRE_MOUNT_VAR: "1"}))
    check("a plain dir fails the required mount check", isinstance(err, reap.ReapError), repr(err))
    buf = io.StringIO()
    with declared(reap.SCRATCH_VAR, root), contextlib.redirect_stdout(buf):
        code = reap.main(["where"])
    check("where: the CLI prints the resolved scratch root",
          code == 0 and f"scratch root: {real}" in buf.getvalue(), buf.getvalue())

    buf = io.StringIO()
    with declared(reap.SCRATCH_VAR, root), contextlib.redirect_stdout(buf):
        code = reap.main(["root"])
    check("root: the CLI prints the marker-verified root", code == 0 and buf.getvalue() == real + "\n",
          buf.getvalue())


# ROOT MARKER: a mis-declared root (a projects dir) must never be swept, and only init-root makes a root.
def projects_dir(parent):
    """A dir laid out like ~/Developer/hylla: real repositories and notes under sweepable prefixes."""
    dev = os.path.join(parent, "dev-projects")
    os.makedirs(dev)
    repo = os.path.join(dev, "hylla-planning")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "main")
    with open(os.path.join(repo, "PLAN.md"), "w") as fh:
        fh.write("plan\n")
    mk(os.path.join(dev, "hylla-notes"), os.path.join(dev, "cas-tools"), os.path.join(dev, "bage-gate-x"))
    for n in os.listdir(dev):
        age(os.path.join(dev, n), 48)
    return dev


def run_marker_cases():
    res = {}
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        dev = projects_dir(root)
        before = sorted(os.listdir(dev))
        repo = fresh_repo(outside)
        reg = os.path.join(outside, "l.json")

        def swept(dry):
            with declared(reap.SCRATCH_VAR, dev):
                return attempt(lambda: reap.sweep(root=None, repo=repo, uid=UID, now=NOW, registry=reg,
                                                  env={reap.IDLE_VAR: "6"}, lsof=listing("/nowhere"),
                                                  dry_run=dry))

        for dry in (True, False):
            rep, err = swept(dry)
            res[f"a projects dir declared as the root is refused (dry_run={dry}), nothing deleted"] = (
                isinstance(err, reap.ReapError) and reap.MARKER in str(err)
                and sorted(os.listdir(dev)) == before
                and os.path.isfile(os.path.join(dev, "hylla-planning", "PLAN.md")))
        with declared(reap.SCRATCH_VAR, dev):
            _, err_u = attempt(lambda: reap.reap_unit("U1"))
            _, err_w = attempt(lambda: reap.where())
        res["reap_unit and where refuse an unmarked declared root"] = (
            isinstance(err_u, reap.ReapError) and isinstance(err_w, reap.ReapError))
        _, err = attempt(lambda: reap.init_root(dev))
        res["init-root refuses the projects dir, naming a foreign child, writing no marker"] = (
            isinstance(err, reap.ReapError) and "hylla-planning" in str(err)
            and not os.path.lexists(os.path.join(dev, reap.MARKER)))

        shutil.copy(os.path.join(BOX, reap.MARKER), os.path.join(dev, reap.MARKER))
        rep, err = swept(False)
        res["a marker copied in from another root refuses, nothing deleted"] = (
            isinstance(err, reap.ReapError) and "names" in str(err) and sorted(os.listdir(dev)) ==
            sorted(before + [reap.MARKER]))
        os.unlink(os.path.join(dev, reap.MARKER))
        with open(os.path.join(outside, "m"), "w") as fh:
            fh.write(os.path.realpath(dev) + "\n")
        os.symlink(os.path.join(outside, "m"), os.path.join(dev, reap.MARKER))
        rep, err = swept(False)
        res["a symlinked marker, even naming the right path, refuses"] = (
            isinstance(err, reap.ReapError) and sorted(os.listdir(dev)) == sorted(before + [reap.MARKER]))
        os.unlink(os.path.join(dev, reap.MARKER))

        moved_from = os.path.join(root, "was-root")
        os.makedirs(moved_from)
        reap.init_root(moved_from)
        os.rename(moved_from, os.path.join(root, "now-root"))
        with declared(reap.SCRATCH_VAR, os.path.join(root, "now-root")):
            _, err = attempt(lambda: reap.scratch_root())
        res["a root moved with its marker refuses at its new path"] = (
            isinstance(err, reap.ReapError) and "names" in str(err))

        stale = os.path.join(root, "stale")
        os.makedirs(stale)
        reap.init_root(stale)
        foreign = os.path.join(root, "foreign")
        os.makedirs(foreign)
        shutil.copy(os.path.join(stale, reap.MARKER), os.path.join(foreign, reap.MARKER))
        _, err = attempt(lambda: reap.init_root(foreign))
        res["init-root refuses over a foreign marker"] = (
            isinstance(err, reap.ReapError) and "names" in str(err))

        # Marker removed after the sweep started: every delete re-checks it, so nothing goes.
        live = os.path.join(root, "live-root")
        os.makedirs(live)
        reap.init_root(live)
        victims = [os.path.join(live, n) for n in ("hylla-old", "cas-old", "hylla-gate-mut-DEAD")]
        mk(*victims)
        for v in victims:
            age(v, 48)

        def lsof_then_unmark():
            os.unlink(os.path.join(live, reap.MARKER))
            return "p1\nfcwd\nn/nowhere\n"

        with declared(reap.SCRATCH_VAR, live):
            rep, err = attempt(lambda: reap.sweep(root=None, repo=repo, uid=UID, now=NOW, registry=reg,
                                                  env={reap.IDLE_VAR: "6"}, lsof=lsof_then_unmark))
        res["a marker removed mid-sweep keeps every candidate, naming the marker"] = (
            err is None and rep["deleted"] == [] and all(os.path.isdir(v) for v in victims)
            and all(any(x == v and reap.MARKER in why for x, why in rep["kept"]) for v in victims))
        # POSITIVE CONTROL: the same victims under a valid marker are swept. Written by hand, because
        # init-root rightly refuses a dir already holding general hylla-*/cas-* names.
        with open(os.path.join(live, reap.MARKER), "w") as fh:
            fh.write(os.path.realpath(live) + "\n")
        with declared(reap.SCRATCH_VAR, live):
            rep, err = attempt(lambda: reap.sweep(root=None, repo=repo, uid=UID, now=NOW, registry=reg,
                                                  env={reap.IDLE_VAR: "6"}, lsof=listing("/nowhere")))
        res["control: under a valid marker the same idle scratch is swept"] = (
            err is None and not any(os.path.lexists(v) for v in victims))
    return res


for name, ok in run_marker_cases().items():
    check(f"marker: {name}", ok)

saved_marker = reap._marker_refusal
reap._marker_refusal = lambda real: None
try:
    marker_res = run_marker_cases()
except Exception as e:  # noqa: BLE001
    marker_res = {"exc": repr(e)}
finally:
    reap._marker_refusal = saved_marker
check("FALSIFIER marker check removed turns the projects-dir case RED",
      not marker_res.get("a projects dir declared as the root is refused (dry_run=False), nothing deleted"),
      str(marker_res))

# INIT-ROOT REFUSALS. Real paths are only ever passed to init_refusal, which reads and never writes.
for label, path in (("/", "/"), ("/Users", "/Users"), ("/Volumes", "/Volumes"),
                    ("case-variant /users", "/users"), ("$HOME", os.path.expanduser("~")),
                    ("an ancestor of $HOME", os.path.dirname(os.path.expanduser("~"))),
                    ("the repository", reap.REPO), ("an ancestor of the repository", os.path.dirname(reap.REPO)),
                    ("a dir inside the repository", os.path.join(reap.REPO, ".claude")),
                    ("a relative path", "scratch"), ("a missing dir", os.path.join(BOX, "no-such-dir"))):
    check(f"init-root refuses {label}", reap.init_refusal(path) is not None, path)
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root:
    home = os.path.join(root, "h", "u")
    proj = os.path.join(root, "r", "proj")
    os.makedirs(home)
    os.makedirs(os.path.join(proj, ".git"))
    gitfile = os.path.join(root, "worktree-like")
    os.makedirs(gitfile)
    with open(os.path.join(gitfile, ".git"), "w") as fh:
        fh.write("gitdir: /elsewhere\n")
    for label, path, kw, why in (
            ("an injected $HOME", home, {"home": home}, "$HOME"),
            ("an ancestor of an injected $HOME", os.path.dirname(home), {"home": home}, "$HOME"),
            ("an injected repository", proj, {"repo": proj}, "repository"),
            ("an ancestor of an injected repository", os.path.dirname(proj), {"repo": proj}, "repository"),
            ("a dir inside an injected repository", os.path.join(proj, ".git"), {"repo": proj},
             "repository"),
            ("a dir holding a .git file", gitfile, {}, ".git")):
        _, err = attempt(lambda p=path, k=kw: reap.init_root(p, **k))
        check(f"init-root refuses {label}, for that reason, writing no marker",
              isinstance(err, reap.ReapError) and why in str(err)
              and not os.path.lexists(os.path.join(path, reap.MARKER)), repr(err))
    # The real layout: a bare root holding refs/ and objects/, with the checkout as a linked worktree
    # inside it. The checkout alone does not cover the bare root's own dirs.
    bare = os.path.join(root, "anc", "bare")
    subprocess.run(["git", "clone", "-q", "--bare", fresh_repo(os.path.join(root, "seed")), bare],
                   check=True, capture_output=True)
    wt = os.path.join(bare, "main")
    git(bare, "worktree", "add", "-q", wt, "main")
    sibling = os.path.join(bare, "lanes")
    os.makedirs(os.path.join(bare, "refs", "tags"), exist_ok=True)
    os.makedirs(sibling)

    def bare_cases():
        out = {}
        # The bare root and its ancestors are also the checkout's ancestors, so either reason serves.
        for label, path, reason in (
                ("refs/tags in the bare git dir", os.path.join(bare, "refs", "tags"), "git dir"),
                ("the bare git dir", bare, ""),
                ("an ancestor of the bare git dir", os.path.dirname(bare), ""),
                ("an empty sibling of the worktree inside the bare root", sibling, "git dir")):
            why = reap.init_refusal(path, repo=wt, home=home)
            out[label] = why is not None and reason in why and not os.path.lexists(
                os.path.join(path, reap.MARKER))
        return out

    for label, ok in bare_cases().items():
        check(f"init-root refuses {label} from a linked worktree", ok)
    nogit = os.path.join(root, "nogit")
    os.makedirs(nogit)
    target = os.path.join(root, "free")
    os.makedirs(target)
    check("init-root with an unresolvable git dir still refuses the checkout and accepts elsewhere",
          reap.init_refusal(target, repo=nogit, home=home) is None
          and "repository" in (reap.init_refusal(nogit, repo=nogit, home=home) or ""))
    saved_common = reap._common_dir

    def _unresolved(_repo):
        raise reap.ReapError("knocked out")

    reap._common_dir = _unresolved
    try:
        knocked = bare_cases()
    finally:
        reap._common_dir = saved_common
    check("FALSIFIER git-dir check removed turns the refs/tags case RED",
          not knocked["refs/tags in the bare git dir"], str(knocked))
    scratchy =os.path.join(root, "scratchy")
    mk(*(os.path.join(scratchy, n) for n in ("hylla-gate", "hylla-gate-lane-x", "hylla-gate-mut-U1-tauri",
                                              "mut3-U1")))
    with open(os.path.join(scratchy, ".DS_Store"), "w") as fh:
        fh.write("")
    got, err = attempt(lambda: reap.init_root(scratchy))
    with open(os.path.join(scratchy, reap.MARKER)) as fh:
        content = fh.read()
    check("init-root accepts a dir holding only scratch names and volume metadata, recording its path",
          err is None and got == os.path.realpath(scratchy)
          and content == os.path.realpath(scratchy) + "\n", repr(err))
    check("init-root is idempotent on its own marker", attempt(lambda: reap.init_root(scratchy))[1] is None)
    with declared(reap.SCRATCH_VAR, scratchy):
        check("an initialised root resolves", reap.scratch_root() == os.path.realpath(scratchy))
    mixed = os.path.join(root, "mixed")
    mk(os.path.join(mixed, "hylla-gate"), os.path.join(mixed, "hylla-scratch"))
    _, err = attempt(lambda: reap.init_root(mixed))
    check("init-root refuses a dir with one child a sweep would take but init does not own",
          isinstance(err, reap.ReapError) and "hylla-scratch" in str(err), repr(err))
    empty = os.path.join(root, "empty")
    os.makedirs(empty)
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap.main(["init-root", empty])
    check("the init-root CLI initialises an empty dir",
          code == 0 and os.path.isfile(os.path.join(empty, reap.MARKER)), buf.getvalue())

# LIVE REGISTRY
with tempfile.TemporaryDirectory() as tmp:
    reg = os.path.join(tmp, "live.json")
    check("an absent registry reads as no live units", reap.live_units(reg) == [])
    reap.live_add("U1", reg)
    reap.live_add("U2", reg)
    reap.live_add("U1", reg)
    check("live add records each unit once", reap.live_units(reg) == ["U1", "U2"], reap.live_units(reg))
    reap.live_rm("U1", reg)
    check("live rm removes the unit", reap.live_units(reg) == ["U2"], reap.live_units(reg))
    _, err = attempt(lambda: reap.live_rm("U9", reg))
    check("live rm of an unregistered unit refuses", isinstance(err, reap.ReapError), repr(err))
    _, err = attempt(lambda: reap.live_add("../x", reg))
    check("live add refuses an unsafe unit id", isinstance(err, reap.ReapError), repr(err))
    check("registry writes leave no temp files behind",
          sorted(os.listdir(tmp)) == ["live.json", "live.json.lock"], str(os.listdir(tmp)))

# GIT TRASH: every sweep ends with the stale report, which never deletes.
with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    git(repo, "branch", "done", "main")
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap.print_git_trash(repo)
    out = buf.getvalue()
    check("git trash: the stale report lists a merged branch", code == 0 and "MERGED" in out
          and "done:" in out, out)
    check("git trash: the report deletes nothing", "done" in git(repo, "branch", "--list", "done"), "")
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap.print_git_trash(os.path.join(tmp, "not-a-repo"))
    check("git trash: a failed report is printed and exits non-zero",
          code == 1 and "FAILED git trash report" in buf.getvalue(), buf.getvalue())
    git(repo, "remote", "add", "origin", os.path.join(tmp, "no-such-remote.git"))
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap.print_git_trash(repo)
    check("git trash: an unreadable remote still prints the local report and exits non-zero",
          code == 1 and "done:" in buf.getvalue() and "FAILED remote report" in buf.getvalue(),
          buf.getvalue())

    calls, real = [], (reap.sweep, reap.print_git_trash)
    reap.sweep = lambda **kw: {"deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": True}
    reap.print_git_trash = lambda *a, **kw: calls.append((a, kw)) or 1
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            code = reap.main(["sweep", "--dry-run"])
    finally:
        reap.sweep, reap.print_git_trash = real
    check("git trash: `reap.py sweep` runs the report, report-only, and carries its failure",
          calls == [((), {})] and code == 1, f"{calls} {code}")

# SWEEP EXIT: a failed leftover pass makes `reap.py sweep` exit non-zero, not only `_print_sweep`.
# Every other arm is a stand-in that says success, so nothing outside this test is read or touched.
ARMS = ("sweep", "print_git_trash", "print_library_orphans", "sweep_devices", "print_derived_data",
        "print_fseventsd")


def cli_sweep_exit(leftover_failed):
    saved = {name: getattr(reap, name) for name in ARMS}
    reap.sweep = lambda **kw: {"deleted": [], "kept": [], "failed": [], "notes": [],
                               "leftover_failed": list(leftover_failed), "dry_run": False}
    for name in ARMS[1:]:
        setattr(reap, name, lambda *a, **kw: 0)
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf):
            code = reap.main(["sweep"])
    finally:
        for name, fn in saved.items():
            setattr(reap, name, fn)
    return code, buf.getvalue()


code, out = cli_sweep_exit([("leftovers of gone", "LaneTestError: fixture")])
check("sweep exit: a failed leftover pass makes `reap.py sweep` exit non-zero, saying it",
      code == 1 and "FAILED leftover pass leftovers of gone: LaneTestError: fixture" in out,
      f"{code} {out}")
failed_lines = out.splitlines()
failed_id = failed_lines[0].split()[-1]
check("sweep recovery: a failed run has one matching completion after every arm",
      failed_lines[0] == f"HYLLA_SWEEP_START {failed_id}"
      and failed_lines[-1] == f"HYLLA_SWEEP_END {failed_id} 1", out)
code, out = cli_sweep_exit([])
check("sweep exit: control, the same sweep with every pass done exits 0", code == 0, f"{code} {out}")
healthy_lines = out.splitlines()
healthy_id = healthy_lines[0].split()[-1]
check("sweep recovery: healthy completion carries a distinct run identity",
      healthy_lines[0] == f"HYLLA_SWEEP_START {healthy_id}"
      and healthy_lines[-1] == f"HYLLA_SWEEP_END {healthy_id} 0"
      and healthy_id != failed_id, out)

# UNKNOWN ENTRIES: every top-level name no arm recognises is REPORTED with size, mtime and held
# state, and never deleted, however idle.
UNKNOWN = ("review-U9", "dogfood-x", ".pnpm-store", "Foo.app", "nm-partial-trash", "stray.txt",
           "hylla-file.log")


def unknown_world(root, outside):
    repo = fresh_repo(outside)
    registry = os.path.join(outside, "live.json")
    for n in ("review-U9", "dogfood-x", ".pnpm-store", "Foo.app", "nm-partial-trash",
              "hylla-gate-lane-gone", "cas-old", *STANDING):
        mk(os.path.join(root, n))
    for n in ("stray.txt", "hylla-file.log", ".DS_Store"):
        with open(os.path.join(root, n), "w") as fh:
            fh.write("evidence\n")
    for n in os.listdir(root):
        age(os.path.join(root, n), 48)
    return repo, registry


def run_unknown(root, repo, registry, lsof, dry_run=False):
    with declared(reap.SESSION_ROOT_VAR, None):
        return reap.sweep(root=root, repo=repo, uid=UID, now=NOW, registry=registry, lsof=lsof,
                          env={reap.IDLE_VAR: "6"}, dry_run=dry_run)


with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo, registry = unknown_world(root, outside)
    held_lsof = listing(os.path.join(root, "dogfood-x", "debug"))
    rep = run_unknown(root, repo, registry, held_lsof)
    unk = {os.path.basename(p): (size, mtime, held) for p, size, mtime, held in rep.get("unknown", [])}
    check("unknown: every unrecognised top-level name is reported, and only those",
          sorted(unk) == sorted(UNKNOWN), str(sorted(unk)))
    check("unknown: nothing unrecognised is deleted by a real sweep, however idle",
          all(os.path.lexists(os.path.join(root, n)) for n in UNKNOWN)
          and not any(os.path.basename(p) in UNKNOWN for p, _, _ in rep["deleted"]),
          str(rep["deleted"]))
    check("unknown: control, the same sweep deletes what an arm does own",
          not os.path.exists(os.path.join(root, "hylla-gate-lane-gone"))
          and not os.path.exists(os.path.join(root, "cas-old")), str(rep["deleted"]))
    check("unknown: sizes come from du, and a dir's size counts its contents",
          all(unk[n][0] > 0 for n in UNKNOWN if n in unk) and unk.get("review-U9", (0,))[0] >= 4096,
          str(unk))
    check("unknown: the last-modified time is the entry's own",
          all(abs(unk[n][1] - (NOW - 48 * 3600)) < 5 for n in UNKNOWN if n in unk), str(unk))
    check("unknown: a dir lsof shows held says so; the rest say not held",
          unk.get("dogfood-x", (0, 0, None))[2] and "running process" in unk["dogfood-x"][2]
          and all(unk[n][2] is None for n in UNKNOWN if n in unk and n != "dogfood-x"), str(unk))
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        reap._print_sweep(rep)
    out = buf.getvalue()
    check("unknown: the printed sweep lists each one, never as a deletion",
          all(f"UNKNOWN {os.path.join(root, n)} (" in out for n in UNKNOWN)
          and "never deleted" in out and f"deleted {os.path.join(root, 'review-U9')}" not in out, out)

with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo, registry = unknown_world(root, outside)
    rep = run_unknown(root, repo, registry, lambda: None)
    unk = {os.path.basename(p): held for p, _, _, held in rep.get("unknown", [])}
    check("unknown: with no lsof snapshot every entry's held state is undecidable, not free",
          sorted(unk) == sorted(UNKNOWN) and all(h and "undecidable" in h for h in unk.values()),
          str(unk))
    check("unknown: a bounded du that cannot finish reports the size unknown rather than hanging",
          reap._du_bytes(os.path.join(root, "review-U9"), timeout=1e-9) == -1, "")
    saved_bound = reap.UNKNOWN_DU_TIMEOUT_S
    reap.UNKNOWN_DU_TIMEOUT_S = 1e-9
    try:
        rep = run_unknown(root, repo, registry, NOTHING_HELD.__str__)
    finally:
        reap.UNKNOWN_DU_TIMEOUT_S = saved_bound
    sizes = {os.path.basename(p): s for p, s, _, _ in rep["unknown"]}
    check("unknown: the sweep's own du is the bounded one",
          sizes and all(sizes[n] == -1 for n in UNKNOWN if n in sizes), str(sizes))


# CLEAN-TARGETS: real cargo build dirs, since a `cargo clean` that silently did nothing is the
# failure to catch. `cargo clean` removes the whole target dir, whatever is in it, so every refusal
# below is checked by the survival of the dir's own contents.
def rlibs(path):
    return [os.path.join(d, f) for d, _, fs in os.walk(path) for f in fs if f.endswith(".rlib")]


def clean_world(root, outside):
    crate = os.path.join(outside, "crate")
    os.makedirs(os.path.join(crate, "src"))
    with open(os.path.join(crate, "Cargo.toml"), "w") as fh:
        fh.write('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
    with open(os.path.join(crate, "src", "lib.rs"), "w") as fh:
        fh.write("pub fn f() {}\n")
    first = os.path.join(root, "hylla-gate-lane-a")
    done = subprocess.run(["cargo", "build", "-q", "--offline"], cwd=crate, capture_output=True,
                          text=True, env={**os.environ, "CARGO_TARGET_DIR": first})
    if done.returncode:
        raise RuntimeError(f"could not build a real target dir: {done.stderr}")
    for n in ("hylla-gate-lane-a-tauri", "hylla-gate-lane-held", "hylla-gate-lane-locked",
              "hylla-gate-lane-dev-phone-tauri", "review-x", *STANDING):
        shutil.copytree(first, os.path.join(root, n), symlinks=True)
    fake = os.path.join(root, "hylla-gate-lane-notcargo")
    os.makedirs(fake)
    with open(os.path.join(fake, "keep.txt"), "w") as fh:
        fh.write("not cargo's\n")
    forged = os.path.join(root, "hylla-gate-lane-forged")
    os.makedirs(forged)
    with open(os.path.join(forged, "CACHEDIR.TAG"), "w") as fh:
        fh.write("not a cachedir signature\n")
    with open(os.path.join(forged, "keep.txt"), "w") as fh:
        fh.write("not cargo's\n")
    victim = os.path.join(outside, "victim")
    shutil.copytree(first, victim, symlinks=True)
    os.symlink(victim, os.path.join(root, "hylla-gate-lane-link"))
    return crate, victim


def lock_file(path):
    fd = os.open(os.path.join(path, "debug", ".cargo-lock"), os.O_RDONLY)
    reap.fcntl.flock(fd, reap.fcntl.LOCK_EX)
    return fd


with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    crate, victim = clean_world(root, outside)
    p = {n: os.path.join(root, n) for n in os.listdir(root)}
    lsof = listing(os.path.join(p["hylla-gate-lane-held"], "debug"))
    fd = lock_file(p["hylla-gate-lane-locked"])
    try:
        before = {n: len(rlibs(path)) for n, path in p.items()}
        dry, err = attempt(lambda: reap.clean_targets(root=root, repo=crate, lsof=lsof, dry_run=True))
        check("clean-targets: --dry-run changes nothing",
              err is None and {n: len(rlibs(path)) for n, path in p.items()} == before, repr(err))
        check("clean-targets: --dry-run names what it would clean, with sizes",
              dry and sorted(os.path.basename(x) for x, _ in dry["cleaned"])
              == ["hylla-gate-lane-a", "hylla-gate-lane-a-tauri"]
              and all(s > 0 for _, s in dry["cleaned"]), str(dry))

        rep, err = attempt(lambda: reap.clean_targets(root=root, repo=crate, lsof=lsof))
        kept = {os.path.basename(x): why for x, why in (rep or {}).get("kept", [])}
        check("clean-targets: a free lane build dir is cleaned by cargo, and its bytes reported",
              err is None and not rlibs(p["hylla-gate-lane-a"]) and not rlibs(p["hylla-gate-lane-a-tauri"])
              and all(s > 0 for _, s in rep["cleaned"]) and len(rep["cleaned"]) == 2, f"{err!r} {rep}")
        check("clean-targets: a dir a process holds is kept",
              rlibs(p["hylla-gate-lane-held"]) and "running process" in kept.get("hylla-gate-lane-held", ""),
              str(kept))
        check("clean-targets: a dir whose cargo build lock is held is kept",
              rlibs(p["hylla-gate-lane-locked"]) and "lock" in kept.get("hylla-gate-lane-locked", ""),
              str(kept))
        # land.py calls cargo_clean with no lsof snapshot in front of it: its own refusals must hold.
        direct = reap.cargo_clean(p["hylla-gate-lane-locked"], crate)
        check("cargo_clean on its own keeps a dir whose build lock is held",
              direct[0] == "kept" and "lock" in direct[1] and rlibs(p["hylla-gate-lane-locked"]),
              str(direct))
        direct = reap.cargo_clean(p["hylla-gate-lane-notcargo"], crate)
        check("cargo_clean on its own keeps a dir cargo did not make",
              direct[0] == "kept" and os.path.isfile(os.path.join(p["hylla-gate-lane-notcargo"], "keep.txt")),
              str(direct))
        check("clean-targets: the dev app's build dir is never cleaned",
              rlibs(p["hylla-gate-lane-dev-phone-tauri"])
              and "Dev app" in kept.get("hylla-gate-lane-dev-phone-tauri", ""), str(kept))
        check("clean-targets: the standing gate dirs are kept without --standing",
              all(rlibs(p[s]) and "standing" in kept.get(s, "") for s in STANDING), str(kept))
        check("clean-targets: a lane-named dir cargo did not make is never handed to cargo clean",
              os.path.isfile(os.path.join(p["hylla-gate-lane-notcargo"], "keep.txt"))
              and "CACHEDIR.TAG" in kept.get("hylla-gate-lane-notcargo", ""), str(kept))
        check("clean-targets: a CACHEDIR.TAG without cargo's signature is refused too",
              os.path.isfile(os.path.join(p["hylla-gate-lane-forged"], "keep.txt"))
              and "CACHEDIR.TAG" in kept.get("hylla-gate-lane-forged", ""), str(kept))
        check("clean-targets: a symlinked lane dir is refused, and its target survives",
              rlibs(victim) and "symlink" in kept.get("hylla-gate-lane-link", ""), str(kept))
        check("clean-targets: a non-lane name is not a candidate at all",
              rlibs(p["review-x"]) and "review-x" not in kept, str(kept))

        rep, err = attempt(lambda: reap.clean_targets(root=root, repo=crate, lsof=lsof, standing=True))
        kept = {os.path.basename(x): why for x, why in (rep or {}).get("kept", [])}
        check("clean-targets: --standing cleans the standing gate dirs",
              err is None and all(not rlibs(p[s]) for s in STANDING), f"{err!r} {rep}")
        check("clean-targets: --standing still never cleans the dev app's build dir",
              rlibs(p["hylla-gate-lane-dev-phone-tauri"]), str(kept))
    finally:
        os.close(fd)

    rep, err = attempt(lambda: reap.clean_targets(root=root, repo=crate, lsof=lambda: None))
    check("clean-targets: with no lsof snapshot nothing is cleaned",
          err is None and rep["cleaned"] == [] and rlibs(p["hylla-gate-lane-locked"])
          and all("undecidable" in why for x, why in rep["kept"]
                  if os.path.basename(x) in ("hylla-gate-lane-locked", "hylla-gate-lane-held")),
          f"{err!r} {rep}")

    buf = io.StringIO()
    real = reap.clean_targets
    reap.clean_targets = lambda **kw: {"cleaned": [], "kept": [], "failed": [], "dry_run": True,
                                       "kw": kw}
    try:
        with contextlib.redirect_stdout(buf):
            code = reap.main(["clean-targets", "--dry-run", "--standing"])
        with contextlib.redirect_stderr(io.StringIO()):
            bad = reap.main(["clean-targets", "--bogus"])
    finally:
        reap.clean_targets = real
    check("clean-targets: the CLI passes --dry-run and --standing through and refuses unknown flags",
          code == 0 and bad == 2, f"{code} {bad} {buf.getvalue()}")

# ROUND 2. Every deleting path, the protected dev-app dir, foreign build dirs, listings, locks.
# Spelled out, never read from reap.LANE_BUILD_SUFFIXES, so cutting that list turns these red.
SIX = ("", "-tauri", "-mobile", "-rel", "-doclint", "-docwarn")
DEV = "hylla-gate-lane-dev-phone-tauri"


def lane_repo(outside):
    """A real git repo that is also a cargo crate: listings and `cargo clean` both run from it."""
    repo = fresh_repo(outside)
    os.makedirs(os.path.join(repo, "src"))
    with open(os.path.join(repo, "Cargo.toml"), "w") as fh:
        fh.write('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
    with open(os.path.join(repo, "src", "lib.rs"), "w") as fh:
        fh.write("pub fn f() {}\n")
    return repo


def cargo_built(repo, target):
    done = subprocess.run(["cargo", "build", "-q", "--offline"], cwd=repo, capture_output=True,
                          text=True, env={**os.environ, "CARGO_TARGET_DIR": target})
    if done.returncode:
        raise RuntimeError(f"could not build a real target dir: {done.stderr}")


def hold(path, mode=None):
    """An open fd holding a flock on `path`, creating it first."""
    os.makedirs(os.path.dirname(path), exist_ok=True)
    fd = os.open(path, os.O_RDONLY | os.O_CREAT, 0o644)
    reap.fcntl.flock(fd, mode if mode is not None else reap.fcntl.LOCK_EX)
    return fd


def lock_free(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        reap.fcntl.flock(fd, reap.fcntl.LOCK_EX | reap.fcntl.LOCK_NB)
    except BlockingIOError:
        return False
    finally:
        os.close(fd)
    return True


with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo = lane_repo(outside)
    seed = os.path.join(outside, "seed-target")
    cargo_built(repo, seed)
    dev = os.path.join(root, DEV)

    def fresh_dev():
        shutil.rmtree(dev, ignore_errors=True)
        shutil.copytree(seed, dev, symlinks=True)
        age(dev, 48)

    # 1. THE DEV APP'S DIR SURVIVES EVERY DELETING PATH with nothing holding it and no lane owning it.
    fresh_dev()
    rep, err = attempt(lambda: reap.reap_lane("dev-phone", root=root, repo=repo, lsof=lambda: NOTHING_HELD))
    check("protected: reap_lane never deletes the dev app's dir",
          err is None and rlibs(dev) and any(p == dev for p, _ in rep["refused"]), f"{err!r} {rep}")
    fresh_dev()
    rep, err = attempt(lambda: reap.sweep(root=root, repo=repo, uid=UID, now=NOW,
                                          env={reap.IDLE_VAR: "6"}, lsof=listing("/nowhere"),
                                          registry=os.path.join(outside, "l.json")))
    check("protected: sweep never deletes the dev app's dir",
          err is None and rlibs(dev) and any(p == dev for p, _ in rep["kept"]), f"{err!r} {rep}")
    fresh_dev()
    for label, arg in (("as named", dev), ("with a trailing slash", dev + "/"),
                       ("in another case", os.path.join(root, DEV.upper()))):
        got = reap.cargo_clean(arg, repo)
        check(f"protected: the shared cargo_clean never cleans the dev app's dir, {label}",
              got[0] == "kept" and "Dev app" in got[1] and rlibs(dev), str(got))
    rep, err = attempt(lambda: reap.clean_targets(root=root, repo=repo, lsof=lambda: NOTHING_HELD,
                                                  standing=True))
    check("protected: clean-targets never cleans the dev app's dir",
          err is None and rlibs(dev), f"{err!r} {rep}")
    # Each layer on its own, so losing one is red even while another still protects the dir.
    fresh_dev()
    layer = reap._new_report()
    reap._delete(dev, root, layer, os.path.realpath(root), set())
    check("protected: the rmtree deleter refuses the dev app's dir by itself",
          rlibs(dev) and any(p == dev and "Dev app" in w for p, w in layer["refused"]), str(layer))
    dirs, _ = reap.lane_build_dirs("dev-phone", repo)
    check("protected: lane_build_dirs marks the dev app's dir kept by itself",
          "Dev app" in (dict(dirs).get(DEV) or ""), str(dirs))
    guard = getattr(reap, "protected_refusal", None)
    check("protected: every path reads ONE definition",
          guard and guard(dev) and guard(os.path.join(root, "hylla-gate-lane-x")) is None, "")
    shutil.rmtree(dev, ignore_errors=True)

    # 2. A FOREIGN BUILD DIR is never followed, whether the env or a config file names it.
    lane = os.path.join(root, "hylla-gate-lane-bd")
    foreign = os.path.join(outside, "foreign-build-dir")
    shutil.copytree(seed, lane, symlinks=True)
    shutil.copytree(seed, foreign, symlinks=True)
    with open(os.path.join(foreign, "precious.txt"), "w") as fh:
        fh.write("not the lane's\n")
    envs = []
    real_run0 = reap.subprocess.run

    def env_watch(args, **kw):
        if args[:2] == ["cargo", "clean"]:
            envs.append(kw.get("env") or {})
        return real_run0(args, **kw)

    reap.subprocess.run = env_watch
    try:
        with declared("CARGO_BUILD_BUILD_DIR", foreign):
            got = reap.cargo_clean(lane, repo)
    finally:
        reap.subprocess.run = real_run0
    check("build-dir: cargo clean runs with no CARGO_BUILD_BUILD_DIR in its env",
          envs and all("CARGO_BUILD_BUILD_DIR" not in e for e in envs), str(len(envs)))
    check("build-dir: cargo_clean with CARGO_BUILD_BUILD_DIR exported leaves the foreign dir whole",
          os.path.isfile(os.path.join(foreign, "precious.txt")) and rlibs(foreign), str(got))
    check("build-dir: control, the lane itself was cleaned", got[0] == "cleaned" and not rlibs(lane),
          str(got))
    shutil.copytree(seed, lane, symlinks=True, dirs_exist_ok=True)
    os.makedirs(os.path.join(repo, ".cargo"))
    with open(os.path.join(repo, ".cargo", "config.toml"), "w") as fh:
        fh.write(f'[build]\nbuild-dir = "{foreign}"\n')
    got = reap.cargo_clean(lane, repo)
    check("build-dir: a build.build-dir in the repo's cargo config is not followed either",
          os.path.isfile(os.path.join(foreign, "precious.txt")) and rlibs(foreign)
          and got[0] == "cleaned", str(got))
    shutil.rmtree(os.path.join(repo, ".cargo"))
    shutil.rmtree(lane, ignore_errors=True)

    # 3. A LISTING THAT FAILS, OR SUCCEEDS WITHOUT NAMING THE REPO, REFUSES ALL SIX.
    six = [os.path.join(root, f"hylla-gate-lane-ls{s}") for s in SIX]
    real_run = reap.subprocess.run

    def empty_listing(args, **kw):
        if args[:1] == ["git"] and "worktree" in args:
            return subprocess.CompletedProcess(args, 0, "", "")
        return real_run(args, **kw)

    def other_repo_listing(args, **kw):
        if args[:1] == ["git"] and "worktree" in args:
            return subprocess.CompletedProcess(args, 0, "worktree /somewhere/else\nHEAD 0\n", "")
        return real_run(args, **kw)

    def failed_listing(args, **kw):
        if args[:1] == ["git"] and "worktree" in args:
            return subprocess.CompletedProcess(args, 128, "", "fatal: not a git repository")
        return real_run(args, **kw)

    for label, fake in (("exits 0 with no output", empty_listing),
                        ("exits 0 naming another repo", other_repo_listing),
                        ("fails", failed_listing)):
        mk(*six)
        reap.subprocess.run = fake
        try:
            rep, err = attempt(lambda: reap.reap_lane("ls", root=root, repo=repo,
                                                      lsof=lambda: NOTHING_HELD))
        finally:
            reap.subprocess.run = real_run
        check(f"listing: a worktree listing that {label} refuses all six build dirs",
              err is None and all(os.path.isdir(p) for p in six) and not rep["deleted"]
              and sorted(p for p, _ in rep["refused"]) == sorted(six), f"{err!r} {rep}")
    rep = reap.reap_lane("ls", root=root, repo=repo, lsof=lambda: NOTHING_HELD)
    check("listing: control, a real listing lets reap_lane delete all six by their literal names",
          not any(os.path.lexists(p) for p in six) and sorted(rep["deleted"]) == sorted(six), str(rep))

    # 4. A HELD BUILD LOCK KEEPS THE DIR ON THE rmtree PATHS, at any depth, under any lock name.
    for rel in ("debug/.cargo-lock", "debug/.cargo-build-lock", "debug/.cargo-artifact-lock",
                "llvm-cov-target/aarch64-apple-darwin/debug/.cargo-lock"):
        path = os.path.join(root, "hylla-gate-lane-lk")
        mk(path)
        age(path, 48)
        fd = hold(os.path.join(path, rel))
        try:
            rep_l = reap.reap_lane("lk", root=root, repo=repo, lsof=lambda: NOTHING_HELD)
            kept_l = os.path.isdir(path)
            rep_s = reap.sweep(root=root, repo=repo, uid=UID, now=NOW, env={reap.IDLE_VAR: "6"},
                               lsof=listing("/nowhere"), registry=os.path.join(outside, "l.json"))
            kept_s = os.path.isdir(path)
        finally:
            os.close(fd)
        check(f"lock: reap_lane keeps a dir whose {rel} is held", kept_l, str(rep_l))
        check(f"lock: sweep keeps a dir whose {rel} is held", kept_s, str(rep_s["deleted"]))
        rep = reap.reap_lane("lk", root=root, repo=repo, lsof=lambda: NOTHING_HELD)
        check(f"lock: control, released {rel} lets reap_lane delete it", not os.path.lexists(path),
              str(rep))
    # A real build holds `.cargo-lock` SHARED only.
    path = os.path.join(root, "hylla-gate-lane-sh")
    shutil.copytree(seed, path, symlinks=True)
    fd = hold(os.path.join(path, "llvm-cov-target", "x86_64-unknown-linux-gnu", "debug", ".cargo-lock"),
              reap.fcntl.LOCK_SH)
    try:
        got = reap.cargo_clean(path, repo)
    finally:
        os.close(fd)
    check("lock: cargo_clean keeps a dir with a shared-held lock four levels down",
          got[0] == "kept" and rlibs(path), str(got))

    # 5. THE LOCKS ARE HELD FOR THE WHOLE `cargo clean`, not tested and let go.
    shutil.copytree(seed, path, symlinks=True, dirs_exist_ok=True)
    locks = [os.path.join(path, "debug", n) for n in (".cargo-lock", ".cargo-build-lock",
                                                      ".cargo-artifact-lock")]
    seen = {}

    def watching_run(args, **kw):
        if args[:2] == ["cargo", "clean"]:
            seen["free during clean"] = [lock_free(p) for p in locks if os.path.exists(p)]
        return real_run(args, **kw)

    reap.subprocess.run = watching_run
    try:
        got = reap.cargo_clean(path, repo)
    finally:
        reap.subprocess.run = real_run
    check("lock: every existing cargo lock is held while `cargo clean` runs",
          got[0] == "cleaned" and seen.get("free during clean") and not any(seen["free during clean"]),
          f"{got} {seen}")
    shutil.rmtree(path, ignore_errors=True)

    # 6. A TRAILING SLASH DOES NOT GET A SYMLINK PAST cargo_clean.
    victim = os.path.join(outside, "victim")
    shutil.copytree(seed, victim, symlinks=True)
    link = os.path.join(root, "hylla-gate-lane-ln")
    os.symlink(victim, link)
    for arg in (link, link + "/", link + "//", link + "/."):
        # The test box's confinement would raise on the victim; production has none, so the
        # symlink refusal must fire before it does.
        got, err = attempt(lambda a=arg: reap.cargo_clean(a, repo))
        check(f"symlink: cargo_clean({os.path.basename(link)}{arg[len(link):]}) is refused",
              err is None and got[0] == "kept" and rlibs(victim), f"{err!r} {got}")
    os.unlink(link)

    # 7. ONLY CARGO'S OWN TAG counts: the generic signature with another tool's line 2 is refused.
    other = os.path.join(root, "hylla-gate-lane-othertag")
    os.makedirs(other)
    with open(os.path.join(other, "CACHEDIR.TAG"), "w") as fh:
        fh.write("Signature: 8a477f597d28d172789f06886806bc55\n# created by some-other-tool\n")
    with open(os.path.join(other, "precious.txt"), "w") as fh:
        fh.write("keep\n")
    got = reap.cargo_clean(other, repo)
    check("tag: a CACHEDIR.TAG another tool wrote is refused", got[0] == "kept"
          and os.path.isfile(os.path.join(other, "precious.txt")), str(got))

    # 8. A LANE CLONED FROM A lanes.py SEED IS CARGO'S, TAG OR NOT. A seed built into a dir made
    # before cargo ran is untagged, every clone inherits that, and `cargo clean --target-dir`
    # refuses an untagged dir: without this, landing a lane frees nothing.
    def seeded(name, stamp):
        path = os.path.join(root, name)
        shutil.rmtree(path, ignore_errors=True)
        shutil.copytree(seed, path, symlinks=True)
        os.unlink(os.path.join(path, "CACHEDIR.TAG"))
        if stamp is not None:
            with open(os.path.join(path, reap.SEED_STAMP), "w") as fh:
                fh.write(stamp)
        return path

    good_stamp = '{"lock_sha256": "' + "ab" * 32 + '", "toolchain": "rustc 1.98.1"}'
    path = seeded("hylla-gate-lane-seeded", good_stamp)
    check("seeded: a stamped, untagged lane dir reads as cargo's",
          reap.cargo_made_refusal(path) is None, str(reap.cargo_made_refusal(path)))
    rep, err = attempt(lambda: reap.clean_targets(root=root, repo=repo, lsof=lambda: NOTHING_HELD,
                                                  dry_run=True))
    check("seeded: a dry run plans the seeded dir and writes nothing into it",
          err is None and path in {x for x, _ in rep["cleaned"]}
          and not os.path.lexists(os.path.join(path, "CACHEDIR.TAG")) and rlibs(path),
          f"{err!r} {rep}")
    got = reap.cargo_clean(path, repo)
    check("seeded: cargo_clean frees a stamped, untagged lane dir",
          got[0] == "cleaned" and not rlibs(path), str(got))
    # The controls: without the stamp, or with a stamp that is not the seed's, it stays refused.
    for label, stamp in (("no stamp", None), ("an empty stamp", ""), ("a stamp that is not JSON", "x"),
                         ("a stamp with no lock hash", '{"toolchain": "rustc"}'),
                         ("a stamp that is a list", "[]")):
        path = seeded("hylla-gate-lane-unseeded", stamp)
        got = reap.cargo_clean(path, repo)
        check(f"seeded: {label} keeps an untagged dir from cargo clean",
              got[0] == "kept" and "CACHEDIR.TAG" in got[1] and rlibs(path), str(got))
    path = seeded("hylla-gate-lane-linkstamp", None)
    real_stamp = os.path.join(outside, "real-stamp.json")
    with open(real_stamp, "w") as fh:
        fh.write(good_stamp)
    os.symlink(real_stamp, os.path.join(path, reap.SEED_STAMP))
    got = reap.cargo_clean(path, repo)
    check("seeded: a symlinked stamp is never followed", got[0] == "kept" and rlibs(path), str(got))

    # 9. THE TAG lanes.py WRITES is the one cargo writes, and never replaces what is there.
    fresh = os.path.join(root, "hylla-gate-lane-tagme")
    os.makedirs(fresh)
    reap.write_cargo_tag(fresh)
    with open(os.path.join(fresh, "CACHEDIR.TAG"), encoding="utf-8") as fh, \
            open(os.path.join(seed, "CACHEDIR.TAG"), encoding="utf-8") as want:
        check("tag: write_cargo_tag writes cargo's own bytes", fh.read() == want.read())
    check("tag: a dir write_cargo_tag tagged reads as cargo's",
          reap.cargo_made_refusal(fresh) is None, str(reap.cargo_made_refusal(fresh)))
    reap.write_cargo_tag(other)
    with open(os.path.join(other, "CACHEDIR.TAG"), encoding="utf-8") as fh:
        check("tag: write_cargo_tag never replaces another tool's tag", "some-other-tool" in fh.read())

# LEASES. An agent's scratch dir under a sweep prefix is idle between its tool calls: no process
# holds it, so without a lease only the idle window keeps it, and a window of 0 keeps nothing.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo = fresh_repo(outside)
    registry = os.path.join(outside, "live.json")
    owner = subprocess.Popen(["/bin/sleep", "300"])
    try:
        leased, err = attempt(lambda: reap.lease("hylla-agent-scratch", root=root, owner=owner.pid))
        check("lease: minting creates the dir and names its owner",
              err is None and os.path.isdir(leased) and os.path.dirname(leased) == os.path.realpath(root)
              and f"pid={owner.pid}" in open(os.path.join(leased, reap.LEASE_FILE)).read(), repr(err))
        mk(leased)
        unleased = os.path.join(root, "hylla-agent-unleased")
        garbled = os.path.join(root, "cas-agent-garbled")
        linked = os.path.join(root, "bage-gate-agent-linked")
        mk(unleased, garbled, linked)
        with open(os.path.join(garbled, reap.LEASE_FILE), "w") as fh:
            fh.write("no owner here\n")
        os.symlink(os.path.join(leased, reap.LEASE_FILE), os.path.join(linked, reap.LEASE_FILE))
        for path in (leased, unleased, garbled, linked):
            age(path, 48)

        def sweep_now():
            return reap.sweep(root=root, repo=repo, uid=UID, now=NOW, registry=registry,
                              env={reap.IDLE_VAR: "0"}, lsof=lambda: NOTHING_HELD)

        rep = sweep_now()
        kept = dict(rep["kept"])
        check("lease: an idle dir leased to a live pid survives a zero-window sweep",
              os.path.isdir(leased) and str(owner.pid) in kept.get(leased, ""), str(rep))
        check("lease: control: the same idle dir with no lease is swept",
              not os.path.lexists(unleased), str(rep))
        check("lease: a lease naming no pid keeps its dir as undecidable",
              os.path.isdir(garbled) and "lease" in kept.get(garbled, ""), str(rep))
        check("lease: a symlinked lease is never followed and keeps its dir",
              os.path.isdir(linked) and "lease" in kept.get(linked, ""), str(rep))
        check("lease: held_refusal names the lease, so every deleter honours it",
              "lease" in (reap.held_refusal(leased, os.path.realpath(root), set()) or ""))

        _, err = attempt(lambda: reap.lease("hylla-agent-scratch", root=root, owner=os.getpid()))
        check("lease: another live owner cannot take a held lease",
              isinstance(err, reap.ReapError) and str(owner.pid) in open(
                  os.path.join(leased, reap.LEASE_FILE)).read(), repr(err))
        again, err = attempt(lambda: reap.lease("hylla-agent-scratch", root=root, owner=owner.pid))
        check("lease: its own owner renews it", err is None and again == leased, repr(err))
        # The CLI mints under the declared root, which confinement keeps these cases out of: the
        # parse is checked against a recorder.
        calls, real_lease = [], reap.lease
        reap.lease = lambda name, root=None, owner=None: calls.append((name, owner)) or name
        try:
            with contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()):
                codes = [reap.main(["lease", "hylla-agent-cli", "--owner-pid", "77"]),
                         reap.main(["lease", "hylla-agent-cli"])]
                bad = [reap.main(a) for a in (["lease"], ["lease", "hylla-agent-cli", "--owner-pid"],
                                              ["lease", "hylla-agent-cli", "--owner-pid", "x"],
                                              ["lease", "hylla-agent-cli", "--bogus", "7"])]
        finally:
            reap.lease = real_lease
        check("lease: the CLI passes the name and --owner-pid through and refuses malformed forms",
              codes == [0, 0] and bad == [2, 2, 2, 2]
              and calls == [("hylla-agent-cli", 77), ("hylla-agent-cli", None)], f"{codes} {bad} {calls}")
        for bad in ("hylla-gate-lane-x", "hylla-gate-mut-x", "hylla-lanetest-x", "hylla-seeds",
                    "hylla-gate", "review-x", "mut1-x", "hylla-a/b", "../hylla-up", "hylla-",
                    "hylla-gate-lane-dev-phone-tauri"):
            _, err = attempt(lambda b=bad: reap.lease(b, root=root, owner=owner.pid))
            check(f"lease: {bad!r} is not a name a lease may mint", isinstance(err, reap.ReapError)
                  and not os.path.lexists(os.path.join(root, bad)), repr(err))
        target = os.path.join(outside, "elsewhere")
        os.makedirs(target)
        os.symlink(target, os.path.join(root, "hylla-agent-link"))
        _, err = attempt(lambda: reap.lease("hylla-agent-link", root=root, owner=owner.pid))
        check("lease: a symlink at the name is refused, its target untouched",
              isinstance(err, reap.ReapError) and os.listdir(target) == [], repr(err))
        dead = subprocess.Popen(["/bin/sleep", "300"])
        dead.kill()
        dead.wait()
        _, err = attempt(lambda: reap.lease("hylla-agent-other", root=root, owner=dead.pid))
        check("lease: a dead owner is refused before anything is made",
              isinstance(err, reap.ReapError)
              and not os.path.lexists(os.path.join(root, "hylla-agent-other")), repr(err))
    finally:
        owner.kill()
        owner.wait()
    # The renewal above touched it after NOW; idle again, only the lease can still keep it.
    age(leased, 48)
    rep = sweep_now()
    check("lease: once its owner is gone the idle dir is swept",
          not os.path.lexists(leased), str(rep))

# EVIDENCE. Agents are told to keep evidence in `<root>/hylla-evidence-*`; it shares the sweep's
# `hylla-` prefix, so only an explicit exemption stops a zero-window sweep from deleting it.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo = fresh_repo(outside)
    ev_dir = os.path.join(root, "hylla-evidence-x")
    ev_upper = os.path.join(root, "HYLLA-EVIDENCE-up")
    ev_file = os.path.join(root, "hylla-evidence-y.log")
    lane = os.path.join(root, "hylla-gate-lane-x")
    other = os.path.join(root, "hylla-agent-x")
    mk(ev_dir, ev_upper, lane, other)
    with open(ev_file, "w") as fh:
        fh.write("evidence\n")
    for path in (ev_dir, ev_upper, ev_file, lane, other):
        age(path, 48)
    rep = reap.sweep(root=root, repo=repo, uid=UID, now=NOW, registry=os.path.join(outside, "l.json"),
                     env={reap.IDLE_VAR: "0"}, lsof=lambda: NOTHING_HELD)
    kept = dict(rep["kept"])
    deleted = [d[0] for d in rep["deleted"]]
    check("evidence: an idle hylla-evidence-* dir survives a zero-window sweep, kept with the reason",
          os.path.isdir(ev_dir) and "evidence" in kept.get(ev_dir, "") and ev_dir not in deleted,
          str(rep))
    check("evidence: the prefix is matched case-folded, as APFS opens it",
          os.path.isdir(ev_upper) and "evidence" in kept.get(ev_upper, ""), str(rep))
    check("evidence: a hylla-evidence-* file is kept with the reason, not left unknown",
          os.path.isfile(ev_file) and "evidence" in kept.get(ev_file, ""), str(rep))
    check("evidence: control: an idle unowned hylla-gate-lane-x is still removed",
          not os.path.lexists(lane) and lane in deleted, str(rep))
    check("evidence: control: another idle hylla-* dir is still removed",
          not os.path.lexists(other), str(rep))
    check("evidence: protected_refusal names it, so every deleting path refuses it",
          "evidence" in (reap.protected_refusal(ev_dir) or "")
          and "evidence" in (reap.protected_refusal(ev_file) or "")
          and reap.protected_refusal(lane) is None)
    _, err = attempt(lambda: reap.lease("hylla-evidence-z", root=root, owner=os.getpid()))
    check("evidence: a lease cannot mint an evidence name", isinstance(err, reap.ReapError)
          and not os.path.lexists(os.path.join(root, "hylla-evidence-z")), repr(err))

# EVIDENCE REPORT: every hylla-evidence-* entry with its size and age, oldest first; deletes nothing.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
        tempfile.TemporaryDirectory() as outside:
    ev_old = os.path.join(root, "hylla-evidence-old")
    ev_upper = os.path.join(root, "HYLLA-EVIDENCE-up")
    ev_file = os.path.join(root, "hylla-evidence-new.log")
    ev_link = os.path.join(root, "hylla-evidence-link")
    near = os.path.join(root, "hylla-evidencex")
    other = os.path.join(root, "hylla-agent-x")
    mk(ev_old, ev_upper, near, other, os.path.join(outside, "big"))
    with open(ev_file, "w") as fh:
        fh.write("evidence\n")
    os.symlink(os.path.join(outside, "big"), ev_link)
    age(ev_old, 48)
    age(ev_upper, 24)
    age(ev_file, 2)
    rows, err = attempt(lambda: reap.evidence_report(root=root, now=NOW))
    rows = rows or []
    names = [os.path.basename(p) for p, _, _ in rows]
    check("evidence report: lists every hylla-evidence-* entry, case-folded, and nothing else",
          sorted(names) == sorted(["hylla-evidence-old", "HYLLA-EVIDENCE-up",
                                   "hylla-evidence-new.log", "hylla-evidence-link"]),
          f"{names} {err!r}")
    by = {os.path.basename(p): (size, age_s) for p, size, age_s in rows}
    check("evidence report: oldest first, ages from the newest mtime in the top two levels",
          names[:3] == ["hylla-evidence-old", "HYLLA-EVIDENCE-up", "hylla-evidence-new.log"]
          and abs(by["hylla-evidence-old"][1] - 48 * 3600) < 5
          and abs(by["hylla-evidence-new.log"][1] - 2 * 3600) < 5, str(rows))
    check("evidence report: a dir's size counts its contents; a symlink is sized as itself",
          by.get("hylla-evidence-old", (0,))[0] >= 4096
          and 0 < by.get("hylla-evidence-link", (0,))[0] < 4096, str(rows))
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap._print_evidence(rows)
    out = buf.getvalue()
    check("evidence report: the printout names each entry, the total and that it deletes nothing",
          code == 0 and all(p in out for p, _, _ in rows) and "4 entries" in out
          and "report only" in out.lower(), out)
    check("evidence report: nothing is deleted",
          all(os.path.lexists(p) for p in (ev_old, ev_upper, ev_file, ev_link, near, other))
          and os.path.isdir(os.path.join(outside, "big")))


# A LANE OF ANOTHER REPOSITORY (an owned package such as bage) builds into
# `<name>-gate-lane-<job>`. The lane arm judges `hylla-gate-lane-*` by THIS repository's worktrees,
# so a foreign lane under that prefix would be deleted on sight; under its own prefix the sweep asks
# the repository its owner stamp names.
FOREIGN = "bage-gate-lane-"


def bare_clone(outside, name):
    """A bare clone named `name`, as the real `bage` is, holding `main`."""
    src = fresh_repo(os.path.join(outside, "src-" + name))
    bare = os.path.join(outside, name)
    subprocess.run(["git", "clone", "-q", "--bare", src, bare], check=True, capture_output=True)
    return bare


def foreign_world(root, outside):
    """(bage, home, {name: path}): a bare `bage` with one registered lane, `live`, and build dirs
    under its prefix, stamped and not. Everything is 48h old unless a case says otherwise."""
    os.makedirs(os.path.join(outside, "src-bage"))
    os.makedirs(os.path.join(outside, "home"))
    bage = bare_clone(outside, "bage")
    home = fresh_repo(os.path.join(outside, "home"))
    git(bage, "worktree", "add", "-q", "-b", BR + "live",
        os.path.join(bage, "lanes", WT + "live"), "main")
    p = {n: os.path.join(root, n) for n in (
        FOREIGN + "live", FOREIGN + "gone", FOREIGN + "plain", FOREIGN + "plainfresh",
        FOREIGN + "wrongjob", FOREIGN + "lost", FOREIGN + "junk", FOREIGN + "theirs",
        FOREIGN + "live-base", FOREIGN + "gone-verify", "hylla-gate-lane-live")}
    mk(*p.values())
    for job in ("live", "gone"):
        reap.write_lane_owner(p[FOREIGN + job], bage, job)
    # A lane's `<job>-<suffix>` dirs are clones of its build dir, so they carry the lane's own stamp.
    reap.write_lane_owner(p[FOREIGN + "live-base"], bage, "live")
    reap.write_lane_owner(p[FOREIGN + "gone-verify"], bage, "gone")
    reap.write_lane_owner(p[FOREIGN + "wrongjob"], bage, "live")
    reap.write_lane_owner(p[FOREIGN + "theirs"], home, "theirs")
    with open(os.path.join(p[FOREIGN + "lost"], reap.LANE_OWNER_FILE), "w") as fh:
        fh.write('{"repo": "%s", "job": "lost"}' % os.path.join(outside, "no-such-repo"))
    with open(os.path.join(p[FOREIGN + "junk"], reap.LANE_OWNER_FILE), "w") as fh:
        fh.write("{not json")
    for path in p.values():
        age(path, 48)
    for fresh in (FOREIGN + "gone", FOREIGN + "plainfresh"):
        age(p[fresh], 0)
    return bage, home, p


def foreign_sweep(root, home, outside):
    with declared(reap.SESSION_ROOT_VAR, None):
        return reap.sweep(root=root, repo=home, uid=UID, now=NOW, lsof=listing("/nowhere"),
                          registry=os.path.join(outside, "live.json"),
                          env={reap.IDLE_VAR: "6", "CLAUDE_SESSION_ID": CUR})


def run_foreign_cases():
    res = {}
    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        bage, home, p = foreign_world(root, outside)
        rep = foreign_sweep(root, home, outside)
        kept = {x: why for x, why in rep["kept"]}
        deleted = {x: why for x, _, why in rep["deleted"]}
        res["a foreign lane dir its registered lane owns is kept, however idle"] = (
            os.path.isdir(p[FOREIGN + "live"]) and "owned by a registered" in kept.get(
                p[FOREIGN + "live"], ""))
        res["a FRESH foreign lane dir no lane of its repository owns is reaped: ownership decides"] = (
            not os.path.lexists(p[FOREIGN + "gone"]) and p[FOREIGN + "gone"] in deleted
            and reap.IDLE_VAR not in deleted[p[FOREIGN + "gone"]])
        res["an unstamped foreign-prefix dir keeps the idle arm: idle is reaped"] = (
            not os.path.lexists(p[FOREIGN + "plain"])
            and "idle" in deleted.get(p[FOREIGN + "plain"], ""))
        res["an unstamped foreign-prefix dir keeps the idle arm: fresh is kept"] = (
            os.path.isdir(p[FOREIGN + "plainfresh"]))
        res["a lane's suffixed dir stamped with the lane's job is kept while the lane lives"] = (
            os.path.isdir(p[FOREIGN + "live-base"]) and "owned by a registered" in kept.get(
                p[FOREIGN + "live-base"], ""))
        res["a lane's suffixed dir stamped with the lane's job is reaped once no lane owns it"] = (
            not os.path.lexists(p[FOREIGN + "gone-verify"]) and p[FOREIGN + "gone-verify"] in deleted)
        res["a stamp naming another job than the dir's is kept as undecidable"] = (
            os.path.isdir(p[FOREIGN + "wrongjob"]) and "undecidable" in kept.get(
                p[FOREIGN + "wrongjob"], ""))
        res["a stamp naming a repository git cannot list is kept as undecidable"] = (
            os.path.isdir(p[FOREIGN + "lost"]) and "undecidable" in kept.get(p[FOREIGN + "lost"], ""))
        res["an unreadable stamp is kept as undecidable"] = (
            os.path.isdir(p[FOREIGN + "junk"]) and "undecidable" in kept.get(p[FOREIGN + "junk"], ""))
        res["a Hylla-named dir is still judged by Hylla's lanes, never another repository's"] = (
            not os.path.lexists(p["hylla-gate-lane-live"]))

        git(bage, "worktree", "remove", "--force", os.path.join(bage, "lanes", WT + "live"))
        rep = foreign_sweep(root, home, outside)
        res["the same foreign dir is reaped once its lane worktree is gone"] = (
            not os.path.lexists(p[FOREIGN + "live"])
            and any(x == p[FOREIGN + "live"] for x, _, _ in rep["deleted"]))

    with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-test-") as root, \
            tempfile.TemporaryDirectory() as outside:
        bage, home, p = foreign_world(root, outside)
        decoy = p["hylla-gate-lane-live"]
        rep = reap.reap_lane("live", root=root, repo=bage, prefix=FOREIGN)
        res["reap_lane refuses a foreign dir its registered lane owns"] = (
            os.path.isdir(p[FOREIGN + "live"])
            and any(x == p[FOREIGN + "live"] and "registered" in why for x, why in rep["refused"]))
        git(bage, "worktree", "remove", "--force", os.path.join(bage, "lanes", WT + "live"))
        rep = reap.reap_lane("live", root=root, repo=bage, prefix=FOREIGN)
        res["reap_lane deletes a foreign lane's dir once its worktree is gone"] = (
            not os.path.lexists(p[FOREIGN + "live"]) and p[FOREIGN + "live"] in rep["deleted"])
        res["reaping a foreign lane never touches the same-named Hylla lane's dir"] = (
            os.path.isdir(decoy) and all(decoy != x for x in rep["deleted"]))
        rep = reap.reap_lane("theirs", root=root, repo=bage, prefix=FOREIGN)
        res["reap_lane refuses a foreign dir whose stamp names another repository"] = (
            os.path.isdir(p[FOREIGN + "theirs"])
            and any(x == p[FOREIGN + "theirs"] and "another repository" in why
                    for x, why in rep["refused"]))

        res["the foreign prefix is the repository's name plus -gate-lane-"] = (
            reap.foreign_lane_prefix(bage) == FOREIGN)
        os.makedirs(os.path.join(outside, "src-lagom"))
        os.makedirs(os.path.join(outside, "src-hylla"))
        for name in ("lagom", "hylla"):
            other = bare_clone(outside, name)
            _, err = attempt(lambda o=other: reap.foreign_lane_prefix(o))
            res[f"a repository named {name!r} gets no lane prefix the sweep cannot see"] = (
                isinstance(err, reap.ReapError) and "SWEEP_PREFIXES" in str(err))
        saved_repo = reap.REPO
        try:
            reap.REPO = home
            res["this repository's lanes keep LANE_PREFIX"] = (
                reap.lane_prefix(home) == reap.LANE_PREFIX and reap.is_home(home))
            res["another repository's lanes take its own prefix"] = (
                reap.lane_prefix(bage) == FOREIGN and not reap.is_home(bage))
            # act: the checkout the suite runs in may not be a git repository at all.
            reap.REPO = os.path.join(outside, "not-a-repo")
            res["a REPO git cannot read makes no repository home"] = not reap.is_home(bage)
        finally:
            reap.REPO = saved_repo
        _, err = attempt(lambda: reap.lease(FOREIGN + "x", root=root, owner=os.getpid()))
        res["a lease cannot mint a foreign lane's name"] = (
            isinstance(err, reap.ReapError) and not os.path.lexists(os.path.join(root, FOREIGN + "x")))
    return res


for name, ok in run_foreign_cases().items():
    check(f"foreign lane: {name}", ok)

saved_read_owner = reap.read_lane_owner
reap.read_lane_owner = lambda target: (None, None)
try:
    _res = run_foreign_cases()
except Exception as e:  # noqa: BLE001
    _res = {"exc": repr(e)}
finally:
    reap.read_lane_owner = saved_read_owner
check("FALSIFIER owner stamp ignored turns the live foreign lane RED",
      not _res.get("a foreign lane dir its registered lane owns is kept, however idle", False),
      str(_res))

# CARGO PIN: the app's per-host include is written from the declared root, and only inside it.
pin_checkout = tempfile.mkdtemp(dir=BOX, prefix="pin-checkout-")
written = reap.write_cargo_pin(pin_checkout)
with open(written, encoding="utf-8") as fh:
    pinned = tomllib.loads(fh.read())
check("cargo-pin: defaults to the standing Tauri gate dir under the declared root",
      written == os.path.join(pin_checkout, ".hylla", "cargo-tauri.toml")
      and pinned == {"build": {"target-dir": os.path.join(os.path.realpath(BOX),
                                                          "hylla-gate-tauri")}}, str(pinned))
lane_dir = os.path.join(BOX, "hylla-gate-lane-pin-tauri")
reap.write_cargo_pin(pin_checkout, lane_dir)
with open(written, encoding="utf-8") as fh:
    check("cargo-pin: a lane's own dir is written as given",
          tomllib.loads(fh.read())["build"]["target-dir"] == lane_dir)
for bad in ("/private/tmp/hylla-gate-tauri", "relative/dir", BOX + "-evil/x"):
    _, err = attempt(lambda b=bad: reap.write_cargo_pin(pin_checkout, b))
    check(f"cargo-pin: {bad!r} outside the root is refused", isinstance(err, reap.ReapError),
          repr(err))
with declared(reap.SCRATCH_VAR, None):
    _, err = attempt(lambda: reap.write_cargo_pin(pin_checkout))
    check("cargo-pin: an undeclared root refuses rather than guessing",
          isinstance(err, reap.ReapError), repr(err))

# A sweep's open-file listing under a caller's PATH that lacks the system admin dirs (a trimmed
# shell's, a hook's): reap runs lsof by its own path, so the listing is still taken, never None,
# which would leave the sweep keeping everything.
trimmed = os.pathsep.join(d for d in os.environ.get("PATH", "").split(os.pathsep)
                          if os.path.realpath(d) not in ("/usr/sbin", "/sbin"))
check("system-path: control, lsof is not on the trimmed PATH",
      shutil.which("lsof", path=trimmed) is None, trimmed)
listing = subprocess.run(
    [sys.executable, "-B", "-c",
     "import sys; sys.path.insert(0, sys.argv[1]); import reap; "
     "t = reap.lsof_snapshot(); print('NONE' if t is None else "
     "'PROCS' if any(l.startswith('p') for l in t.splitlines()) else 'EMPTY')",
     os.path.dirname(os.path.abspath(__file__))],
    capture_output=True, text=True, env={**os.environ, "PATH": trimmed}, timeout=660)
check("system-path: reap's lsof listing is taken under a trimmed PATH",
      listing.returncode == 0 and listing.stdout.strip() == "PROCS",
      f"exit {listing.returncode}: {listing.stdout.strip()} {listing.stderr.strip()[-400:]}")

# A snapshot that is not lsof's whole `-Fn` listing is no snapshot (None keeps everything): read
# as one, garbage or a cut listing hides a holder, and the sweep deletes a dir in use.
SNAPSHOT_FAKES = {
    "garbage": "printf 'abc\\n'\nexit 0\n",
    "pid-plus-garbage": "printf 'p4242\\nf3\\nn/x\\njunk\\n'\nexit 0\n",
    "pid-not-a-number": "printf 'pabc\\nf3\\nn/x\\n'\nexit 0\n",
    "name-before-a-file": "printf 'p4242\\nn/x\\n'\nexit 0\n",
    "exit1-listed": "printf 'p4242\\nf3\\nn/x\\n'\nexit 1\n",
    "not-utf8": "printf 'p4242\\nf3\\nn/x\\377\\n'\nexit 0\n",
    # Real `lsof -Fn` gives each file exactly one `n` line, right after its `f` line, and no NUL.
    "blank-in-file": "printf 'p4242\\nf3\\n\\nn/x\\n'\nexit 0\n",
    "nul-in-name": "printf 'p4242\\nf3\\nn/x\\000y\\n'\nexit 0\n",
    "name-twice": "printf 'p4242\\nf3\\nn/x\\nn/y\\n'\nexit 0\n",
    "last-file-cut": "printf 'p4242\\nf3\\nn/x\\nf4\\n'\nexit 0\n",
    # Real lsof ends every answer with a newline, so one without it was cut short.
    "no-final-newline": "printf 'p4242\\nf3\\nn/x'\nexit 0\n",
    # Real lsof escapes a CR and ends lines with "\n" alone, so a raw CR is never its word.
    "cr-in-name": "printf 'p4242\\nf3\\nn/x\\rf4\\nn/y\\n'\nexit 0\n",
    "crlf": "printf 'p4242\\r\\nf3\\r\\nn/x\\r\\n'\nexit 0\n",
}
import lanetest  # noqa: E402 - reap reads its lsof path from it, as reap itself loads it

real_lsof = lanetest.LSOF
for name, body in SNAPSHOT_FAKES.items():
    fake = os.path.join(BOX, f"fake-lsof-snapshot-{name}")
    with open(fake, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(fake, 0o755)
    lanetest.LSOF = fake
    try:
        got, err = attempt(REAL_LSOF_SNAPSHOT)
    finally:
        lanetest.LSOF = real_lsof
    check(f"snapshot {name}: an answer that is not lsof's listing is no snapshot",
          got is None and err is None, f"{got!r} {err!r}")
good = os.path.join(BOX, "fake-lsof-snapshot-good")
with open(good, "w", encoding="utf-8") as fh:
    fh.write("#!/bin/sh\nprintf 'p4242\\nfcwd\\nn/\\nf3\\nn/x\\np17\\n'\nexit 0\n")
os.chmod(good, 0o755)
lanetest.LSOF = good
try:
    got, err = attempt(REAL_LSOF_SNAPSHOT)
finally:
    lanetest.LSOF = real_lsof
check("snapshot control: a well-formed listing is the snapshot",
      got == "p4242\nfcwd\nn/\nf3\nn/x\np17\n" and err is None, f"{got!r} {err!r}")

# A name holding a character str.splitlines breaks at is one line of lsof's listing
# (`lanetest.lsof_lines`): split there, its tail reads as garbage and the sweep keeps everything
# while such a name is open anywhere. Real lsof prints U+2028 and U+2029 raw and escapes the rest,
# so the real lsof proves those two and a stand-in proves each other one.
for name, octal in {"U+0085": "\\302\\205", "x0b": "\\013", "x0c": "\\014", "x1c": "\\034",
                    "x1d": "\\035", "x1e": "\\036", "U+2028": "\\342\\200\\250"}.items():
    fake = os.path.join(BOX, f"fake-lsof-snapshot-break-{name}")
    with open(fake, "w", encoding="utf-8") as fh:
        fh.write(f"#!/bin/sh\nprintf 'p4242\\nf3\\nn/x{octal}junk\\n'\nexit 0\n")
    os.chmod(fake, 0o755)
    lanetest.LSOF = fake
    try:
        got, err = attempt(REAL_LSOF_SNAPSHOT)
    finally:
        lanetest.LSOF = real_lsof
    check(f"snapshot break {name}: a name holding it is one line of the snapshot",
          got is not None and got.startswith("p4242\nf3\nn/x") and err is None, f"{got!r} {err!r}")
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-break-") as break_root:
    break_root = os.path.realpath(break_root)
    held_dir = os.path.join(break_root, "hylla-held", "debug")
    os.makedirs(held_dir)
    # Real lsof escapes a CR, so a CR name is taken too, never refused as a raw CR.
    for name, char in (("U+2028", chr(0x2028)), ("U+2029", chr(0x2029)), ("CR", "\r")):
        with open(os.path.join(break_root, f"evil{char}junk"), "w"), \
                open(os.path.join(held_dir, "w.log"), "w"):
            snap, err = attempt(REAL_LSOF_SNAPSHOT)
            held = reap._held_paths(snap, break_root) if snap is not None else None
        check(f"real lsof, a {name} name: the snapshot is taken and names the held dir",
              err is None and held is not None and held_dir in held,
              f"snapshot {'None' if snap is None else 'taken'}, held {held!r} {err!r}")

# The same rule for a listing a caller passes in (`lsof=`): text that is not lsof's `-Fn` listing
# is no snapshot, never "nothing held there", so the sweep keeps everything.
with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-held-") as held_root:
    held_root = os.path.realpath(held_root)
    inside = os.path.join(held_root, "hylla-held", "debug")
    for name, text in {
        "garbage-before-a-holder": f"p4242\nf3\njunk\nn{inside}\n",
        "name-before-a-file": f"p4242\nn{inside}\n",
        "name-twice": f"p4242\nf3\nn/x\nn{inside}\n",
        "blank-in-file": f"p4242\nf3\n\nn{inside}\n",
        "nul-in-name": f"p4242\nf3\nn{inside}\0x\n",
        "pid-not-a-number": f"pabc\nf3\nn{inside}\n",
        "no-final-newline": f"p4242\nf3\nn{inside}",
        "cr-in-name": f"p4242\nf3\nn/x\rf4\nn{inside}\n",
        "crlf": f"p4242\r\nf3\r\nn{inside}\r\n",
    }.items():
        got, err = attempt(lambda t=text: reap._held_paths(t, held_root))
        check(f"held paths {name}: a caller's text that is not lsof's listing is no snapshot",
              got is None and err is None, f"{got!r} {err!r}")
    got, err = attempt(lambda: reap._held_paths(f"p4242\nfcwd\nn{inside}\n", held_root))
    check("held paths control: a well-formed listing names the held dir and its ancestors",
          got == {inside, os.path.dirname(inside)} and err is None, f"{got!r} {err!r}")
    # One name holding U+2028 is one held path (`lanetest.lsof_lines`), never a second name.
    victim = os.path.join(held_root, "hylla-victim", "x")
    got, err = attempt(lambda: reap._held_paths(
        f"p4242\nf3\nn{held_root}/a{chr(0x2028)}n{victim}\n", held_root))
    check("held paths U+2028: a name's tail is no second held path",
          got == set() and err is None, f"{got!r} {err!r}")

# IDLE LANE CLEAN: the sweep cargo-cleans a REGISTERED lane's build dirs once the LANE — its
# worktree plus every dir it exactly owns — has sat past the declared idle window. The unit is the
# lane, not the dir, so a lane whose agent only reads for hours is judged by its newest change.
# `cargo clean` removes a build dir WHOLE (the next build recreates it); the worktree and the
# source are never touched, and the cost of a wrong guess is a rebuild, never work. Real cargo
# target dirs, since a `cargo clean` that silently did nothing is the failure to catch. A dir
# belongs to the LONGEST matching lane name, and only through `-`: a `.`-suffixed name is kept,
# never cleaned.
def copy_target(source, name, root):
    shutil.copytree(source, os.path.join(root, name), symlinks=True)


with tempfile.TemporaryDirectory(dir=BOX, prefix="reap-idle-") as root, \
        tempfile.TemporaryDirectory() as outside:
    repo = fresh_repo(outside)
    # cargo clean runs with cwd=repo, so the repo holds a manifest like the real one does.
    os.makedirs(os.path.join(repo, "src"))
    with open(os.path.join(repo, "Cargo.toml"), "w") as fh:
        fh.write('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
    with open(os.path.join(repo, "src", "lib.rs"), "w") as fh:
        fh.write("pub fn f() {}\n")
    git(repo, "add", "Cargo.toml", "src/lib.rs")
    git(repo, "commit", "-q", "-m", "manifest")

    # The build lands OUTSIDE the swept root, as a pristine source: cargo clean removes the
    # whole target dir (as it does for land.py and the standing gate dirs), so the sweep-2
    # prep re-copies from here instead of aging dirs the first sweep took away.
    pristine = os.path.join(outside, "probe-target")
    built = subprocess.run(["cargo", "build", "-q", "--offline"], cwd=repo, capture_output=True,
                           text=True, env={**os.environ, "CARGO_TARGET_DIR": pristine})
    if built.returncode:
        raise RuntimeError(f"could not build a real target dir: {built.stderr}")
    CARGO_NAMES = ("old", "old-tauri", "old-mobile", "held", "held-mobile", "dev-phone",
                   "dev-phone-tauri", "gone", "gone-tauri", "sym", "sym-tauri", "a", "a-tauri",
                   "a-rel", "warm", "warm-tauri", "edge", "past")
    for n in CARGO_NAMES:
        copy_target(pristine, f"hylla-gate-lane-{n}", root)
    # A dir cargo did not make, and a `.`-suffixed name: both keep, whatever the lane's age.
    mk(os.path.join(root, "hylla-gate-lane-old-docwarn"), os.path.join(root, "hylla-gate-lane-a.x"))
    JOBS = ("old", "warm", "held", "dev-phone", "gone", "sym", "a", "a-rel", "edge", "past")
    for job in JOBS:
        git(repo, "worktree", "add", "-q", "-b", BR + job, os.path.join(outside, "lanes", WT + job))
    outside_fresh = os.path.join(outside, "fresh-outside.txt")
    with open(outside_fresh, "w") as fh:
        fh.write("fresh\n")
    os.symlink(outside_fresh, os.path.join(outside, "lanes", WT + "sym", "link"))
    for job in JOBS:
        age(os.path.join(outside, "lanes", WT + job), 48)
    for name in os.listdir(root):
        age(os.path.join(root, name), 48)
    # The window's boundary: a lane 5.9 h old keeps (inside the 6 h window), a lane 6.1 h old
    # cleans (past it). Both sides of `age < idle_s` are watched, so a threshold the suite
    # cannot distinguish is impossible.
    for path in (os.path.join(outside, "lanes", WT + "edge"),
                 os.path.join(root, "hylla-gate-lane-edge")):
        age(path, 5.9)
    for path in (os.path.join(outside, "lanes", WT + "past"),
                 os.path.join(root, "hylla-gate-lane-past")):
        age(path, 6.1)
    # Freshness markers, applied after the aging: a-rel's agent is working (its worktree), warm's
    # agent touched one build dir, and the symlink's TARGET is fresh but the link itself is not.
    # Each marker is set 1 h old, never "now": a marker written after `NOW` has a future mtime,
    # and a negative age passes any threshold. The whole subtree is aged, because writing the
    # marker freshens its dirs too.
    with open(os.path.join(outside, "lanes", WT + "a-rel", "rel.txt"), "w") as fh:
        fh.write("now\n")
    age_recently(os.path.join(outside, "lanes", WT + "a-rel"))
    with open(os.path.join(root, "hylla-gate-lane-warm-tauri", "debug", "deps", "now.rlib"),
              "w") as fh:
        fh.write("now\n")
    age_recently(os.path.join(root, "hylla-gate-lane-warm-tauri"))
    with open(outside_fresh, "w") as fh:
        fh.write("fresh now\n")
    os.utime(outside_fresh, (NOW - 3600, NOW - 3600))
    # The gone lane: registered, but its worktree path provably absent (git still lists it).
    shutil.rmtree(os.path.join(outside, "lanes", WT + "gone"))
    registry = os.path.join(outside, "live.json")
    # live_units refuses an unreadable registry rather than guessing, so the file is written
    # the way the tooling writes it (sweep_world does the same).
    reap.live_add("NOLANE", registry)
    # Evidence: one dir cited only by a done card (swept), one by a live card (kept).
    reap.evidence("evdone", ["carddone7"], root=root)
    reap.evidence("evlive", ["cardlive9"], root=root)
    reap.evidence_done("carddone7", root=root)
    age(os.path.join(root, "hylla-evidence-evdone"), 48)
    age(os.path.join(root, "hylla-evidence-evlive"), 48)
    age(os.path.join(root, reap.CARDS_DONE_DIR), 48)

    # A later section rebinds the file's `listing` helper, so this one carries its own builder
    # with the same shape: lsof's `-Fn` text naming the held paths.
    def idle_listing(*paths):
        return lambda: "p4242\n" + "".join(f"fcwd\nn{p}\n" for p in paths)

    def run_idle(**kw):
        kw.setdefault("env", {reap.IDLE_VAR: "6"})
        kw.setdefault("lsof", idle_listing(os.path.join(root, "hylla-gate-lane-held-mobile",
                                                        "debug")))
        now = kw.pop("now", NOW)
        # The declared session root must exist (the other sections' worlds create theirs by
        # making dirs inside it); this world puts nothing there, so create it.
        os.makedirs(session_root_of(root), exist_ok=True)
        with declared(reap.SESSION_ROOT_VAR, session_root_of(root)):
            return reap.sweep(root=root, repo=repo, uid=UID, now=now, registry=registry, **kw)

    # Control, before any sweep: every cargo-made dir exists and holds rlibs. The path is
    # spelled with the prefix and asserted to EXIST, so a wrong path fails loudly here
    # instead of reading as "no rlibs" (the bug this control was added for).
    missing = [n for n in CARGO_NAMES
               if not os.path.isdir(os.path.join(root, f"hylla-gate-lane-{n}"))
               or not rlibs(os.path.join(root, f"hylla-gate-lane-{n}"))]
    check("idle lanes: control, every cargo-made dir exists with rlibs before any sweep",
          not missing, f"missing or bare: {missing}")

    lanes_cleaned_soon = ("hylla-gate-lane-old", "hylla-gate-lane-old-tauri",
                          "hylla-gate-lane-old-mobile", "hylla-gate-lane-held",
                          "hylla-gate-lane-gone", "hylla-gate-lane-gone-tauri",
                          "hylla-gate-lane-sym", "hylla-gate-lane-sym-tauri",
                          "hylla-gate-lane-a", "hylla-gate-lane-a-tauri",
                          "hylla-gate-lane-dev-phone", "hylla-gate-lane-past")
    dry = run_idle(dry_run=True)
    check("idle lanes: --dry-run names every dir it would clean, with sizes",
          sorted(os.path.basename(x) for x, _s, _w in dry.get("cleaned", []))
          == sorted(lanes_cleaned_soon)
          and all(s > 0 for _x, s, _w in dry.get("cleaned", [])), str(dry.get("cleaned")))
    check("idle lanes: --dry-run measures the idleness walk per lane, so the cost ships with a "
          "number", any("walk" in n and "old" in n for n in dry.get("notes", [])),
          str(dry.get("notes")))
    bare = [n for n in CARGO_NAMES
            if not rlibs(os.path.join(root, f"hylla-gate-lane-{n}"))]
    check("idle lanes: --dry-run cleans nothing", not bare, f"dirs without rlibs: {bare}")
    listed = reap.evidence_report(root=root, now=NOW)
    check("evidence: the report lists every evidence dir with sizes and ages",
          {os.path.basename(x) for x, _s, _a in listed} == {"hylla-evidence-evdone",
                                                           "hylla-evidence-evlive"},
          str(listed))
    _, err = attempt(lambda: reap.sweep(root=root, repo=repo, uid=UID, now=NOW,
                                        registry=registry, lsof=lambda: NOTHING_HELD, env={}))
    check("idle lanes: an undeclared idle window refuses before anything is touched",
          isinstance(err, reap.ReapError) and reap.IDLE_VAR in str(err), repr(err))

    rep = run_idle()
    cleaned = {os.path.basename(x) for x, _s, _w in rep.get("cleaned", [])}
    kept = {os.path.basename(x): w for x, w in rep.get("kept", [])}
    check("idle lanes: an idle registered lane's dirs are cargo-cleaned, sizes reported",
          cleaned == set(lanes_cleaned_soon)
          and all(not rlibs(os.path.join(root, n)) for n in lanes_cleaned_soon),
          f"cleaned={sorted(cleaned)}")
    check("idle lanes: cleaned dirs are gone whole; the worktree stays",
          os.path.isdir(os.path.join(outside, "lanes", WT + "old"))
          and all(not os.path.lexists(os.path.join(root, n)) for n in lanes_cleaned_soon), "")
    check("idle lanes: a FRESH lane keeps its dirs (the agent is working)",
          os.path.basename("hylla-gate-lane-a-rel") in kept
          and rlibs(os.path.join(root, "hylla-gate-lane-a-rel")), str(kept.get(
              "hylla-gate-lane-a-rel")))
    check("idle lanes: the LANE is the unit — one fresh build dir keeps the whole lane",
          all(f"hylla-gate-lane-warm{n}" in kept and rlibs(os.path.join(root, f"hylla-gate-lane-warm{n}"))
              for n in ("", "-tauri")), str({k: kept[k] for k in kept if "warm" in k}))
    check("idle lanes: a dir a process holds is kept while its lane's other dirs still clean",
          "hylla-gate-lane-held-mobile" in kept
          and rlibs(os.path.join(root, "hylla-gate-lane-held-mobile")), str(kept))
    check("idle lanes: the dev app's dir is never cleaned, however idle",
          "hylla-gate-lane-dev-phone-tauri" in kept
          and rlibs(os.path.join(root, "hylla-gate-lane-dev-phone-tauri")), str(kept))
    check("idle lanes: a registered worktree whose path is provably gone does not keep its dirs",
          "hylla-gate-lane-gone" in cleaned and "hylla-gate-lane-gone-tauri" in cleaned, str(cleaned))
    check("idle lanes: a dir cargo did not make is kept with its contents",
          "hylla-gate-lane-old-docwarn" in kept
          and os.path.isfile(os.path.join(root, "hylla-gate-lane-old-docwarn", "debug", "deps",
                                          "x.rlib")), str(kept))
    check("idle lanes: a symlink to a fresh file outside does not keep the lane fresh",
          "hylla-gate-lane-sym" in cleaned, str(cleaned))
    check("idle lanes: a `.`-suffixed name is kept, never cleaned",
          "hylla-gate-lane-a.x" in kept and os.path.isdir(os.path.join(root, "hylla-gate-lane-a.x")),
          str(kept))
    check("idle lanes: an owned dir that survives says its ownership, whatever kept it",
          all("owned by a registered" in kept.get(n, "") for n in
              ("hylla-gate-lane-a-rel", "hylla-gate-lane-warm", "hylla-gate-lane-warm-tauri",
               "hylla-gate-lane-held-mobile", "hylla-gate-lane-dev-phone-tauri",
               "hylla-gate-lane-old-docwarn", "hylla-gate-lane-a.x")),
          str({k: kept[k] for k in kept if k.startswith("hylla-gate-lane-")}))
    check("evidence: a dir cited only by done cards is swept; a live card's is kept",
          not os.path.exists(os.path.join(root, "hylla-evidence-evdone"))
          and os.path.isdir(os.path.join(root, "hylla-evidence-evlive")), "")
    check("idle lanes: a lane 5.9 h old sits inside the 6 h window and keeps",
          "hylla-gate-lane-edge" in kept
          and rlibs(os.path.join(root, "hylla-gate-lane-edge")), str(kept.get(
              "hylla-gate-lane-edge")))
    check("idle lanes: a lane 6.1 h old is past the window and cleans",
          "hylla-gate-lane-past" in cleaned, str(cleaned))

    # The direction reversed: a-rel idle, a fresh. The first sweep cargo-cleaned the idle
    # lanes' dirs — cargo clean removes the whole target dir — so a dir this prep ages is
    # re-copied from the pristine build ONLY when the sweep removed it: the control's kept
    # dirs keep their own bytes, and a faulted sweep's removed dirs are rebuilt so the rows
    # fail by name instead of crashing.
    for n in ("hylla-gate-lane-a", "hylla-gate-lane-a-tauri", "hylla-gate-lane-a-rel"):
        if not os.path.isdir(os.path.join(root, n)):
            copy_target(pristine, n, root)
        age(os.path.join(root, n), 48)
    age(os.path.join(outside, "lanes", WT + "a"), 48)
    age(os.path.join(outside, "lanes", WT + "a-rel"), 48)
    with open(os.path.join(outside, "lanes", WT + "a", "a.txt"), "a") as fh:
        fh.write("now\n")
    age_recently(os.path.join(outside, "lanes", WT + "a"))
    rep2 = run_idle()
    cleaned2 = {os.path.basename(x) for x, _s, _w in rep2.get("cleaned", [])}
    check("idle lanes: ownership resolves the other way round too",
          "hylla-gate-lane-a-rel" in cleaned2
          and "hylla-gate-lane-a" not in cleaned2
          and rlibs(os.path.join(root, "hylla-gate-lane-a"))
          and not rlibs(os.path.join(root, "hylla-gate-lane-a-rel")),
          f"cleaned={sorted(cleaned2)}")

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
