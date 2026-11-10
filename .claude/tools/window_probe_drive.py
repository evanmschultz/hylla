"""Probe 2: what a test app does while one WebKit helper is stopped. Measures; judges nothing.

    python3 -B .claude/tools/window_probe_drive.py <job> <folder for screenshots>
        [--seconds S] [--phases gpu,network,idle] [--quiet-control] [--page-beat]
        [--no-stopped-screenshot]

`--quiet-control` leaves the remote request and the click out of the control phase, so a stop can be
measured on a page that has made no request through the Network helper.

Changes nothing on the app but one button of its own, added to the page so a click has a harmless
target and a counted effect; the signals go through `helper-stop`, whose own checks tie the helper
to the job's recorded app. Each action has a budget, so a frozen page reads as a time-out, not a
hung probe. Never names a pid of its own.

The remote request goes to a server here, because a `fetch` of the page's own address may never
reach the Network helper: a hit counted on this side is the proof that the request left the app.
The click is AppKit's own mouse (`lanes.click`), because a page event would skip the route a person
uses. A control phase must show both working, or the stopped phases say nothing.

WebDriver reaches the page through the app, so a stalled action does not say which of them stalled.
The page therefore keeps a clock of its own, a timer whose long gaps are read after the stop: no gap
means the page ran throughout. `/status` touches no page, so it answers for the driver's server alone.
"""

import argparse
import base64
import http.server
import json
import os
import subprocess
import sys
import threading
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import reap  # noqa: E402

BUDGET_S = 8.0
# Longer than `lanes.click` can take on one mouse step, so an abandoned click never races the next
# one for the report file it deletes.
CLICK_BUDGET_S = 45.0
TARGET_ID = "window-probe-target"
RAF = ("const done = arguments[arguments.length - 1];"
       "requestAnimationFrame(() => requestAnimationFrame(() => done('frames')));")
FETCH = ("const done = arguments[arguments.length - 1];"
         "fetch(arguments[0], {cache: 'no-store'}).then(r => done('fetched ' + r.status),"
         " e => done('fetch failed ' + e));")
ADD_TARGET = """
const id = arguments[0];
if (document.getElementById(id)) return 'already there';
const b = document.createElement('button');
b.id = id;
b.style.cssText = 'position:fixed;left:40px;top:40px;width:220px;height:60px;z-index:2147483647';
b.textContent = 'probe clicks 0';
window.__probeClicks = { count: 0, trusted: 0 };
const beats = { count: 0, last: performance.now(), gaps: [] };
window.__probeBeats = beats;
setInterval(() => {
  const now = performance.now();
  if (now - beats.last > 1000) beats.gaps.push([Math.round(beats.last), Math.round(now - beats.last)]);
  beats.last = now;
  beats.count += 1;
}, 250);
b.addEventListener('click', (e) => {
  window.__probeClicks.count += 1;
  if (e.isTrusted) window.__probeClicks.trusted += 1;
  b.textContent = 'probe clicks ' + window.__probeClicks.count;
});
document.documentElement.appendChild(b);
return 'added';
"""
# WebDriver and native calls can both stall while the page runs on, so the page also calls out by
# itself: a beat counted at the server needs neither of them.
START_BEAT = "setInterval(() => { fetch(url, {cache: 'no-store'}).catch(() => {}); }, 1000);"
READ_CLICKS = "return window.__probeClicks;"
READ_BEATS = ("const b = window.__probeBeats;"
              "return { pageNow: Math.round(performance.now()), count: b.count, gaps: b.gaps };")


def hits_server():
    """A loopback server counting each request by its path, and when it came."""
    hits = {}
    start = time.monotonic()

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802 - the name http.server calls
            hits.setdefault(self.path, []).append(round(time.monotonic() - start, 3))
            self.send_response(200)
            self.send_header("Access-Control-Allow-Origin", "*")
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")

        def log_message(self, *_args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, hits, start


def bounded(name, action, budget=BUDGET_S):
    """Run `action` for at most `budget`, say what came back, and return the worker if it is still
    running."""
    got = {}

    def run():
        try:
            got["value"] = action()
        except Exception as e:  # noqa: BLE001 - the failure is the measurement
            got["error"] = repr(e)
    started = time.monotonic()
    worker = threading.Thread(target=run, daemon=True)
    worker.start()
    worker.join(budget)
    took = time.monotonic() - started
    said = "TIMED OUT" if worker.is_alive() else got.get("error") or str(got.get("value"))[:200]
    print(json.dumps({"action": name, "seconds": round(took, 3), "result": said}), flush=True)
    return worker if worker.is_alive() else None


class Probe:
    def __init__(self, job, folder):
        self.job = job
        self.folder = folder
        root = reap._root(None)
        _pid, port = lanes.lane_app_port(job, root)
        self.wd = lanes.WebDriver(port)
        self.wd.open()
        self.base = f"/session/{self.wd.sid}"
        self.server, self.hits, self.start = hits_server()
        self.click_worker = None
        self.clicks_known = 0
        self.stopped_screenshot = True
        self.href = self.sync("return location.href")

    def sync(self, script, args=()):
        return self.wd.call("POST", f"{self.base}/execute/sync",
                            {"script": script, "args": list(args)})

    def run_async(self, script, args=()):
        return self.wd.call("POST", f"{self.base}/execute/async",
                            {"script": script, "args": list(args)})

    def click(self):
        lanes.click(self.job, f"#{TARGET_ID}", out=lambda _line: None)
        return "clicked"

    def wait_for_click(self):
        """How the count stands once it moves past the last one seen; the budget says when it never
        did."""
        while True:
            now = self.sync(READ_CLICKS)
            if now["count"] > self.clicks_known:
                self.clicks_known = now["count"]
                return now
            time.sleep(0.05)

    def shot(self, name):
        encoded = self.wd.call("GET", f"{self.base}/screenshot")
        path = os.path.join(self.folder, f"{name}.png")
        with open(path, "wb") as fh:
            fh.write(base64.b64decode(encoded))
        return path

    def local_actions(self):
        bounded("server-status", lambda: self.wd.call("GET", "/status"))
        bounded("script", lambda: self.sync("return document.readyState"))
        bounded("frames", lambda: self.run_async(RAF))
        bounded("ipc", lambda: self.wd.invoke("plugin:app|identifier"))
        bounded("fetch-own-address", lambda: self.run_async(FETCH, [self.href]))

    def remote_and_click(self, name):
        remote = f"http://127.0.0.1:{self.server.server_address[1]}/{name}"
        bounded("fetch-remote", lambda: self.run_async(FETCH, [remote]))
        print(json.dumps({"server-hits-so-far": self.hits.get(f"/{name}", [])}), flush=True)
        if self.click_worker is not None and self.click_worker.is_alive():
            print(json.dumps({"action": "click", "result": "skipped: the last click still runs"}),
                  flush=True)
        else:
            self.click_worker = bounded("click", self.click, CLICK_BUDGET_S)
            bounded("click-seen-by-page", self.wait_for_click)

    def phase(self, name, remote_and_click=True):
        print(f"--- {name}, load {os.getloadavg()[0]:.1f}", flush=True)
        self.local_actions()
        if remote_and_click:
            self.remote_and_click(name)
        bounded("page-clock", lambda: self.sync(READ_BEATS))
        if name.endswith("-stopped") and not self.stopped_screenshot:
            print(json.dumps({"action": "screenshot", "result": "left out"}), flush=True)
        else:
            bounded("screenshot", lambda: self.shot(name))

    def start_beat(self):
        url = f"http://127.0.0.1:{self.server.server_address[1]}/beat"
        print(f"--- beat: {self.sync('const url = arguments[0];' + START_BEAT + 'return 1;', [url])}",
              flush=True)

    def close(self):
        beats = self.hits.pop("/beat", [])
        gaps = [[a, round(b - a, 3)] for a, b in zip(beats, beats[1:]) if b - a > 3]
        print(json.dumps({"beats": len(beats), "last": beats[-1:], "gaps-over-3s": gaps,
                          "seconds-now": round(time.monotonic() - self.start, 3)}), flush=True)
        print(json.dumps({"server-hits-all-phases": self.hits}), flush=True)
        self.server.shutdown()
        bounded("page-clock-at-end", lambda: self.sync(READ_BEATS))
        bounded("clicks-at-end", lambda: self.sync(READ_CLICKS))
        bounded("session-close", self.wd.close)


def helper_state(line):
    """The state `ps` reads for the pid `helper-stop` just said it stopped, so a stop that did not
    take shows in the log."""
    words = line.split()
    if len(words) < 3 or words[1] != "pid" or not words[2].isdecimal():
        return f"no pid in {line!r}"
    r = subprocess.run(["ps", "-o", "stat=", "-p", words[2]], capture_output=True, text=True,
                       timeout=BUDGET_S, check=False)
    return r.stdout.strip() or "gone"


def stopped_phase(probe, job, kind, seconds):
    if kind == "idle":
        # Nothing stopped: the same wait with no signal, for what the page's clocks read when idle.
        print(f"--- idle for {seconds:g}s", flush=True)
        time.sleep(seconds)
        probe.phase("idle-after")
        return
    stop = subprocess.Popen([sys.executable, "-B", os.path.join(TOOLS, "lanes.py"), "helper-stop",
                             job, kind, "--for", f"{seconds:g}"],
                            stdout=subprocess.PIPE, text=True)
    try:
        said = stop.stdout.readline().strip()
        print(said, flush=True)
        if stop.poll() is not None:
            print(f"--- {kind}: helper-stop already ended, exit {stop.returncode}", flush=True)
            return
        time.sleep(2)
        print(f"--- {kind}: helper state {helper_state(said)}", flush=True)
        probe.phase(f"{kind}-stopped")
        print(f"--- {kind}: helper still stopped when the phase ended: {stop.poll() is None}, "
              f"state {helper_state(said)}", flush=True)
        rest = stop.stdout.read().strip()
        print(f"--- {kind}: helper-stop exit {stop.wait()}: {rest}", flush=True)
    finally:
        # TERM makes helper-stop resume, so a driver that fails leaves nothing stopped.
        if stop.poll() is None:
            stop.terminate()
            stop.wait()
    probe.phase(f"{kind}-resumed")


def main(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("job")
    parser.add_argument("folder")
    # Long enough that every action of a phase, each at its whole budget, ends inside the stop.
    parser.add_argument("--seconds", type=float, default=120.0)
    parser.add_argument("--phases", default="gpu,network")
    parser.add_argument("--quiet-control", action="store_true")
    parser.add_argument("--page-beat", action="store_true")
    parser.add_argument("--no-stopped-screenshot", action="store_true")
    args = parser.parse_args(argv)
    probe = Probe(args.job, args.folder)
    probe.stopped_screenshot = not args.no_stopped_screenshot
    print(f"--- page: {probe.href}", flush=True)
    print(f"--- target: {probe.sync(ADD_TARGET, [TARGET_ID])}", flush=True)
    if args.page_beat:
        probe.start_beat()
    try:
        probe.phase("control", remote_and_click=not args.quiet_control)
        for kind in args.phases.split(","):
            stopped_phase(probe, args.job, kind, args.seconds)
    finally:
        probe.close()


if __name__ == "__main__":
    main(sys.argv[1:])
