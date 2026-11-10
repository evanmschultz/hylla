"""Keeps native_open_proxy.py's stdin open between commands, which a one-shot shell cannot do.

    python3 -B native_open_proxy_drive.py run --folder <test-owned dir> --upstream-port N
        --listen-port N --max-connections N --chunk-bytes N --max-chunks N --max-bytes N
        --lifetime S --io-timeout S --stop-timeout S [--owner-pid P]
    python3 -B native_open_proxy_drive.py send --folder <test-owned dir> '<one JSON object>'

`run` creates three files in the folder and refuses if any exists: commands.jsonl, whose new bytes
it passes to the relay's stdin; proxy.jsonl, the relay's stdout; proxy.stderr. It prints metadata
only: STARTED with the one child pid, ENDED with why. Exit: the relay's own, 3 on a refusal (nothing
started), 1 when the commands file failed or the relay had to be killed.

commands.jsonl is a plain append-only file, not a FIFO, so a writer can never block on a driver that
has gone. `send` appends one line, and refuses unless a live driver holds that file. A rewrite that
shrinks it ends the relay loudly. The relay itself refuses a malformed line.

The relay ends on {"command":"close"}, on its own limits, or when the owner ends: `--owner-pid`,
else the nearest `claude` above this process, as `lanes.py app` picks a lane app's owner. Ending
means closing its stdin, which is why the driver holds the only write end: a killed driver ends it
too. Only after `--stop-timeout` is the one child this process started killed, through its Popen,
which never signals a pid already reaped. No other process is signalled. `lanes.py release` does
not know this process: end it first with close.
"""

from __future__ import annotations

import argparse
import fcntl
import json
import os
import stat
import subprocess
import sys
import threading
from pathlib import Path

import lanetest

PROXY = Path(__file__).with_name("native_open_proxy.py")
COMMANDS_NAME = "commands.jsonl"
LOG_NAME = "proxy.jsonl"
STDERR_NAME = "proxy.stderr"
COMMAND_POLL_S = 0.05
COMMAND_READ_BYTES = 4096
OWNER_POLL_S = 1.0
INT_FLAGS = ("upstream-port", "listen-port", "max-connections", "chunk-bytes", "max-chunks",
             "max-bytes")
FLOAT_FLAGS = ("lifetime", "io-timeout")


class Refused(Exception):
    """Nothing was started or sent."""


def say(record: str, **fields: int | str | bool | None) -> None:
    print(json.dumps({"driver": record, **fields}), flush=True)


def checked_folder(folder: str) -> str:
    """`folder` itself, never through a symlink, this user's and writable by no one else, so no
    other user can write the commands the relay obeys."""
    try:
        mode = os.lstat(folder)
    except OSError as e:
        raise Refused(f"{folder} is not a folder ({e.strerror})") from None
    if not stat.S_ISDIR(mode.st_mode):
        raise Refused(f"{folder} is not a folder (a symlink is refused)")
    if mode.st_uid != os.getuid():
        raise Refused(f"{folder} belongs to uid {mode.st_uid}, not this user")
    if mode.st_mode & 0o022:
        raise Refused(f"{folder} is writable by others (mode {stat.S_IMODE(mode.st_mode):o})")
    return folder


def create(folder: str, name: str) -> int:
    path = os.path.join(folder, name)
    try:
        return os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    except OSError as e:
        raise Refused(f"cannot create {path} ({e.strerror}); each run takes a fresh folder") \
            from None


def resolved_owner(explicit: int | None) -> tuple[int, tuple[str, str]]:
    """The owner's pid and identity; `ps` naming it again later is what proves it the same. An
    explicit pid goes straight to `ps`, so this never sends a probe signal to a process it did not
    start, as `lanes.owner_pid`'s check of an explicit pid would."""
    owner = explicit
    try:
        if owner is None:
            # Imported here: an explicit owner and `send` need none of lanes.py.
            import lanes
            try:
                owner = lanes.owner_pid()
            except lanes.LaneError as e:
                raise Refused(str(e)) from None
        if owner <= 1:
            raise Refused(f"owner pid {owner} is not a single process")
        ident = lanetest.identity(owner)
    except lanetest.LaneTestError as e:
        raise Refused(str(e)) from None
    if ident is None:
        raise Refused(f"owner pid {owner} ended before the relay started")
    return owner, ident


def copy_log(source: int, log: int, failures: list[str]) -> None:
    """The relay's stdout must be a pipe, since asyncio refuses a plain file there. Stopping on a
    failed write closes that pipe, and the relay then ends on its own observer_error."""
    try:
        while data := os.read(source, 65536):
            while data:
                data = data[os.write(log, data):]
    except OSError as e:
        failures.append(f"proxy log: {e.strerror}")
    finally:
        os.close(source)


def watch_owner(owner: int, ident: tuple[str, str], gone: threading.Event,
                done: threading.Event) -> None:
    """Off the command loop, since `ps` can take seconds under load and a command's time matters.
    A `ps` that fails says nothing about the owner, so it is said and the watch goes on; the
    relay's own lifetime is the bound."""
    while not done.wait(OWNER_POLL_S):
        try:
            if lanetest.identity(owner) != ident:
                gone.set()
                return
        except lanetest.LaneTestError as e:
            print(f"native_open_proxy_drive: {e}", file=sys.stderr, flush=True)


def new_bytes(path: str, offset: int) -> tuple[bytes, str | None]:
    """The bytes after `offset`, and why the file can no longer be followed. Opened by path each
    time, so a replaced file is read as what it now is, not followed as a stale one."""
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    except OSError:
        return b"", "commands_lost"
    try:
        if os.fstat(fd).st_size < offset:
            return b"", "commands_shrunk"
        return os.pread(fd, COMMAND_READ_BYTES, offset), None
    finally:
        os.close(fd)


def forward(child: subprocess.Popen, path: str, gone: threading.Event) -> str:
    """Passes command bytes to the relay until something ends the run, and says what. The pipe is
    non-blocking so a relay that stops reading can never hide the owner's end."""
    stdin = child.stdin.fileno()
    os.set_blocking(stdin, False)
    offset, pending = 0, b""
    while True:
        if child.poll() is not None:
            return "proxy_exit"
        if gone.is_set():
            return "owner_ended"
        if not pending:
            pending, why = new_bytes(path, offset)
            if why:
                return why
            offset += len(pending)
        if pending:
            try:
                pending = pending[os.write(stdin, pending):]
            except BlockingIOError:
                # The relay's control pipe is full; the bytes stay pending.
                pass
            except BrokenPipeError:
                # The relay closed stdin on its way out; the next poll reads its exit.
                pending = b""
        gone.wait(COMMAND_POLL_S)


def run(args: argparse.Namespace) -> int:
    folder = checked_folder(args.folder)
    owner, ident = resolved_owner(args.owner_pid)
    commands = os.path.join(folder, COMMANDS_NAME)
    # Held for this process's life: `send` reads a free lock as no driver, even after a SIGKILL.
    held = create(folder, COMMANDS_NAME)
    fcntl.flock(held, fcntl.LOCK_EX)
    log = create(folder, LOG_NAME)
    stderr = create(folder, STDERR_NAME)
    argv = [sys.executable, "-B", str(PROXY)]
    for flag in (*INT_FLAGS, *FLOAT_FLAGS):
        argv.extend(["--" + flag, str(getattr(args, flag.replace("-", "_")))])
    # bufsize=0: a line must reach the relay when written, and stdin is used through its fd.
    child = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=stderr,
                             bufsize=0)
    say("STARTED", child_pid=child.pid, owner_pid=owner, commands=commands,
        log=os.path.join(folder, LOG_NAME))
    failures: list[str] = []
    gone, done = threading.Event(), threading.Event()
    # A daemon, so a copy that outlasts its bound is reported and cannot hold this process open.
    copier = threading.Thread(target=copy_log, args=(os.dup(child.stdout.fileno()), log, failures),
                              daemon=True)
    child.stdout.close()
    copier.start()
    threading.Thread(target=watch_owner, args=(owner, ident, gone, done), daemon=True).start()
    reason = forward(child, commands, gone)
    done.set()
    child.stdin.close()
    killed = False
    try:
        code = child.wait(args.stop_timeout)
    except subprocess.TimeoutExpired:
        child.kill()
        code, killed = child.wait(), True
    copier.join(args.stop_timeout)
    if copier.is_alive():
        failures.append("proxy log: copy did not finish")
    say("ENDED", reason=reason, child_exit=code, killed=killed, failures="; ".join(failures))
    if killed or failures or reason not in ("proxy_exit", "owner_ended"):
        return 1
    return code


def send(args: argparse.Namespace) -> int:
    folder = checked_folder(args.folder)
    try:
        command = json.loads(args.command)
    except ValueError:
        command = None
    if type(command) is not dict:
        raise Refused(f"{args.command!r} is not one JSON object")
    path = os.path.join(folder, COMMANDS_NAME)
    try:
        fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_NOFOLLOW)
    except OSError as e:
        raise Refused(f"cannot open {path} ({e.strerror}); start `run` first") from None
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except BlockingIOError:
            # O_APPEND makes this one write whole, whatever else appends.
            os.write(fd, (json.dumps(command) + "\n").encode())
            return 0
        raise Refused(f"no driver holds {path}: it ended, and this command would go nowhere")
    finally:
        os.close(fd)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    start = sub.add_parser("run", help="start the relay and follow the commands file")
    start.add_argument("--folder", required=True, help="a test-owned folder this run fills")
    for flag in INT_FLAGS:
        start.add_argument("--" + flag, type=int, required=True)
    for flag in FLOAT_FLAGS:
        start.add_argument("--" + flag, type=float, required=True)
    start.add_argument("--stop-timeout", type=float, required=True,
                       help="seconds the relay has to end after stdin closes, then it is killed")
    start.add_argument("--owner-pid", type=int, help="default: the nearest claude above this")
    append = sub.add_parser("send", help="append one command for a running driver")
    append.add_argument("--folder", required=True)
    append.add_argument("command", help="one JSON object, e.g. {\"command\":\"stall\",\"id\":1}")
    args = parser.parse_args(argv)
    try:
        return run(args) if args.cmd == "run" else send(args)
    except Refused as e:
        print(f"native_open_proxy_drive: refused: {e}", file=sys.stderr)
        return 3


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
