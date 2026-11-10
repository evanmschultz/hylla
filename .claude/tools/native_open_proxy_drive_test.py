"""Real driver, real relay and real loopback; no app, device or user data is used. The one
stand-in is a relay that ignores stdin, since the real one never wedges on purpose."""

from __future__ import annotations

import asyncio
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import lanes
import lanetest
import native_open_proxy_drive as drive

DRIVE = Path(__file__).with_name("native_open_proxy_drive.py")
PAYLOAD = b"\x00\xffsynthetic-drive\r\n"
LIMITS = {"listen-port": 0, "max-connections": 4, "chunk-bytes": 64, "max-chunks": 32,
          "max-bytes": 4096, "lifetime": 30, "io-timeout": 0.5, "stop-timeout": 8}
# Longer than the driver's command poll, so a stdin closed after one command would show.
SEVERAL_POLLS_S = drive.COMMAND_POLL_S * 6


def declared(**overrides: int | float) -> list[str]:
    argv: list[str] = []
    for key, value in {**LIMITS, **overrides}.items():
        argv.extend(["--" + key, str(value)])
    return argv


def owner_process() -> subprocess.Popen:
    """A process that ends when its stdin closes, so a test ends it without a signal."""
    return subprocess.Popen([sys.executable, "-B", "-c", "import sys; sys.stdin.read()"],
                            stdin=subprocess.PIPE)


class DriverTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        folder = tempfile.TemporaryDirectory(prefix="proxy-drive-test-")
        self.addCleanup(folder.cleanup)
        self.folder = os.path.realpath(folder.name)
        self.log = os.path.join(self.folder, drive.LOG_NAME)
        self.commands = os.path.join(self.folder, drive.COMMANDS_NAME)
        self.owner = owner_process()
        self.children: list[asyncio.subprocess.Process] = []
        self.server = await asyncio.start_server(self.echo, "127.0.0.1", 0)
        self.upstream_port = self.server.sockets[0].getsockname()[1]
        self.peers: set[asyncio.Task[None]] = set()
        self.clients: list[asyncio.StreamWriter] = []

    def echo(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        task = asyncio.create_task(self.peer(reader, writer))
        self.peers.add(task)
        task.add_done_callback(self.peers.discard)

    async def peer(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            while data := await reader.read(4096):
                writer.write(data)
                await writer.drain()
        except ConnectionError:
            # The relay's end of a test that ended abruptly.
            pass
        finally:
            writer.close()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()

    async def asyncTearDown(self) -> None:
        for writer in self.clients:
            writer.transport.abort()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()
        self.owner.stdin.close()
        self.owner.wait(timeout=10)
        for child in self.children:
            # The driver ends with its owner; the relay's lifetime bounds the rest.
            async with asyncio.timeout(20):
                await child.communicate()
        self.server.close()
        peers = list(self.peers)
        for task in peers:
            task.cancel()
        await asyncio.gather(*peers, return_exceptions=True)
        await self.server.wait_closed()

    async def start(self, *extra: str, **overrides: int | float) -> asyncio.subprocess.Process:
        child = await asyncio.create_subprocess_exec(
            sys.executable, "-B", str(DRIVE), "run", "--folder", self.folder,
            "--upstream-port", str(self.upstream_port), "--owner-pid", str(self.owner.pid),
            *declared(**overrides), *extra,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        self.children.append(child)
        return child

    async def send(self, raw: str) -> tuple[int, str]:
        child = await asyncio.create_subprocess_exec(
            sys.executable, "-B", str(DRIVE), "send", "--folder", self.folder, raw,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        async with asyncio.timeout(10):
            _, stderr = await child.communicate()
        return child.returncode or 0, stderr.decode()

    def logged(self) -> list[dict]:
        try:
            with open(self.log, encoding="utf-8") as fh:
                return [json.loads(line) for line in fh if line.endswith("\n")]
        except FileNotFoundError:
            return []

    async def wait_logged(self, wanted: str) -> dict:
        async with asyncio.timeout(15):
            while True:
                for event in self.logged():
                    if event["event"] == wanted:
                        return event
                await asyncio.sleep(0.02)

    async def ready(self) -> int:
        return (await self.wait_logged("READY"))["port"]

    async def ended(self, child: asyncio.subprocess.Process) -> tuple[int, dict]:
        """The driver's exit code and its last record."""
        async with asyncio.timeout(20):
            stdout, stderr = await child.communicate()
        records = [json.loads(line) for line in stdout.splitlines()]
        self.assertEqual(records[0]["driver"], "STARTED", stderr)
        self.assertEqual(records[-1]["driver"], "ENDED", stderr)
        return child.returncode or 0, records[-1]

    async def exchange(self, port: int) -> None:
        async with asyncio.timeout(4):
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            self.clients.append(writer)
            writer.write(PAYLOAD)
            await writer.drain()
            self.assertEqual(await reader.readexactly(len(PAYLOAD)), PAYLOAD)

    async def port_refuses(self, port: int) -> None:
        async with asyncio.timeout(10):
            while True:
                try:
                    _, writer = await asyncio.open_connection("127.0.0.1", port)
                except OSError:
                    return
                self.clients.append(writer)
                await asyncio.sleep(0.05)

    async def test_commands_reach_the_relay_and_stdin_stays_open_across_them(self) -> None:
        child = await self.start()
        port = await self.ready()
        self.assertEqual(await self.send('{"command":"release","id":1}'), (0, ""))
        await self.wait_logged("RELEASED")
        await asyncio.sleep(SEVERAL_POLLS_S)
        self.assertNotIn("CLOSED", [e["event"] for e in self.logged()], "stdin reached EOF")
        await self.exchange(port)
        self.assertEqual(await self.send('{"command":"close"}'), (0, ""))
        closed = await self.wait_logged("CLOSED")
        self.assertEqual(closed["reason"], "control_closed")
        code, record = await self.ended(child)
        self.assertEqual((code, record["reason"], record["child_exit"]), (0, "proxy_exit", 0))
        await self.port_refuses(port)
        self.assertNotIn("synthetic", Path(self.log).read_text(encoding="utf-8"))

    async def test_a_second_command_arrives_on_the_same_stdin(self) -> None:
        # A second release is refused only if it reached the relay; an EOF would read as CLOSED.
        child = await self.start()
        await self.ready()
        self.assertEqual(await self.send('{"command":"release","id":1}'), (0, ""))
        await self.wait_logged("RELEASED")
        await asyncio.sleep(SEVERAL_POLLS_S)
        self.assertEqual(await self.send('{"command":"release","id":1}'), (0, ""))
        error = await self.wait_logged("ERROR")
        self.assertEqual(error["reason"], "invalid_control")
        code, record = await self.ended(child)
        self.assertEqual((code, record["child_exit"]), (2, 2))

    async def test_a_line_written_in_two_parts_is_one_command(self) -> None:
        child = await self.start()
        await self.ready()
        with open(self.commands, "ab", buffering=0) as fh:
            fh.write(b'{"command":"release",')
            await asyncio.sleep(SEVERAL_POLLS_S)
            self.assertEqual([e["event"] for e in self.logged()], ["READY"])
            fh.write(b'"id":1}\n')
        await self.wait_logged("RELEASED")
        self.assertEqual(await self.send('{"command":"close"}'), (0, ""))
        code, _ = await self.ended(child)
        self.assertEqual(code, 0)

    async def test_owner_end_closes_the_relay(self) -> None:
        child = await self.start()
        port = await self.ready()
        await self.exchange_after_release(port)
        self.owner.stdin.close()
        self.owner.wait(timeout=10)
        code, record = await self.ended(child)
        self.assertEqual((code, record["reason"], record["child_exit"]), (0, "owner_ended", 0))
        self.assertEqual((await self.wait_logged("CLOSED"))["reason"], "control_closed")
        await self.port_refuses(port)

    async def exchange_after_release(self, port: int) -> None:
        self.assertEqual(await self.send('{"command":"release","id":1}'), (0, ""))
        await self.wait_logged("RELEASED")
        await self.exchange(port)

    async def test_the_drivers_own_death_closes_the_relay(self) -> None:
        # SIGKILL runs no handler in the driver: the kernel closing its pipe must be enough.
        child = await self.start()
        port = await self.ready()
        started = json.loads(await child.stdout.readline())
        child.kill()
        await child.wait()
        await self.port_refuses(port)
        async with asyncio.timeout(10):
            while lanetest.identity(started["child_pid"]) is not None:
                await asyncio.sleep(0.05)

    async def test_a_shrunk_commands_file_ends_the_relay_loudly(self) -> None:
        child = await self.start()
        await self.ready()
        self.assertEqual(await self.send('{"command":"release","id":1}'), (0, ""))
        await self.wait_logged("RELEASED")
        os.truncate(self.commands, 0)
        code, record = await self.ended(child)
        self.assertEqual((code, record["reason"]), (1, "commands_shrunk"))

    async def test_relay_refusal_passes_through(self) -> None:
        child = await self.start(**{"max-connections": 0})
        code, record = await self.ended(child)
        self.assertEqual((code, record["reason"], record["child_exit"]), (2, "proxy_exit", 2))
        self.assertEqual(self.logged(), [])
        stderr = Path(self.folder, drive.STDERR_NAME).read_text(encoding="utf-8")
        self.assertEqual(json.loads(stderr)["event"], "ERROR")

    async def refused_run(self, *needles: str, owner: int | None = None,
                          folder: str | None = None) -> None:
        child = await asyncio.create_subprocess_exec(
            sys.executable, "-B", str(DRIVE), "run", "--folder", folder or self.folder,
            "--upstream-port", str(self.upstream_port),
            "--owner-pid", str(owner or self.owner.pid), *declared(),
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        async with asyncio.timeout(10):
            stdout, stderr = await child.communicate()
        self.assertEqual(child.returncode, 3, stderr)
        self.assertEqual(stdout, b"", "a refusal started a relay")
        for needle in needles:
            self.assertIn(needle, stderr.decode())

    async def test_refusals_start_no_relay(self) -> None:
        gone = subprocess.Popen([sys.executable, "-B", "-c", "pass"])
        gone.wait(timeout=10)
        await self.refused_run("owner", str(gone.pid), owner=gone.pid)
        self.assertEqual(os.listdir(self.folder), [])
        await self.refused_run("not a folder", folder=os.path.join(self.folder, "missing"))
        link = os.path.join(self.folder, "link")
        os.mkdir(os.path.join(self.folder, "real"))
        os.symlink(os.path.join(self.folder, "real"), link)
        await self.refused_run("not a folder", folder=link)
        open_to_all = os.path.join(self.folder, "open")
        os.mkdir(open_to_all)
        os.chmod(open_to_all, 0o777)
        await self.refused_run("writable", folder=open_to_all)
        stale = os.path.join(self.folder, "stale")
        os.mkdir(stale, 0o700)
        Path(stale, drive.COMMANDS_NAME).write_text("", encoding="utf-8")
        await self.refused_run(drive.COMMANDS_NAME, folder=stale)
        self.assertEqual(os.listdir(stale), [drive.COMMANDS_NAME])

    async def test_send_refuses_without_a_live_driver_and_a_bad_command(self) -> None:
        code, stderr = await self.send('{"command":"close"}')
        self.assertEqual(code, 3)
        self.assertIn(drive.COMMANDS_NAME, stderr)
        child = await self.start()
        await self.ready()
        before = Path(self.commands).read_bytes()
        for raw in ("not-json", "[1]", "1"):
            code, stderr = await self.send(raw)
            self.assertEqual(code, 3, raw)
            self.assertIn("JSON object", stderr)
        self.assertEqual(Path(self.commands).read_bytes(), before)
        self.assertEqual(await self.send('{"command":"close"}'), (0, ""))
        await self.ended(child)
        code, stderr = await self.send('{"command":"close"}')
        self.assertEqual(code, 3)
        self.assertIn("no driver", stderr)

    async def test_wedged_relay_is_killed_by_exact_pid_after_the_declared_wait(self) -> None:
        with tempfile.TemporaryDirectory(prefix="proxy-drive-wedge-") as scripts:
            wedged = Path(scripts, "wedged.py")
            wedged.write_text("import time\ntime.sleep(60)\n", encoding="utf-8")
            out = io.StringIO()
            result: list[int] = []

            def run() -> None:
                # No --owner-pid here: the default is the same claude process a lane app's is.
                result.append(drive.main(
                    ["run", "--folder", self.folder, "--upstream-port", "1",
                     *declared(**{"stop-timeout": 0.3})]))
            with patch.object(drive, "PROXY", wedged), \
                    patch.object(lanes, "owner_pid", return_value=self.owner.pid), \
                    contextlib.redirect_stdout(out):
                thread = threading.Thread(target=run)
                thread.start()
                try:
                    # The file comes after the owner's identity is read, so the owner may end now.
                    async with asyncio.timeout(20):
                        while not os.path.exists(self.commands):
                            await asyncio.sleep(0.02)
                    self.owner.stdin.close()
                    self.owner.wait(timeout=10)
                    deadline = time.monotonic() + 20
                    while thread.is_alive() and time.monotonic() < deadline:
                        await asyncio.sleep(0.05)
                finally:
                    thread.join(timeout=30)
        self.assertEqual(result, [1])
        records = [json.loads(line) for line in out.getvalue().splitlines()]
        self.assertEqual(records[-1]["reason"], "owner_ended")
        self.assertTrue(records[-1]["killed"])
        self.assertIsNone(lanetest.identity(records[0]["child_pid"]))


if __name__ == "__main__":
    unittest.main()
