"""The install tool must keep every terminal through an update, fail loudly when one is lost,
refuse an app it cannot ask to quit, and never signal anything.

Everything runs in a folder of the test's own. The installed and new bundles are folders laid out
as bundles; their daemon program is a stand-in script that answers `identify`, `list` and
`handover` from a state file, as the real `hylla-sessions` answers from its socket. The daemon's
pid, the pid a handover names as the new daemon, and every shell are real processes of the test's
own that write down every signal they can catch; after every case each must have heard none and
still be running, so a signal sent any way at all fails it. The running app is a stand-in that
listens on the update socket as the real app does, checks the token, answers and exits. Nothing
of the developer's is read, signalled or launched (`--no-launch`).
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).parent
TOOL = HERE / "stable_install.py"

FAKE_DAEMON = r'''#!/usr/bin/env python3
import json, os, sys
state_path = os.environ["STABLE_INSTALL_TEST_STATE"]
state = json.load(open(state_path))
cmd, args = sys.argv[1], sys.argv[2:]
opt = lambda name: args[args.index(name) + 1]
state.setdefault("calls", []).append([cmd] + args)
def save():
    json.dump(state, open(state_path, "w"))
if cmd in ("identify", "list") and state["daemon"] is None:
    save()
    sys.exit(f"hylla-sessions: no session daemon is listening on {opt('--socket')}: refused")
if cmd == "identify":
    save()
    print(json.dumps(state["daemon"]))
elif cmd == "list":
    save()
    print(json.dumps(state["sessions"]))
elif cmd == "handover":
    mode = state.get("handover", "ok")
    if mode == "fail":
        save()
        sys.exit("hylla-sessions: the handover failed: the new service exited")
    exe = opt("--exe")
    if exe != state["daemon"]["exe"]:
        save()
        sys.exit(f"hylla-sessions: {exe} is not the program this terminal service started from")
    program = os.path.join(os.path.dirname(exe), "hylla-sessions")
    # The new daemon is a recorder the test started, never a pid that may be anyone's.
    new = {"pid": state["next_daemon_pid"], "exe": program,
           "exe_ino": os.stat(program).st_ino, "protocol": 1, "can_hand_over": True}
    state["daemon"] = new
    if mode.startswith("lose:"):
        state["sessions"] = [s for s in state["sessions"] if s["session"] != mode[5:]]
    save()
    print(new["pid"])
'''

FAKE_APP = r'''#!/usr/bin/env python3
import json, os, socket, sys, time
data = sys.argv[1]
token = "t0ken-" + str(os.getpid())
with open(os.path.join(data, "app-control.token"), "w") as fh:
    fh.write(token)
path = os.path.join(data, "app-control.sock")
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(path)
srv.listen(1)
open(os.path.join(data, "app.ready"), "w").close()
while True:
    conn, _ = srv.accept()
    line = conn.makefile().readline()
    req = json.loads(line)
    with open(os.path.join(data, "app.asked"), "w") as fh:
        json.dump(req, fh)
    if req.get("token") != token or req.get("action") != "update_now":
        conn.sendall(b'{"ok":false,"error":"wrong token"}\n')
        conn.close()
        continue
    # As the real app does with files unsaved: it says it waits, again while it waits, and then
    # either goes on (the person saved) or refuses (the person said not now).
    waits = os.path.join(data, "app.waits")
    if os.path.exists(waits):
        then = open(waits).read().strip()
        for _ in range(3):
            conn.sendall(b'{"waiting":"2 files have unsaved changes; the person was asked"}\n')
            time.sleep(0.2)
        if then == "decline":
            conn.sendall(b'{"ok":false,"error":"the person chose not to update now: '
                         b'2 files have unsaved changes"}\n')
            conn.close()
            os.unlink(waits)
            continue
    conn.sendall(json.dumps({"ok": True, "pid": os.getpid(), "notice_shown": True}).encode() + b"\n")
    conn.close()
    os.unlink(path)
    sys.exit(0)
'''


# A process that writes down every signal it can catch and otherwise waits: the daemon and each
# shell. SIGKILL and SIGSTOP cannot be caught; a process gone or stopped afterwards shows those.
RECORDER = r'''
import os, signal, sys
out, ready = sys.argv[1], sys.argv[2]
def heard(number, _frame):
    with open(out, "a") as fh:
        fh.write(f"{number}\n")
for sig in signal.valid_signals():
    if sig in (signal.SIGKILL, signal.SIGSTOP):
        continue
    try:
        signal.signal(sig, heard)
    except (OSError, ValueError):
        pass
open(ready, "w").close()
while True:
    signal.pause()
'''


OLD_APP_C = r'''
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <unistd.h>
static int out;
static void heard(int sig) {
    char line[16];
    int n = snprintf(line, sizeof line, "%d\n", sig);
    write(out, line, n);
}
int main(int argc, char **argv) {
    out = open(argv[1], O_WRONLY | O_CREAT | O_APPEND, 0600);
    for (int sig = 1; sig < NSIG; sig++)
        if (sig != SIGKILL && sig != SIGSTOP) signal(sig, heard);
    close(open(argv[2], O_WRONLY | O_CREAT, 0600));
    for (;;) pause();
}
'''


class World:
    """One install, laid out in a folder of the test's own."""

    def __init__(self, root: Path):
        self.root = root
        self.app = root / "Hylla.app"
        self.new = root / "build" / "Hylla.app"
        self.data = root / "data"
        self.data.mkdir()
        self.state = root / "state.json"
        self.procs: list[subprocess.Popen] = []
        self.recorders: list[tuple[subprocess.Popen, Path]] = []
        for bundle, marker in ((self.app, "old"), (self.new, "new")):
            macos = bundle / "Contents" / "MacOS"
            macos.mkdir(parents=True)
            (bundle / "Contents" / "Info.plist").write_bytes(_plist("Hylla"))
            (macos / "Hylla").write_text(marker)
            (macos / "hylla-sessions").write_text(FAKE_DAEMON)
            os.chmod(macos / "hylla-sessions", 0o755)
            (bundle / "marker").write_text(marker)

    def sleeper(self) -> int:
        """A recorder of the test's own, in a session of its own so no terminal's signal reaches
        it; returns its pid."""
        n = len(self.recorders)
        heard, ready = self.root / f"signals-{n}.txt", self.root / f"ready-{n}"
        proc = subprocess.Popen([sys.executable, "-B", "-c", RECORDER, str(heard), str(ready)],
                                start_new_session=True)
        self.procs.append(proc)
        deadline = time.monotonic() + 10
        while not ready.exists():
            assert time.monotonic() < deadline, "a recorder never started"
            time.sleep(0.02)
        self.recorders.append((proc, heard))
        return proc.pid

    def signalled(self) -> list[str]:
        """Every daemon and shell this world made that heard a signal, stopped or died."""
        found = []
        for proc, heard in self.recorders:
            if heard.exists() and heard.read_text().strip():
                found.append(f"pid {proc.pid} heard signal(s) {heard.read_text().split()}")
            if proc.poll() is not None:
                found.append(f"pid {proc.pid} is gone ({proc.returncode})")
            else:
                state = subprocess.run(["ps", "-o", "stat=", "-p", str(proc.pid)],
                                       capture_output=True, text=True).stdout.strip()
                if state.startswith("T"):
                    found.append(f"pid {proc.pid} was stopped")
        return found

    def daemon(self, *, as_app: bool = False, handover: str = "ok", shells=("desktop-1",)):
        exe = self.app / "Contents" / "MacOS" / ("Hylla" if as_app else "hylla-sessions")
        sessions = [{"session": name, "pid": self.sleeper(), "exited": None} for name in shells]
        state = {"daemon": {"pid": self.sleeper(), "exe": str(exe),
                            "exe_ino": exe.stat().st_ino, "protocol": 1, "can_hand_over": True},
                 "sessions": sessions, "handover": handover,
                 "next_daemon_pid": self.sleeper()}
        self.state.write_text(json.dumps(state))
        return sessions

    def no_daemon(self):
        self.state.write_text(json.dumps({"daemon": None, "sessions": []}))

    def running_app(self) -> subprocess.Popen:
        script = self.root / "fake_app.py"
        script.write_text(FAKE_APP)
        proc = subprocess.Popen([sys.executable, "-B", str(script), str(self.data)])
        self.procs.append(proc)
        # Reaped the moment it exits, as launchd reaps the real app: an unreaped child stays
        # in the process table and reads as still running.
        threading.Thread(target=proc.wait, daemon=True).start()
        deadline = time.monotonic() + 10
        while not (self.data / "app.ready").exists():
            assert time.monotonic() < deadline, "the stand-in app never listened"
            time.sleep(0.02)
        return proc

    def old_build_running(self) -> subprocess.Popen:
        """A process listed as the installed app's own executable, with no update socket; it
        writes down every signal it can catch, as the recorders do."""
        exe = self.app / "Contents" / "MacOS" / "Hylla"
        source = self.root / "wait.c"
        source.write_text(OLD_APP_C)
        subprocess.run(["cc", "-o", str(exe), str(source)], check=True, timeout=120)
        heard, ready = self.root / "signals-old-app.txt", self.root / "ready-old-app"
        proc = subprocess.Popen([str(exe), str(heard), str(ready)], start_new_session=True)
        self.procs.append(proc)
        deadline = time.monotonic() + 10
        while not ready.exists():
            assert time.monotonic() < deadline, "the old build never started"
            time.sleep(0.02)
        self.recorders.append((proc, heard))
        return proc

    def run(self, *extra: str) -> subprocess.CompletedProcess:
        env = dict(os.environ, STABLE_INSTALL_TEST_STATE=str(self.state))
        return subprocess.run(
            [sys.executable, "-B", str(TOOL), "--app", str(self.app), "--new", str(self.new),
             "--data-dir", str(self.data), "--no-launch", "--quit-timeout-s", "10",
             "--notice-ms", "100", *extra],
            capture_output=True, text=True, env=env, timeout=120)

    def read_state(self):
        return json.loads(self.state.read_text())

    def leftovers(self) -> list[str]:
        return sorted(p.name for p in self.root.iterdir() if ".previous-" in p.name
                      or ".installing-" in p.name)

    def close(self):
        for proc in self.procs:
            if proc.poll() is None:
                proc.kill()
            proc.wait()


def _plist(executable: str) -> bytes:
    import plistlib
    return plistlib.dumps({"CFBundleExecutable": executable, "CFBundleIdentifier": "app.test"})


def case(failures: list[str], name: str, body) -> None:
    """Runs `body`, then checks the tool signalled nothing it could reach: the daemon, every
    shell, and an older app left running all wrote down every signal they heard."""
    with tempfile.TemporaryDirectory(prefix="si") as tmp:
        world = World(Path(tmp))
        try:
            body(world)
            signalled = world.signalled()
            if signalled:
                failures.append(f"{name}: the tool signalled: {signalled}")
        except AssertionError as e:
            failures.append(f"{name}: {e}")
        finally:
            world.close()


def every_shell_moves(w: World):
    phone = "phone-3-" + "ab" * 32
    shells = w.daemon(shells=("desktop-1", "desktop-2", phone))
    app = w.running_app()
    run = w.run()
    assert run.returncode == 0, run.stdout + run.stderr
    assert app.wait(timeout=10) == 0, "the app did not quit on the request"
    asked = json.loads((w.data / "app.asked").read_text())
    assert asked["action"] == "update_now" and "stable_install.py" in asked["requester"], asked
    assert (w.app / "marker").read_text() == "new", "the new bundle is not installed"
    assert w.leftovers() == [], w.leftovers()
    state = w.read_state()
    assert state["daemon"]["exe"] == str(w.app / "Contents/MacOS/hylla-sessions"), state
    # The new daemon is one of the recorders `case` checks heard nothing.
    assert state["daemon"]["pid"] == state["next_daemon_pid"], state
    assert state["daemon"]["pid"] in [p.pid for p, _ in w.recorders], state
    assert "every terminal moved: desktop-1" in run.stdout, run.stdout
    # A terminal a phone opened is kept and checked like the desktop's (DL-645).
    assert f"{phone} (pid" in run.stdout.split("every terminal moved:")[1], run.stdout
    assert all(json.dumps(s["pid"]) in run.stdout for s in shells), run.stdout


def a_daemon_run_as_the_app_moves_to_its_own_program(w: World):
    w.daemon(as_app=True)
    w.running_app()
    run = w.run()
    assert run.returncode == 0, run.stdout + run.stderr
    handover = [c for c in w.read_state()["calls"] if c[0] == "handover"]
    assert handover and handover[0][handover[0].index("--exe") + 1] == str(
        w.app / "Contents/MacOS/Hylla"), handover


def a_lost_shell_fails_loudly_and_keeps_the_old_bundle(w: World):
    w.daemon(shells=("desktop-1", "desktop-2"), handover="lose:desktop-2")
    w.running_app()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "FAILED: the shell desktop-2" in run.stdout and "is gone" in run.stdout, run.stdout
    assert len(w.leftovers()) == 1 and ".previous-" in w.leftovers()[0], w.leftovers()


def a_failed_handover_fails_loudly(w: World):
    w.daemon(handover="fail")
    w.running_app()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "the terminals did not move" in run.stdout, run.stdout
    assert "still pid" in run.stdout, run.stdout


def an_older_build_running_is_refused_and_nothing_changes(w: World):
    w.daemon()
    w.old_build_running()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "older build" in run.stdout and "Nothing was changed" in run.stdout, run.stdout
    assert (w.app / "marker").read_text() == "old"
    assert not any(c[0] == "handover" for c in w.read_state()["calls"])


def an_update_waits_while_the_person_saves(w: World):
    w.daemon()
    (w.data / "app.waits").write_text("save")
    app = w.running_app()
    run = w.run()
    assert run.returncode == 0, run.stdout + run.stderr
    assert app.wait(timeout=10) == 0, "the app did not quit once the files were saved"
    assert run.stdout.count("the app waits for the person") == 1, run.stdout
    assert (w.app / "marker").read_text() == "new", run.stdout


def a_person_who_says_not_now_changes_nothing(w: World):
    w.daemon()
    (w.data / "app.waits").write_text("decline")
    app = w.running_app()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "chose not to update now" in run.stdout, run.stdout
    assert app.poll() is None, "the app quit although the person said not now"
    assert (w.app / "marker").read_text() == "old"
    assert not any(c[0] == "handover" for c in w.read_state()["calls"])


def no_app_and_no_daemon_installs(w: World):
    w.no_daemon()
    run = w.run()
    assert run.returncode == 0, run.stdout + run.stderr
    assert "no terminal service is running" in run.stdout, run.stdout
    assert (w.app / "marker").read_text() == "new"


def a_new_build_without_a_daemon_program_is_refused(w: World):
    w.daemon()
    (w.new / "Contents/MacOS/hylla-sessions").unlink()
    run = w.run()
    assert run.returncode == 1 and "carries no hylla-sessions" in run.stdout, run.stdout
    assert (w.app / "marker").read_text() == "old"


def the_recorders_hear_a_signal(failures: list[str]) -> None:
    """The check itself: a recorder sent SIGTERM says so, and one sent SIGKILL reads as gone.
    Without this, a recorder that heard nothing would pass every case."""
    with tempfile.TemporaryDirectory(prefix="si") as tmp:
        world = World(Path(tmp))
        try:
            termed, killed = world.sleeper(), world.sleeper()
            os.kill(termed, signal.SIGTERM)
            os.kill(killed, signal.SIGKILL)
            deadline = time.monotonic() + 10
            while len(world.signalled()) < 2 and time.monotonic() < deadline:
                time.sleep(0.05)
            found = world.signalled()
            if not any(f"pid {termed} heard signal(s) ['{int(signal.SIGTERM)}']" in f
                       for f in found):
                failures.append(f"a recorder sent SIGTERM did not say so: {found}")
            if not any(f"pid {killed} is gone" in f for f in found):
                failures.append(f"a recorder sent SIGKILL did not read as gone: {found}")
        finally:
            world.close()


def main() -> int:
    failures: list[str] = []
    cases = [every_shell_moves, a_daemon_run_as_the_app_moves_to_its_own_program,
             a_lost_shell_fails_loudly_and_keeps_the_old_bundle, a_failed_handover_fails_loudly,
             an_older_build_running_is_refused_and_nothing_changes,
             an_update_waits_while_the_person_saves, a_person_who_says_not_now_changes_nothing,
             no_app_and_no_daemon_installs, a_new_build_without_a_daemon_program_is_refused]
    for body in cases:
        case(failures, body.__name__, body)
    the_recorders_hear_a_signal(failures)
    for line in failures:
        print(line)
    print(f"stable_install: {len(cases) + 1} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
