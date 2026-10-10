"""Versions, version ranges and lockfiles, shared by freshness.py and upstream_advisories.py.

A version or range this module cannot read raises VersionError. Its callers report that as a
problem, never as "no match": an unreadable range read as "covers nothing" is the fail-open that
let an advisory through in the first place.
"""

import re
import tomllib


class VersionError(ValueError):
    pass


_CORE = re.compile(r"^(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")


def parse(text):
    """A semver version as a sortable key. A missing minor or patch reads as 0 ("2.0" is 2.0.0),
    the way advisory ranges write them; build metadata is ignored, as semver orders it."""
    m = _CORE.match(text.strip())
    if not m:
        raise VersionError(f"`{text}` is not a version")
    major, minor, patch, pre = m.groups()
    nums = (int(major), int(minor or 0), int(patch or 0))
    if pre is None:
        # A release sorts after every prerelease of the same core.
        return nums + ((1,),)
    ids = []
    for part in pre.split("."):
        if not part:
            raise VersionError(f"`{text}` has an empty prerelease identifier")
        # Numeric identifiers sort below alphanumeric ones, and numerically among themselves.
        ids.append((0, int(part), "") if part.isdigit() else (1, 0, part))
    return nums + ((0, tuple(ids)),)


def is_prerelease(text):
    return parse(text)[3][0] == 0


_OPS = ("<=", ">=", "<", ">", "=")


def parse_range(text):
    """A GitHub advisory range (`>= 2.0.0, <= 2.11.5`, `<1.3`, `=1.4.0`, `1.2.3`) as a list of
    (operator, key). Anything else, an `||` included, raises."""
    if text is None or not str(text).strip():
        raise VersionError("empty range")
    if "||" in text:
        raise VersionError(f"`{text}` holds `||`, which this reader does not read")
    out = []
    for part in text.split(","):
        part = part.strip()
        op = next((o for o in _OPS if part.startswith(o)), "=")
        rest = part[len(op):].strip() if part.startswith(op) else part
        out.append((op, parse(rest)))
    return out


def in_range(version, constraints):
    v = parse(version)
    for op, bound in constraints:
        ok = {"<": v < bound, "<=": v <= bound, ">": v > bound, ">=": v >= bound,
              "=": v == bound}[op]
        if not ok:
            return False
    return True


def cargo_lock(path):
    """{name: {version}} from a Cargo.lock."""
    with open(path, "rb") as fh:
        data = tomllib.load(fh)
    out = {}
    for pkg in data.get("package", []):
        out.setdefault(pkg["name"], set()).add(pkg["version"])
    return out


def pnpm_lock(path):
    """({name: {version}}, [keys whose version is no registry version]) from a pnpm lockfile.

    pnpm 12 writes TWO YAML documents, the first holding only pnpm itself; both are read. Keys are
    read under `packages:` and `snapshots:`, where a snapshot key may carry a peer suffix in
    parentheses. A key resolving to a tarball, git or file source is returned separately, because
    no version range can be judged against it.
    """
    out, other = {}, []
    section = None
    with open(path, encoding="utf-8") as fh:
        for raw in fh:
            line = raw.rstrip("\n")
            if line == "---":
                section = None
                continue
            if line and not line.startswith(" ") and not line.startswith("#"):
                section = line.split(":", 1)[0]
                continue
            if section not in ("packages", "snapshots"):
                continue
            if not line.startswith("  ") or line.startswith("   ") or not line.rstrip().endswith(
                    (":", "{}")):
                continue
            key = line.strip()
            key = key[:-2].rstrip() if key.endswith("{}") else key
            key = key.rstrip(":").strip().strip("'\"")
            key = key.split("(", 1)[0]
            at = key.rfind("@")
            if at <= 0:
                other.append(key)
                continue
            name, version = key[:at], key[at + 1:]
            try:
                parse(version)
            except VersionError:
                other.append(key)
                continue
            out.setdefault(name, set()).add(version)
    return out, sorted(set(other))
