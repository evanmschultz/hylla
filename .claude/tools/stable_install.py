"""Install a new Hylla build over an installed one without ending a single terminal.

    python3 -B .claude/tools/stable_install.py --app /Applications/Hylla.app \\
        --new <built>/Hylla.app --data-dir "<the installed app's data directory>" \\
        --cli <target>/release/hylla

What it does, in order, and the one thing it never does:

0. Backs up the data directory, before anything is asked to quit: an APFS clone beside it,
   `<name>-backup-<UTC stamp>`, without the control token or any socket. A failed backup stops
   here with nothing changed; `--backup-only` makes the backup, prints its path and stops.
1. Reads which daemon holds the terminals and every desktop shell it holds, through the NEW
   install's own daemon program (`identify`, `list`), which starts nothing.
2. Asks the running app to "update now" over its own socket, with this launch's token. The app
   says "Updating Hylla...", naming this tool, and quits without the quit question, recording
   that this tool asked; every quit a person starts still asks. With a file unsaved the app
   asks the person and waits, and so does this (`--unsaved-wait-s`); the person may say not now,
   which stops this with nothing changed. A running app with no such socket is an older build:
   this stops and says to quit it by hand.
3. Waits for the app to be gone, then checks the daemon and every shell are still there, and
   backs up the data directory again. With the app quit nothing writes mid-copy, so this second
   backup is the consistent one. If it fails, the old app is opened again unchanged (unless
   `--no-launch`) and nothing is installed.
4. Swaps the bundle whole: the new one is copied beside the old with `ditto`, the old renamed
   aside, the new renamed in. A file a running process maps is never written over: macOS kills
   a process whose code is overwritten in place, and the daemon is such a process.
5. Asks the daemon to hand every terminal to the new install's daemon program, then CHECKS that
   the same shells, by name and pid, are alive in a daemon running the new file. Any shell
   missing is a loud failure naming it.
   The command-line program from the same build (`--cli`, checked to run before step 2) goes to
   `--cli-dest` (default `~/.cargo/bin/hylla`, which every agent's board server runs), by
   rename. Without it a schema the new app writes leaves every new board server refusing to
   open the data.
6. Opens the new app in the background (`open -g`) and removes the old bundle.

IT NEVER SIGNALS THE DAEMON, nor the app: the app quits on request and the daemon moves by
request. Every terminal is checked, wherever it was opened: the phone never owns one (DL-645).

Pointed at a lane's test app (`--app` and `--data-dir` under the lane's test dir) it touches
nothing of the developer's.
"""

from __future__ import annotations

import argparse
import ctypes
import errno
import getpass
import hashlib
import json
import os
import plistlib
import shutil
import socket
import stat
import subprocess
import sys
import time
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

DAEMON_PROGRAM = "hylla-sessions"
SESSIONS_SOCKET = "sessions.sock"
CONTROL_SOCKET = "app-control.sock"
CONTROL_TOKEN = "app-control.token"
# `CLONE_NOFOLLOW` in <sys/clonefile.h>: a link is cloned as a link, never what it points at.
CLONE_NOFOLLOW = 0x0001
# `RENAME_EXCL` in <sys/stdio.h>: the rename fails with EEXIST rather than replace the target.
RENAME_EXCL = 0x00000004


class InstallError(Exception):
    """A step that failed; the message says what is left as it was."""


@dataclass(frozen=True)
class Shell:
    session: str
    pid: int


@dataclass(frozen=True)
class Daemon:
    pid: int
    exe: str
    ino: int | None


def log(message: str) -> None:
    print(f"stable_install: {message}", flush=True)


def main_executable(bundle: Path) -> Path:
    """The app's own executable, as its Info.plist names it."""
    plist = bundle / "Contents" / "Info.plist"
    try:
        with open(plist, "rb") as fh:
            name = plistlib.load(fh)["CFBundleExecutable"]
    except (OSError, KeyError, plistlib.InvalidFileException) as e:
        raise InstallError(f"{bundle} is not an app bundle: {plist}: {e}") from e
    return bundle / "Contents" / "MacOS" / name


def program_of(bundle: Path) -> Path:
    return bundle / "Contents" / "MacOS" / DAEMON_PROGRAM


def ask_daemon(program: Path, what: str, data_dir: Path, timeout_ms: int):
    """`identify` or `list` through `program`; None when no daemon serves."""
    run = subprocess.run(
        [str(program), what, "--socket", str(data_dir / SESSIONS_SOCKET),
         "--timeout-ms", str(timeout_ms)],
        capture_output=True, text=True, timeout=timeout_ms / 1000 + 30)
    if run.returncode != 0:
        # `ClientError::DaemonNotRunning` in hylla-sessions' client.
        if "no session daemon is listening" in run.stderr:
            return None
        raise InstallError(f"`{program.name} {what}` failed: {run.stderr.strip()}")
    return json.loads(run.stdout)


def daemon_of(identity) -> Daemon:
    return Daemon(pid=int(identity["pid"]), exe=identity.get("exe") or "",
                  ino=identity.get("exe_ino"))


def running_shells(listing) -> list[Shell]:
    """Every shell still running, the desktop's and those a phone opened alike."""
    return [Shell(row["session"], int(row["pid"])) for row in listing
            if row.get("exited") is None]


def alive(pid: int) -> bool:
    """Whether `pid` exists. Signal 0 delivers nothing; it only asks."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def update_now(data_dir: Path, notice_ms: int, timeout_s: float,
               unsaved_wait_s: float) -> dict | None:
    """Asks the app on `data_dir` to quit for an update. None when no app listens there.

    With files unsaved the app asks the person and says it waits, again every few seconds; this
    waits with it for up to `unsaved_wait_s` in all. Hanging up calls the update off in the app."""
    path = data_dir / CONTROL_SOCKET
    try:
        token = (data_dir / CONTROL_TOKEN).read_text().strip()
    except FileNotFoundError:
        token = None
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(timeout_s)
    try:
        sock.connect(str(path))
    except (FileNotFoundError, ConnectionRefusedError):
        sock.close()
        return None
    if token is None:
        sock.close()
        raise InstallError(f"{path} answers but {data_dir / CONTROL_TOKEN} is missing")
    request = {"action": "update_now", "token": token, "notice_ms": notice_ms,
               "requester": f"stable_install.py (pid {os.getpid()}, user {getpass.getuser()})"}
    with sock:
        sock.sendall((json.dumps(request) + "\n").encode())
        reader = sock.makefile("rb")
        said, deadline = None, None
        while True:
            reply = reader.readline()
            try:
                answer = json.loads(reply)
            except json.JSONDecodeError as e:
                raise InstallError(f"the app's answer is not JSON: {reply!r}") from e
            if "waiting" not in answer:
                break
            # `Waiting` in update_now.rs: files are unsaved and the person was asked.
            if answer["waiting"] != said:
                said = answer["waiting"]
                log(f"the app waits for the person: {said}")
            if deadline is None:
                deadline = time.monotonic() + unsaved_wait_s
            left = deadline - time.monotonic()
            if left <= 0:
                raise InstallError(f"the person did not save within {unsaved_wait_s}s "
                                   "(--unsaved-wait-s); the update is called off and nothing "
                                   "was changed")
            sock.settimeout(left)
    if not answer.get("ok"):
        raise InstallError(f"the app refused to update: {answer.get('error')}")
    return answer


def app_running(exe: Path, besides: frozenset[int] = frozenset()) -> list[int]:
    """Pids running exactly `exe`, the old app's own executable, but for `besides`: an older
    build runs its terminal service from that same executable, and the service is no app."""
    import lanetest  # the system tools' declared paths; only this check needs them
    out = subprocess.run([lanetest.PS, "-A", "-ww", "-o", "pid=,comm="], capture_output=True,
                         text=True, check=True, timeout=10).stdout
    pids = []
    for line in out.splitlines():
        pid, _, comm = line.strip().partition(" ")
        if pid.isdigit() and comm.strip() == str(exe) and int(pid) not in besides:
            pids.append(int(pid))
    return pids


def wait_until(what: str, timeout_s: float, probe) -> None:
    deadline = time.monotonic() + timeout_s
    while not probe():
        if time.monotonic() >= deadline:
            raise InstallError(f"{what}: not within {timeout_s}s")
        time.sleep(0.1)


def swap(app: Path, new: Path) -> Path:
    """Puts `new` at `app` whole; returns where the old bundle went."""
    staged = app.with_name(f"{app.name}.installing-{os.getpid()}")
    aside = app.with_name(f"{app.name}.previous-{os.getpid()}")
    if staged.exists() or aside.exists():
        raise InstallError(f"{staged} or {aside} already exists; nothing was changed")
    subprocess.run(["ditto", str(new), str(staged)], check=True, timeout=600)
    os.rename(app, aside)
    try:
        os.rename(staged, app)
    except OSError:
        os.rename(aside, app)
        raise
    return aside


def check_cli(cli: Path) -> None:
    """The new command-line program must run, before anything is asked to quit."""
    if not cli.is_file() or not os.access(cli, os.X_OK):
        raise InstallError(f"{cli} is not an executable file; nothing was changed")
    ran = subprocess.run([str(cli), "--version"], capture_output=True, text=True, timeout=60)
    if ran.returncode != 0:
        raise InstallError(f"{cli} --version failed ({ran.returncode}): "
                           f"{ran.stderr.strip()}; nothing was changed")


def install_cli(cli: Path, dest: Path) -> None:
    """Puts the command-line program from the same build at `dest`, by rename, so a board
    server already running keeps its own file and every new one opens the data this app wrote.
    An app update that moves a database schema without it leaves every agent's board server
    refusing to start."""
    staged = dest.with_name(f".{dest.name}.installing-{os.getpid()}")
    if staged.exists():
        raise InstallError(f"{staged} already exists")
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(cli, staged)
    os.chmod(staged, 0o755)
    os.rename(staged, dest)
    if hashlib.sha256(dest.read_bytes()).digest() != hashlib.sha256(cli.read_bytes()).digest():
        raise InstallError(f"{dest} does not match {cli} after the install")


def check_moved(before: list[Shell], old: Daemon, now: Daemon | None, listing,
                expected_exe: Path) -> list[str]:
    """Every way the terminals did not all move to a daemon of the new install."""
    problems = []
    if now is None:
        return ["no daemon serves the terminals after the update"]
    if now.pid == old.pid:
        problems.append(f"the daemon is still pid {old.pid}; it did not move")
    try:
        want = expected_exe.stat().st_ino
    except FileNotFoundError:
        want = None
    if now.ino != want:
        problems.append(f"the daemon runs {now.exe} (inode {now.ino}), not the new "
                        f"{expected_exe} (inode {want})")
    if Path(now.exe).name != DAEMON_PROGRAM:
        problems.append(f"the daemon runs {now.exe}, not its own program {DAEMON_PROGRAM}")
    held = {Shell(row["session"], int(row["pid"])): row for row in listing}
    for shell in before:
        row = held.get(shell)
        if row is None:
            problems.append(f"the shell {shell.session} (pid {shell.pid}) is gone")
        elif row.get("exited") is not None:
            problems.append(f"the shell {shell.session} (pid {shell.pid}) ended: "
                            f"{row['exited']}")
        elif not alive(shell.pid):
            problems.append(f"the shell {shell.session} (pid {shell.pid}) is listed but its "
                            "process is gone")
    return problems


def _libc_call(name: str, *argtypes):
    """A libc function by name, or None where libc has no such call."""
    call = getattr(ctypes.CDLL(None, use_errno=True), name, None)
    if call is not None:
        call.argtypes = argtypes
        call.restype = ctypes.c_int
    return call


def _clonefile():
    """libc's `clonefile(2)`: an APFS copy-on-write clone, so a backup costs no space until either
    side changes."""
    return _libc_call("clonefile", ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32)


def _renamex_np():
    """libc's `renamex_np(2)`. With `RENAME_EXCL` the check that a target is free and the rename
    onto it are one step, so nothing made in between is ever replaced."""
    return _libc_call("renamex_np", ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint)


def clone(src: Path, dst: Path, clonefile) -> None:
    if clonefile(os.fsencode(src), os.fsencode(dst), CLONE_NOFOLLOW) != 0:
        err = ctypes.get_errno()
        raise OSError(err, f"clonefile {src}: {os.strerror(err)}")


def rename_excl(src: Path, dst: Path, renamex_np) -> None:
    if renamex_np(os.fsencode(src), os.fsencode(dst), RENAME_EXCL) != 0:
        err = ctypes.get_errno()
        if err == errno.EEXIST:
            raise InstallError(f"the backup: {dst} already exists; nothing was changed")
        raise OSError(err, f"renamex_np {src}: {os.strerror(err)}")


@dataclass(frozen=True)
class CopyManifest:
    entries: dict[str, tuple]
    excluded: dict[str, str]


def inventory(root: Path) -> CopyManifest:
    """Read independently of the copier so omitted or changed bytes cannot pass publication."""
    entries, excluded = {}, {}

    def failed(error):
        raise error

    for here, dirs, files, fd in os.fwalk(root, onerror=failed, follow_symlinks=False):
        relative = Path(here).relative_to(root)
        folder = os.fstat(fd)
        if not folder.st_mode & 0o444 or not folder.st_mode & 0o111:
            raise InstallError(f"the backup: unreadable directory {here}; nothing was changed")
        if Path(here).resolve(strict=True) != Path(here):
            raise InstallError(f"the backup: directory changed at {here}; nothing was changed")
        entries[str(relative)] = ("directory", stat.S_IMODE(folder.st_mode))
        for name in sorted(dirs + files):
            path = Path(here) / name
            key = str(relative / name)
            info = os.stat(name, dir_fd=fd, follow_symlinks=False)
            mode = info.st_mode
            if key == CONTROL_TOKEN and stat.S_ISREG(mode):
                excluded[key] = "launch control credential; reminted at launch"
            elif stat.S_ISSOCK(mode):
                excluded[key] = "live socket; reminted at launch"
            elif stat.S_ISDIR(mode):
                continue
            elif stat.S_ISLNK(mode):
                link = os.readlink(name, dir_fd=fd)
                try:
                    resolved = path.resolve(strict=True)
                except (OSError, RuntimeError) as error:
                    raise InstallError(f"the backup: invalid link {path}: {error}") from error
                if Path(link).is_absolute() or not resolved.is_relative_to(root):
                    raise InstallError(f"the backup: external or absolute link {path}")
                if info != os.stat(name, dir_fd=fd, follow_symlinks=False):
                    raise InstallError(f"the backup: link changed at {path}")
                entries[key] = ("link", link)
            elif stat.S_ISREG(mode):
                opened = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)
                with os.fdopen(opened, "rb") as stream:
                    before = os.fstat(stream.fileno())
                    if (before.st_dev, before.st_ino) != (info.st_dev, info.st_ino):
                        raise InstallError(f"the backup: file changed at {path}")
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                    after = os.fstat(stream.fileno())
                    if (before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (
                            after.st_size, after.st_mtime_ns, after.st_ctime_ns):
                        raise InstallError(f"the backup: file changed while reading {path}")
                entries[key] = ("file", stat.S_IMODE(mode), before.st_size, digest)
            else:
                raise InstallError(f"the backup: {path} is neither a file, a folder nor a "
                                   "link, and a backup does not skip what it cannot copy; "
                                   "nothing was changed")
    # Links to an omitted endpoint would become dangling in the published copy.
    for key, entry in entries.items():
        if entry[0] == "link":
            resolved = (root / key).resolve(strict=True)
            if str(resolved.relative_to(root)) not in entries:
                raise InstallError(f"the backup: link {root / key} points to excluded runtime data")
    return CopyManifest(entries, excluded)


def checked_copy(data_dir: Path, target: Path) -> CopyManifest:
    """Publish only a checked tree; this does not establish database consistency."""
    source_arg, target_arg = Path(data_dir).absolute(), Path(target).absolute()
    try:
        data_dir = source_arg.resolve(strict=True)
        target = target_arg.parent.resolve(strict=True) / target_arg.name
    except OSError as error:
        raise InstallError(f"the backup: cannot resolve copy roots: {error}") from error
    if source_arg != data_dir or target_arg != target:
        raise InstallError("the backup: aliased copy roots are refused; nothing was changed")
    if target.is_relative_to(data_dir) or data_dir.is_relative_to(target):
        raise InstallError("the backup: source and destination overlap; nothing was changed")
    if os.path.lexists(target):
        raise InstallError(f"the backup: {target} already exists; nothing was changed")
    if not data_dir.is_dir():
        raise InstallError(f"the backup: {data_dir} is not a folder; nothing was changed")
    clonefile, renamex_np = _clonefile(), _renamex_np()
    if clonefile is None or renamex_np is None:
        raise InstallError("the backup: this system has no clonefile(2) or renamex_np(2); "
                           "nothing was changed")
    staged = target.with_name(f"{target.name}.partial-{os.getpid()}")
    try:
        os.mkdir(staged, 0o700)
    except OSError as error:
        raise InstallError(f"the backup could not start ({error}); existing partial stage "
                           f"{staged} is not reused or removed; nothing was changed") from error
    try:
        manifest = inventory(data_dir)
        for key, entry in manifest.entries.items():
            if key == ".":
                continue
            src, dst = data_dir / key, staged / key
            if entry[0] == "directory":
                os.mkdir(dst, 0o700)
                os.chmod(dst, 0o700)
            else:
                clone(src, dst, clonefile)
        # Population needs owner write access even when the source tree is read-only.
        directories = [(key, entry[1]) for key, entry in manifest.entries.items()
                       if entry[0] == "directory"]
        for key, mode in sorted(directories, key=lambda row: len(Path(row[0]).parts),
                                reverse=True):
            os.chmod(staged / key, mode)
        if inventory(data_dir) != manifest:
            raise InstallError("the backup: source manifest changed; nothing was published")
        copied = inventory(staged)
        if copied.entries != manifest.entries or copied.excluded:
            raise InstallError("the backup: staged manifest differs; nothing was published")
        rename_excl(staged, target, renamex_np)
    except (InstallError, OSError) as error:
        try:
            shutil.rmtree(staged)
        except OSError as cleanup:
            raise InstallError(f"the backup failed ({error}); partial stage remains at "
                               f"{staged}: {cleanup}; nothing was published") from error
        raise InstallError(f"the backup failed ({error}); nothing was changed") from error
    return manifest


def backup(data_dir: Path, now: datetime | None = None, label: str = "backup") -> Path:
    """Clones `data_dir` to a sibling `<name>-backup-<UTC stamp>` and returns it.

    The control token and every socket stay behind: the token is this launch's key to quitting
    the app, and a socket is a live endpoint, not data. Any other file that is neither a regular
    file, a folder nor a link is refused, since a backup that silently skips it is not one. The
    clone is built under a `.partial-<pid>` name and renamed in only when whole, and never over
    anything at the target, so a failure leaves no backup and nothing else changed."""
    original = Path(data_dir).absolute()
    data_dir = Path(os.path.realpath(data_dir))
    # macOS exposes /var through /private/var; a named data-root link is not that platform alias.
    if original.is_symlink():
        raise InstallError("the backup: aliased source root is refused; nothing was changed")
    if not data_dir.is_dir():
        raise InstallError(f"the backup: {data_dir} is not a folder; nothing was changed")
    stamp = (now or datetime.now(timezone.utc)).strftime("%Y%m%dT%H%M%S%fZ")
    target = data_dir.with_name(f"{data_dir.name}-backup-{stamp}")
    manifest = checked_copy(data_dir, target)
    log(f"{label}: {target}")
    log(f"left out of the backup: {', '.join(manifest.excluded) or 'nothing'}")
    return target


def install(args) -> int:
    app, new, data = Path(args.app), Path(args.new), Path(args.data_dir)
    old_exe = main_executable(app)
    main_executable(new)
    new_program = program_of(new)
    if not new_program.is_file():
        raise InstallError(f"{new} carries no {DAEMON_PROGRAM}; it cannot hold the terminals")
    cli, cli_dest = Path(args.cli), Path(args.cli_dest)
    check_cli(cli)
    # Before anything asks the app to quit: a failed backup stops here, with nothing changed.
    backup(data)

    identity = ask_daemon(new_program, "identify", data, args.ask_ms)
    old = daemon_of(identity) if identity else None
    before = [] if old is None else running_shells(
        ask_daemon(new_program, "list", data, args.ask_ms) or [])
    if old is None:
        log("no terminal service is running; there are no terminals to keep")
    else:
        log(f"terminal service pid {old.pid} runs {old.exe}; {len(before)} "
            f"terminal(s) to keep: {', '.join(s.session for s in before) or 'none'}")

    answer = update_now(data, args.notice_ms, args.ask_ms / 1000 + args.notice_ms / 1000 + 5,
                        args.unsaved_wait_s)
    if answer is None:
        running = app_running(old_exe, frozenset() if old is None else frozenset({old.pid}))
        if running:
            raise InstallError(
                f"{app} is running (pid {', '.join(map(str, running))}) and has no update "
                f"socket at {data / CONTROL_SOCKET}: it is an older build. Quit it yourself "
                "(it will ask), then run this again. Nothing was changed.")
        log("the app is not running")
    else:
        pid = int(answer["pid"])
        log(f"the app (pid {pid}) is quitting for the update; it showed its notice: "
            f"{answer.get('notice_shown')}")
        wait_until(f"the app (pid {pid}) to quit", args.quit_timeout_s, lambda: not alive(pid))

    if old is not None:
        if not alive(old.pid):
            raise InstallError(f"the terminal service pid {old.pid} died with the quit; "
                               "nothing was changed")
        still = running_shells(ask_daemon(new_program, "list", data, args.ask_ms) or [])
        lost = sorted(set(before) - set(still), key=lambda s: s.session)
        if lost:
            raise InstallError(f"the quit ended {lost}; nothing was changed")

    # The app has quit, so nothing writes its databases mid-copy: this is the consistent backup.
    try:
        backup(data, label="backup (consistent, app quit)")
    except InstallError as e:
        log(f"FAILED: {e}")
        if args.launch:
            subprocess.run(["open", "-g", str(app)], check=True, timeout=60)
            log(f"opened the old app again, unchanged, at {app}; nothing was installed")
        else:
            log("the old app is left closed (--no-launch); nothing was installed")
        return 1

    aside = swap(app, new)
    log(f"installed {new} at {app}; the old bundle is at {aside} until the check passes")

    problems: list[str] = []
    try:
        install_cli(cli, cli_dest)
        log(f"installed the command-line program {cli} at {cli_dest}")
    except (InstallError, OSError) as e:
        problems.append(f"the command-line program was not installed at {cli_dest}: {e}")
    if old is not None:
        moved = subprocess.run(
            [str(program_of(app)), "handover", "--socket", str(data / SESSIONS_SOCKET),
             "--exe", old.exe, "--timeout-ms", str(args.move_ms),
             "--reply-timeout-ms", str(args.move_ms + args.ask_ms)],
            capture_output=True, text=True, timeout=args.move_ms / 1000 + 60)
        if moved.returncode != 0:
            problems.append(f"the terminals did not move: {moved.stderr.strip()}")
        identity = ask_daemon(program_of(app), "identify", data, args.ask_ms)
        listing = ask_daemon(program_of(app), "list", data, args.ask_ms) or []
        expected = Path(old.exe)
        if expected.name != DAEMON_PROGRAM:
            # An older build ran the daemon as the app; its move lands on the program beside it.
            expected = expected.with_name(DAEMON_PROGRAM)
        problems += check_moved(before, old, daemon_of(identity) if identity else None,
                                listing, expected)

    if args.launch:
        subprocess.run(["open", "-g", str(app)], check=True, timeout=60)
        log(f"opened {app} in the background")
    if problems:
        for p in problems:
            log(f"FAILED: {p}")
        log(f"the old bundle is kept at {aside}")
        return 1
    shutil.rmtree(aside)
    log(f"every terminal moved: {', '.join(f'{s.session} (pid {s.pid})' for s in before) or 'none'}")
    return 0


def parse(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--app", help="the installed bundle to replace")
    p.add_argument("--new", help="the new bundle to install")
    p.add_argument("--data-dir", required=True, help="the installed app's data directory")
    p.add_argument("--backup-only", action="store_true",
                   help="make the data backup, print its path, and stop: nothing is asked to "
                        "quit and nothing is installed")
    p.add_argument("--notice-ms", type=int, default=3000,
                   help="how long the app may wait to show its notice; the app refuses more "
                        "than 10000 (`NOTICE_MAX_MS` in update_now.rs)")
    p.add_argument("--ask-ms", type=int, default=5000, help="the bound on each question")
    p.add_argument("--move-ms", type=int, default=30000, help="the bound on the handover")
    p.add_argument("--quit-timeout-s", type=float, default=60, help="the bound on the quit")
    p.add_argument("--unsaved-wait-s", type=float, default=1800,
                   help="how long to wait while the app asks the person to save unsaved files; "
                        "past it the update is called off and nothing is changed")
    p.add_argument("--no-launch", dest="launch", action="store_false",
                   help="leave the new app closed (a lane relaunches through lanes.py)")
    p.add_argument("--cli", help="the command-line program built from the same commit as --new "
                                 "(`<target>/release/hylla`); every agent's board server runs it")
    p.add_argument("--cli-dest", default=str(Path.home() / ".cargo" / "bin" / "hylla"),
                   help="where the board servers run the command-line program from")
    args = p.parse_args(argv)
    if not args.backup_only and not (args.app and args.new and args.cli):
        p.error("--app, --new and --cli are required, unless --backup-only")
    return args


def main(argv=None) -> int:
    args = parse(sys.argv[1:] if argv is None else argv)
    try:
        if args.backup_only:
            backup(Path(args.data_dir))
            return 0
        return install(args)
    except (InstallError, subprocess.CalledProcessError, OSError) as e:
        log(f"FAILED: {e}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
