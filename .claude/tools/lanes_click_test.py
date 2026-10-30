"""`lanes.py click` against the REAL desktop, and against the real `lsof` for every refusal.

- The real-desktop tier is the declare suite's (`lanes_declare_test.real_desktops`): this
  checkout's wdio desktop, built as the slot a holder job takes, launched and recorded as
  `lanes.py app <job> --wdio` launches it, with the WebDriver port that launch minted. A click
  there must open the tab bar's "New tab" menu, which opens on the press: a WebDriver click, the
  element's own `click()`, leaves it shut (the control). Each refusal on the real app is read off
  the same menu: it stays shut.
- `FakeDesktop` stays only for what no real build may be: the installed (`app.hylla`) or dev
  (`app.hylla.dev`) identity, and a process on the port that is not the recorded app.

Every case runs the real CLI in a child process, so exit codes are the ones an agent sees. Every
scratch root is under the declare suite's BOX, and CASCADE_REAP_CONFINE_ROOT makes any path
outside it raise.

    python3 -B .claude/tools/lanes_click_test.py
"""

import contextlib
import os
import subprocess
import sys
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes_declare_test as dt  # noqa: E402
import lanetest  # noqa: E402

LANES = os.path.join(TOOLS, "lanes.py")
CASES_VAR = "LANES_CLICK_TEST_CASES"
# The tab bar's New tab trigger, shown at every window size; the menu it opens changes nothing. It
# opens on a press, and on a click with no press too (for a screen reader), so whether a press
# came is read from the events the button got, and whether the OS made them (`isTrusted`).
NEW_TAB = 'button[aria-label="New tab"]'
MENU_OPEN = "return document.querySelector('[role=\"menu\"][data-state=\"open\"]') !== null;"
# Starts the log of what reaches the button, once per page; each call empties it.
ARM = """
const b = document.querySelector(arguments[0]);
window.__clickSeen = [];
if (!b.__clickArmed) {
  b.__clickArmed = true;
  for (const t of ["pointerdown", "mousedown", "click"])
    b.addEventListener(t, (e) => window.__clickSeen.push(t + (e.isTrusted ? ":os" : ":script")),
                       true);
}
return true;
"""
SEEN = "return window.__clickSeen ?? null;"
# Shuts an open menu as Escape does: the menu listens on the document.
ESCAPE = ("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));"
          "return true;")
# What a person's click gives the button: the OS's press first. Radix cancels the press as it
# opens the menu, so the mouse-down and click that would follow may never reach the button.
OS_PRESS = "pointerdown:os"
MENU_WAIT_S = 10
# How long after a refusal the log is read: longer than AppKit takes to deliver a click.
QUIET_S = 1.5

failures = []
ran = []
# What `main` builds for this suite (`dt.real_desktops`); None when the tier does not run.
REAL = None


def fail(msg):
    failures.append(msg)


def case(fn):
    ran.append(fn)
    return fn


def click(*argv, timeout=120):
    """(exit code, stdout, stderr) of the real CLI. One that does not end is its own hang, a
    plain failure."""
    p = subprocess.run([sys.executable, "-B", LANES, "click", *argv],
                       capture_output=True, text=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def expect(label, got, want_code, *needles):
    code, out, err = got
    if code != want_code:
        fail(f"{label}: exit {code}, not {want_code}\nstdout: {out}\nstderr: {err}")
        return
    for n in needles:
        if n not in (out if want_code == 0 else err):
            fail(f"{label}: {'stdout' if want_code == 0 else 'stderr'} lacks {n!r}: {out}{err}")


def page(port, script, *args):
    """What `script` returns in the app's page, on a session of this suite's own."""
    sid = dt.wd(port, "POST", "/session",
                {"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})["sessionId"]
    try:
        return dt.wd(port, "POST", f"/session/{sid}/execute/sync",
                     {"script": script, "args": list(args)})
    finally:
        dt.wd(port, "DELETE", f"/session/{sid}")


def until(what, check, wait_s=dt.REAL_WAIT_S, slow=False):
    """Until `check` holds. `slow` marks a wait on the machine being slow (the page drawn), the
    one kind the gate may re-run; any other is what the case proves."""
    deadline = time.monotonic() + wait_s
    while True:
        got = check()
        if got:
            return got
        if time.monotonic() > deadline:
            raise (lanetest.BoundExpired if slow else AssertionError)(
                f"{what}: not within {wait_s}s")
        time.sleep(0.25)


@case
def only_a_wait_on_a_slow_machine_is_a_deadline():
    """The page being drawn is the machine's speed, so its wait is the gate's to re-run; a menu
    that does not open or shut, and a click that does not end, are what the cases prove, so
    each is a plain failure."""
    for slow, want in ((False, AssertionError), (True, lanetest.BoundExpired)):
        got = None
        try:
            until("probe", lambda: False, 0, slow=slow)
        except Exception as e:  # noqa: BLE001 - the type is what is checked
            got = e
        if type(got) is not want:
            fail(f"until(slow={slow}) raised {got!r}, not {want.__name__}")
    try:
        click("x", NEW_TAB, timeout=0.001)
    except lanetest.BoundExpired as e:
        fail(f"a click that did not end is a deadline: {e}")
    except subprocess.TimeoutExpired:
        pass
    else:
        fail("control: lanes.py click ended within 1 ms")


def drawn(port):
    """Until New tab is on screen: the page answers before the app has drawn it."""
    until("the tab bar's New tab", lambda: page(
        port, "const b = document.querySelector(arguments[0]);"
              "return b !== null && b.getBoundingClientRect().width > 0;", NEW_TAB), slow=True)


def quiet_after(port, label):
    """Fails `label` unless nothing reached the button since `ARM`, once a click would have."""
    time.sleep(QUIET_S)
    seen = page(port, SEEN)
    if seen != []:
        fail(f"{label}: the button got {seen}, so something clicked")
    if page(port, MENU_OPEN):
        fail(f"{label}: the menu opened")


@case
def clicks_the_one_match_on_the_jobs_own_app_as_the_os_does_where_webdriver_does_not():
    """The control first: WebDriver's own Element Click on New tab reaches it as one script-made
    click, no press. Then `click` reaches it first as the OS's press and with nothing script-made,
    the menu opens, and it says what it clicked, on which identity, pid, port and data."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    with dt.real_lane("x", bundle, ident, slot) as r:
        port = r["port"]
        drawn(port)
        page(port, ARM, NEW_TAB)
        sid = dt.wd(port, "POST", "/session",
                    {"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})["sessionId"]
        try:
            el = dt.wd(port, "POST", f"/session/{sid}/element",
                       {"using": "css selector", "value": NEW_TAB})
            dt.wd(port, "POST", f"/session/{sid}/element/{next(iter(el.values()))}/click", {})
        finally:
            dt.wd(port, "DELETE", f"/session/{sid}")
        seen = page(port, SEEN)
        if seen != ["click:script"]:
            fail(f"control: WebDriver's own click reached New tab as {seen}, not one "
                 "script-made click")
        page(port, ESCAPE)
        until("the menu shut again", lambda: not page(port, MENU_OPEN), MENU_WAIT_S)
        page(port, ARM, NEW_TAB)
        got = click("x", NEW_TAB)
        expect("click on x's own app", got, 0, "clicked <button> 'New tab'", f"on {ident}",
               f"pid {r['pid']}", f"port {port}", os.path.realpath(r["data"]))
        seen = page(port, SEEN)
        if not seen or seen[0] != OS_PRESS or not all(s.endswith(":os") for s in seen):
            fail(f"click on x's own app: New tab got {seen}, not the OS's press first and "
                 "nothing script-made")
        until("click on x's own app: the menu open after click", lambda: page(port, MENU_OPEN),
              MENU_WAIT_S)


@case
def refuses_a_port_a_selector_and_a_job_that_are_not_one_match_on_the_jobs_app():
    """On x's real recorded app: a port the launch did not mint, a selector matching nothing, one
    matching many, and job y, whose lane runs no app. Each exits 3 and nothing reaches New tab."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    with dt.real_lane("x", bundle, ident, slot) as r, dt.listener() as other:
        port = r["port"]
        drawn(port)
        page(port, ARM, NEW_TAB)
        lanetest.app_slot("y", r["root"])
        for label, argv, needles in (
                ("a port not minted", ("x", NEW_TAB, "--port", str(other.port)),
                 (f"port {other.port} is not the WebDriver port", f"serves {port}")),
                ("a selector matching nothing", ("x", "#no-such-element"),
                 ("no shown element matches",)),
                ("a selector matching many", ("x", "button"),
                 ("shown elements match", "--words")),
                ("job y", ("y", NEW_TAB), ("no app of y recorded with a WebDriver port",))):
            expect(f"real app, {label}", click(*argv), 3, *needles)
            quiet_after(port, f"real app, {label}")
        if other.contacted:
            fail(f"the port not minted was contacted: {other.contacted}")
        # Covered: an open menu lays its layer over the page, so New tab's centre is not New tab.
        sid = dt.wd(port, "POST", "/session",
                    {"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})["sessionId"]
        try:
            el = dt.wd(port, "POST", f"/session/{sid}/element",
                       {"using": "css selector", "value": NEW_TAB})
            dt.wd(port, "POST", f"/session/{sid}/element/{next(iter(el.values()))}/click", {})
        finally:
            dt.wd(port, "DELETE", f"/session/{sid}")
        until("the menu open, covering the page", lambda: page(port, MENU_OPEN), MENU_WAIT_S)
        page(port, ARM, NEW_TAB)
        expect("real app, New tab covered", click("x", NEW_TAB), 3, "is covered at its centre by")
        time.sleep(QUIET_S)
        if page(port, SEEN) != []:
            fail(f"real app, New tab covered: the button got {page(port, SEEN)}")


@case
def refuses_the_real_app_unless_it_is_the_jobs_own_recorded_slot_build():
    """The same real build launched as self-pair.sh does, never recorded as x's app; and recorded
    as x's app while x holds the next slot, so it answers another lane's identity. Each exits 3
    and nothing reaches New tab."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    for label, holds, recorded, needles in (
            ("not recorded", slot, False, ("no app of x recorded with a WebDriver port",)),
            ("another slot's build", slot + 1, True,
             (f"'{ident}'", f"not the lane test app {lanetest.slot_identity(slot + 1)[0]}"))):
        with dt.real_lane("x", bundle, ident, holds, recorded=recorded) as r:
            drawn(r["port"])
            page(r["port"], ARM, NEW_TAB)
            expect(f"real app, {label}", click("x", NEW_TAB), 3, *needles)
            quiet_after(r["port"], f"real app, {label}")


@contextlib.contextmanager
def recorded_fake(identifier, held=("data",), pid=None):
    """A lane test dir for x holding slot 1, a stand-in desktop answering `identifier`, and `pid`
    (this process by default) recorded as x's app on the stand-in's port. Yields (root, desktop)."""
    with dt.lane("x", held=held) as root, dt.desktop(identifier) as d:
        lanetest.record("x", pid or os.getpid(), "app", root, port=d.port)
        yield root, d


@case
def refuses_his_stable_and_dev_identities_and_asks_them_nothing_else():
    """What no real build may answer: the installed and dev identities. Refused by name; the only
    thing asked is who the app is."""
    for ident in ("app.hylla", "app.hylla.dev"):
        with recorded_fake(ident) as (_, d):
            expect(f"identifier {ident}", click("x", NEW_TAB), 3, f"'{ident}'",
                   "not the lane test app app.hylla.test.slot1")
            if [c for c, _ in d.invoked] != ["plugin:app|identifier"]:
                fail(f"identifier {ident}: asked {d.invoked}")


@case
def refuses_a_listener_holding_another_settings_db_and_never_asks_it():
    with recorded_fake("app.hylla.test.slot1", held=("data", "elsewhere")) as (_, d):
        expect("held elsewhere", click("x", NEW_TAB), 3, "outside")
        if d.opened:
            fail(f"held elsewhere: a session was opened: {d.opened}")


@case
def refuses_a_port_whose_listener_is_not_the_recorded_app():
    """x's record names another live process on the stand-in's port: what listens is not it."""
    other = subprocess.Popen(["sleep", "60"])
    try:
        with recorded_fake("app.hylla.test.slot1", pid=other.pid) as (_, d):
            expect("listener not the recorded app", click("x", NEW_TAB), 3,
                   f"pid {os.getpid()} listens on port {d.port}, not the recorded app, "
                   f"pid {other.pid}")
            if d.opened:
                fail(f"listener not the recorded app: a session was opened: {d.opened}")
    finally:
        other.kill()
        other.wait()


@case
def refuses_when_the_recorded_app_no_longer_runs():
    """x's recorded app has exited: its port is no one's to click on."""
    gone = subprocess.Popen(["sleep", "60"])
    try:
        with recorded_fake("app.hylla.test.slot1", pid=gone.pid) as (_, d):
            gone.kill()
            gone.wait()
            expect("recorded app gone", click("x", NEW_TAB), 3,
                   "no app of x recorded with a WebDriver port runs")
            if d.opened:
                fail(f"recorded app gone: a session was opened: {d.opened}")
    finally:
        if gone.poll() is None:
            gone.kill()
            gone.wait()


@case
def record_refuses_a_port_that_is_not_one():
    with dt.lane("x") as root:
        for port in (0, 65536, True, "4444"):
            try:
                lanetest.record("x", os.getpid(), "app", root, port=port)
            except lanetest.LaneTestError as e:
                if "is not a TCP port" not in str(e):
                    fail(f"record(port={port!r}) refused for another reason: {e}")
            else:
                fail(f"record(port={port!r}) was recorded")
        if any("port" in r for r in lanetest.records(lanetest.testdir("x", root))):
            fail("a refused port reached the record")


def main():
    global REAL
    ended = []
    with dt.real_desktops() as REAL:
        ended = lanetest.run_cases(ran, failures, CASES_VAR)
    # What the real tier's build and release add is no case's (lanetest.finish_cases).
    failures.extend(dt.failures)
    return lanetest.finish_cases("lanes_click", CASES_VAR, ended, failures)


if __name__ == "__main__":
    sys.exit(main())
