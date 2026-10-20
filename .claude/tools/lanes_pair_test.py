"""`lanes.py pair` against the REAL desktop up to the phone, and stand-in `idb` and `xcrun`.

The real-desktop cases run this checkout's desktop, built for real by the declare suite's
`real_desktops`, named and launched as self-pair.sh does: `pair` accepts the slot's build and
refuses its pre-slot name, and refuses the real app built as another slot, as the per-job name and
as the phone test app. Main's shared build (`lanes.py app --backend main`), bundled as that verb
bundles it, is accepted as the job's own recorded app and refused as anything else. Every real
desktop is paired in THIS process and stopped at acceptance (`pair_until_accepted`), never through
the CLI: past it, pairing opens the link on this machine's networks and needs the signed phone app
answering on a simulator, which no stand-in may play.

Every other case needs a desktop that answers as a phone pairs with it, which the real app does
only when a real phone pairs, or an identity no real build may take (`app.hylla`, `app.hylla.dev`):
`PairDesktop` (the declare suite's stand-in, taught the pairing commands). This process listens on its port and holds the lane's settings.db open, so the real
`lsof` the verb runs sees it. The phone stand-ins sit first on the child's PATH, answer from a
device list and a label map this suite writes, and append every call they get to one event log the
stand-in desktop appends to as well, so the ORDER of steps across desktop and phone is read from
what each side received. The keeper that owns the simulator is a real `sleep` lanetest spawns and
records, as `lanes.py sim` does.

Every stand-in case runs the real CLI in a child process, so exit codes are the ones an agent
sees. Every scratch root is under the declare suite's BOX, and
CASCADE_REAP_CONFINE_ROOT makes any path outside it raise. No simulator.

    python3 -B .claude/tools/lanes_pair_test.py
"""

import contextlib
import io
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes_declare_test as dt  # noqa: E402
import lanetest  # noqa: E402
import reap  # noqa: E402

LANES = os.path.join(TOOLS, "lanes.py")
LOG_VAR = "LANES_PAIR_TEST_LOG"
CONF_VAR = "LANES_PAIR_TEST_CONF"
# A one-time secret: no output of the verb may hold it, or any part of its fragment.
LINK = "http://127.0.0.1:4973/#v=2&k=SECRETKEYMATERIAL0123&p=PINSECRET987&h=5000"
SECRETS = (LINK, "SECRETKEYMATERIAL0123", "PINSECRET987")
RUNTIME = "com.apple.CoreSimulator.SimRuntime.iOS-26-4"
LANE_UDID = "AAAAAAAA-1111-2222-3333-444444444444"
PRO_UDID = "BBBBBBBB-1111-2222-3333-444444444444"
# A developer's own simulators, made up: no list of them is declared, so pair refuses them for
# their names alone.
OWN_PHONES = ("Dev Phone", "Dev Phone Small")
# Where each label sits on the stand-in phone's centre column. The pair screen's "More" is a fold
# bar, met at its centre as its one button, named "Show more".
LABELS = {"Show more": 24, "No camera? Paste the pairing link": 60, "Pair": 120, "Unlock": 180}
SCREEN = {"width": 200, "height": 240}

failures = []
ran = []
# What `main` builds for this suite (`dt.real_desktops`); None when the tier does not run.
REAL = None

STUB = r'''#!{python} -B
import json, os, sys
who = os.path.basename(sys.argv[0])
argv = sys.argv[1:]
conf = json.load(open(os.environ["{conf}"]))
def log(**kw):
    with open(os.environ["{log}"], "a") as fh:
        fh.write(json.dumps({{"who": who, "argv": argv, **kw}}) + "\n")
if who == "xcrun":
    if argv[:3] == ["simctl", "list", "devices"]:
        log()
        print(json.dumps({{"devices": conf["devices"]}}))
        sys.exit(0)
    if argv[:2] == ["simctl", "spawn"] and "notifyutil" in argv:
        log()
        sys.exit(0)
    if argv[:2] == ["simctl", "io"] and argv[3] == "screenshot":
        log()
        open(argv[4], "wb").write(b"\x89PNG\r\n\x1a\n")
        sys.exit(0)
    log(unexpected=True)
    print("stub xcrun: unexpected " + " ".join(argv), file=sys.stderr)
    sys.exit(2)
if argv[:2] == ["ui", "describe-all"]:
    print(json.dumps([{{"frame": {{"x": 0, "y": 0, **conf["screen"]}}}}]))
    sys.exit(0)
if argv[:2] == ["ui", "describe-point"]:
    y = int(argv[-1])
    for label, at in conf["labels"].items():
        if at <= y < at + 12:
            print(json.dumps({{"AXLabel": label,
                               "frame": {{"x": 50, "y": at, "width": 100, "height": 12}}}}))
            sys.exit(0)
    print(json.dumps({{"AXLabel": None}}))
    sys.exit(0)
if argv[:2] == ["ui", "tap"]:
    y = int(argv[-1])
    hit = [l for l, at in conf["labels"].items() if at <= y < at + 12]
    log(label=hit[0] if hit else None)
    sys.exit(0)
if argv[:2] == ["ui", "text"]:
    log()
    if conf.get("text_fails"):
        print("idb: could not type " + argv[-1], file=sys.stderr)
        sys.exit(1)
    sys.exit(0)
log(unexpected=True)
print("stub idb: unexpected " + " ".join(argv), file=sys.stderr)
sys.exit(2)
'''


def fail(msg):
    failures.append(msg)


def case(fn):
    ran.append(fn)
    return fn


class PairDesktop(dt.FakeDesktop):
    """The declare suite's desktop, plus the pairing commands, logging what it is asked."""

    def __init__(self, identifier, log, connected=False, **kw):
        self.log = log
        # The phone was unlocked earlier this launch: once enrolled it dials and is on the link.
        self.connected = connected
        self.devices, self.requests, self.shows = [], [], 0
        self.lock = threading.Lock()
        super().__init__(identifier, **kw)
        self.current["enabled"], self.current["listen"] = False, None
        self.listening = False

    def answer(self, cmd, args):
        with self.lock:
            with open(self.log, "a", encoding="utf-8") as fh:
                fh.write(json.dumps({"who": "desktop", "cmd": cmd, "args": args}) + "\n")
            if cmd == "remote_link_settings_save":
                self.listening = bool(args["settings"].get("enabled"))
                return super().answer(cmd, args)
            if cmd == "remote_pairing_show":
                if not self.current.get("enabled"):
                    return {"view": {"state": "off"}}
                self.shows += 1
                # The phone asks once the link it was given has been minted and read once more.
                if self.shows == 2 and not self.devices:
                    self.requests = [{"id": "req-1", "label": "iPhone"}]
                return {"view": self.pairing()}
            if cmd == "remote_pairing_offering":
                if not isinstance(args.get("shown"), bool):
                    return {"error": f"bad offering {args}"}
                return {"view": None}
            if cmd == "remote_pairing_decide":
                if args != {"id": "req-1", "allow": True} or not self.requests:
                    return {"error": f"bad decide {args}"}
                self.requests = []
                self.devices = [{"id": "dev-1", "label": "iPhone", "fingerprint": "ab:cd"}]
                return {"view": self.pairing()}
            if cmd == "remote_connections":
                live = self.connected and bool(self.devices)
                return {"view": [{"connection": 1, "deviceId": "dev-1", "label": "iPhone"}]
                        if live else []}
            return super().answer(cmd, args)

    def pairing(self):
        return {"state": "on", "link": LINK, "fingerprint": "1c10:5009", "qrSvg": "<svg/>",
                "devices": list(self.devices), "requests": list(self.requests),
                "autoRevoked": []}


@contextlib.contextmanager
def phone(job, root, devices=None, keeper=True, text_fails=False, labels=None):
    """The stand-in `idb` and `xcrun` and a recorded keeper for `job` in `root`. Yields a dict
    with the keeper, env, the event log's path and reader, and a work dir."""
    work = tempfile.mkdtemp(dir=dt.BOX, prefix="pair-")
    log, conf = os.path.join(work, "events.jsonl"), os.path.join(work, "conf.json")
    open(log, "w").close()
    bindir = os.path.join(work, "bin")
    os.makedirs(bindir)
    for who in ("idb", "xcrun"):
        exe = os.path.join(bindir, who)
        with open(exe, "w", encoding="utf-8") as fh:
            fh.write(STUB.format(python=sys.executable, conf=CONF_VAR, log=LOG_VAR))
        os.chmod(exe, 0o755)
    kpid = lanetest.spawn_keeper(job, 300, root) if keeper else None
    if devices is None:
        devices = [("cas-sim-%s-{keeper}" % job, LANE_UDID, "Booted")]
    entries = [{"name": n.replace("{keeper}", str(kpid)), "udid": u, "state": s,
                "isAvailable": True} for n, u, s in devices]
    with open(conf, "w", encoding="utf-8") as fh:
        json.dump({"devices": {RUNTIME: entries},
                   "labels": LABELS if labels is None else labels, "screen": SCREEN,
                   "text_fails": text_fails}, fh)
    env = {**os.environ, "PATH": bindir + os.pathsep + os.environ["PATH"], LOG_VAR: log,
           CONF_VAR: conf}

    def events():
        with open(log, encoding="utf-8") as fh:
            return [json.loads(line) for line in fh if line.strip()]
    try:
        yield {"keeper": kpid, "env": env, "events": events, "log": log, "work": work}
    finally:
        if kpid:
            with contextlib.suppress(ProcessLookupError, ChildProcessError):
                os.kill(kpid, signal.SIGTERM)
                os.waitpid(kpid, 0)


@contextlib.contextmanager
def rig(job="x", identifier=None, devices=None, keeper=True, text_fails=False, labels=None,
        connected=False, **lane_kw):
    """A lane test dir, a stand-in desktop holding its settings.db, a recorded keeper, the
    stand-in phone tools.

    `devices` is the simulator list: a list of (name, udid, state), where "{keeper}" in a name is
    the keeper's pid. `labels` replaces the phone's label map; `connected` puts the phone on the
    link once enrolled. Yields a dict with the desktop, root, keeper, env and a reader of the
    log."""
    with dt.lane(job, **lane_kw) as root, \
            phone(job, root, devices, keeper, text_fails, labels) as p:
        # The fresh root's first lane holds slot 1 (`dt.lane`).
        d = PairDesktop("app.hylla.test.slot1" if identifier is None else identifier, p["log"],
                        connected=connected)
        try:
            yield {"desktop": d, "root": root, **p}
        finally:
            d.close()


def pair(r, *argv):
    """The real CLI, on the stand-in desktop of `r` (`rig`) alone: it has no stop at acceptance,
    so a real desktop never reaches it (`pair_until_accepted`)."""
    if not isinstance(r.get("desktop"), PairDesktop):
        raise AssertionError("the pair CLI is run on a stand-in desktop alone")
    port = r["desktop"].port
    p = subprocess.run([sys.executable, "-B", LANES, "pair", "x", "--port", str(port), *argv],
                       capture_output=True, text=True, timeout=300, env=r["env"])
    return p.returncode, p.stdout, p.stderr


class AcceptedDesktop(Exception):
    """Raised from `pair`'s first report, which it makes only once the desktop is accepted."""


class PastAcceptance(Exception):
    """Raised in place of a WebDriver command `pair` sends past the identity question."""


# The one command `pair` sends a desktop before it accepts it (`lanes.lane_session`).
IDENTITY_QUESTION = "plugin:app|identifier"


def pair_until_accepted(p, port, root):
    """`lanes.pair` for x on the real desktop at `port`, run in THIS process with the stand-in
    phone `p`, stopped at acceptance. Every real desktop goes through here, never through the CLI,
    which has no stop: past acceptance pairing turns the desktop's phone link on.

    Two stops, each enough alone. `out` raises at `pair`'s first report, which it makes only once
    the desktop passed every check. And every WebDriver command but IDENTITY_QUESTION raises
    before it is sent, so even a `pair` changed to report later, or never, or to accept what it
    should refuse, sends the desktop nothing that writes. Returns ("accepted", first report),
    ("refused", why), or ("past acceptance", the command it was about to send)."""
    import lanes
    said, sessions = [], []
    real_invoke, real_open = lanes.WebDriver.invoke, lanes.WebDriver.open

    def invoke(self, cmd, args=None):
        if cmd != IDENTITY_QUESTION:
            raise PastAcceptance(cmd)
        return real_invoke(self, cmd, args)

    def open_session(self):
        sessions.append(self)
        return real_open(self)

    def first_report(msg):
        said.append(msg)
        raise AcceptedDesktop(msg)
    saved_env = dict(os.environ)
    os.environ.update({k: p["env"][k] for k in ("PATH", LOG_VAR, CONF_VAR)})
    lanes.WebDriver.invoke, lanes.WebDriver.open = invoke, open_session
    try:
        lanes.pair(reap.REPO, "x", port, root=root, out=first_report)
        got = ("past acceptance", "pair returned")
    except AcceptedDesktop:
        got = ("accepted", said[0])
    except PastAcceptance as e:
        got = ("past acceptance", str(e))
    except lanes.PairRefused as e:
        got = ("refused", str(e))
    finally:
        lanes.WebDriver.invoke, lanes.WebDriver.open = real_invoke, real_open
        os.environ.clear()
        os.environ.update(saved_env)
        # The stop leaves the accepted session open; a refusal already ended its own.
        for wd in sessions:
            with contextlib.suppress(lanes.LaneError):
                wd.close()
    return got


def expect_refused(label, got, *needles):
    kind, said = got
    if kind != "refused":
        return fail(f"{label}: {kind}, not refused: {said}")
    for n in needles:
        if n not in said:
            fail(f"{label}: the refusal lacks {n!r}: {said}")


def expect_accepted(label, got, want):
    kind, said = got
    if kind != "accepted" or not said.startswith(want):
        fail(f"{label}: {kind} ({said}), not accepted as {want}")


@case
def pair_accepts_the_real_desktop_self_pair_names_and_refuses_its_old_name():
    """self-pair.sh names its desktop through `lanes.desktop_identity` and launches it by `focus`
    alone, on that job's data; `pair` must accept that real desktop. The first thing `pair` says,
    and only once the desktop passed every check, is which desktop it took; the run is stopped
    there (`pair_until_accepted`), since the pairing that follows opens the link on this machine's
    networks and needs the signed phone app on a simulator. The name self-pair.sh gave before
    slots (an identifier recorded, no slot taken) is refused before anything."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    with dt.real_lane("x", bundle, ident, slot, recorded=False) as r, \
            phone("x", r["root"]) as p:
        port, root = r["port"], r["root"]
        before = dt.ask(port, "remote_link_settings_show").get("settings")
        slot_file = os.path.join(lanetest.testdir("x", root), lanetest.SLOT)
        os.rename(slot_file, slot_file + ".away")
        lanetest.record_identifier("x", "app.hylla.test.x", root)
        expect_refused("real desktop, named as self-pair.sh named it before slots",
                       pair_until_accepted(p, port, root), "no lane test app was built for x")
        if phone_calls(p):
            fail(f"real desktop, old name: acted on a device: {phone_calls(p)}")
        os.rename(slot_file + ".away", slot_file)
        expect_accepted("the real desktop self-pair.sh names", pair_until_accepted(p, port, root),
                        f"ok desktop {ident} (pid {r['pid']}, {os.path.realpath(r['data'])})")
        if phone_calls(p):
            fail(f"pair acted on a device before the desktop was taken: {phone_calls(p)}")
        after = dt.ask(port, "remote_link_settings_show").get("settings")
        if after != before:
            fail(f"pair changed the real desktop's link before it was stopped: {before} -> {after}")


def expect(label, got, want_code, *needles):
    code, out, err = got
    if code != want_code:
        fail(f"{label}: exit {code}, not {want_code}\nstdout: {out}\nstderr: {err}")
    for n in needles:
        if n not in err:
            fail(f"{label}: stderr lacks {n!r}: {err}")
    leaked = [s for s in SECRETS if s in out or s in err]
    if leaked:
        fail(f"{label}: printed the pairing link (or part of it): {leaked}")


def phone_calls(r):
    """Every call that acts on a device: anything but a listing or a look."""
    return [e for e in r["events"]() if e["who"] in ("idb", "xcrun")
            and e["argv"][:3] != ["simctl", "list", "devices"]]


def expect_untouched(label, r, asked=True):
    """Nothing saved, no device acted on, and (when `asked` is False) the app never asked."""
    d = r["desktop"]
    if d.saves():
        fail(f"{label}: saved {d.saves()}")
    if phone_calls(r):
        fail(f"{label}: acted on a device: {phone_calls(r)}")
    if not asked and (d.opened or d.invoked):
        fail(f"{label}: the app was asked anyway: {d.opened} {d.invoked}")
    if d.opened != d.closed:
        fail(f"{label}: sessions opened {d.opened}, ended {d.closed}")


@case
def refuses_the_real_desktop_built_as_any_other_app():
    """The real wdio desktop as another slot's build (x holds the next slot), as the per-job name
    lane apps ran as before slots, and as the phone test app, each on x's data and launched as
    self-pair.sh launches it: refused by name before any device is touched, the real row
    unchanged. Each runs stopped at acceptance (`pair_until_accepted`)."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    for label, build, answers, holds in (
            ("another slot's build", bundle, ident, slot + 1),
            ("the per-job name", REAL[dt.PER_JOB_BUILD[0]], dt.PER_JOB_BUILD[0], 1),
            ("the phone test app", REAL[dt.PHONE_BUILD[0]], dt.PHONE_BUILD[0], 1)):
        with dt.real_lane("x", build, answers, holds, recorded=False) as r, \
                phone("x", r["root"]) as p:
            port = r["port"]
            before = dt.ask(port, "remote_link_settings_show").get("settings")
            own = lanetest.slot_identity(holds)[0]
            expect_refused(f"real desktop as {label}", pair_until_accepted(p, port, r["root"]),
                           f"'{answers}'", f"not the lane test app {own}")
            if phone_calls(p):
                fail(f"real desktop as {label}: acted on a device: {phone_calls(p)}")
            after = dt.ask(port, "remote_link_settings_show").get("settings")
            if after != before:
                fail(f"real desktop as {label}: a refusal changed the row: {before} -> {after}")


@case
def refuses_every_desktop_but_the_jobs_lane_test_app():
    """Answers no real build may give: the installed and dev identities, whose builds would share
    the developer's own app state (the declare suite's FakeDesktop says why)."""
    for ident in ("app.hylla", "app.hylla.dev"):
        with rig(identifier=ident) as r:
            expect(f"identifier {ident}", pair(r), 3, f"'{ident}'",
                   "not the lane test app app.hylla.test.slot1")
            expect_untouched(f"identifier {ident}", r)


SHARED = "app.hylla.test.shared"
# The bundle main's shared binary is wrapped in here: a test identity of its own, so it shares no
# macOS state with a lane's app, which `lanes.py app --backend main` bundles under its slot. The
# binary still answers SHARED, the identity it was compiled with.
SHARED_BUNDLE = ("app.hylla.test.suites-shared", "Hylla Test suites shared")
# What `main` sets up for the shared cases (`shared_desktop`); None when the tier does not run.
SHARED_REAL = None


@contextlib.contextmanager
def shared_desktop(real):
    """main's shared wdio build, as `lanes.py app --backend main` runs it (`lanes.shared_app`,
    then `lanes.bundle_shared`): bundled with no compile into this checkout's desktops dir, its
    front end this checkout's build served on a port of its own. Bundled only when the real tier
    runs (`real`); a failure is a failure, never a skip.

    MAIN'S SHARED BUILD IS NEVER BUILT HERE: it and the seed under it are real shared state, and a
    run of this suite rebuilt both cold. When the shared build is not current for main, or the seed
    a build would start from is stale, the tier SKIPs, naming why, under the gate's REQUIRE too:
    `lanes.py app <job> --backend main` builds it. Yields {"bundle", "env"} or None."""
    if real is None:
        yield None
        return
    import lanes
    app_dir = os.path.join(dt.CHECKOUT, lanes.TOOL_DIR["tauri"])
    dest = os.path.join(lanes.desktops_target(dt.desktops_tauri_target()), "shared")
    work = tempfile.mkdtemp(dir=dt.BOX, prefix="shared-")
    server, built = None, None
    try:
        with dt._real_state():
            try:
                target, name = lanes.shared_app(reap.REPO, True, dt.REAL_ROOT, build=False)
            except lanes.SharedNotBuilt as e:
                print(f"SKIP the shared tier (every real shared-build case): {e}; "
                      "`lanes.py app <job> --backend main` builds it")
                target = None
            if target is not None:
                lanetest.record_identifier(dt.holder_job(), SHARED_BUNDLE[0], dt.REAL_ROOT)
    except Exception as e:  # noqa: BLE001 - a read that fails is the tier failing
        fail(f"the shared tier could not read main's shared build: {type(e).__name__}: {e}")
        target = None
    if target is None:
        yield None
        return
    try:
        with open(os.path.join(work, "server.log"), "w", encoding="utf-8") as log:
            server, url = lanes._serve_front_end(app_dir, log)
            os.makedirs(dest, exist_ok=True)
            conf = {"identifier": SHARED_BUNDLE[0], "productName": SHARED_BUNDLE[1],
                    "build": {"devUrl": url}}
            bundle = lanes.bundle_shared(app_dir, target, name, os.path.join(work, "tauri.json"),
                                         conf, True, dest)
            print(f"shared tier: {bundle} on main's {name}, front end at {url}")
            built = {"bundle": bundle, "env": {lanes.DEV_URL_VAR: url}}
    except Exception as e:  # noqa: BLE001 - a build that fails is the tier failing
        fail(f"the shared tier could not bundle main's shared build: {type(e).__name__}: {e}")
        built = None
    try:
        yield built
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()


@contextlib.contextmanager
def _toy_real_root(stale_seed):
    """A scratch root under BOX standing where the real one does (`dt.REAL_ROOT`, `reap.REPO`):
    a repository committing the desktop lock, and a tauri seed whose stamp is stale (it names
    another lock) or fresh by every field `seed_status` reads; no shared build is made from it.
    `lanes.refresh` and `lanes.clone`, the two ways a shared build starts, record their call and
    raise at entry, so no build runs whatever the code under test does."""
    import lanes
    box = tempfile.mkdtemp(dir=dt.BOX, prefix="toyroot-")
    repo, root = os.path.join(box, "repo"), os.path.join(box, "scratch")
    os.makedirs(os.path.join(repo, "app", "src-tauri"))
    os.makedirs(root)
    with open(os.path.join(repo, "app", "src-tauri", "Cargo.lock"), "w") as fh:
        fh.write("# toy lock\n")
    with open(os.path.join(repo, "app", "src-tauri", "Cargo.toml"), "w") as fh:
        fh.write("[package]\nname = \"toy\"\n")
    for argv in (["init", "-q", "-b", "main"], ["add", "-A"],
                 ["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "toy"]):
        subprocess.run(["git", "-C", repo, *argv], check=True, capture_output=True)
    reap.init_root(root, repo=repo)
    seed = lanes.seed_path(root, "tauri")
    os.makedirs(seed)
    steps = lanes.STEPS["tauri"]
    stamp = {"inputs": {"a": "0" * 64}, "commit": "1" * 40, "built_at": "then",
             "lock_sha256": "0" * 64 if stale_seed else lanes.lock_sha_at(repo, "main", "tauri"),
             "toolchain": lanes.toolchain(repo),
             "profile_sha256": lanes.profile_sha_at(repo, "main", "tauri"),
             "profile_env": dict(lanes.PROFILE_ENV), "steps": [n for n, _ in steps],
             "step_inputs_sha256": {n: lanes.step_input_shas("tauri", a) for n, a in steps}}
    with open(os.path.join(seed, lanes.STAMP), "w") as fh:
        json.dump(stamp, fh)
    if lanes.seed_status(root, "tauri", repo)[0] != ("stale" if stale_seed else "fresh"):
        raise AssertionError(f"control: the toy seed reads {lanes.seed_status(root, 'tauri', repo)}")
    calls = []

    def started(name):
        def at_entry(*a, **kw):
            calls.append(name)
            raise lanes.LaneError(f"stop: {name} would build")
        return at_entry

    saved = (dt.REAL_ROOT, reap.REPO, lanes.refresh, lanes.clone)
    target, checkout = os.environ.get("CARGO_TARGET_DIR"), dt.CHECKOUT
    os.environ["CARGO_TARGET_DIR"] = os.path.join(root, "toy-target")
    dt.CHECKOUT = repo
    dt.REAL_ROOT, reap.REPO = root, repo
    lanes.refresh, lanes.clone = started("refresh"), started("clone")
    try:
        yield {"root": root, "seed": seed, "calls": calls}
    finally:
        dt.REAL_ROOT, reap.REPO, lanes.refresh, lanes.clone = saved
        dt.CHECKOUT = checkout
        if target is None:
            os.environ.pop("CARGO_TARGET_DIR", None)
        else:
            os.environ["CARGO_TARGET_DIR"] = target


@case
def the_shared_tier_skips_and_builds_nothing_when_its_build_is_not_current():
    """The shared tier runs on the real root, so it never rebuilds main's shared app or the seed
    under it: a stale tauri seed, or a fresh one with no shared build made from it, SKIPs the
    tier with a line naming the shared build and the seed's state, and nothing starts a build."""
    for stale, needles in ((True, ("hylla-app-wdio is not built", "tauri seed is stale",
                                   "built from Cargo.lock")),
                           (False, ("hylla-app-wdio is not built", "fresh tauri seed"))):
        label = "a stale seed" if stale else "a fresh seed, no shared build"
        with _toy_real_root(stale) as toy:
            before = os.listdir(toy["root"]) + os.listdir(toy["seed"])
            out = io.StringIO()
            failed = len(failures)
            with contextlib.redirect_stdout(out):
                with shared_desktop({"slot": None}) as got:
                    pass
            said = out.getvalue()
            if toy["calls"]:
                fail(f"shared tier, {label}: a build started ({toy['calls']}): {said}")
            if got is not None or len(failures) != failed:
                fail(f"shared tier, {label}: did not skip ({got}); {failures[failed:]}")
            if not said.startswith("SKIP the shared tier") or not all(n in said for n in needles):
                fail(f"shared tier, {label}: the SKIP line does not name why: {said!r}")
            after = [n for n in os.listdir(toy["root"]) + os.listdir(toy["seed"])
                     if not n.endswith(".lock")]
            if sorted(after) != sorted(n for n in before if not n.endswith(".lock")):
                fail(f"shared tier, {label}: the root changed: {sorted(before)} -> {sorted(after)}")


@case
def declares_on_the_shared_backend_after_pairing_when_it_is_the_jobs_own_recorded_app():
    """`pair --declare` on main's shared build, recorded as x's app: the declaration proves the
    desktop again on its own session, and takes the shared identity there too.

    WHY A STAND-IN HERE, AND ONLY THIS: whether the real shared build is accepted, and every
    refusal of it, run on that build, stopped at acceptance (the two cases below). Past
    acceptance `pair` never asks which identity it took, so pairing itself is the slot cases'
    (`pairs_in_order_on_the_lane_simulator_and_never_prints_the_link`). What is left is the
    declaration, which runs only once pairing has turned the link on and needs the signed phone
    app on a simulator: no real run may go there."""
    with rig(identifier=SHARED) as r:
        lanetest.record("x", os.getpid(), "app", r["root"])
        got = pair(r, "--declare", "full-app", "--lane", dt.LANE)
        expect("shared backend, then --declare", got, 0)
        if got[0] == 0 and r["desktop"].invoked.count((IDENTITY_QUESTION, {})) != 2:
            fail(f"shared backend, --declare: the app was not asked who it is twice: "
                 f"{[c for c, _ in r['desktop'].invoked]}")


@case
def pairs_the_real_shared_build_when_it_is_the_jobs_own_recorded_app():
    """main's real shared build on x's data, answering app.hylla.test.shared, launched and
    recorded as `lanes.py app x` launches it: `pair` accepts it, as x's own slot, stopped at
    acceptance (`pair_until_accepted`), the real row unchanged and no device touched. The control
    for every refusal of the same build below."""
    if SHARED_REAL is None:
        return
    with dt.real_lane("x", SHARED_REAL["bundle"], SHARED_BUNDLE[0], 1,
                      env=SHARED_REAL["env"]) as r, phone("x", r["root"]) as p:
        port, root = r["port"], r["root"]
        said = dt.ask(port, IDENTITY_QUESTION)
        if said != SHARED:
            return fail(f"control: main's shared build answers {said!r}, not {SHARED}")
        before = dt.ask(port, "remote_link_settings_show").get("settings")
        expect_accepted("the real shared build, recorded as x's app",
                        pair_until_accepted(p, port, root),
                        f"ok desktop app.hylla.test.slot1 (pid {r['pid']}, "
                        f"{os.path.realpath(r['data'])})")
        if phone_calls(p):
            fail(f"shared build accepted: acted on a device: {phone_calls(p)}")
        after = dt.ask(port, "remote_link_settings_show").get("settings")
        if after != before:
            fail(f"shared build accepted: the row changed before the stop: {before} -> {after}")


def _record_other_role(r):
    lanetest.record("x", r["pid"], "frontend", r["root"])


def _record_other_job(r):
    lanetest.ensure("y", r["root"])
    lanetest.record("y", r["pid"], "app", r["root"])


def _reuse_pid(r):
    rewrite_record(r, r["pid"], comm="/bin/not-the-app")


@case
def refuses_the_real_shared_build_unless_it_is_the_jobs_own_recorded_app():
    """main's real shared build on x's data, answering app.hylla.test.shared, launched as
    `lanes.py app` launches it but never recorded as x's app: launched by `focus` alone, then
    recorded in another role, or as job y's app; or recorded as x's app and the record no longer
    naming the process. Each is refused by name before any device is touched, the real row
    unchanged, each run stopped at acceptance (`pair_until_accepted`). The control: the same build
    recorded as x's app is accepted (the case above)."""
    if SHARED_REAL is None:
        return
    bundle, env = SHARED_REAL["bundle"], SHARED_REAL["env"]
    for label, recorded, change in (("nothing recorded", False, None),
                                    ("recorded in another role", False, _record_other_role),
                                    ("another job's app", False, _record_other_job),
                                    ("pid reused", True, _reuse_pid)):
        with dt.real_lane("x", bundle, SHARED_BUNDLE[0], 1, recorded=recorded, env=env) as r, \
                phone("x", r["root"]) as p:
            port, root = r["port"], r["root"]
            said = dt.ask(port, IDENTITY_QUESTION)
            if said != SHARED:
                fail(f"control: main's shared build answers {said!r}, not {SHARED}")
                continue
            if change:
                change(r)
            before = dt.ask(port, "remote_link_settings_show").get("settings")
            expect_refused(f"shared build, {label}", pair_until_accepted(p, port, root),
                           f"'{SHARED}'", "not the lane test app app.hylla.test.slot1",
                           "the shared build is taken only from the app `lanes.py app` launched")
            if phone_calls(p):
                fail(f"shared build, {label}: acted on a device: {phone_calls(p)}")
            after = dt.ask(port, "remote_link_settings_show").get("settings")
            if after != before:
                fail(f"shared build, {label}: a refusal changed the row: {before} -> {after}")


def rewrite_record(r, pid, **change):
    path = os.path.join(lanetest.testdir("x", r["root"]), lanetest.PIDS)
    with open(path, encoding="utf-8") as fh:
        recs = json.load(fh)
    for rec in recs:
        if rec.get("pid") == pid and rec.get("role") == "app":
            rec.update(change)
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(recs, fh)


@case
def refuses_a_desktop_holding_another_settings_db_and_never_asks_it():
    with rig(held=("data", "elsewhere")) as r:
        expect("held elsewhere", pair(r), 3, "outside")
        expect_untouched("held elsewhere", r, asked=False)


@case
def refuses_without_a_lane_test_dir():
    with rig(minted=False, keeper=False, held=("elsewhere",)) as r:
        expect("no lane test dir", pair(r), 3, "hylla-lanetest-x", "does not exist")
        expect_untouched("no lane test dir", r, asked=False)


@case
def refuses_a_simulator_not_minted_for_the_job():
    for devices, needle in (
            ([("cas-sim-y-{keeper}", LANE_UDID, "Booted")], "no booted simulator"),
            ([(f"cas-sim-x-{os.getpid()}", LANE_UDID, "Booted")], "no booted simulator"),
            ([("cas-sim-x-{keeper}", LANE_UDID, "Shutdown")], "no booted simulator"),
            ([("hylla-selfpair-x", LANE_UDID, "Booted")], "no booted simulator")):
        with rig(devices=devices) as r:
            expect(f"devices {devices}", pair(r), 3, needle, "lanes.py sim x")
            expect_untouched(f"devices {devices}", r, asked=False)
    # Named by --udid, each says why it is not the job's.
    for devices, needle in (
            ([(f"cas-sim-x-{os.getpid()}", LANE_UDID, "Booted")], "no live keeper"),
            ([("cas-sim-x-{keeper}", LANE_UDID, "Shutdown")], "not booted"),
            ([("cas-sim-y-{keeper}", LANE_UDID, "Booted")], "not cas-sim-x-<pid>")):
        with rig(devices=devices) as r:
            expect(f"--udid on {devices}", pair(r, "--udid", LANE_UDID), 3, needle)
            expect_untouched(f"--udid on {devices}", r, asked=False)
    with rig(keeper=False, devices=[("cas-sim-x-999999", LANE_UDID, "Booted")]) as r:
        expect("no keeper recorded", pair(r), 3, "no booted simulator")
        expect_untouched("no keeper recorded", r, asked=False)


def rewrite_keeper(r, **change):
    """Change the recorded keeper's identity, as if its pid now names another process."""
    path = os.path.join(lanetest.testdir("x", r["root"]), lanetest.PIDS)
    with open(path, encoding="utf-8") as fh:
        recs = json.load(fh)
    for rec in recs:
        if rec.get("pid") == r["keeper"]:
            rec.update(change)
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(recs, fh)


@case
def refuses_a_simulator_whose_recorded_keeper_no_longer_runs_as_recorded():
    """The keeper was recorded, but has died or its pid now names another process."""
    def died(r):
        os.kill(r["keeper"], signal.SIGTERM)
        os.waitpid(r["keeper"], 0)
    breaks = (("keeper died", died),
              ("pid reused: other start",
               lambda r: rewrite_keeper(r, start="Thu Jan  1 00:00:00 1970")),
              ("pid reused: other command",
               lambda r: rewrite_keeper(r, comm="/bin/not-the-keeper")))
    for label, broken in breaks:
        for argv, needle in (((), "no booted simulator"), (("--udid", LANE_UDID), "no live keeper")):
            with rig() as r:
                broken(r)
                expect(f"{label} {argv}", pair(r, *argv), 3, needle, "lanes.py sim x")
                expect_untouched(f"{label} {argv}", r, asked=False)


@case
def refuses_the_developers_own_phones():
    """His own booted simulators: never chosen, and refused when named."""
    for name in OWN_PHONES:
        with rig(devices=[(name, PRO_UDID, "Booted")]) as r:
            expect(f"only {name} booted", pair(r), 3, "no booted simulator")
            expect_untouched(f"only {name} booted", r, asked=False)
        with rig(devices=[("cas-sim-x-{keeper}", LANE_UDID, "Booted"),
                          (name, PRO_UDID, "Booted")]) as r:
            expect(f"--udid {name}", pair(r, "--udid", PRO_UDID), 3, f"'{name}'")
            expect_untouched(f"--udid {name}", r, asked=False)
            if any(PRO_UDID in json.dumps(e) for e in r["events"]() if e["who"] == "idb"):
                fail(f"--udid {name}: idb was pointed at it")


@case
def refuses_two_lane_simulators_without_a_udid():
    with rig(devices=[("cas-sim-x-{keeper}", LANE_UDID, "Booted"),
                      ("cas-sim-x-{keeper}", PRO_UDID, "Booted")]) as r:
        expect("two of x's", pair(r), 3, "--udid")
        expect_untouched("two of x's", r, asked=False)


@case
def refuses_a_list_that_does_not_ship_before_anything_else():
    with rig() as r:
        expect("--declare board", pair(r, "--declare", "board"), 3,
               "the one that ships is full-app")
        expect_untouched("--declare board", r, asked=False)
    with rig() as r:
        expect("--declare with no lane checkout", pair(r, "--declare", "full-app"), 3,
               "no lane checkout", f"{os.sep}wt-x")
        expect_untouched("--declare with no lane checkout", r, asked=False)


def steps_of(r):
    """The log reduced to the steps that matter, in the order they happened."""
    out = []
    for e in r["events"]():
        if e["who"] == "desktop" and e["cmd"] == "remote_pairing_offering":
            # Which way it was told matters as much as that it was told.
            out.append(("desktop", e["cmd"], (e.get("args") or {}).get("shown")))
        elif e["who"] == "desktop":
            out.append(("desktop", e["cmd"]))
        elif e["who"] == "idb" and e["argv"][:2] == ["ui", "tap"]:
            out.append(("tap", e.get("label")))
        elif e["who"] == "idb" and e["argv"][:2] == ["ui", "text"]:
            out.append(("text", e["argv"][-1] == LINK))
        elif e["who"] == "xcrun" and "notifyutil" in e["argv"]:
            out.append(("notify", " ".join(e["argv"][e["argv"].index("notifyutil") + 1:])))
        elif e["who"] == "xcrun" and e["argv"][:2] == ["simctl", "io"]:
            out.append(("shot", e["argv"][2]))
    return out


PAIRED_STEPS = [
    ("desktop", "plugin:app|identifier"),
    ("desktop", "remote_link_settings_show"),
    ("desktop", "remote_link_settings_save"),
    ("desktop", "remote_pairing_show"),
    # The desktop listens for a pairing only while it is told a code is shown.
    ("desktop", "remote_pairing_offering", True),
    ("tap", "Show more"),
    ("tap", "No camera? Paste the pairing link"),
    ("text", True),
    ("tap", "Pair"),
    ("desktop", "remote_pairing_show"),
    ("desktop", "remote_pairing_decide"),
    ("desktop", "remote_pairing_show"),
    ("desktop", "remote_pairing_offering", False),
    ("notify", "-s com.apple.BiometricKit.enrollmentChanged 1"),
    ("notify", "-p com.apple.BiometricKit.enrollmentChanged"),
    ("desktop", "remote_connections"),
]
PAIR_STEPS = PAIRED_STEPS + [
    ("tap", "Unlock"),
    ("notify", "-p com.apple.BiometricKit_Sim.pearl.match"),
]


@case
def pairs_in_order_on_the_lane_simulator_and_never_prints_the_link():
    with rig(devices=[("cas-sim-x-{keeper}", LANE_UDID, "Booted"),
                      (OWN_PHONES[0], PRO_UDID, "Booted")]) as r:
        shot = os.path.join(r["work"], "terminal.png")
        got = pair(r, "--shot", shot)
        expect("pair", got, 0)
        code, out, err = got
        if code:
            return
        steps = steps_of(r)
        if steps != PAIR_STEPS + [("shot", LANE_UDID)]:
            fail("pair: steps out of order or missing:\n  "
                 + "\n  ".join(map(str, steps)))
        for e in r["events"]():
            if e["who"] == "idb" and e["argv"][2:4] != ["--udid", LANE_UDID]:
                fail(f"pair: an idb call not pinned to the lane simulator: {e['argv']}")
            if e["who"] == "xcrun" and "notifyutil" in e["argv"] and LANE_UDID not in e["argv"]:
                fail(f"pair: a simctl call not on the lane simulator: {e['argv']}")
        saved = r["desktop"].saves()
        if len(saved) != 1:
            return fail(f"pair saved {len(saved)} times: {saved}")
        row = saved[0]
        host, _, port = (row.get("listen") or "").partition(":")
        if row.get("enabled") is not True or host != "127.0.0.1" or not port.isdigit() \
                or int(port) == r["desktop"].port:
            fail(f"pair did not turn the link on at a loopback port of its own: {row}")
        if row.get("tuning") != {"settings_recheck_ms": 1000} or row.get("commands") != []:
            fail(f"pair did not keep the rest of the row: {row}")
        if not os.path.isfile(shot) or shot not in out:
            fail(f"pair took no screenshot at {shot}, or did not name it: {out}")
        d = r["desktop"]
        if d.opened != d.closed or len(d.opened) != 1:
            fail(f"pair did not open and end one session: {d.opened} {d.closed}")
        for word in ("link on at 127.0.0.1:", "pairing link minted", "link entered",
                     "allowed", "paired", "unlocked"):
            if word not in out:
                fail(f"pair did not report the step {word!r}: {out}")


@case
def a_failing_phone_step_fails_loud_without_the_link():
    """idb echoing the link in its error: exit 1, the step named, the link redacted."""
    with rig(text_fails=True) as r:
        got = pair(r)
        expect("idb text fails", got, 1, "ui text", "<pairing link>")
        if any(s == ("tap", "Pair") for s in steps_of(r)):
            fail("idb text fails: went on to tap Pair")
        if r["desktop"].opened != r["desktop"].closed:
            fail("idb text fails: the session was left open")
        # Told a code is shown, the desktop is told it stopped, even on the way out of a failure.
        offers = [s[2] for s in steps_of(r) if s[:2] == ("desktop", "remote_pairing_offering")]
        if offers != [True, False]:
            fail(f"idb text fails: the shown code was not cleared on the way out: {offers}")


@case
def a_repair_on_an_unlocked_phone_does_not_wait_for_unlock():
    """The app asks for its unlock once a launch: paired again in a launch already unlocked, it
    draws no Unlock and dials at once. Pairing sees it on the link and taps nothing more."""
    with rig(labels={k: v for k, v in LABELS.items() if k != "Unlock"}, connected=True) as r:
        got = pair(r)
        expect("re-pair, already unlocked", got, 0)
        code, out, _ = got
        if code:
            return
        if steps_of(r) != PAIRED_STEPS:
            fail("re-pair, already unlocked: steps out of order or missing:\n  "
                 + "\n  ".join(map(str, steps_of(r))))
        if "already unlocked" not in out:
            fail(f"re-pair, already unlocked: did not say so: {out}")


@case
def declare_is_saved_before_the_link_admits_the_phone():
    """An unlocked phone starts its first terminal at once, so a list saved after the unlock
    reaches it too late: that terminal is refused as not declared."""
    with rig() as r:
        got = pair(r, "--declare", "full-app", "--lane", dt.LANE)
        expect("pair --declare full-app", got, 0)
        code, out, _ = got
        if code:
            return
        saved = r["desktop"].saves()
        if len(saved) != 2 or any(s.get("commands") != dt.SHIPPED for s in saved):
            return fail(f"pair --declare: the link was on without the list: saves {saved}")
        if saved[1].get("enabled") is not True or not saved[1].get("listen"):
            fail(f"pair --declare did not turn the link on: {saved}")
        steps = steps_of(r)
        last_save = max(i for i, s in enumerate(steps)
                        if s == ("desktop", "remote_link_settings_save"))
        first_tap = min(i for i, s in enumerate(steps) if s[0] == "tap")
        if last_save > first_tap:
            fail("pair --declare: a save came after the phone was touched:\n  "
                 + "\n  ".join(map(str, steps)))
        if f"declared full-app on app.hylla.test.slot1: {len(dt.SHIPPED)} commands" not in out:
            fail(f"pair --declare did not report the declaration: {out}")
        # The declaration proves the desktop on its own session, before pairing opens its own.
        d = r["desktop"]
        if len(d.opened) != 2 or d.opened != d.closed:
            fail(f"pair --declare: sessions opened {d.opened}, ended {d.closed}")
        cmds = [c for c, _ in d.invoked]
        if cmds.count("plugin:app|identifier") != 2:
            fail(f"pair --declare: the app was not asked who it is twice: {cmds}")


@case
def pair_hands_the_declaration_to_the_one_declare_function():
    """In-process, with `lanes.declare` replaced: pair calls it, once, with the job and port."""
    import lanes
    calls = []

    held = {}

    def fake_declare(repo, job, name, port, root=None):
        calls.append((repo, job, name, port))
        # Saves nothing, so pair's check that the link came on with the list sees the row as is.
        return {"identifier": "app.hylla.test.slot1", "pid": os.getpid(), "data": "d",
                "seed": "s", "commands": held["desktop"].current.get("commands")}
    with rig() as r:
        held["desktop"] = r["desktop"]
        saved_env, real = dict(os.environ), lanes.declare
        os.environ.update({k: r["env"][k] for k in ("PATH", LOG_VAR, CONF_VAR)})
        lanes.declare = fake_declare
        try:
            lanes.pair(reap.REPO, "x", r["desktop"].port, declare_list="full-app",
                       out=lambda _msg: None)
        except Exception as e:  # noqa: BLE001 - reported as a failure
            fail(f"in-process pair crashed: {type(e).__name__}: {e}")
        finally:
            lanes.declare = real
            os.environ.clear()
            os.environ.update(saved_env)
        if calls != [(reap.REPO, "x", "full-app", r["desktop"].port)]:
            fail(f"pair called declare {calls}")


def main():
    global REAL, SHARED_REAL
    only = [n for n in os.environ.get(dt.CASES_VAR, "").split(",") if n]
    unknown = sorted(set(only) - {fn.__name__ for fn in ran})
    if unknown:
        print(f"no case {unknown} in this suite ({dt.CASES_VAR})")
        return 1
    selected = [fn for fn in ran if not only or fn.__name__ in only]
    with dt.real_desktops((dt.PER_JOB_BUILD, dt.PHONE_BUILD)) as REAL, \
            shared_desktop(REAL) as SHARED_REAL:
        for fn in selected:
            try:
                fn()
            except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
                fail(f"{fn.__name__} crashed: {type(e).__name__}: {e}")
    # What the declare suite's helpers recorded (the real tier's build and release) is this run's.
    failures.extend(dt.failures)
    for f in failures:
        print(f)
    print(f"lanes_pair: {len(selected)} case(s), {len(failures)} failure(s)")
    return 1 if failures or not selected else 0


if __name__ == "__main__":
    sys.exit(main())
