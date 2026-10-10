"""Upstream repository advisories against our lockfiles.

    python3 -B .claude/tools/upstream_advisories.py check [--root <repo>] [--config <toml>]

Reads `gh api repos/<owner>/<repo>/security-advisories` for every repository declared in
`.github/upstream-advisories.toml` and fails when a published advisory names a version range that
covers a version in one of the declared lockfiles. Exit 0: nothing covered and every advisory read.
Exit 1: a hit, or anything it could not read. Exit 2: usage.

WHY THIS EXISTS: a repository advisory need not reach OSV, RustSec or GitHub's reviewed database.
GHSA-w28w-mhc8-qvjv (tauri <= 2.11.5, High) was in none of them, so osv-scanner, cargo-deny and
Dependabot alerts could not report it.

WHY AN UNREADABLE ADVISORY FAILS: skipping one reads as "covers nothing", which is the miss this
tool exists to prevent. An odd ecosystem or range is answered in the config by an alias or an
override with its WHY; one that no longer matches anything is stale and fails too.

gh, not a hand-built HTTP client: it carries the job token in CI and the developer's sign-in
locally, so no token passes through this file. Every call is bounded by a timeout.
"""

import json
import os
import subprocess
import sys
import tomllib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import depversions  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CONFIG = os.path.join(".github", "upstream-advisories.toml")
# One repository's advisories, every page, in one call: a bound on a hang, far above a normal read.
TIMEOUT_S = 120
# Lockfile kind by basename, and the advisory ecosystem it answers for.
KINDS = {"Cargo.lock": ("rust", depversions.cargo_lock),
         "pnpm-lock.yaml": ("npm", lambda p: depversions.pnpm_lock(p)[0])}


class ConfigError(ValueError):
    pass


class FetchError(RuntimeError):
    pass


def _need(entry, keys, where):
    for k in keys:
        v = entry.get(k)
        if not isinstance(v, str) or not v.strip():
            raise ConfigError(f"{where}: `{k}` must be a non-empty string")


def load_config(path):
    """The declared repositories, lockfiles, aliases and overrides, checked."""
    try:
        with open(path, "rb") as fh:
            cfg = tomllib.load(fh)
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise ConfigError(f"{path}: {e}") from None
    locks = cfg.get("lockfiles")
    if not isinstance(locks, list) or not locks:
        raise ConfigError(f"{path}: `lockfiles` must list at least one lockfile")
    for lock in locks:
        if not isinstance(lock, str) or os.path.basename(lock) not in KINDS:
            raise ConfigError(f"{path}: lockfile `{lock}` is not one of {sorted(KINDS)}")
    repos = cfg.get("repo")
    if not isinstance(repos, list) or not repos:
        raise ConfigError(f"{path}: declare at least one [[repo]]")
    for r in repos:
        _need(r, ("name", "why"), f"{path} [[repo]] {r.get('name')}")
        if r["name"].count("/") != 1 or not all(r["name"].split("/")):
            raise ConfigError(f"{path}: repo `{r['name']}` is not owner/name")
    for a in cfg.setdefault("alias", []):
        _need(a, ("ecosystem", "name", "as_ecosystem", "as_name", "why"), f"{path} [[alias]]")
        if a["as_ecosystem"] not in {k for k, _ in KINDS.values()}:
            raise ConfigError(f"{path}: alias as_ecosystem `{a['as_ecosystem']}` is not read here")
    for o in cfg.setdefault("range_override", []):
        _need(o, ("ghsa", "written", "read_as", "why"), f"{path} [[range_override]]")
        try:
            depversions.parse_range(o["read_as"])
        except depversions.VersionError as e:
            raise ConfigError(f"{path}: override {o['ghsa']} read_as: {e}") from None
    return cfg


def read_tree(root, lockfiles):
    """{ecosystem: {name: {version: [lockfile, ...]}}} over every declared lockfile."""
    out = {eco: {} for eco, _ in KINDS.values()}
    for rel in lockfiles:
        eco, read = KINDS[os.path.basename(rel)]
        for name, versions in read(os.path.join(root, rel)).items():
            for v in versions:
                out[eco].setdefault(name, {}).setdefault(v, []).append(rel)
    return out


def _arrays(text):
    """Every JSON value in `text`, back to back, as `gh --paginate` prints one per page."""
    dec, i, out = json.JSONDecoder(), 0, []
    while True:
        while i < len(text) and text[i].isspace():
            i += 1
        if i >= len(text):
            return out
        value, i = dec.raw_decode(text, i)
        out.append(value)


def fetch(repo, gh="gh", timeout=TIMEOUT_S):
    """Every published advisory of `repo`. Raises FetchError on any failure, never returns less."""
    argv = [gh, "api", "--paginate",
            f"repos/{repo}/security-advisories?state=published&per_page=100"]
    try:
        p = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise FetchError(f"{repo}: gh ran past {timeout}s") from None
    except OSError as e:
        raise FetchError(f"{repo}: gh could not start: {e}") from None
    if p.returncode:
        raise FetchError(f"{repo}: gh exited {p.returncode}: {p.stderr.strip()[-300:]}")
    try:
        pages = _arrays(p.stdout)
    except ValueError as e:
        raise FetchError(f"{repo}: gh printed no JSON: {e}") from None
    out = []
    for page in pages:
        if not isinstance(page, list):
            raise FetchError(f"{repo}: a page is not an array: {str(page)[:200]}")
        out.extend(page)
    return out


def judge(cfg, advisories, tree):
    """(hits, problems, stats) for `advisories` ({repo: [advisory]}) against `tree`."""
    hits, problems = [], []
    stats = {"repos": 0, "advisories": 0, "entries": 0, "not_ours": 0, "skipped": 0}
    aliases = {(a["ecosystem"], a["name"]): a for a in cfg["alias"]}
    overrides = {o["ghsa"]: o for o in cfg["range_override"]}
    used_alias, used_override = set(), set()
    for r in cfg["repo"]:
        repo = r["name"]
        if repo not in advisories:
            problems.append(f"{repo}: no advisories were read for this declared repository")
            continue
        stats["repos"] += 1
        for adv in advisories[repo]:
            ghsa = adv.get("ghsa_id") or "<no ghsa_id>"
            if adv.get("state") != "published" or adv.get("withdrawn_at"):
                stats["skipped"] += 1
                continue
            stats["advisories"] += 1
            vulns = adv.get("vulnerabilities")
            if not vulns:
                problems.append(f"{repo} {ghsa}: names no vulnerable package, so nothing here can "
                                "say whether it covers us; read it by hand")
                continue
            for v in vulns:
                stats["entries"] += 1
                pkg = v.get("package") or {}
                eco, name = pkg.get("ecosystem"), pkg.get("name")
                if not eco or not name:
                    problems.append(f"{repo} {ghsa}: an entry names no package ({pkg or None})")
                    continue
                if (eco, name) in aliases:
                    used_alias.add((eco, name))
                    a = aliases[(eco, name)]
                    eco, name = a["as_ecosystem"], a["as_name"]
                if eco not in tree:
                    problems.append(f"{repo} {ghsa}: ecosystem `{eco}` (package `{name}`) is not "
                                    "one this reads; declare an [[alias]] for it")
                    continue
                written = v.get("vulnerable_version_range")
                text = written
                o = overrides.get(ghsa)
                if o and o["written"] == written:
                    used_override.add(ghsa)
                    text = o["read_as"]
                try:
                    constraints = depversions.parse_range(text)
                except depversions.VersionError as e:
                    problems.append(f"{repo} {ghsa}: range `{written}` for {eco} `{name}` cannot "
                                    f"be read ({e}); declare a [[range_override]]")
                    continue
                ours = tree[eco].get(name)
                if not ours:
                    stats["not_ours"] += 1
                    continue
                for version, lockfiles in sorted(ours.items()):
                    try:
                        inside = depversions.in_range(version, constraints)
                    except depversions.VersionError as e:
                        problems.append(f"{repo} {ghsa}: our {eco} `{name}` {version}: {e}")
                        continue
                    if inside:
                        for lock in lockfiles:
                            hits.append({"repo": repo, "ghsa": ghsa, "severity": adv.get("severity"),
                                         "ecosystem": eco, "name": name, "version": version,
                                         "lockfile": lock, "range": written,
                                         "patched": v.get("patched_versions"),
                                         "url": adv.get("html_url"), "summary": adv.get("summary")})
    for key in sorted(set(aliases) - used_alias):
        problems.append(f"stale [[alias]] {key[0]}/{key[1]}: no advisory read names it; remove it")
    for ghsa in sorted(set(overrides) - used_override):
        problems.append(f"stale [[range_override]] {ghsa}: no advisory read has the range "
                        f"`{overrides[ghsa]['written']}`; remove or rewrite it")
    return hits, problems, stats


def check(root, config):
    try:
        cfg = load_config(config)
    except ConfigError as e:
        print(f"upstream advisories: {e}", file=sys.stderr)
        return 1
    tree = read_tree(root, cfg["lockfiles"])
    advisories, problems = {}, []
    for r in cfg["repo"]:
        try:
            advisories[r["name"]] = fetch(r["name"])
        except FetchError as e:
            problems.append(str(e))
    hits, judged, stats = judge(cfg, advisories, tree)
    # A fetch failure already names its repository; judge's "no advisories were read" would
    # repeat it.
    problems += [p for p in judged if not p.endswith("no advisories were read for this declared "
                                                     "repository")]
    for r in cfg["repo"]:
        n = len(advisories.get(r["name"], []))
        print(f"  {r['name']}: {n if r['name'] in advisories else 'NOT READ'} advisories")
    print(f"upstream advisories: {stats['repos']} repositories, {stats['advisories']} published "
          f"advisories, {stats['entries']} entries ({stats['not_ours']} name a package not in our "
          f"lockfiles), {stats['skipped']} withdrawn or unpublished skipped")
    for h in hits:
        print(f"HIT  {h['ghsa']} ({h['severity']}) {h['ecosystem']} `{h['name']}` {h['version']} "
              f"in {h['lockfile']} is inside `{h['range']}`; patched `{h['patched']}`\n"
              f"     {h['summary']}\n     {h['url']}")
    for p in problems:
        print(f"UNREAD  {p}")
    bad = bool(hits or problems)
    print("RESULT: " + ("FAIL" if bad else "PASS")
          + (f" ({len(hits)} hit(s), {len(problems)} unread)" if bad else ""))
    return 1 if bad else 0


def main(argv):
    root, config = REPO, None
    args = list(argv)
    if not args or args[0] != "check":
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    args = args[1:]
    while args:
        if args[0] == "--root" and len(args) > 1:
            root, args = args[1], args[2:]
        elif args[0] == "--config" and len(args) > 1:
            config, args = args[1], args[2:]
        else:
            print(f"unknown argument {args[0]}", file=sys.stderr)
            return 2
    return check(root, config or os.path.join(root, CONFIG))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
