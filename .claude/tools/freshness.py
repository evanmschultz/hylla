"""Freshness report: every exact pin against the newest stable release older than 72 hours.

    python3 -B .claude/tools/freshness.py [--out <file>] [--json <file>]

Reads the exact pins (`=X.Y.Z`) in every Cargo manifest the three shipped graphs reach (the root
workspace and its members, app/src-tauri, mobile/src-tauri, and every path dependency they
follow), and the exact versions in app/package.json and mobile/package.json. For each, it asks
crates.io or the npm registry for every release and prints the pin, the newest eligible release,
its age, whether the pin itself is yanked or deprecated, and any newer release still inside the
72-hour window.

ELIGIBLE (the build skill's freshness rule): not a prerelease, not yanked or deprecated, published at least 72
hours ago. REPORT ONLY: it changes no manifest and no lockfile; moving a pin stays the
orchestrator's. Exit 0: every pin was read. Exit 1: a registry could not be read for at least one
pin, so the report is incomplete. Exit 2: usage.

Also listed, because the exact-pin rule (DL-357) is broken by each: registry requirements that
are not exact. Named and not judged: git and path dependencies (`cargo xtask owned-pins` checks
the owned git pins), npm peer dependencies, and pins outside these manifests (workflow tools,
toolchains, pnpm overrides).
"""

import collections
import datetime
import glob
import json
import os
import re
import sys
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import depversions  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CARGO_ROOTS = ["Cargo.toml", "app/src-tauri/Cargo.toml", "mobile/src-tauri/Cargo.toml"]
PACKAGE_JSONS = ["app/package.json", "mobile/package.json"]
CRATES = "https://crates.io/api/v1/crates"
NPM = "https://registry.npmjs.org"
WINDOW = datetime.timedelta(hours=72)
# One request: a bound on a hang. A full npm document runs to megabytes, so it is not tight.
TIMEOUT_S = 30
# crates.io's data-access policy: at most one request per second, and a User-Agent that names the
# application and, it suggests, a way to reach its owner.
CRATES_PAUSE_S = 1.0
UA = "hylla-freshness-report (+https://github.com/hylla-io)"
MAX_PAGES = 100
DEP_TABLES = ("dependencies", "dev-dependencies", "build-dependencies", "dev_dependencies",
              "build_dependencies")
NPM_SECTIONS = ("dependencies", "devDependencies", "optionalDependencies")
EXACT = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")

Pin = collections.namedtuple("Pin", "eco name version where")


class FetchError(RuntimeError):
    pass


def _rel(root, path):
    return os.path.relpath(path, root).replace(os.sep, "/")


def _tables(doc):
    """(section label, {name: spec}) for every dependency table in one manifest."""
    for t in DEP_TABLES:
        if isinstance(doc.get(t), dict):
            yield t, doc[t]
    ws = doc.get("workspace", {})
    if isinstance(ws.get("dependencies"), dict):
        yield "workspace.dependencies", ws["dependencies"]
    for cfg, body in (doc.get("target") or {}).items():
        for t in DEP_TABLES:
            if isinstance(body.get(t), dict):
                yield f"target.{cfg}.{t}", body[t]


def cargo_pins(root, roots=None):
    """(pins, loose, skipped) over every manifest the declared roots reach."""
    root = os.path.realpath(root)
    queue = [os.path.join(root, r) for r in (roots or CARGO_ROOTS)]
    seen, pins, loose, skipped = set(), {}, [], []
    while queue:
        manifest = os.path.realpath(queue.pop(0))
        if manifest in seen or not os.path.isfile(manifest):
            continue
        seen.add(manifest)
        here = os.path.dirname(manifest)
        rel = _rel(root, manifest)
        with open(manifest, "rb") as fh:
            doc = tomllib.load(fh)
        ws = doc.get("workspace") or {}
        excluded = {os.path.realpath(os.path.join(here, e)) for e in ws.get("exclude", [])}
        for pattern in ws.get("members", []):
            for d in sorted(glob.glob(os.path.join(here, pattern))):
                if os.path.realpath(d) not in excluded:
                    queue.append(os.path.join(d, "Cargo.toml"))
        for section, deps in _tables(doc):
            for key, spec in deps.items():
                spec = {"version": spec} if isinstance(spec, str) else (spec or {})
                name = spec.get("package", key)
                where = f"{rel}:{section}"
                if spec.get("path"):
                    # Built from the tree, whatever `version` it also carries for publishing.
                    target = os.path.realpath(os.path.join(here, spec["path"]))
                    if target.startswith(root + os.sep):
                        queue.append(os.path.join(target, "Cargo.toml"))
                    continue
                if spec.get("workspace") is True:
                    continue
                if spec.get("git"):
                    ref = spec.get("tag") or spec.get("rev") or spec.get("branch") or "no ref"
                    skipped.append(f"{where}: {name} (git {ref})")
                    continue
                req = spec.get("version")
                if req is None:
                    continue
                req = str(req).strip()
                if req.startswith("=") and EXACT.match(req[1:].strip()):
                    v = req[1:].strip()
                    pins.setdefault(("crates.io", name, v), []).append(where)
                else:
                    loose.append((name, req, where))
    out = [Pin(e, n, v, w) for (e, n, v), w in sorted(pins.items())]
    return out, loose, skipped


def npm_pins(root, files=None):
    """(pins, loose, skipped) over the declared package.json files."""
    pins, loose, skipped = {}, [], []
    for rel in files or PACKAGE_JSONS:
        with open(os.path.join(root, rel), encoding="utf-8") as fh:
            doc = json.load(fh)
        for section in NPM_SECTIONS:
            for name, spec in (doc.get(section) or {}).items():
                where = f"{rel}:{section}"
                if isinstance(spec, str) and EXACT.match(spec.strip()):
                    pins.setdefault(("npm", name, spec.strip()), []).append(where)
                else:
                    loose.append((name, spec, where))
        peers = doc.get("peerDependencies") or {}
        if peers:
            skipped.append(f"{rel}:peerDependencies ({len(peers)}): ranges by design, not judged")
    out = [Pin(e, n, v, w) for (e, n, v), w in sorted(pins.items())]
    return out, loose, skipped


def http_get(url):
    req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=TIMEOUT_S) as resp:
            return json.load(resp)
    except (OSError, ValueError) as e:
        raise FetchError(f"{url}: {e}") from None


def _ts(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00")) if text else None


def crate_releases(name, get):
    """[(version, published, withdrawn)] for a crate, every page."""
    base = f"{CRATES}/{urllib.parse.quote(name, safe='')}/versions"
    url, out = f"{base}?per_page=100", []
    for _ in range(MAX_PAGES):
        data = get(url)
        for v in data.get("versions", []):
            out.append((v["num"], _ts(v.get("created_at")), bool(v.get("yanked"))))
        nxt = (data.get("meta") or {}).get("next_page")
        if not nxt:
            return out
        url = base + nxt
    raise FetchError(f"{name}: more than {MAX_PAGES} pages of versions")


def npm_releases(name, get):
    """[(version, published, withdrawn)] for an npm package; deprecated counts as withdrawn."""
    doc = get(f"{NPM}/{urllib.parse.quote(name, safe='@')}")
    times = doc.get("time") or {}
    return [(v, _ts(times.get(v)), bool((meta or {}).get("deprecated")))
            for v, meta in (doc.get("versions") or {}).items()]


def _key(v):
    try:
        return depversions.parse(v)
    except depversions.VersionError:
        return None


def judge_one(pin, releases, now):
    cutoff = now - WINDOW
    # Keyed by precedence, which ignores build metadata: crates.io lists toml `1.1.6+spec-1.1.0`
    # for the pin `=1.1.6`.
    by_version = {_key(v): (pub, gone) for v, pub, gone in releases if _key(v) is not None}
    pk = _key(pin.version)
    row = {"eco": pin.eco, "name": pin.name, "pin": pin.version, "where": pin.where,
           "pin_published": None, "pin_age_days": None, "pin_flag": "", "eligible": None,
           "eligible_published": None, "eligible_age_days": None, "newer_too_young": [],
           "status": "", "error": ""}
    stable = [(v, pub, gone) for v, pub, gone in releases
              if _key(v) is not None and not depversions.is_prerelease(v) and not gone]
    eligible = [(v, pub) for v, pub, _ in stable if pub is not None and pub <= cutoff]
    if eligible:
        v, pub = max(eligible, key=lambda t: _key(t[0]))
        row.update(eligible=v, eligible_published=pub.isoformat(),
                   eligible_age_days=(now - pub).days)
    row["newer_too_young"] = sorted(
        (v for v, pub, _ in stable if pub is not None and pub > cutoff and pk is not None
         and _key(v) > pk), key=_key)
    if pk not in by_version:
        row["status"] = "NOT-ON-REGISTRY"
        return row
    pub, gone = by_version[pk]
    if pub:
        row.update(pin_published=pub.isoformat(), pin_age_days=(now - pub).days)
    if gone:
        row["pin_flag"] = "YANKED" if pin.eco == "crates.io" else "DEPRECATED"
    ek = _key(row["eligible"]) if row["eligible"] else None
    if ek is None:
        row["status"] = "NO-ELIGIBLE"
    elif pk == ek:
        row["status"] = "CURRENT"
    elif pk < ek:
        row["status"] = "BEHIND"
    elif gone:
        row["status"] = "PIN-" + row["pin_flag"]
    elif depversions.is_prerelease(pin.version):
        row["status"] = "PRERELEASE"
    else:
        row["status"] = "YOUNGER-THAN-72H"
    return row


def judge(pins, get, now, pause=CRATES_PAUSE_S):
    """(rows, errors): one row per pin; `errors` counts pins whose registry could not be read."""
    rows, errors, cache = [], 0, {}
    for pin in pins:
        key = (pin.eco, pin.name)
        if key not in cache:
            try:
                if pin.eco == "crates.io":
                    if cache and pause:
                        time.sleep(pause)
                    cache[key] = crate_releases(pin.name, get)
                else:
                    cache[key] = npm_releases(pin.name, get)
            except FetchError as e:
                cache[key] = e
        got = cache[key]
        if isinstance(got, FetchError):
            errors += 1
            rows.append({"eco": pin.eco, "name": pin.name, "pin": pin.version, "where": pin.where,
                         "status": "ERROR", "error": str(got), "pin_flag": "", "eligible": None,
                         "eligible_age_days": None, "pin_age_days": None, "newer_too_young": [],
                         "pin_published": None, "eligible_published": None})
        else:
            rows.append(judge_one(pin, got, now))
    return rows, errors


ORDER = ["ERROR", "PIN-YANKED", "PIN-DEPRECATED", "BEHIND", "NOT-ON-REGISTRY", "NO-ELIGIBLE",
         "YOUNGER-THAN-72H", "PRERELEASE", "CURRENT"]


def render(rows, loose, skipped, now, errors):
    lines = [f"Freshness report, {now.isoformat(timespec='minutes')}",
             "Eligible: newest release that is not a prerelease, not yanked or deprecated, "
             "published 72h or more before now.", ""]
    counts = collections.Counter(r["status"] for r in rows)
    flagged = sum(1 for r in rows if r["pin_flag"])
    lines.append(f"{len(rows)} exact pins: " + ", ".join(
        f"{counts[s]} {s}" for s in ORDER if counts[s]) + f"; {flagged} pin(s) yanked or deprecated")
    if errors:
        lines.append(f"INCOMPLETE: {errors} pin(s) could not be read from their registry")
    lines.append("")
    head = ("status", "ecosystem", "name", "pin", "flag", "eligible", "elig.age(d)", "pin.age(d)",
            "newer <72h", "declared in")
    table = [head]
    for r in sorted(rows, key=lambda r: (ORDER.index(r["status"]), r["eco"], r["name"])):
        where = r["where"][0] + (f" (+{len(r['where']) - 1})" if len(r["where"]) > 1 else "")
        table.append((r["status"], r["eco"], r["name"], r["pin"], r["pin_flag"] or "-",
                      r["eligible"] or "-", "-" if r["eligible_age_days"] is None
                      else str(r["eligible_age_days"]), "-" if r["pin_age_days"] is None
                      else str(r["pin_age_days"]), ",".join(r["newer_too_young"]) or "-", where))
    widths = [max(len(row[i]) for row in table) for i in range(len(head))]
    for row in table:
        lines.append("  ".join(c.ljust(w) for c, w in zip(row, widths)).rstrip())
    for r in rows:
        if r["error"]:
            lines.append(f"ERROR {r['eco']} {r['name']}: {r['error']}")
    lines += ["", f"NOT EXACT ({len(loose)}): a requirement that resolves to more than one "
              "version breaks DL-357"]
    lines += [f"  {where}: {name} = {req!r}" for name, req, where in loose]
    lines += ["", f"NOT JUDGED ({len(skipped)})"] + [f"  {s}" for s in skipped]
    return "\n".join(lines) + "\n"


def main_exit(errors):
    return 1 if errors else 0


def main(argv):
    out_path = json_path = None
    args = list(argv)
    while args:
        if args[0] in ("--out", "--json") and len(args) > 1:
            if args[0] == "--out":
                out_path = args[1]
            else:
                json_path = args[1]
            args = args[2:]
        else:
            print(__doc__.split("\n\n")[1], file=sys.stderr)
            return 2
    now = datetime.datetime.now(datetime.timezone.utc)
    cpins, closse, cskip = cargo_pins(REPO)
    npins, nloose, nskip = npm_pins(REPO)
    rows, errors = judge(cpins + npins, http_get, now)
    text = render(rows, closse + nloose, cskip + nskip, now, errors)
    sys.stdout.write(text)
    if out_path:
        with open(out_path, "w", encoding="utf-8") as fh:
            fh.write(text)
    if json_path:
        with open(json_path, "w", encoding="utf-8") as fh:
            json.dump({"generated": now.isoformat(), "rows": rows, "errors": errors,
                       "not_exact": closse + nloose, "not_judged": cskip + nskip}, fh, indent=1)
    return main_exit(errors)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
