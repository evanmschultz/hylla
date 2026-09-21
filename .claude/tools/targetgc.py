"""MEASURE duplicated cargo artifacts. REPORT ONLY — collecting them is not decidable on disk.

Cargo has no target GC (rust-lang/cargo#13136, open) and a build dir grows one artifact set per unit
configuration forever. Measured here: 22.28 GiB of the standing workspace gate dir is duplicate
configurations of units it already holds. The waste is real, so this tool quantifies it.

WHY THIS TOOL DELETES NOTHING, and why no version of it may without a new input.
Cargo names artifacts `<stem>-<16 hex>`, the unit's `-C metadata`. Several hashes per crate name are
normal and often ALL LIVE at once: one per feature resolution, profile, host/target kind. Cargo's own
per-unit record, `<profile>/.fingerprint/<pkg>-<hash>/<kind>.json`, carries what the unit IS —
`features`, `declared_features`, `target`, `profile`, `path`, `rustflags`, `config`, `compile_kind`,
plus `rustc` and `deps`. Two hashes agreeing on all of those but `deps` LOOK superseded. Measured on
two `hylla-model` units that were BOTH live at the same moment, under two workspace selections:

    hylla-model-506759cabcbc946c  features [] profile 9064458550379966240 target 2135022745202838241
    hylla-model-e8a3ec91b12af91f  features [] profile 9064458550379966240 target 2135022745202838241
    ... identical in every field including `rustc`; only `deps` differs.

A superseded generation differs in exactly the same single field. So the fingerprint cannot separate
"a second live configuration" from "last week's build", and MTIME cannot either: whichever
configuration ran most recently carries the newest timestamps, and cargo does NOT refresh a fresh
unit's `invoked.timestamp` (measured), so no timestamp anywhere means "last used".

BOTH deletion rules were built and executed against a real build dir, and both went red:
  - newest-per-unit-key, cutoff 0: collected 5 units, freed 1.9 MiB, and the NEXT run of the
    most-recently-built configuration rebuilt 14 units. Three of the five were in NO live set at all
    — removing a build-script unit re-runs the script, its output fingerprint changes, and every
    dependant goes dirty ("info of dependency `serde` changed").
  - the same rule with build-script units excluded: collected 2, freed 1.8 MiB, and the same
    configuration rebuilt 4 — cargo's own `--message-format=json` live set showed both collected
    hashes were IN USE by it.
Nothing was corrupted either time; cargo rebuilt and finished clean. The cost is compile time, not
data. But a reaper that reports success while deleting live artifacts is worse than none, so the
verbs that would do it are absent rather than defaulted off.

WHAT WOULD MAKE IT SOUND: a recorded live set. `cargo <cmd> --message-format=json` emits a
compiler-artifact message for EVERY unit in the plan, fresh ones included, carrying real filenames —
authoritative, and available only per invocation. A ledger appended by whatever runs cargo here, of
each invocation's hashes and time, makes "in no configuration used in N days" decidable, and the
standing gate dirs run only a handful of configurations. Wiring that into how cargo is invoked is a
design fork, not an implementation detail: it is the developer's call, and it is the reason this
file stops at measurement.

WHAT ALREADY RECLAIMS SOUNDLY: `reap.py sweep` (whole dirs no lane or process owns) and
`reap.py sweep --trim-standing` (`*/incremental`, `llvm-cov-target`, `doc` — cargo rebuilds them).

REFUSALS, each standing alone, so this stays read-only by construction as well as by intent:
  - every dir must lie inside the marker-verified CASCADE_SCRATCH_ROOT (`reap.py root`)
  - a dir carrying none of cargo's marks is refused, never entered
  - only `<profile>/{deps,build,.fingerprint}` direct children whose name parses as `<stem>-<16 hex>`
    are ever counted; a deps entry no fingerprint unit claims is undecidable and reported as such
  - an unreadable or unparseable fingerprint JSON makes that hash undecidable
  - build-script units are never counted as duplicates: their state is shared per package

    python3 -B targetgc.py report [<dir>...]   read-only; duplication per build dir
"""

import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

# Cargo formats `-C metadata` as exactly 16 lowercase hex digits.
HASHED = re.compile(r"^(?P<stem>.+)-(?P<hash>[0-9a-f]{16})(?P<ext>\..*)?$")
ARTIFACT_DIRS = ("deps", "build")
FINGERPRINT = ".fingerprint"
BUILD_SCRIPT = "build-script"
# What a unit IS. `rustc` and `deps` are excluded: they are the only fields a second live
# configuration differs in, which is why duplication here is reported and never acted on.
IDENTITY = ("features", "declared_features", "target", "profile", "path", "rustflags", "config",
            "compile_kind")


class TargetGcError(RuntimeError):
    pass


def _profile_names(path):
    try:
        return sorted(e.name for e in os.scandir(path)
                      if e.is_dir(follow_symlinks=False) and not e.name.startswith("."))
    except OSError:
        return []


def is_build_dir(path):
    """True when `path` carries cargo's own marks. A dir without them is never entered."""
    if os.path.islink(path) or not os.path.isdir(path):
        return False
    if os.path.isfile(os.path.join(path, "CACHEDIR.TAG")):
        return True
    return any(os.path.isdir(os.path.join(path, p, FINGERPRINT)) for p in _profile_names(path))


def build_dirs(root=None):
    """Every cargo build dir directly under the scratch root, standing gate dirs included."""
    root = reap.scratch_root() if root is None else root
    return [os.path.join(root, n) for n in sorted(os.listdir(root))
            if is_build_dir(os.path.join(root, n))]


def _parse(name):
    m = HASHED.match(name)
    return (m.group("stem"), m.group("hash"), m.group("ext") or "") if m else None


def unit_key(fp_dir):
    """(pkg, kind, identity...) for a fingerprint dir, or None when it cannot be read.

    None is the fail-closed answer: an unreadable unit is never counted as a duplicate of anything.
    """
    parsed = _parse(os.path.basename(fp_dir))
    if not parsed or os.path.islink(fp_dir) or not os.path.isdir(fp_dir):
        return None
    try:
        jsons = sorted(e.name for e in os.scandir(fp_dir)
                       if e.is_file(follow_symlinks=False) and e.name.endswith(".json"))
    except OSError:
        return None
    # Exactly one unit per fingerprint dir; anything else is a shape this does not model.
    if len(jsons) != 1 or BUILD_SCRIPT in jsons[0]:
        return None
    try:
        with open(os.path.join(fp_dir, jsons[0]), encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError, UnicodeDecodeError):
        return None
    if not isinstance(data, dict) or any(f not in data for f in IDENTITY):
        return None
    return (parsed[0], jsons[0]) + tuple(json.dumps(data[f], sort_keys=True) for f in IDENTITY)


def countable(path, build_dir):
    """Why `path` is not a countable artifact entry, or None.

    Nothing shallower than `<profile>/<container>/<entry>` can be named, so a build dir, a profile
    dir and a container dir can never be reached through here.
    """
    real_build = os.path.realpath(build_dir)
    container = os.path.dirname(path)
    if os.path.islink(container) or os.path.islink(path):
        return "symlink: its target is never followed"
    real = os.path.realpath(path)
    if not real.startswith(real_build + os.sep):
        return f"resolves outside {build_dir}"
    parts = os.path.relpath(real, real_build).split(os.sep)
    if len(parts) != 3:
        return f"not a <profile>/<container>/<entry> path under {build_dir}"
    if parts[1] not in ARTIFACT_DIRS + (FINGERPRINT,):
        return f"container {parts[1]} is not deps, build or {FINGERPRINT}"
    if os.path.realpath(container) != os.path.join(real_build, parts[0], parts[1]):
        return f"not a direct child of {parts[0]}/{parts[1]}"
    if not _parse(os.path.basename(path)):
        return "name is not <stem>-<16 hex>"
    return None


def _size(path):
    if os.path.islink(path):
        return 0
    if not os.path.isdir(path):
        try:
            return os.lstat(path).st_size
        except OSError:
            return 0
    total = 0
    for dirpath, _dirnames, filenames in os.walk(path):
        for f in filenames:
            try:
                total += os.lstat(os.path.join(dirpath, f)).st_size
            except OSError:
                pass
    return total


def duplication(build_dir):
    """{"groups": [(key, [hashes])], "bytes": int, "undecidable": [(path, why)]} for one build dir.

    `bytes` is what every member of a duplicate group BUT ONE occupies: the ceiling on what a sound
    collector could ever give back, never a plan to delete any particular one of them.
    """
    if not is_build_dir(build_dir):
        raise TargetGcError(f"{build_dir!r} carries none of cargo's marks; refusing to enter it")
    report = {"groups": [], "bytes": 0, "undecidable": [], "units": 0}
    for name in _profile_names(build_dir):
        profile = os.path.join(build_dir, name)
        fp_root = os.path.join(profile, FINGERPRINT)
        if not os.path.isdir(fp_root) or os.path.islink(fp_root):
            continue
        units, claimed = {}, set()
        for entry in sorted(os.scandir(fp_root), key=lambda e: e.name):
            if countable(entry.path, build_dir):
                report["undecidable"].append((entry.path, countable(entry.path, build_dir)))
                continue
            claimed.add(_parse(entry.name)[1])
            key = unit_key(entry.path)
            if key is None:
                report["undecidable"].append((entry.path, "unreadable, unmodelled, or a "
                                                          "build-script unit"))
                continue
            units.setdefault(key, []).append((_parse(entry.name)[1], entry.path))
        report["units"] += sum(len(v) for v in units.values())

        by_hash = {}
        for key, items in units.items():
            for h, path in items:
                by_hash[h] = (key, [path])
        for kind in ARTIFACT_DIRS:
            container = os.path.join(profile, kind)
            if os.path.islink(container) or not os.path.isdir(container):
                continue
            for entry in sorted(os.scandir(container), key=lambda e: e.name):
                parsed = _parse(entry.name)
                if not parsed or countable(entry.path, build_dir):
                    continue
                if parsed[1] in by_hash:
                    by_hash[parsed[1]][1].append(entry.path)
                elif parsed[1] not in claimed:
                    report["undecidable"].append(
                        (entry.path, "no fingerprint unit claims this hash"))

        for key, items in sorted(units.items()):
            if len(items) < 2:
                continue
            sizes = sorted((sum(_size(p) for p in by_hash[h][1]), h) for h, _ in items)
            report["groups"].append((key[0], key[1], [h for _, h in sizes]))
            report["bytes"] += sum(s for s, _ in sizes[:-1])
    return report


def survey(dirs=None, root=None):
    """Duplication per build dir. Reads only; every refusal is reported rather than raised."""
    root_real = os.path.realpath(reap.scratch_root() if root is None else root)
    out = {"dirs": [], "refused": [], "bytes": 0}
    for build_dir in (build_dirs(root_real) if dirs is None else list(dirs)):
        if not reap._inside(build_dir, root_real):
            out["refused"].append((build_dir, f"outside the declared scratch root {root_real}"))
            continue
        try:
            rep = duplication(build_dir)
        except (TargetGcError, OSError) as e:
            out["refused"].append((build_dir, str(e)))
            continue
        out["dirs"].append((build_dir, rep))
        out["bytes"] += rep["bytes"]
    return out


def _gib(n):
    return f"{n / 2**30:.2f} GiB"


def _print(out, verbose=False):
    for build_dir, rep in out["dirs"]:
        print(f"{build_dir}: {len(rep['groups'])} duplicated unit configurations across "
              f"{rep['units']} units, {_gib(rep['bytes'])} held by all-but-one member; "
              f"{len(rep['undecidable'])} undecidable entries")
        if verbose:
            for pkg, kind, hashes in rep["groups"]:
                print(f"  {pkg} {kind}: {len(hashes)} hashes {' '.join(hashes)}")
            for path, why in rep["undecidable"]:
                print(f"  undecidable {path}: {why}")
    for path, why in out["refused"]:
        print(f"refused {path}: {why}")
    print(f"TOTAL duplicated-configuration bytes: {_gib(out['bytes'])} — REPORT ONLY; which member "
          "of a group is live is not decidable from disk (see this file's header)")
    return 0


def main(argv):
    opts = list(argv)
    verbose = "--verbose" in opts
    if verbose:
        opts.remove("--verbose")
    if opts and opts[0] == "report":
        return _print(survey(dirs=opts[1:] or None), verbose)
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (TargetGcError, reap.ReapError) as e:
        print(f"targetgc: {e}", file=sys.stderr)
        sys.exit(1)
