"""targetgc.py against a THROWAWAY declared scratch root holding synthetic cargo build dirs.

The real scratch is never a candidate: CASCADE_SCRATCH_ROOT is declared as the test box and
initialised with its marker, CASCADE_REAP_CONFINE_ROOT confines the module to it, and every call
passes a dir inside it. The tool deletes nothing by construction, so the load-bearing cases are that
it stays read-only, that its unit identity separates live siblings from duplicates, and that every
undecidable entry is reported rather than counted. The falsifier section re-runs cases with ONE
guard knocked out and requires them to go RED.
"""

import atexit
import contextlib
import io
import json
import os
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402
import targetgc  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="targetgc-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = BOX
for _v in (reap.SESSION_ROOT_VAR, reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)
reap.init_root(BOX)

# Spelled out, not read from targetgc, so a falsifier widening the tool's set cannot widen the test.
IDENTITY = ("features", "declared_features", "target", "profile", "path", "rustflags", "config",
            "compile_kind")
checks = []


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001
        return None, e


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)


def unit(build, pkg, h, kind="lib", crate=None, deps="a", ident=None, profile="debug"):
    """One synthetic cargo unit: its fingerprint dir plus its deps/ artifacts."""
    crate = crate or pkg.replace("-", "_")
    data = {f: ("[]" if f in ("features", "declared_features", "rustflags") else 1)
            for f in IDENTITY}
    data.update(ident or {})
    data["rustc"] = 1
    data["deps"] = deps
    fp = os.path.join(build, profile, ".fingerprint", f"{pkg}-{h}")
    write(os.path.join(fp, f"{kind}-{crate}.json"), json.dumps(data))
    write(os.path.join(fp, "invoked.timestamp"), "x")
    write(os.path.join(build, profile, "deps", f"lib{crate}-{h}.rlib"), "x" * 1024)
    write(os.path.join(build, profile, "deps", f"{crate}-{h}.d"), "x")
    return fp


def build_dir(name):
    path = os.path.join(BOX, name)
    write(os.path.join(path, "CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55")
    return path


def snapshot(path):
    return sorted(os.path.join(d, f) for d, _s, fs in os.walk(path) for f in fs)


def groups(rep):
    return sorted((pkg, kind, len(h)) for pkg, kind, h in rep["groups"])


def why(rep):
    return " | ".join(f"{p}::{w}" for p, w in rep["undecidable"])


# ---------------------------------------------------------------- the core rule

b = build_dir("hylla-gate-lane-alpha")
unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
before = snapshot(b)
rep = targetgc.duplication(b)
check("two hashes differing only in `deps` are one duplicated configuration",
      groups(rep) == [("serde", "lib-serde.json", 2)], groups(rep))
check("the reported bytes are all-but-one member, not the whole group",
      1024 <= rep["bytes"] < 2100, rep["bytes"])
check("reporting is read-only: not one file changed", snapshot(b) == before)

b = build_dir("hylla-gate-lane-beta")
unit(b, "serde", "c" * 16, ident={"features": '["std"]'})
unit(b, "serde", "d" * 16, ident={"features": '["std", "derive"]'})
check("two FEATURE sets of one crate are separate live units, never a duplicate",
      targetgc.duplication(b)["groups"] == [])

b = build_dir("hylla-gate-lane-gamma")
unit(b, "serde", "e" * 16, ident={"compile_kind": 0})
unit(b, "serde", "f" * 16, ident={"compile_kind": 7})
check("a host unit beside a target unit is not a duplicate",
      targetgc.duplication(b)["groups"] == [])

b = build_dir("hylla-gate-lane-eps")
unit(b, "serde", "a" * 16, kind="lib")
unit(b, "serde", "b" * 16, kind="test")
check("a lib unit and a test unit of one crate are different units",
      targetgc.duplication(b)["groups"] == [])

b = build_dir("hylla-gate-lane-bs")
unit(b, "serde", "a" * 16, kind="run-build-script", crate="build_script_build", deps="old")
unit(b, "serde", "b" * 16, kind="run-build-script", crate="build_script_build", deps="new")
rep = targetgc.duplication(b)
check("build-script units are never counted: their state is shared per package",
      rep["groups"] == [] and "build-script" in why(rep), why(rep))

b = build_dir("hylla-gate-lane-zeta")
unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
write(os.path.join(b, "debug", "deps", f"libmystery-{'9' * 16}.rlib"), "x")
rep = targetgc.duplication(b)
check("a deps entry no fingerprint unit claims is reported undecidable",
      "no fingerprint unit claims" in why(rep), why(rep))

b = build_dir("hylla-gate-lane-eta")
fp = unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
write(os.path.join(fp, "lib-serde.json"), "{ this is not json")
rep = targetgc.duplication(b)
check("an unparseable fingerprint JSON is undecidable, not a duplicate",
      rep["groups"] == [] and "unreadable" in why(rep), why(rep))

b = build_dir("hylla-gate-lane-many")
for i, h in enumerate(("1", "2", "3", "4")):
    unit(b, "hylla-mcp", h * 16, kind="test", crate="hylla_mcp", deps=f"gen{i}")
rep = targetgc.duplication(b)
check("a four-generation group reports three members' worth of bytes",
      groups(rep) == [("hylla-mcp", "test-hylla_mcp.json", 4)] and 3072 <= rep["bytes"] < 4200,
      f"{groups(rep)} {rep['bytes']}")

# ---------------------------------------------------------------- what it refuses to enter

plain = os.path.join(BOX, "hylla-not-a-build-dir")
os.makedirs(os.path.join(plain, "src"), exist_ok=True)
write(os.path.join(plain, "src", "main.rs"), "fn main() {}")
_o, e = attempt(lambda: targetgc.duplication(plain))
check("a dir carrying none of cargo's marks is refused, never entered",
      isinstance(e, targetgc.TargetGcError), str(e))
out = targetgc.survey(dirs=[plain], root=BOX)
check("survey reports that refusal rather than raising",
      out["dirs"] == [] and out["refused"] and "cargo" in out["refused"][0][1], out["refused"])

outside = tempfile.mkdtemp(dir="/private/tmp", prefix="targetgc-outside-")
atexit.register(shutil.rmtree, outside, True)
write(os.path.join(outside, "CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55")
unit(outside, "serde", "a" * 16, deps="old")
unit(outside, "serde", "b" * 16, deps="new")
out = targetgc.survey(dirs=[outside], root=BOX)
check("a build dir outside the declared scratch root is refused",
      out["dirs"] == [] and "outside the declared scratch root" in out["refused"][0][1],
      out["refused"])

b = build_dir("hylla-gate-lane-kappa")
unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
link = os.path.join(b, "debug", "deps", f"libevil-{'1' * 16}.rlib")
os.symlink(os.path.join(outside, "debug"), link)
targetgc.duplication(b)
check("a symlink in deps/ is never followed and never touched",
      os.path.islink(link) and os.path.isdir(os.path.join(outside, "debug")))

# The standing dirs are ordinary build dirs to a MEASUREMENT, and hold most of the duplication.
b = build_dir("hylla-gate")
unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
before = snapshot(b)
check("a standing gate dir is measured, and nothing in it is altered",
      targetgc.duplication(b)["groups"] and snapshot(b) == before)

# ---------------------------------------------------------------- the entry-point lock

check("no entry point can delete: the module exposes no removal call",
      not any(hasattr(targetgc, n) for n in ("collect", "gc", "sweep", "_remove", "_delete")),
      [n for n in ("collect", "gc", "sweep", "_remove", "_delete") if hasattr(targetgc, n)])
source = open(targetgc.__file__, encoding="utf-8").read()
check("...and it imports no removal primitive",
      "rmtree" not in source and "os.unlink" not in source and "os.remove" not in source)
with contextlib.redirect_stderr(io.StringIO()):
    for argv in ([], ["gc", BOX], ["sweep"], ["nonsense"]):
        check(f"CLI refuses {argv}", targetgc.main(argv) == 2)

# ---------------------------------------------------------------- path guard, directly

b = build_dir("hylla-gate-lane-mu")
unit(b, "serde", "a" * 16)
for path, what in (
    (b, "the build dir itself"),
    (os.path.join(b, "debug"), "a profile dir"),
    (os.path.join(b, "debug", "deps"), "a container dir"),
    (os.path.join(b, "debug", ".fingerprint"), "the fingerprint container"),
    (os.path.join(b, "debug", "incremental", f"x-{'a' * 16}"), "an incremental dir"),
    (os.path.join(b, "debug", "deps", "no-hash-here.rlib"), "an unhashed name"),
    (os.path.join(b, "debug", "deps", "sub", f"libserde-{'a' * 16}.rlib"), "a nested path"),
    (os.path.join(outside, "debug", "deps", f"libserde-{'a' * 16}.rlib"), "a path outside"),
):
    check(f"countable() rejects {what}", targetgc.countable(path, b) is not None,
          f"{path} -> {targetgc.countable(path, b)}")
check("countable() accepts a real artifact entry",
      targetgc.countable(os.path.join(b, "debug", "deps", f"libserde-{'a' * 16}.rlib"), b) is None)

# ---------------------------------------------------------------- falsifiers


def falsify(name, patch, restore, must_hold):
    patch()
    try:
        red = not must_hold()
    except Exception:  # noqa: BLE001
        red = True
    finally:
        restore()
    check(f"falsifier: {name}", red, "guard removed and the case still passed")


def feature_sets_stay_separate():
    box = build_dir("falsify-identity")
    unit(box, "serde", "c" * 16, ident={"features": '["std"]'})
    unit(box, "serde", "d" * 16, ident={"features": '["std", "derive"]'})
    return targetgc.duplication(box)["groups"] == []


saved_identity = targetgc.IDENTITY
falsify("dropping `features` from the unit identity merges two live feature sets",
        lambda: setattr(targetgc, "IDENTITY", tuple(f for f in saved_identity if f != "features")),
        lambda: setattr(targetgc, "IDENTITY", saved_identity), feature_sets_stay_separate)

saved_bs = targetgc.BUILD_SCRIPT
falsify("a build-script marker that matches nothing lets build-script units be counted",
        lambda: setattr(targetgc, "BUILD_SCRIPT", "\0never"),
        lambda: setattr(targetgc, "BUILD_SCRIPT", saved_bs),
        lambda: targetgc.duplication(os.path.join(BOX, "hylla-gate-lane-bs"))["groups"] == [])

saved_parse = targetgc._parse
falsify("a hash parser that accepts any name makes unhashed files countable",
        lambda: setattr(targetgc, "_parse", lambda n: (n, "0" * 16, "")),
        lambda: setattr(targetgc, "_parse", saved_parse),
        lambda: targetgc.countable(os.path.join(BOX, "hylla-gate-lane-mu", "debug", "deps",
                                                "no-hash-here.rlib"),
                                   os.path.join(BOX, "hylla-gate-lane-mu")) is not None)

# ---------------------------------------------------------------- CLI

b = build_dir("hylla-gate-lane-cli")
unit(b, "serde", "a" * 16, deps="old")
unit(b, "serde", "b" * 16, deps="new")
before = snapshot(b)
buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    code = targetgc.main(["report", b, "--verbose"])
check("CLI report names the dir, the group, and says REPORT ONLY",
      code == 0 and b in buf.getvalue() and "serde" in buf.getvalue()
      and "REPORT ONLY" in buf.getvalue() and snapshot(b) == before, buf.getvalue())

check("build_dirs finds cargo build dirs under the root and skips plain dirs",
      os.path.join(BOX, "hylla-gate-lane-alpha") in targetgc.build_dirs(BOX)
      and os.path.join(BOX, "hylla-not-a-build-dir") not in targetgc.build_dirs(BOX))

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
