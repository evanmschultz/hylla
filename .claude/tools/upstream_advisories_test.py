"""upstream_advisories judges recorded repository advisories against lockfiles: the advisory that
started it (GHSA-w28w-mhc8-qvjv, tauri <= 2.11.5) must fire, the tree as it stands must not, and
every advisory it cannot read must refuse rather than pass.

The advisories are real responses, recorded 2026-10-09 (testdata/upstream_advisories). The
lockfiles are written here, small, in the real formats, with the second pnpm document holding the
package so a reader of the first document alone goes red.

    python3 -B .claude/tools/upstream_advisories_test.py
"""

import atexit
import copy
import json
import os
import shutil
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import depversions  # noqa: E402
import upstream_advisories as ua  # noqa: E402

BOX = tempfile.mkdtemp(prefix="upstream-advisories-test-")
atexit.register(shutil.rmtree, BOX, True)

with open(os.path.join(HERE, "testdata", "upstream_advisories", "recorded.json")) as fh:
    RECORDED = {k: v for k, v in json.load(fh).items() if not k.startswith("_")}
CONFIG = ua.load_config(os.path.join(REPO, ".github", "upstream-advisories.toml"))

failures = []


def check(cond, what):
    if not cond:
        failures.append(what)


def cargo_lock(pkgs):
    body = "version = 4\n\n" + "".join(
        f'[[package]]\nname = "{n}"\nversion = "{v}"\n\n' for n, v in pkgs)
    return body


def pnpm_lock(second_doc_pkgs):
    """pnpm 12's shape: a first document holding pnpm itself, then the project's."""
    first = ("---\nlockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    configDependencies: {}\n\n"
             "packages:\n\n  '@pnpm/exe@12.4.1':\n    resolution: {integrity: sha512-x}\n\n"
             "snapshots:\n\n  '@pnpm/exe@12.4.1': {}\n")
    second = "---\nlockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies: {}\n\npackages:\n\n"
    for n, v in second_doc_pkgs:
        second += f"  '{n}@{v}':\n    resolution: {{integrity: sha512-y}}\n\n"
    second += "snapshots:\n\n"
    for n, v in second_doc_pkgs:
        second += f"  '{n}@{v}(react@19.1.0)':\n    dependencies:\n      x: 1.0.0\n\n"
    return first + second


def tree(cargo=(), pnpm=()):
    root = tempfile.mkdtemp(dir=BOX)
    with open(os.path.join(root, "Cargo.lock"), "w") as fh:
        fh.write(cargo_lock(cargo))
    with open(os.path.join(root, "pnpm-lock.yaml"), "w") as fh:
        fh.write(pnpm_lock(pnpm))
    return ua.read_tree(root, ["Cargo.lock", "pnpm-lock.yaml"])


def judge(t, cfg=None, advisories=None):
    return ua.judge(cfg or CONFIG, RECORDED if advisories is None else advisories, t)


def ids(hits):
    return sorted({h["ghsa"] for h in hits})


def main():
    # The case that started it: tauri 2.11.5 is inside GHSA-w28w-mhc8-qvjv and nothing else.
    hits, problems, _ = judge(tree(cargo=[("tauri", "2.11.5"), ("tokio", "1.53.1")]))
    check(ids(hits) == ["GHSA-w28w-mhc8-qvjv"], f"tauri 2.11.5 hit {ids(hits)}")
    check(problems == [], f"the recorded advisories under the real config raised {problems}")
    if hits:
        h = hits[0]
        check(h["lockfile"] == "Cargo.lock" and h["version"] == "2.11.5"
              and "github.com/tauri-apps/tauri" in h["url"], f"a hit lacks where and what: {h}")

    # Two-part bounds (`>=2.0, <=2.11.0`) read as 2.0.0.
    hits, _, _ = judge(tree(cargo=[("tauri", "2.11.0")]))
    check(ids(hits) == ["GHSA-7gmj-67g7-phm9", "GHSA-w28w-mhc8-qvjv"], f"tauri 2.11.0 hit {ids(hits)}")

    # Fixed, and prerelease order: 2.0.0-beta.19 is inside, beta.20 and 2.12.0 are not.
    hits, _, _ = judge(tree(cargo=[("tauri", "2.12.0")]))
    check(hits == [], f"tauri 2.12.0 hit {ids(hits)}")
    hits, _, _ = judge(tree(cargo=[("tauri", "2.0.0-beta.19")]))
    check("GHSA-57fm-592m-34r7" in ids(hits), f"tauri 2.0.0-beta.19 hit {ids(hits)}")
    hits, _, _ = judge(tree(cargo=[("tauri", "2.0.0-beta.20")]))
    check("GHSA-57fm-592m-34r7" not in ids(hits), f"tauri 2.0.0-beta.20 hit {ids(hits)}")

    # The alias carries tauri's `tauri-apps` ecosystem onto the crate.
    hits, _, _ = judge(tree(cargo=[("tauri", "1.1.3")]))
    check("GHSA-4wm2-cwcf-wwvp" in ids(hits), f"tauri 1.1.3 through the alias hit {ids(hits)}")

    # npm, from the SECOND pnpm document, and its peer-suffixed snapshot key.
    hits, _, _ = judge(tree(pnpm=[("@tauri-apps/cli", "1.5.5")]))
    check(ids(hits) == ["GHSA-2rcp-jvr4-r259"], f"@tauri-apps/cli 1.5.5 hit {ids(hits)}")
    check(all(h["lockfile"] == "pnpm-lock.yaml" for h in hits), f"npm hit names {hits}")
    hits, _, _ = judge(tree(pnpm=[("@tauri-apps/cli", "2.12.0")]))
    check(hits == [], f"@tauri-apps/cli 2.12.0 hit {ids(hits)}")

    # The override reads tokio's backwards range; without it the advisory refuses.
    hits, _, _ = judge(tree(cargo=[("tokio", "1.20.0")]))
    check(ids(hits) == ["GHSA-7rrj-xr53-82p7"], f"tokio 1.20.0 hit {ids(hits)}")
    bare = copy.deepcopy(CONFIG)
    bare["range_override"] = []
    _, problems, _ = judge(tree(cargo=[("tokio", "1.53.1")]), cfg=bare)
    check(any("GHSA-7rrj-xr53-82p7" in p and "1.7.0>=" in p for p in problems),
          f"an unreadable range without its override passed: {problems}")

    # An unknown ecosystem refuses rather than reading as "not ours".
    bare = copy.deepcopy(CONFIG)
    bare["alias"] = []
    _, problems, _ = judge(tree(), cfg=bare)
    check(any("tauri-apps" in p and "GHSA-4wm2-cwcf-wwvp" in p for p in problems),
          f"an unknown ecosystem passed: {problems}")

    # A missing package or range refuses; a withdrawn or unpublished advisory is not judged.
    base = {"ghsa_id": "GHSA-test-test-test", "html_url": "u", "severity": "high",
            "state": "published", "withdrawn_at": None}
    for vuln, why in [({"package": None, "vulnerable_version_range": "< 9"}, "no package"),
                      ({"package": {"ecosystem": "rust", "name": "tauri"},
                        "vulnerable_version_range": None}, "no range"),
                      ({"package": {"ecosystem": "rust", "name": None},
                        "vulnerable_version_range": "< 9"}, "no package name")]:
        adv = dict(base, vulnerabilities=[vuln])
        _, problems, _ = judge(tree(cargo=[("tauri", "2.12.0")]), cfg=_no_stale(),
                               advisories={"x/y": [adv]})
        check(any("GHSA-test-test-test" in p for p in problems), f"{why} passed: {problems}")
    vuln = {"package": {"ecosystem": "rust", "name": "tauri"}, "vulnerable_version_range": "< 9"}
    for adv in [dict(base, withdrawn_at="2026-01-01T00:00:00Z", vulnerabilities=[vuln]),
                dict(base, state="draft", vulnerabilities=[vuln])]:
        hits, problems, _ = judge(tree(cargo=[("tauri", "2.12.0")]), cfg=_no_stale(),
                                  advisories={"x/y": [adv]})
        check(hits == [] and problems == [], f"a withdrawn or draft advisory was judged: {adv}")
    # An advisory with no vulnerabilities array names nothing it could match.
    _, problems, _ = judge(tree(), cfg=_no_stale(),
                           advisories={"x/y": [dict(base, vulnerabilities=None)]})
    check(any("GHSA-test-test-test" in p for p in problems),
          f"an advisory naming no package passed: {problems}")

    # An alias or override that matches nothing is stale.
    _, problems, _ = judge(tree(), advisories={"x/y": []})
    check(any("stale" in p and "GHSA-7rrj-xr53-82p7" in p for p in problems),
          f"a stale override passed: {problems}")
    check(any("stale" in p and "tauri-apps" in p for p in problems),
          f"a stale alias passed: {problems}")
    moved = copy.deepcopy(RECORDED)
    moved["tokio-rs/tokio"][0]["vulnerabilities"][0]["vulnerable_version_range"] = ">= 1.7.0, < 1.24.0"
    _, problems, _ = judge(tree(), advisories=moved)
    check(any("stale" in p and "GHSA-7rrj-xr53-82p7" in p for p in problems),
          f"an override whose range upstream rewrote is not reported stale: {problems}")

    # A repository the config declares but no fetch answered is a problem, never a pass.
    partial = {k: v for k, v in RECORDED.items() if k != "tokio-rs/tokio"}
    _, problems, _ = judge(tree(), advisories=partial)
    check(any("tokio-rs/tokio" in p for p in problems), f"an unread repository passed: {problems}")

    # The real tree, as it stands, against the recorded advisories: nothing fires.
    real = ua.read_tree(REPO, CONFIG["lockfiles"])
    check(sum(len(v) for v in real["rust"].values()) > 100 and len(real["npm"]) > 100,
          f"control: the real lockfiles read as {len(real['rust'])} crates, {len(real['npm'])} npm")
    check("tauri" in real["rust"] and "@tauri-apps/cli" in real["npm"],
          "control: the real tree lacks tauri or @tauri-apps/cli")
    hits, problems, _ = judge(real)
    check(hits == [] and problems == [], f"the real tree: hits {hits}, problems {problems}")

    ranges()
    fetching()
    config_refusals()

    for f in failures:
        print(f"FAIL  {f}")
    print(f"upstream_advisories: {len(failures)} failure(s)")
    return 1 if failures else 0


def _no_stale():
    cfg = copy.deepcopy(CONFIG)
    cfg["alias"], cfg["range_override"], cfg["repo"] = [], [], [{"name": "x/y", "why": "test"}]
    return cfg


def ranges():
    r = depversions.parse_range
    for version, text, want in [
        ("2.11.5", ">= 2.0.0, <= 2.11.5", True), ("2.11.6", ">= 2.0.0, <= 2.11.5", False),
        ("1.9.9", ">= 2.0.0, <= 2.11.5", False), ("2.0.0", ">=2.0, <=2.11.0", True),
        ("1.4.0", "=1.4.0", True), ("1.4.1", "=1.4.0", False), ("1.2.3", "1.2.3", True),
        ("1.2.9", "< 1.3", True), ("1.3.0", "< 1.3", False),
        ("2.0.0-alpha.1", ">= 2.0.0-alpha.0, <2.0.0-alpha.2", True),
        ("2.0.0-alpha.10", ">= 2.0.0-alpha.0, <2.0.0-alpha.2", False),
        ("2.0.0", ">= 2.0.0-alpha.0, <2.0.0-alpha.2", False),
        ("0.16.0+build.7", "<= 0.16.0", True),
    ]:
        got = depversions.in_range(version, r(text))
        check(got == want, f"{version} in `{text}`: got {got}, want {want}")
    for bad in ["1.7.0>=, < 1.24.0", "< 1 || > 3", "", ">= v2", "~1.2", None]:
        try:
            r(bad)
            failures.append(f"range `{bad}` parsed")
        except depversions.VersionError:
            pass


def fake_gh(name, body):
    path = os.path.join(BOX, name)
    with open(path, "w") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(path, 0o755)
    return path


def fetching():
    # gh --paginate prints one JSON array per page, back to back.
    two_pages = fake_gh("gh-pages", "printf '[{\"ghsa_id\":\"A\"}]\\n[{\"ghsa_id\":\"B\"}]\\n'\n")
    got = ua.fetch("o/r", gh=two_pages, timeout=10)
    check([a["ghsa_id"] for a in got] == ["A", "B"], f"two pages read as {got}")
    for name, body, want in [
        ("gh-404", "echo 'gh: Not Found (HTTP 404)' >&2; exit 1\n", "HTTP 404"),
        ("gh-junk", "echo '<html>'\n", "JSON"),
        ("gh-obj", "echo '{\"message\": \"x\"}'\n", "array"),
    ]:
        try:
            ua.fetch("o/r", gh=fake_gh(name, body), timeout=10)
            failures.append(f"fetch accepted {name}")
        except ua.FetchError as e:
            check(want in str(e), f"{name}: the refusal does not say why: {e}")
    t0 = time.monotonic()
    try:
        ua.fetch("o/r", gh=fake_gh("gh-hang", "sleep 30\n"), timeout=1)
        failures.append("fetch waited out a hung gh")
    except ua.FetchError as e:
        check("1" in str(e) and time.monotonic() - t0 < 15, f"a hang was not cut at its timeout: {e}")
    argv_log = os.path.join(BOX, "argv.txt")
    ua.fetch("tauri-apps/tauri", gh=fake_gh("gh-argv", f'echo "$@" > {argv_log}; echo "[]"\n'),
             timeout=10)
    with open(argv_log) as fh:
        argv = fh.read()
    check("--paginate" in argv and "repos/tauri-apps/tauri/security-advisories" in argv
          and "state=published" in argv, f"gh was called as {argv!r}")


def config_refusals():
    for body, want in [
        ('lockfiles = ["Cargo.lock"]\n[[repo]]\nname = "a/b"\n', "why"),
        ('[[repo]]\nname = "a/b"\nwhy = "x"\n', "lockfiles"),
        ('lockfiles = ["Cargo.lock"]\n', "repo"),
        ('lockfiles = ["Cargo.lock"]\n[[repo]]\nname = "ab"\nwhy = "x"\n', "owner/name"),
        ('lockfiles = ["x.txt"]\n[[repo]]\nname = "a/b"\nwhy = "x"\n', "x.txt"),
    ]:
        path = os.path.join(BOX, "cfg.toml")
        with open(path, "w") as fh:
            fh.write(body)
        try:
            ua.load_config(path)
            failures.append(f"config accepted: {body!r}")
        except ua.ConfigError as e:
            check(want in str(e), f"config refusal for {body!r} does not name `{want}`: {e}")


if __name__ == "__main__":
    sys.exit(main())
