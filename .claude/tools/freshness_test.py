"""freshness reads every exact pin the shipped graphs declare and judges each against the newest
stable release older than 72 hours, from recorded registry responses (testdata/freshness).

The cases are the real ones that started it: yoke-derive 0.8.3 was yanked upstream, and 0.8.4
was younger than 72 hours on 2026-10-02 and eligible by 2026-10-09; tauri 2.12.2 was a day old
on 2026-10-10. The registries are the true boundary, so a fetch function stands in for them.

    python3 -B .claude/tools/freshness_test.py
"""

import atexit
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import freshness  # noqa: E402

BOX = tempfile.mkdtemp(prefix="freshness-test-")
atexit.register(shutil.rmtree, BOX, True)
with open(os.path.join(HERE, "testdata", "freshness", "registry.json")) as fh:
    RECORDED = {k: v for k, v in json.load(fh).items() if not k.startswith("_")}
UTC = datetime.timezone.utc

failures = []


def check(cond, what):
    if not cond:
        failures.append(what)


def recorded_get(url):
    if url not in RECORDED:
        raise freshness.FetchError(f"no recording for {url}")
    return RECORDED[url]


def row(pins, name, now):
    rows, _ = freshness.judge(pins, recorded_get, now, pause=0)
    found = [r for r in rows if r["name"] == name]
    return found[0] if found else None


def pin(eco, name, version):
    return freshness.Pin(eco, name, version, [f"test:{name}"])


def write(path, text):
    full = os.path.join(BOX, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w") as fh:
        fh.write(text)


def main():
    # A yanked pin is flagged, and a yanked release is never the one to move to.
    r = row([pin("crates.io", "yoke-derive", "0.8.3")], "yoke-derive",
            datetime.datetime(2026, 10, 2, 12, tzinfo=UTC))
    check(r and r["pin_flag"] == "YANKED", f"yoke-derive 0.8.3 not flagged yanked: {r}")
    check(r and r["eligible"] == "0.8.2" and r["status"] == "PIN-YANKED",
          f"on 2026-10-02 0.8.4 is under 72h and 0.8.3 is yanked, so 0.8.2: {r}")
    check(r and r["newer_too_young"] == ["0.8.4"], f"0.8.4 not named as too young: {r}")
    r = row([pin("crates.io", "yoke-derive", "0.8.3")], "yoke-derive",
            datetime.datetime(2026, 10, 9, 12, tzinfo=UTC))
    check(r and r["eligible"] == "0.8.4" and r["status"] == "BEHIND",
          f"by 2026-10-09 0.8.4 is past 72h: {r}")
    check(r and r["eligible_age_days"] == 8, f"0.8.4's age on 2026-10-09 12:00: {r}")

    # Across both pages: 2.12.2 is a day old, so 2.12.1 is eligible and the 2.12.0 pin is behind.
    now = datetime.datetime(2026, 10, 10, 4, tzinfo=UTC)
    r = row([pin("crates.io", "tauri", "2.12.0")], "tauri", now)
    check(r and r["eligible"] == "2.12.1" and r["status"] == "BEHIND", f"tauri 2.12.0: {r}")
    check(r and r["newer_too_young"] == ["2.12.2"], f"tauri's too-young release not named: {r}")
    r = row([pin("crates.io", "tauri", "2.0.0")], "tauri", now)
    check(r and r["pin_published"] is not None, f"a version on the second page was not read: {r}")
    r = row([pin("crates.io", "tauri", "2.12.1")], "tauri", now)
    check(r and r["status"] == "CURRENT", f"tauri 2.12.1 at its newest eligible: {r}")
    r = row([pin("crates.io", "tauri", "2.12.2")], "tauri", now)
    check(r and r["status"] == "YOUNGER-THAN-72H", f"a pin inside the window: {r}")
    r = row([pin("crates.io", "tauri", "9.9.9")], "tauri", now)
    check(r and r["status"] == "NOT-ON-REGISTRY", f"a pin the registry lacks: {r}")

    # npm: prereleases never count; the scoped name is encoded the registry's way.
    r = row([pin("npm", "@tauri-apps/cli", "2.12.0")], "@tauri-apps/cli", now)
    check(r and r["eligible"] == "2.12.1" and r["status"] == "BEHIND", f"@tauri-apps/cli: {r}")

    # A prerelease is never eligible, even one past 72h that outranks every stable release. The
    # recordings hold only prereleases below the eligible version, which cannot tell, so a made-up
    # 3.0.0-alpha.2 from 2026-09-01 is added on both registries.
    alpha, alpha_at = "3.0.0-alpha.2", datetime.datetime(2026, 9, 1, tzinfo=UTC)
    rel = freshness.crate_releases("tauri", recorded_get) + [(alpha, alpha_at, False)]
    r = freshness.judge_one(pin("crates.io", "tauri", "2.12.0"), rel, now)
    check(r["eligible"] == "2.12.1" and r["status"] == "BEHIND",
          f"crates.io: an old prerelease above the newest stable was picked: {r}")
    check(alpha not in r["newer_too_young"], f"crates.io: a prerelease named as too young: {r}")
    doc = json.loads(json.dumps(RECORDED["https://registry.npmjs.org/@tauri-apps%2Fcli"]))
    doc["versions"][alpha] = {}
    doc["time"][alpha] = "2026-09-01T00:00:00Z"
    rows, _ = freshness.judge([pin("npm", "@tauri-apps/cli", "2.12.0")], lambda url: doc, now,
                              pause=0)
    check(rows[0]["eligible"] == "2.12.1" and rows[0]["status"] == "BEHIND",
          f"npm: an old prerelease above the newest stable was picked: {rows[0]}")

    # A deprecated npm release is never eligible, and a deprecated pin is flagged.
    doc = {"versions": {"1.0.0": {}, "1.1.0": {"deprecated": "broken"}},
           "time": {"1.0.0": "2026-01-01T00:00:00Z", "1.1.0": "2026-02-01T00:00:00Z"}}
    rows, _ = freshness.judge([pin("npm", "x", "1.1.0")], lambda url: doc, now, pause=0)
    check(rows[0]["eligible"] == "1.0.0" and rows[0]["pin_flag"] == "DEPRECATED",
          f"a deprecated release: {rows[0]}")

    # Build metadata does not change a version: crates.io lists toml `1.1.6+spec-1.1.0` (as seen
    # in the first real run, 2026-10-10) for the pin `=1.1.6`.
    rel = [("1.1.6+spec-1.1.0", datetime.datetime(2026, 9, 10, tzinfo=UTC), False),
           ("1.1.7+spec-1.1.0", datetime.datetime(2026, 10, 9, tzinfo=UTC), False)]
    r = freshness.judge_one(pin("crates.io", "toml", "1.1.6"), rel, now)
    check(r["status"] == "CURRENT" and r["pin_published"], f"a pin with build metadata upstream: {r}")

    # A registry that cannot be read is an error row and an incomplete report, never "current".
    rows, errors = freshness.judge([pin("crates.io", "nope", "1.0.0")], recorded_get, now, pause=0)
    check(errors == 1 and rows[0]["status"] == "ERROR", f"a failed fetch: {rows} {errors}")
    check(freshness.main_exit(errors) == 1, "an incomplete report exits 0")

    # Every request carries a timeout, and crates.io gets a User-Agent, which its policy requires.
    seen = {}

    def fake_urlopen(req, timeout=None, **kw):
        seen["timeout"], seen["ua"] = timeout, req.get_header("User-agent")
        raise OSError("offline")
    real = urllib.request.urlopen
    urllib.request.urlopen = fake_urlopen
    try:
        freshness.http_get("https://crates.io/api/v1/crates/x/versions?per_page=100")
        failures.append("http_get swallowed a failure")
    except freshness.FetchError:
        pass
    finally:
        urllib.request.urlopen = real
    check(seen.get("timeout") and seen["timeout"] <= 60, f"no bounded timeout: {seen}")
    check(seen.get("ua") and "@" not in seen["ua"], f"User-Agent missing or carries an address: {seen}")

    manifests()
    real_tree()

    for f in failures:
        print(f"FAIL  {f}")
    print(f"freshness: {len(failures)} failure(s)")
    return 1 if failures else 0


def manifests():
    write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\nexclude = ["shell"]\n'
          '[workspace.dependencies]\nserde = "=1.0.200"\nloose = "1.0"\n')
    write("crates/a/Cargo.toml", '[package]\nname = "a"\n[dependencies]\n'
          'serde = { workspace = true }\nfoo = "=1.2.3"\n'
          'bar = { version = "=0.1.0", features = ["x"] }\n'
          'renamed = { package = "real-name", version = "=2.0.0" }\n'
          'local = { path = "../../local" }\n'
          'internal = { path = "../../local", version = "=0.0.1" }\n'
          'owned = { git = "https://example.invalid/o.git", tag = "v1.0.0" }\n'
          '[target.\'cfg(unix)\'.dependencies]\nunixy = "=0.3.0"\n'
          '[dev-dependencies]\ntesty = "=0.9.0"\n[build-dependencies]\nbuildy = "^1"\n')
    write("local/Cargo.toml", '[package]\nname = "local"\n[dependencies]\ndeep = "=4.5.6"\n')
    write("shell/Cargo.toml", '[package]\nname = "shell"\n[dependencies]\nfoo = "=1.2.4"\n')
    write("fuzz/Cargo.toml", '[package]\nname = "fuzz"\n[dependencies]\nnotread = "=0.0.1"\n')
    write("app/package.json", json.dumps({
        "dependencies": {"react": "19.1.0", "caret": "^1.0.0", "ws": "workspace:*"},
        "devDependencies": {"typescript": "7.0.2", "pre": "2.0.0-rc.1"},
        "peerDependencies": {"peer": "1.0.0"}}))
    pins, loose, skipped = freshness.cargo_pins(BOX, roots=["Cargo.toml", "shell/Cargo.toml"])
    got = sorted((p.name, p.version) for p in pins)
    want = sorted([("serde", "1.0.200"), ("foo", "1.2.3"), ("bar", "0.1.0"),
                   ("real-name", "2.0.0"), ("unixy", "0.3.0"), ("testy", "0.9.0"),
                   ("deep", "4.5.6"), ("foo", "1.2.4")])
    check(got == want, f"cargo pins read {got}, want {want}")
    check(sorted(n for n, _, _ in loose) == ["buildy", "loose"], f"loose requirements: {loose}")
    check(any("owned" in s for s in skipped), f"the git pin is not named as skipped: {skipped}")
    npins, nloose, nskipped = freshness.npm_pins(BOX, ["app/package.json"])
    check(sorted((p.name, p.version) for p in npins)
          == [("pre", "2.0.0-rc.1"), ("react", "19.1.0"), ("typescript", "7.0.2")],
          f"npm pins: {npins}")
    check(sorted(n for n, _, _ in nloose) == ["caret", "ws"], f"npm loose: {nloose}")
    check(any("peerDependencies" in s for s in nskipped), f"peers not named skipped: {nskipped}")


def real_tree():
    pins, loose, _ = freshness.cargo_pins(REPO)
    names = {p.name for p in pins}
    check({"tauri", "tokio", "rusqlite"} <= names,
          f"control: tauri/tokio/rusqlite among the real pins: {({'tauri', 'tokio', 'rusqlite'} & names)}")
    # An independent count: every `"=X` in a tracked manifest that is not a test fixture or a
    # fuzz harness. The walk from the three roots must reach each one.
    listed = subprocess.run(["git", "-C", REPO, "ls-files", "*Cargo.toml"], capture_output=True,
                            text=True, check=True).stdout.split()
    shipped = [m for m in listed if "fixtures/" not in m and "/fuzz/" not in m]
    # A path dependency is built from the tree whatever version it carries, so it is no pin.
    want = 0
    for m in shipped:
        with open(os.path.join(REPO, m)) as fh:
            want += sum(1 for ln in fh if re.search(r'"=\d', ln) and "path" not in ln)
    got = sum(len(p.where) for p in pins)
    check(want > 100 and got == want, f"the walk read {got} exact pins; the manifests hold {want}")
    check(not any("fixtures/" in w for p in pins for w in p.where),
          "a test fixture's manifest was read as a shipped one")
    npins, _, _ = freshness.npm_pins(REPO)
    check(any(p.name == "@tauri-apps/cli" for p in npins) and len(npins) > 50,
          f"control: the real package.json pins read as {len(npins)}")


if __name__ == "__main__":
    sys.exit(main())
