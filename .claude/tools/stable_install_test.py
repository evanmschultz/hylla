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
import re
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime, timezone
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
    # What the app writes as it quits, so a backup shows whether it was taken before or after.
    open(os.path.join(data, "app.quit"), "w").close()
    if os.path.exists(os.path.join(data, "app.poison")):
        os.mkfifo(os.path.join(data, "late.fifo"))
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
        with sqlite3.connect(self.data / "settings.db") as db:
            db.execute("PRAGMA user_version = 1")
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

    def daemon(self, *, as_app: bool = False, handover: str = "ok", shells=("desktop-1",),
               pid: int | None = None):
        """The terminal service; `pid` names a process of the test's own to stand as it, else a
        recorder is started for it."""
        exe = self.app / "Contents" / "MacOS" / ("Hylla" if as_app else "hylla-sessions")
        sessions = [{"session": name, "pid": self.sleeper(), "exited": None} for name in shells]
        state = {"daemon": {"pid": pid or self.sleeper(), "exe": str(exe),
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
        writes down every signal it can catch, as the recorders do. The executable is built
        once: rewriting it under a running copy would end that copy."""
        exe = self.app / "Contents" / "MacOS" / "Hylla"
        source = self.root / "wait.c"
        if not source.exists():
            source.write_text(OLD_APP_C)
            subprocess.run(["cc", "-o", str(exe), str(source)], check=True, timeout=120)
        n = len(self.recorders)
        heard, ready = self.root / f"signals-old-app-{n}.txt", self.root / f"ready-old-app-{n}"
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

    def backup_only(self) -> subprocess.CompletedProcess:
        env = dict(os.environ, STABLE_INSTALL_TEST_STATE=str(self.state))
        return subprocess.run(
            [sys.executable, "-B", str(TOOL), "--backup-only", "--data-dir", str(self.data)],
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
    assert "is running" in run.stdout and "Nothing was changed" in run.stdout, run.stdout
    assert "older build" not in run.stdout.lower(), run.stdout
    assert (w.app / "marker").read_text() == "old"
    assert not any(c[0] == "handover" for c in w.read_state()["calls"])


def a_terminal_service_run_as_the_app_is_not_taken_for_the_app(w: World):
    """An older build runs its terminal service from the app's own executable. With the app
    quit, that service is the only process listed as the executable, and it is no app."""
    service = w.old_build_running()
    w.daemon(as_app=True, pid=service.pid)
    run = w.run()
    assert run.returncode == 0, run.stdout + run.stderr
    assert "older build" not in run.stdout, run.stdout
    assert "the app is not running" in run.stdout, run.stdout
    assert (w.app / "marker").read_text() == "new", run.stdout
    handover = [c for c in w.read_state()["calls"] if c[0] == "handover"]
    assert handover and handover[0][handover[0].index("--exe") + 1] == str(
        w.app / "Contents/MacOS/Hylla"), handover
    assert service.poll() is None, "the terminal service ended"


def an_older_app_beside_a_service_run_as_the_app_is_still_refused(w: World):
    service = w.old_build_running()
    w.daemon(as_app=True, pid=service.pid)
    app = w.old_build_running()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert f"is running (pid {app.pid})" in run.stdout, run.stdout
    assert "older build" not in run.stdout.lower(), run.stdout
    assert f"{service.pid}" not in run.stdout.split("is running (pid")[1].split(")")[0], run.stdout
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


def fill_data(w: World) -> socket.socket:
    """The data an installed app keeps beside its two control files, and a live sessions socket;
    returns the socket so it stays bound while the case runs."""
    (w.data / "hylla.db").write_bytes(b"corpus" * 1000)
    (w.data / "logs").mkdir()
    (w.data / "logs" / "app.log").write_text("a line\n")
    (w.data / "linked").symlink_to("hylla.db")
    sessions = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sessions.bind(str(w.data / "sessions.sock"))
    return sessions


def backups_of(w: World) -> list[Path]:
    return sorted(p for p in w.root.iterdir() if p.name.startswith("data-backup-"))


def the_backup(w: World, run: subprocess.CompletedProcess) -> Path:
    found = backups_of(w)
    assert len(found) == 1, f"{len(found)} backup(s): {found}\n{run.stdout}{run.stderr}"
    return found[0]


def tree(root: Path) -> dict[str, bytes | str]:
    """Every entry below `root`, a link as its target and a file as its bytes."""
    found: dict[str, bytes | str] = {}
    for path in sorted(root.rglob("*")):
        rel = str(path.relative_to(root))
        if path.is_symlink():
            found[rel] = f"-> {os.readlink(path)}"
        elif path.is_file():
            found[rel] = path.read_bytes()
        elif path.is_dir():
            found[rel] = "dir"
        else:
            found[rel] = "special"
    return found


def backup_only_clones_the_data_without_the_token_or_any_socket(w: World):
    w.no_daemon()
    sessions = fill_data(w)
    app = w.running_app()
    try:
        before = tree(w.data)
        run = w.backup_only()
        assert run.returncode == 0, run.stdout + run.stderr
        backup = the_backup(w, run)
        assert f"backup: {os.path.realpath(backup)}" in run.stdout, run.stdout
        assert re.fullmatch(r"data-backup-\d{8}T\d{12}Z", backup.name), backup.name
        copied = tree(backup)
        for gone in ("app-control.token", "app-control.sock", "sessions.sock"):
            assert gone in before, f"control: the data dir holds no {gone}"
            assert gone not in copied, f"the backup holds {gone}"
        kept = {k: v for k, v in before.items()
                if k not in ("app-control.token", "app-control.sock", "sessions.sock")}
        assert copied == kept, (sorted(copied), sorted(kept))
        assert tree(w.data) == before, "the backup changed the data dir"
        assert app.poll() is None and not (w.data / "app.asked").exists(), "the app was asked"
        assert (w.app / "marker").read_text() == "old"
    finally:
        sessions.close()


def an_install_publishes_one_verified_postquit_backup_before_swap(w: World):
    w.daemon()
    sessions = fill_data(w)
    try:
        w.running_app()
        run = w.run()
        assert run.returncode == 0, run.stdout + run.stderr
        backup = the_backup(w, run)
        assert (backup / "hylla.db").read_bytes() == b"corpus" * 1000
        assert (backup / "app.quit").exists(), "the backup preceded the app's final write"
        expected = {key: value for key, value in tree(w.data).items()
                    if key not in ("app-control.token", "app-control.sock", "sessions.sock")}
        assert tree(backup) == expected, "the postquit backup lost data or copied runtime state"
        # Inventory requires canonical roots; temporary paths can retain a platform alias.
        assert tool_module().inventory(backup.resolve(strict=True)).entries == \
            tool_module().inventory(w.data.resolve(strict=True)).entries
        asked = run.stdout.find("is quitting for the update")
        consistent = run.stdout.find(f"backup (consistent, app quit): {os.path.realpath(backup)}")
        installed = run.stdout.find("stable_install: installed ")
        assert 0 <= asked < consistent < installed, run.stdout
    finally:
        sessions.close()


def tool_module():
    sys.path.insert(0, str(HERE))
    import stable_install
    return stable_install


def a_failed_consistent_backup_reopens_the_old_app_and_stops(w: World):
    """A failed postquit copy must reopen the unchanged app, not install unprotected data.
    Record `open` at the external boundary so no real app starts."""
    import contextlib
    import io

    stable_install = tool_module()
    w.daemon()
    (w.data / "hylla.db").write_bytes(b"corpus")
    (w.data / "app.poison").touch()
    app = w.running_app()
    opened, real_run = [], subprocess.run

    def run_but_open(cmd, *a, **k):
        if cmd[0] == "open":
            opened.append(list(cmd))
            return subprocess.CompletedProcess(cmd, 0)
        return real_run(cmd, *a, **k)

    out = io.StringIO()
    saved_env = os.environ.get("STABLE_INSTALL_TEST_STATE")
    os.environ["STABLE_INSTALL_TEST_STATE"] = str(w.state)
    stable_install.subprocess.run = run_but_open
    try:
        with contextlib.redirect_stdout(out):
            rc = stable_install.main(
                ["--app", str(w.app), "--new", str(w.new), "--data-dir", str(w.data),
                 "--quit-timeout-s", "10", "--notice-ms", "100"])
    finally:
        stable_install.subprocess.run = real_run
        if saved_env is None:
            os.environ.pop("STABLE_INSTALL_TEST_STATE", None)
        else:
            os.environ["STABLE_INSTALL_TEST_STATE"] = saved_env
    said = out.getvalue()
    assert rc == 1, said
    assert app.wait(timeout=10) == 0, "control: the app did not quit"
    assert "late.fifo is neither a file" in said, said
    assert opened == [["open", "-g", str(w.app)]], opened
    assert "opened the old app again, unchanged" in said and "nothing was installed" in said, said
    assert (w.app / "marker").read_text() == "old"
    assert w.leftovers() == [], w.leftovers()
    assert not any(c[0] == "handover" for c in w.read_state()["calls"])
    assert backups_of(w) == [] and not any(".partial-" in p.name for p in w.root.iterdir()), \
        sorted(p.name for p in w.root.iterdir())


def a_failed_consistent_backup_without_launch_says_the_app_stays_closed(w: World):
    w.daemon()
    (w.data / "hylla.db").write_bytes(b"corpus")
    (w.data / "app.poison").touch()
    w.running_app()
    run = w.run()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "the old app is left closed (--no-launch)" in run.stdout, run.stdout
    assert "nothing was installed" in run.stdout, run.stdout
    assert (w.app / "marker").read_text() == "old"
    assert not any(c[0] == "handover" for c in w.read_state()["calls"])
    assert (w.data / "app.quit").exists(), "the failing copy preceded quit"
    assert backups_of(w) == [] and w.leftovers() == []
    assert not any(".partial-" in p.name for p in w.root.iterdir())


def an_unreadable_postquit_copy_leaves_the_old_bundle_and_no_backup(w: World):
    w.daemon()
    (w.data / "hylla.db").write_bytes(b"corpus")
    unreadable = w.data / "unreadable.db"
    unreadable.write_bytes(b"x")
    unreadable.chmod(0)
    try:
        app = w.running_app()
        run = w.run()
        assert run.returncode == 1, run.stdout + run.stderr
        assert "FAILED: the backup" in run.stdout and "nothing was changed" in run.stdout, \
            run.stdout
        assert app.wait(timeout=10) == 0, "the app did not quit before the copy"
        assert (w.data / "app.asked").exists() and (w.data / "app.quit").exists()
        assert "the old app is left closed (--no-launch)" in run.stdout, run.stdout
        assert "nothing was installed" in run.stdout, run.stdout
        assert not any(c[0] == "handover" for c in w.read_state()["calls"])
        assert w.leftovers() == [], w.leftovers()
        assert (w.app / "marker").read_text() == "old"
        assert backups_of(w) == [] and not any(".partial-" in p.name for p in w.root.iterdir()), \
            sorted(p.name for p in w.root.iterdir())
    finally:
        unreadable.chmod(0o600)


def a_file_it_cannot_copy_fails_the_backup_rather_than_being_skipped(w: World):
    (w.data / "hylla.db").write_bytes(b"corpus")
    os.mkfifo(w.data / "a.fifo")
    run = w.backup_only()
    assert run.returncode == 1, run.stdout + run.stderr
    assert "a.fifo is neither a file, a folder nor a link" in run.stdout, run.stdout
    assert backups_of(w) == [] and not any(".partial-" in p.name for p in w.root.iterdir()), \
        sorted(p.name for p in w.root.iterdir())


def a_backup_never_replaces_a_target_made_while_it_copies(w: World):
    """Something else makes the target after the check and before the rename. An empty folder is
    the hard case: a plain rename(2) replaces it without a word."""
    stable_install = tool_module()
    (w.data / "hylla.db").write_bytes(b"corpus")
    at = datetime(2026, 10, 22, 13, 46, 0, 654321, tzinfo=timezone.utc)
    target = w.root / "data-backup-20261022T134600654321Z"
    real_clone = stable_install.clone

    def clone_and_race(src, dst, clonefile):
        os.makedirs(target, exist_ok=True)
        real_clone(src, dst, clonefile)

    stable_install.clone = clone_and_race
    try:
        stable_install.backup(w.data, now=at)
    except stable_install.InstallError as e:
        assert "already exists" in str(e) and "nothing was changed" in str(e), e
    else:
        raise AssertionError("the backup was renamed over a target made while it copied")
    finally:
        stable_install.clone = real_clone
    assert target.is_dir() and list(target.iterdir()) == [], \
        f"the other target was replaced: {list(target.iterdir())}"
    assert not any(".partial-" in p.name for p in w.root.iterdir()), \
        sorted(p.name for p in w.root.iterdir())


def a_backup_never_reuses_a_target(w: World):
    stable_install = tool_module()

    assert hasattr(stable_install, "backup"), "stable_install has no backup step"
    (w.data / "hylla.db").write_bytes(b"corpus")
    at = datetime(2026, 10, 22, 13, 45, 0, 123456, tzinfo=timezone.utc)
    first = stable_install.backup(w.data, now=at)
    assert first.name == "data-backup-20261022T134500123456Z", first.name
    try:
        stable_install.backup(w.data, now=at)
    except stable_install.InstallError as e:
        assert "already exists" in str(e) and "nothing was changed" in str(e), e
    else:
        raise AssertionError("a second backup at the same stamp was taken")
    assert [p.name for p in backups_of(w)] == [first.name], backups_of(w)
    assert not any(".partial-" in p.name for p in w.root.iterdir())
    # Two backups taken one after another get two stamps.
    w.no_daemon()
    a, b = w.backup_only(), w.backup_only()
    assert a.returncode == 0 and b.returncode == 0, a.stdout + b.stdout
    assert len(backups_of(w)) == 3, backups_of(w)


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


def copy_checks() -> int:
    """Fixture-only copy checks never launch an app or reach installed state."""
    from unittest.mock import patch

    tool = tool_module()
    failures = []
    count = 0

    def check(name, body):
        nonlocal count
        count += 1
        with tempfile.TemporaryDirectory(prefix="copy-check-") as tmp:
            root = Path(tmp).resolve()
            source = root / "data"
            source.mkdir()
            (source / "unknown.bin").write_bytes(b"unknown\x00content")
            try:
                body(root, source)
            except (AssertionError, tool.InstallError) as e:
                failures.append(f"{name}: {e}")

    def refused(root, source, action=None):
        before = tree(source)
        try:
            (action or (lambda: tool.backup(source)))()
        except tool.InstallError:
            pass
        else:
            raise AssertionError("unsafe copy was published")
        assert not list(root.glob("data-backup-*")), list(root.iterdir())
        assert tree(source) == before, "source changed"

    def accepted(_root, source):
        (source / "empty").mkdir()
        (source / "link").symlink_to("unknown.bin")
        result = tool.backup(source)
        assert tree(result) == tree(source)

    check("accepted unknown bytes and internal link", accepted)
    for kind in ("absolute", "escaping", "dangling", "loop"):
        def bad_link(root, source, kind=kind):
            external = root / "outside"
            external.write_text("not source data")
            targets = {"absolute": str(source / "unknown.bin"), "escaping": "../outside",
                       "dangling": "missing", "loop": "link"}
            (source / "link").symlink_to(targets[kind])
            refused(root, source)
        check(f"refuse {kind} link", bad_link)

    def unreadable(root, source):
        folder = source / "unreadable"
        folder.mkdir()
        (folder / "kept").write_text("must not vanish")
        folder.chmod(0)
        try:
            refused(root, source)
        finally:
            folder.chmod(0o700)
    check("refuse unreadable directory", unreadable)

    for kind in ("missing", "corrupt", "extra", "raced-link"):
        def changed_stage(root, source, kind=kind):
            real_clone = tool.clone
            def faulty(src, dst, clonefile):
                if kind != "missing":
                    real_clone(src, dst, clonefile)
                if kind == "corrupt":
                    dst.write_bytes(b"wrong")
                elif kind == "extra":
                    (dst.parent / "unexpected").write_text("extra")
                elif kind == "raced-link":
                    dst.unlink()
                    dst.symlink_to("../outside")
            with patch.object(tool, "clone", faulty):
                refused(root, source)
        check(f"refuse staged {kind}", changed_stage)

    def walk_error(root, source):
        real_scandir = os.scandir
        denied_once = False
        def denied(path):
            nonlocal denied_once
            if not denied_once:
                denied_once = True
                raise PermissionError(errno.EACCES, "injected directory denial", str(source))
            return real_scandir(path)
        import errno
        with patch.object(os, "scandir", denied):
            try:
                tool.backup(source)
            except tool.InstallError:
                pass
            else:
                raise AssertionError("walk error was silently published")
        assert not list(root.glob("data-backup-*"))
    check("walk errors stop publication", walk_error)

    for kind in ("same", "inside", "ancestor", "alias"):
        def overlap(root, source, kind=kind):
            targets = {"same": source, "inside": source / "copy", "ancestor": root}
            if kind == "alias":
                alias = root / "alias"
                alias.symlink_to(source, target_is_directory=True)
                action = lambda: tool.checked_copy(alias, root / "copy")
            else:
                action = lambda: tool.checked_copy(source, targets[kind])
            refused(root, source, action)
            assert not (root / "copy").exists()
            assert not (source / "copy").exists()
        check(f"refuse {kind} roots", overlap)

    def stale_stage(root, source):
        target = root / "copy"
        stage = root / f"copy.partial-{os.getpid()}"
        stage.mkdir()
        (stage / "recovery").write_text("keep for diagnosis")
        try:
            tool.checked_copy(source, target)
        except tool.InstallError as error:
            assert str(stage) in str(error), error
        else:
            raise AssertionError("existing partial stage reused")
        assert (stage / "recovery").read_text() == "keep for diagnosis"
        assert not target.exists()
    check("existing stage preserved with diagnosis", stale_stage)

    def runtime_exclusions(root, source):
        (source / tool.CONTROL_TOKEN).write_text("fixture credential")
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as endpoint:
            endpoint.bind(str(source / "runtime.sock"))
            target = root / "copy"
            manifest = tool.checked_copy(source, target)
            assert set(manifest.excluded) == {tool.CONTROL_TOKEN, "runtime.sock"}
            assert tree(target) == {"unknown.bin": b"unknown\x00content"}
    check("manifest names only runtime exclusions", runtime_exclusions)

    def nested_token_is_data(root, source):
        nested = source / "unknown" / "nested"
        nested.mkdir(parents=True)
        (nested / tool.CONTROL_TOKEN).write_bytes(b"ordinary nested data\x00")
        (nested / "unrecognized.bin").write_bytes(b"keep every unknown byte")
        (nested / "token-link").symlink_to(tool.CONTROL_TOKEN)
        (source / tool.CONTROL_TOKEN).write_text("fixture credential")
        target = root / "copy"
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as endpoint:
            endpoint.bind(str(source / tool.CONTROL_SOCKET))
            before = tree(source)
            manifest = tool.checked_copy(source, target)
            assert set(manifest.excluded) == {tool.CONTROL_TOKEN, tool.CONTROL_SOCKET}, \
                manifest.excluded
            expected = {key: value for key, value in before.items()
                        if key not in (tool.CONTROL_TOKEN, tool.CONTROL_SOCKET)}
            assert tree(target) == expected, (tree(target), expected)
            assert tree(source) == before, "source changed"
    check("nested ordinary app-control.token is preserved", nested_token_is_data)

    for mode in (0o775, 0o555):
        def directory_modes(root, source, mode=mode):
            import stat

            parent = source / "parent"
            child = parent / "child"
            child.mkdir(parents=True)
            (child / "unknown.bin").write_bytes(b"readable data in a nonwritable tree")
            directories = [source, parent, child]
            for directory in reversed(directories):
                directory.chmod(mode)
            target = root / "copy"
            before = tree(source)
            saved_umask = os.umask(0o022)
            try:
                manifest = tool.checked_copy(source, target)
                assert tree(target) == before
                assert tree(source) == before, "source changed"
                for key in (".", "parent", "parent/child"):
                    assert manifest.entries[key] == ("directory", mode)
                    assert stat.S_IMODE((source / key).stat().st_mode) == mode
                    actual = stat.S_IMODE((target / key).stat().st_mode)
                    assert actual == mode, (key, oct(actual), oct(mode))
            finally:
                os.umask(saved_umask)
                for base in (source, target, root / f"copy.partial-{os.getpid()}"):
                    for key in (".", "parent", "parent/child"):
                        directory = base / key
                        if directory.is_dir():
                            directory.chmod(0o700)
        check(f"preserve directory mode {mode:04o} under umask 0022", directory_modes)

    def link_to_excluded(root, source):
        (source / tool.CONTROL_TOKEN).write_text("fixture credential")
        (source / "link").symlink_to(tool.CONTROL_TOKEN)
        refused(root, source)
    check("link to excluded runtime data refused", link_to_excluded)

    def raced_source(root, source):
        (source / "link").symlink_to("unknown.bin")
        real_clone = tool.clone
        def race(src, dst, clonefile):
            real_clone(src, dst, clonefile)
            if src.name == "link":
                src.unlink()
                src.symlink_to("../outside")
        (root / "outside").write_text("outside")
        with patch.object(tool, "clone", race):
            try:
                tool.backup(source)
            except tool.InstallError:
                pass
            else:
                raise AssertionError("raced source link published")
        assert not list(root.glob("data-backup-*"))
    check("raced source link refused", raced_source)

    def target_race(root, source):
        target = root / "copy"
        real_clone = tool.clone
        def race(src, dst, clonefile):
            real_clone(src, dst, clonefile)
            target.mkdir(exist_ok=True)
        with patch.object(tool, "clone", race):
            try:
                tool.checked_copy(source, target)
            except tool.InstallError as error:
                assert "already exists" in str(error), error
            else:
                raise AssertionError("competing target overwritten")
        assert target.is_dir() and not list(target.iterdir())
        assert not list(root.glob("*.partial-*"))
    check("exclusive publication preserves competing target", target_race)

    for line in failures:
        print(line)
    print(f"copy checks: {count} cases, {len(failures)} failure(s)")
    return int(bool(failures))


def data_root_checks() -> int:
    """A supplied folder needs provenance before any install side effect is allowed."""
    from contextlib import ExitStack
    from types import SimpleNamespace
    from unittest.mock import patch
    import sqlite3

    tool = tool_module()
    failures = []
    for has_settings in (True, False):
        name = "accepted settings database" if has_settings else "refuse unproven folder"
        with tempfile.TemporaryDirectory(prefix="data-root-check-") as tmp:
            root = Path(tmp).resolve()
            data = root / "supplied-data"
            data.mkdir()
            (data / "unrelated.bin").write_bytes(b"not proof of an installed app")
            if has_settings:
                # DataDirs keeps settings.db here even when the corpus path is overridden.
                with sqlite3.connect(data / "settings.db") as db:
                    db.execute("PRAGMA user_version = 1")
            app, new = root / "old.app", root / "new.app"
            for bundle in (app, new):
                macos = bundle / "Contents" / "MacOS"
                macos.mkdir(parents=True)
                (bundle / "Contents" / "Info.plist").write_bytes(_plist("Hylla"))
                (macos / tool.DAEMON_PROGRAM).write_bytes(b"fixture; never executed")
            before = tree(root)
            args = SimpleNamespace(app=app, new=new, data_dir=data, ask_ms=100,
                                   notice_ms=0, unsaved_wait_s=1, quit_timeout_s=1,
                                   move_ms=100, launch=False)
            try:
                with ExitStack() as stack:
                    # Provenance must pass before lifecycle queries, without copying live data.
                    validated = stack.enter_context(patch.object(
                        tool, "ask_daemon", side_effect=tool.InstallError(
                            "test boundary: validated root reached daemon query")))
                    backed_up = stack.enter_context(patch.object(
                        tool, "backup", side_effect=AssertionError("pre-quit backup reached")))
                    forbidden = [stack.enter_context(patch.object(
                        tool, method, side_effect=AssertionError(f"{method} reached")))
                        for method in ("update_now", "app_running", "swap")]
                    forbidden.append(stack.enter_context(patch.object(
                        tool.subprocess, "run", side_effect=AssertionError("process operation reached"))))
                    forbidden.append(stack.enter_context(patch.object(
                        tool.shutil, "rmtree", side_effect=AssertionError("removal reached"))))
                    try:
                        tool.install(args)
                    except tool.InstallError as error:
                        message = str(error)
                    else:
                        raise AssertionError("install returned past the guarded boundary")
                    for operation in forbidden:
                        operation.assert_not_called()
                    backed_up.assert_not_called()
                    if has_settings:
                        validated.assert_called_once_with(
                            new / "Contents" / "MacOS" / tool.DAEMON_PROGRAM,
                            "identify", data, args.ask_ms)
                        assert message == "test boundary: validated root reached daemon query", message
                    else:
                        validated.assert_not_called()
                        assert str(data) in message and "settings.db" in message, message
                        assert "no terminals" not in message.lower(), message
                assert tree(root) == before, "the narrow check changed disposable state"
            except AssertionError as error:
                failures.append(f"{name}: {error}")
    for failure in failures:
        print(failure)
    print(f"data root checks: 2 cases, {len(failures)} failure(s)")
    return int(bool(failures))


def install_copy_checks() -> int:
    """Disposable writers exercise the real copier; lifecycle calls never reach an app."""
    from contextlib import ExitStack, redirect_stdout
    from io import StringIO
    from types import SimpleNamespace
    from unittest.mock import patch
    import select
    import sqlite3

    tool = tool_module()
    failures = []
    modes = ("checked-copy accepted control", "pre-quit writer", "quiet install ordering",
             "post-quit daemon writer", "post-quit corrupt copy")
    writer_code = (
        "import pathlib, sys\n"
        "path = pathlib.Path(sys.argv[1])\n"
        "for line in sys.stdin:\n"
        "    if line.strip() == 'quit': break\n"
        "    path.write_bytes(line.encode())\n"
        "    print('written', flush=True)\n"
    )
    for mode in modes:
        with tempfile.TemporaryDirectory(prefix="install-copy-check-") as tmp:
            root = Path(tmp).resolve()
            data = root / "data"
            data.mkdir()
            with sqlite3.connect(data / "settings.db") as db:
                db.execute("PRAGMA user_version = 1")
            payload = data / "writer.bin"
            payload.write_bytes(b"before quit")
            app, new = root / "old.app", root / "new.app"
            for bundle, marker in ((app, b"old"), (new, b"new")):
                macos = bundle / "Contents" / "MacOS"
                macos.mkdir(parents=True)
                (bundle / "Contents" / "Info.plist").write_bytes(_plist("Hylla"))
                (macos / tool.DAEMON_PROGRAM).write_bytes(b"fixture; never executed")
                (bundle / "marker").write_bytes(marker)
            bundles_before = tree(app), tree(new)
            if mode == "checked-copy accepted control":
                try:
                    target = root / "accepted-copy"
                    before = tree(data)
                    manifest = tool.checked_copy(data, target)
                    assert tree(target) == before and tree(data) == before
                    assert manifest.entries == tool.inventory(data).entries
                    assert (tree(app), tree(new)) == bundles_before
                except (AssertionError, tool.InstallError) as error:
                    failures.append(f"{mode}: {error}")
                continue
            args = SimpleNamespace(app=app, new=new, data_dir=data, ask_ms=100,
                                   notice_ms=0, unsaved_wait_s=1, quit_timeout_s=1,
                                   move_ms=100, launch=False)
            events = []
            quit_seen = False
            quit_requested = False
            app_probes = 0
            fixture_app_pid = 12345
            mutations = 0
            real_clone = tool.clone
            writer = subprocess.Popen(
                [sys.executable, "-I", "-B", "-c", writer_code, str(payload)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                text=True)

            def write_payload(value):
                assert writer.poll() is None, "fixture writer exited"
                assert writer.stdin is not None, "fixture writer has no input pipe"
                assert writer.stdout is not None, "fixture writer has no acknowledgement pipe"
                writer.stdin.write(value + "\n")
                writer.stdin.flush()
                assert select.select([writer.stdout], [], [], 5)[0], "writer did not acknowledge"
                assert writer.stdout.readline() == "written\n", "writer failed"
                assert payload.read_bytes() == (value + "\n").encode()

            def clone_with_writer(src, dst, clonefile):
                nonlocal mutations
                real_clone(src, dst, clonefile)
                events.append("clone after quit" if quit_seen else "clone before quit")
                if src == payload:
                    if ((mode == "pre-quit writer" and not quit_seen)
                            or (mode == "post-quit daemon writer" and quit_seen)):
                        mutations += 1
                        write_payload(f"writer mutation {mutations}")
                    elif mode == "post-quit corrupt copy" and quit_seen:
                        dst.write_bytes(b"corrupt staged bytes")

            def quit_app(*_args):
                nonlocal quit_requested
                assert not quit_requested, "quit requested twice"
                quit_requested = True
                events.append("quit requested")
                return {"pid": fixture_app_pid, "notice_shown": True}

            def lifecycle_alive(pid):
                nonlocal app_probes, quit_seen
                if pid == writer.pid:
                    return writer.poll() is None
                assert pid == fixture_app_pid and quit_requested, (pid, events)
                app_probes += 1
                assert app_probes <= 2, "app wait exceeded its deterministic lifecycle"
                if app_probes == 1:
                    events.append("app still running")
                    return True
                write_payload("last app write")
                quit_seen = True
                events.append("quit")
                return False

            def daemon_query(_program, action, _data, _timeout):
                if action == "identify":
                    return {"pid": writer.pid, "exe": str(app / "Contents/MacOS" /
                                                          tool.DAEMON_PROGRAM)}
                assert action == "list", action
                return []

            def swap_boundary(*_args):
                events.append("swap")
                assert quit_seen, "swap preceded quit"
                assert "clone before quit" not in events, events
                found = sorted(root.glob("data-backup-*"))
                assert len(found) == 1, found
                assert tool.inventory(found[0]).entries == tool.inventory(data).entries
                assert tree(found[0]) == tree(data), "published bytes differ at swap"
                assert (found[0] / "writer.bin").read_bytes() == b"last app write\n"
                raise tool.InstallError("test boundary: verified copy before swap")

            output = StringIO()
            try:
                with ExitStack() as stack:
                    stack.enter_context(patch.object(tool, "clone", clone_with_writer))
                    stack.enter_context(patch.object(tool, "ask_daemon", daemon_query))
                    stack.enter_context(patch.object(tool, "update_now", quit_app))
                    stack.enter_context(patch.object(tool, "alive", lifecycle_alive))
                    stack.enter_context(patch.object(tool, "app_running", side_effect=AssertionError(
                        "acknowledged quit must use the app wait route")))
                    swapped = stack.enter_context(patch.object(tool, "swap", side_effect=swap_boundary))
                    stack.enter_context(patch.object(
                        tool.subprocess, "run", side_effect=AssertionError("process operation reached")))
                    with redirect_stdout(output):
                        try:
                            result = tool.install(args)
                        except tool.InstallError as error:
                            assert str(error) == "test boundary: verified copy before swap", str(error)
                            result = 0
                    said = output.getvalue()
                    assert quit_requested and quit_seen, "live pre-quit copy stopped the install before quit"
                    assert app_probes == 2, "install did not wait through the external app lifecycle"
                    assert events.index("quit requested") < events.index("app still running") < events.index("quit")
                    assert "clone before quit" not in events, events
                    assert "clone after quit" in events, events
                    if mode in ("pre-quit writer", "quiet install ordering"):
                        assert result == 0, said
                        swapped.assert_called_once_with(app, new)
                        assert events.index("quit") < events.index("clone after quit") < events.index("swap")
                        assert mutations == 0, mutations
                    else:
                        assert result == 1, said
                        swapped.assert_not_called()
                        assert "FAILED:" in said and "nothing was installed" in said, said
                        diagnostic = ("source manifest changed" if mode == "post-quit daemon writer"
                                      else "staged manifest differs")
                        assert diagnostic in said, said
                        assert not list(root.glob("data-backup-*")), list(root.iterdir())
                        if mode == "post-quit daemon writer":
                            assert mutations == 1 and writer.poll() is None
                    assert (tree(app), tree(new)) == bundles_before, "bundles changed"
                    assert not list(root.glob("*.partial-*")), list(root.iterdir())
            except (AssertionError, tool.InstallError) as error:
                failures.append(f"{mode}: {error}")
            finally:
                # Only this Popen child is eligible for forced cleanup if EOF cannot stop it.
                try:
                    writer.communicate(timeout=5)
                    if writer.returncode != 0:
                        failures.append(f"{mode}: fixture writer failed ({writer.returncode})")
                except (subprocess.TimeoutExpired, OSError, ValueError) as error:
                    failures.append(f"{mode}: fixture writer cleanup failed: {error}")
                    try:
                        if writer.poll() is None:
                            writer.terminate()
                        writer.communicate(timeout=2)
                    except (subprocess.TimeoutExpired, OSError, ValueError):
                        if writer.poll() is None:
                            writer.kill()
                        writer.wait(timeout=2)
                    finally:
                        for pipe in (writer.stdin, writer.stdout, writer.stderr):
                            if pipe is not None:
                                pipe.close()
                assert writer.poll() is not None, "fixture writer was not reaped"
    for failure in failures:
        print(failure)
    print(f"install copy checks: {len(modes)} cases, {len(failures)} failure(s)")
    return int(bool(failures))


def endpoint_checks() -> int:
    """An unavailable endpoint proves no build age and grants no install permission."""
    from contextlib import ExitStack
    from types import SimpleNamespace
    from unittest.mock import patch

    tool = tool_module()
    with tempfile.TemporaryDirectory(prefix="endpoint-check-") as tmp:
        root = Path(tmp)
        app, new, data = root / "old.app", root / "new.app", root / "data"
        data.mkdir()
        with sqlite3.connect(data / "settings.db") as db:
            db.execute("PRAGMA user_version = 1")
        before = tree(data)
        assert tool.update_now(data, 0, 1, 1) is None
        assert tree(data) == before, "missing endpoint changed its root"
        args = SimpleNamespace(app=app, new=new, data_dir=data, ask_ms=100,
                               notice_ms=0, unsaved_wait_s=1)
        # No backup, daemon, process listing or bundle operation may escape this narrow branch.
        with ExitStack() as stack:
            stack.enter_context(patch.object(tool, "main_executable", side_effect=lambda b: b / "main"))
            stack.enter_context(patch.object(tool, "program_of", return_value=Path(sys.executable)))
            backed_up = stack.enter_context(patch.object(tool, "backup"))
            stack.enter_context(patch.object(tool, "ask_daemon", return_value=None))
            stack.enter_context(patch.object(tool, "app_running", return_value=[12345]))
            swapped = stack.enter_context(patch.object(tool, "swap", side_effect=AssertionError("bundle swap reached")))
            stack.enter_context(patch.object(tool.subprocess, "run", side_effect=AssertionError("process operation reached")))
            try:
                tool.install(args)
            except tool.InstallError as error:
                message = str(error)
            else:
                raise AssertionError("a running app with an unavailable endpoint was not refused")
            swapped.assert_not_called()
            backed_up.assert_not_called()
        assert "is running" in message and "Nothing was changed" in message, message
        assert str(data / tool.CONTROL_SOCKET) in message, message
        assert "older build" not in message.lower(), message
        assert tree(data) == before, "refusal changed disposable state"
    print("endpoint checks: 1 case, 0 failures")
    return 0


def main() -> int:
    if sys.argv[1:] == ["--install-copy-checks"]:
        return install_copy_checks()
    if sys.argv[1:] == ["--data-root-checks"]:
        return data_root_checks()
    if sys.argv[1:] == ["--endpoint-checks"]:
        return endpoint_checks()
    if sys.argv[1:] == ["--copy-checks"]:
        return copy_checks()
    failures: list[str] = []
    if data_root_checks():
        failures.append("supplied data root provenance checks failed")
    try:
        endpoint_checks()
    except AssertionError as error:
        failures.append(f"endpoint refusal diagnosis: {error}")
    if copy_checks():
        failures.append("fixture copy safety checks failed")
    if install_copy_checks():
        failures.append("install copy ordering checks failed")
    cases = [every_shell_moves, a_daemon_run_as_the_app_moves_to_its_own_program,
             a_lost_shell_fails_loudly_and_keeps_the_old_bundle, a_failed_handover_fails_loudly,
             an_older_build_running_is_refused_and_nothing_changes,
             a_terminal_service_run_as_the_app_is_not_taken_for_the_app,
             an_older_app_beside_a_service_run_as_the_app_is_still_refused,
             an_update_waits_while_the_person_saves, a_person_who_says_not_now_changes_nothing,
             no_app_and_no_daemon_installs, a_new_build_without_a_daemon_program_is_refused,
             backup_only_clones_the_data_without_the_token_or_any_socket,
             an_install_publishes_one_verified_postquit_backup_before_swap,
             a_failed_consistent_backup_reopens_the_old_app_and_stops,
             a_failed_consistent_backup_without_launch_says_the_app_stays_closed,
             an_unreadable_postquit_copy_leaves_the_old_bundle_and_no_backup,
             a_file_it_cannot_copy_fails_the_backup_rather_than_being_skipped,
             a_backup_never_replaces_a_target_made_while_it_copies,
             a_backup_never_reuses_a_target]
    for body in cases:
        case(failures, body.__name__, body)
    the_recorders_hear_a_signal(failures)
    for line in failures:
        print(line)
    print(f"stable_install: {len(cases) + 1} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
