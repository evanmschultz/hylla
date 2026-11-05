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
        self.cli = root / "build" / "hylla"
        self.cli.write_text("#!/bin/sh\necho 'hylla new'\n")
        os.chmod(self.cli, 0o755)
        self.cli_dest = root / "bin" / "hylla"
        self.cli_dest.parent.mkdir()
        self.cli_dest.write_text("#!/bin/sh\necho 'hylla old'\n")
        os.chmod(self.cli_dest, 0o755)

    def cli_args(self) -> list[str]:
        return ["--cli", str(self.cli), "--cli-dest", str(self.cli_dest)]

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
             "--notice-ms", "100", *self.cli_args(), *extra],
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
    assert w.cli_dest.read_bytes() == w.cli.read_bytes(), "the new command-line program is not installed"
    assert os.access(w.cli_dest, os.X_OK), "the installed command-line program is not executable"
    assert [p.name for p in w.cli_dest.parent.iterdir()] == ["hylla"], list(w.cli_dest.parent.iterdir())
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
    assert f"is running (pid {app.pid})" in run.stdout and "older build" in run.stdout, \
        run.stdout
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


def an_install_without_the_cli_is_refused_before_any_quit(w: World):
    """Every agent's board server runs the command-line program, so an app update without it
    leaves a newer schema that the old program refuses to open."""
    w.daemon()
    app = w.running_app()
    env = dict(os.environ, STABLE_INSTALL_TEST_STATE=str(w.state))
    run = subprocess.run(
        [sys.executable, "-B", str(TOOL), "--app", str(w.app), "--new", str(w.new),
         "--data-dir", str(w.data), "--no-launch"],
        capture_output=True, text=True, env=env, timeout=120)
    assert run.returncode == 2 and "--cli" in run.stderr, run.stdout + run.stderr
    assert app.poll() is None, "the app was asked to quit"
    assert (w.app / "marker").read_text() == "old"
    assert "hylla old" in w.cli_dest.read_text()


def a_cli_that_does_not_run_is_refused_before_any_quit(w: World):
    w.daemon()
    app = w.running_app()
    w.cli.write_text("#!/bin/sh\necho broken >&2\nexit 3\n")
    run = w.run()
    assert run.returncode == 1 and "--version failed (3)" in run.stdout, run.stdout + run.stderr
    assert app.poll() is None, "the app was asked to quit"
    assert (w.app / "marker").read_text() == "old"
    assert "hylla old" in w.cli_dest.read_text()
    assert backups_of(w) == [], "a refused install made a backup"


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


def an_install_backs_up_before_the_quit_and_again_after_it(w: World):
    w.daemon()
    sessions = fill_data(w)
    try:
        w.running_app()
        run = w.run()
        assert run.returncode == 0, run.stdout + run.stderr
        found = backups_of(w)
        assert len(found) == 2, f"{len(found)} backup(s): {found}\n{run.stdout}"
        first, second = found
        for backup in found:
            assert (backup / "hylla.db").read_bytes() == b"corpus" * 1000
            assert not (backup / "app-control.token").exists(), f"{backup} holds the token"
        # The first is taken while the app runs, the second once it has quit.
        assert not (first / "app.quit").exists(), "the first backup was taken after the quit"
        assert (second / "app.quit").exists(), "the second backup was taken before the quit"
        said = run.stdout.find(f"backup: {os.path.realpath(first)}")
        asked = run.stdout.find("is quitting for the update")
        consistent = run.stdout.find(f"backup (consistent, app quit): {os.path.realpath(second)}")
        installed = run.stdout.find("stable_install: installed ")
        assert 0 <= said < asked < consistent < installed, run.stdout
    finally:
        sessions.close()


def tool_module():
    sys.path.insert(0, str(HERE))
    import stable_install
    return stable_install


def a_failed_consistent_backup_reopens_the_old_app_and_stops(w: World):
    """Backup 2 fails once the app has quit: the old app is opened again, unchanged, and nothing
    is installed. Run in this process so `open` is recorded at the boundary, never run."""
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
                 "--quit-timeout-s", "10", "--notice-ms", "100", *w.cli_args()])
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
    assert len(backups_of(w)) == 1 and not any(".partial-" in p.name for p in w.root.iterdir()), \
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


def a_failed_backup_stops_the_install_before_any_quit(w: World):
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
        assert app.poll() is None and not (w.data / "app.asked").exists(), "the app was asked"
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

    def accepted(root, source):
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


def main() -> int:
    if sys.argv[1:] == ["--copy-checks"]:
        return copy_checks()
    failures: list[str] = []
    if copy_checks():
        failures.append("fixture copy safety checks failed")
    cases = [every_shell_moves, a_daemon_run_as_the_app_moves_to_its_own_program,
             a_lost_shell_fails_loudly_and_keeps_the_old_bundle, a_failed_handover_fails_loudly,
             an_older_build_running_is_refused_and_nothing_changes,
             a_terminal_service_run_as_the_app_is_not_taken_for_the_app,
             an_older_app_beside_a_service_run_as_the_app_is_still_refused,
             an_update_waits_while_the_person_saves, a_person_who_says_not_now_changes_nothing,
             no_app_and_no_daemon_installs, a_new_build_without_a_daemon_program_is_refused,
             an_install_without_the_cli_is_refused_before_any_quit,
             a_cli_that_does_not_run_is_refused_before_any_quit,
             backup_only_clones_the_data_without_the_token_or_any_socket,
             an_install_backs_up_before_the_quit_and_again_after_it,
             a_failed_consistent_backup_reopens_the_old_app_and_stops,
             a_failed_consistent_backup_without_launch_says_the_app_stays_closed,
             a_failed_backup_stops_the_install_before_any_quit,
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
