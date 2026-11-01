"""Probe 2: what a test app does while one WebKit helper is stopped. Measures; judges nothing.

    python3 -B .claude/tools/window_probe_drive.py <job> <folder for screenshots> [seconds]

Changes nothing on the app but one button of its own, added to the page so a click has a harmless
target and a counted effect; the signals go through `helper-stop`, whose own checks tie the helper
to the job's recorded app. Each action has a budget, so a frozen page reads as a time-out, not a
hung probe. Never names a pid of its own.

The remote request goes to a server here, because a `fetch` of the page's own address may never
reach the Network helper: a hit counted on this side is the proof that the request left the app.
The click is AppKit's own mouse (`lanes.click`), because a page event would skip the route a person
uses. A control phase must show both working, or the stopped phases say nothing.
"""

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
b.addEventListener('click', (e) => {
  window.__probeClicks.count += 1;
  if (e.isTrusted) window.__probeClicks.trusted += 1;
  b.textContent = 'probe clicks ' + window.__probeClicks.count;
});
document.documentElement.appendChild(b);
return 'added';
"""
READ_CLICKS = "return window.__probeClicks;"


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

    def wait_for_click(self, before):
        """How the count stands once it moves past `before`; the budget says when it never did."""
        while True:
            now = self.sync(READ_CLICKS)
            if now["count"] > before:
                return now
            time.sleep(0.05)

    def shot(self, name):
        path = os.path.join(self.folder, f"{name}.png")
        with open(path, "wb") as fh:
            fh.write(base64.b64decode(self.wd.call("GET", f"{self.base}/screenshot")))
        return path

    def phase(self, name):
        print(f"--- {name}", flush=True)
        remote = f"http://127.0.0.1:{self.server.server_address[1]}/{name}"
        bounded("script", lambda: self.sync("return document.readyState"))
        bounded("frames", lambda: self.run_async(RAF))
        bounded("ipc", lambda: self.wd.invoke("plugin:app|identifier"))
        bounded("fetch-own-address", lambda: self.run_async(FETCH, [self.href]))
        bounded("fetch-remote", lambda: self.run_async(FETCH, [remote]))
        print(json.dumps({"server-hits-so-far": self.hits.get(f"/{name}", [])}), flush=True)
        if self.click_worker is not None and self.click_worker.is_alive():
            print(json.dumps({"action": "click", "result": "skipped: the last click still runs"}),
                  flush=True)
        else:
            before = self.sync(READ_CLICKS)["count"]
            self.click_worker = bounded("click", self.click, CLICK_BUDGET_S)
            bounded("click-seen-by-page", lambda: self.wait_for_click(before))
        bounded("screenshot", lambda: self.shot(name))

    def close(self):
        print(json.dumps({"server-hits-all-phases": self.hits}), flush=True)
        self.server.shutdown()
        try:
            self.wd.close()
        except lanes.LaneError as e:
            print(f"session not closed: {e}", flush=True)


def main(argv):
    job, folder = argv[:2]
    # Long enough that every action of a phase, each at its whole budget, ends inside the stop.
    seconds = float(argv[2]) if len(argv) > 2 else 120.0
    probe = Probe(job, folder)
    print(f"--- page: {probe.href}", flush=True)
    print(f"--- target: {probe.sync(ADD_TARGET, [TARGET_ID])}", flush=True)
    probe.phase("control")
    for kind in ("gpu", "network"):
        stop = subprocess.Popen([sys.executable, "-B", os.path.join(TOOLS, "lanes.py"), "helper-stop",
                                 job, kind, "--for", f"{seconds:g}"])
        time.sleep(2)
        if stop.poll() is not None:
            print(f"--- {kind}: helper-stop already ended, exit {stop.returncode}", flush=True)
            continue
        probe.phase(f"{kind}-stopped")
        print(f"--- {kind}: helper still stopped when the phase ended: {stop.poll() is None}",
              flush=True)
        print(f"--- {kind}: helper-stop exit {stop.wait()}", flush=True)
        probe.phase(f"{kind}-resumed")
    print(f"--- clicks the page counted: {probe.sync(READ_CLICKS)}", flush=True)
    probe.close()


if __name__ == "__main__":
    main(sys.argv[1:])
