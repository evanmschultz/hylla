"""Real loopback and child-process checks; no app, device or user data is used."""

from __future__ import annotations

import argparse
import asyncio
import contextlib
import io
import json
import socket
import struct
import sys
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import native_open_proxy

PROXY = Path(__file__).with_name("native_open_proxy.py")
PAYLOAD = b"\x00\xffsynthetic-handshake\r\n"


class ProxyTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.peers: set[asyncio.Task[None]] = set()
        self.peer_errors: list[Exception] = []
        self.close_upstream = False
        self.send_then_close = False
        self.server = await asyncio.start_server(self.accept, "127.0.0.1", 0)
        self.children: list[asyncio.subprocess.Process] = []
        self.clients: list[asyncio.StreamWriter] = []
        self.events: list[dict] = []

    def accept(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        task = asyncio.create_task(self.peer(reader, writer))
        self.peers.add(task)
        task.add_done_callback(self.peers.discard)

    async def peer(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            if self.close_upstream:
                return
            if self.send_then_close:
                writer.write(PAYLOAD)
                await writer.drain()
                return
            async with asyncio.timeout(5):
                while data := await reader.read(4096):
                    writer.write(data)
                    await writer.drain()
        except (ConnectionError, TimeoutError):
            # Refusal tests deliberately close transports with unread bytes.
            pass
        except Exception as error:
            self.peer_errors.append(error)
        finally:
            writer.close()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()

    async def asyncTearDown(self) -> None:
        for writer in self.clients:
            writer.close()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()
        for child in self.children:
            if child.stdin is not None:
                child.stdin.close()
            # The child has its own finite lifetime. No signal fallback is permitted.
            async with asyncio.timeout(8):
                await child.communicate()
        self.server.close()
        peers = list(self.peers)
        for task in peers:
            task.cancel()
        await asyncio.gather(*peers, return_exceptions=True)
        await self.server.wait_closed()
        self.assertEqual(self.peer_errors, [])

    async def spawn(self, **overrides: int | float) -> asyncio.subprocess.Process:
        limits = {"listen-port": 0, "max-connections": 4, "chunk-bytes": 64,
                  "max-chunks": 32, "max-bytes": 4096,
                  "lifetime": 4, "io-timeout": 0.5}
        limits.update(overrides)
        argv = [sys.executable, "-B", str(PROXY), "--upstream-port",
                str(self.server.sockets[0].getsockname()[1])]
        for key, value in limits.items():
            argv.extend(["--" + key, str(value)])
        child = await asyncio.create_subprocess_exec(
            *argv, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE)
        self.children.append(child)
        return child

    async def start(self, **overrides: int | float) -> tuple[asyncio.subprocess.Process, int]:
        child = await self.spawn(**overrides)
        event = await self.event(child, "READY")
        return child, event["port"]

    def pipes(self, child: asyncio.subprocess.Process
              ) -> tuple[asyncio.StreamWriter, asyncio.StreamReader]:
        stdin, stdout = child.stdin, child.stdout
        if stdin is None or stdout is None:
            self.fail("child binary stdin/stdout pipes are required")
        return stdin, stdout

    async def terminal(self, child: asyncio.subprocess.Process, port: int,
                       wanted: str, code: int) -> dict:
        terminal = await self.event(child, wanted)
        _, stdout = self.pipes(child)
        async with asyncio.timeout(6):
            remaining = await stdout.read()
            self.assertEqual(await child.wait(), code)
        self.assertEqual(remaining, b"", "records after terminal")
        with self.assertRaises(OSError):
            await asyncio.open_connection("127.0.0.1", port)
        return terminal

    async def event(self, child: asyncio.subprocess.Process, wanted: str) -> dict:
        _, stdout = self.pipes(child)
        async with asyncio.timeout(6):
            while True:
                line = await stdout.readline()
                self.assertTrue(line, f"child EOF before {wanted}")
                event = json.loads(line)
                self.events.append(event)
                if event["event"] == wanted:
                    return event
                self.assertNotEqual(event["event"], "ERROR", event)

    async def command(self, child: asyncio.subprocess.Process, command: dict) -> None:
        stdin, _ = self.pipes(child)
        stdin.write(json.dumps(command).encode() + b"\n")
        await stdin.drain()

    async def connect(self, port: int) -> tuple[asyncio.StreamReader, asyncio.StreamWriter]:
        async with asyncio.timeout(2):
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
        self.clients.append(writer)
        return reader, writer

    async def exchange(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        writer.write(PAYLOAD)
        await writer.drain()
        async with asyncio.timeout(2):
            self.assertEqual(await reader.readexactly(len(PAYLOAD)), PAYLOAD)

    async def test_fixed_listen_port_accepted(self) -> None:
        reservation = socket.socket()
        try:
            reservation.bind(("127.0.0.1", 0))
            requested = reservation.getsockname()[1]
        finally:
            reservation.close()
        child, port = await self.start(**{"listen-port": requested})
        self.assertEqual(port, requested)
        await self.command(child, {"command": "release", "id": 1})
        await self.event(child, "RELEASED")
        reader, writer = await self.connect(requested)
        await self.exchange(reader, writer)
        await self.command(child, {"command": "close"})
        await self.terminal(child, requested, "CLOSED", 0)

    async def test_occupied_listen_port_refused_before_ready(self) -> None:
        occupied = self.server.sockets[0].getsockname()[1]
        child = await self.spawn(**{"listen-port": occupied})
        async with asyncio.timeout(6):
            stdout, stderr = await child.communicate()
        self.assertEqual(child.returncode, 2)
        self.assertEqual(stdout, b"", "occupied port must not emit READY or relocate")
        self.assertEqual(json.loads(stderr)["event"], "ERROR")

    async def test_invalid_listen_ports_refused_before_ready(self) -> None:
        for port in (-1, 65536):
            with self.subTest(port=port):
                child = await self.spawn(**{"listen-port": port})
                async with asyncio.timeout(6):
                    stdout, stderr = await child.communicate()
                self.assertEqual(child.returncode, 2)
                self.assertEqual(stdout, b"")
                self.assertEqual(json.loads(stderr)["event"], "ERROR")

    async def test_immediate_release_accepted_control(self) -> None:
        child, port = await self.start()
        await self.command(child, {"command": "release", "id": 1})
        await self.event(child, "RELEASED")
        reader, writer = await self.connect(port)
        await self.exchange(reader, writer)
        bypass = await self.event(child, "BYPASSED")
        self.assertEqual(bypass["reason"], "released_before_bytes")
        self.assertEqual(bypass["bytecount"], len(PAYLOAD))
        await self.command(child, {"command": "close"})
        await self.terminal(child, port, "CLOSED", 0)
        self.assertFalse(any(e["event"] == "HELD" for e in self.events))

    async def test_hold_release_and_later_connection_not_held(self) -> None:
        child, port = await self.start()
        reader, writer = await self.connect(port)
        writer.write(PAYLOAD)
        await writer.drain()
        held = await self.event(child, "HELD")
        self.assertEqual(held["id"], 1)
        self.assertEqual(held["side"], "upstream")
        self.assertEqual(held["reason"], "awaiting_release")
        self.assertEqual(held["bytecount"], len(PAYLOAD))
        self.assertEqual(held["upstream_eof"], "unknown_while_held")
        with self.assertRaises(TimeoutError):
            async with asyncio.timeout(0.1):
                await reader.read(1)
        later_reader, later_writer = await self.connect(port)
        await self.exchange(later_reader, later_writer)
        await self.command(child, {"command": "release", "id": 1})
        async with asyncio.timeout(2):
            self.assertEqual(await reader.readexactly(len(PAYLOAD)), PAYLOAD)
        await self.exchange(reader, writer)
        await self.command(child, {"command": "close"})
        closed = await self.event(child, "CLOSED")
        self.assertEqual(closed["connections"], 2)
        self.assertEqual(sum(e["event"] == "HELD" for e in self.events), 1)
        self.assertNotIn("synthetic", json.dumps(self.events))

    async def test_realistic_opaque_payload_preserved(self) -> None:
        child, port = await self.start(**{"chunk-bytes": 4096,
                                         "max-chunks": 1024,
                                         "max-bytes": 1048576})
        await self.command(child, {"command": "release", "id": 1})
        await self.event(child, "RELEASED")
        reader, writer = await self.connect(port)
        payload = bytes(range(256)) * 512
        writer.write(payload)
        await writer.drain()
        async with asyncio.timeout(2):
            self.assertEqual(await reader.readexactly(len(payload)), payload)
        await self.command(child, {"command": "close"})
        closed = await self.event(child, "CLOSED")
        self.assertEqual(closed["bytecount"], len(payload) * 2)

    async def test_control_eof_cleans_held_socket_and_listener(self) -> None:
        child, port = await self.start()
        reader, writer = await self.connect(port)
        writer.write(PAYLOAD)
        await writer.drain()
        await self.event(child, "HELD")
        stdin, _ = self.pipes(child)
        stdin.close()
        await self.terminal(child, port, "CLOSED", 0)
        self.assertEqual(await reader.read(), b"")

    async def test_client_eof_drops_hold_without_blocking_later_connection(self) -> None:
        child, port = await self.start()
        _, writer = await self.connect(port)
        writer.write(PAYLOAD)
        await writer.drain()
        await self.event(child, "HELD")
        writer.close()
        await writer.wait_closed()
        reader, later = await self.connect(port)
        await self.exchange(reader, later)
        await self.command(child, {"command": "close"})
        await self.event(child, "CLOSED")

    async def test_stale_reset_does_not_stop_healthy_replacement(self) -> None:
        child, port = await self.start()
        _, stale = await self.connect(port)
        stale.write(PAYLOAD)
        await stale.drain()
        await self.event(child, "HELD")
        reader, healthy = await self.connect(port)
        await self.exchange(reader, healthy)
        sock = stale.get_extra_info("socket")
        self.assertIsNotNone(sock)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        stale.transport.abort()
        ended = await self.event(child, "CONNECTION_END")
        self.assertEqual(ended["id"], 1)
        self.assertEqual(ended["side"], "client")
        self.assertEqual(ended["reason"], "socket_error")
        await self.exchange(reader, healthy)
        await self.command(child, {"command": "close"})
        await self.terminal(child, port, "CLOSED", 0)

    async def test_both_pumps_done_preserve_first_socket_observation(self) -> None:
        for first_side in ("client", "upstream"):
            with self.subTest(first_side=first_side):
                accepted = asyncio.Queue()
                server = await asyncio.start_server(
                    lambda reader, writer: accepted.put_nowait((reader, writer)),
                    "127.0.0.1", 0)
                writers = []
                tasks = []
                try:
                    port = server.sockets[0].getsockname()[1]
                    metadata_reader, client = await self.connect(port)
                    client_reader, client_output = await accepted.get()
                    _, upstream = await self.connect(port)
                    upstream_reader, upstream_output = await accepted.get()
                    writers = [client_output, upstream_output]
                    proxy = native_open_proxy.Proxy(
                        port, native_open_proxy.Limits(4, 64, 32, 4096, 4, 0.5),
                        client_output, listen_port=0)
                    tasks = [asyncio.create_task(proxy.pump(
                        2, client_reader, upstream_output, False)),
                        asyncio.create_task(proxy.pump(
                            2, upstream_reader, client_output, True))]
                    index = 0 if first_side == "client" else 1
                    before = time.monotonic_ns()
                    (client, upstream)[index].write_eof()
                    async with asyncio.timeout(2):
                        first = await tasks[index]
                    between = time.monotonic_ns()
                    (client, upstream)[1 - index].write_eof()
                    async with asyncio.timeout(2):
                        second = await tasks[1 - index]
                    after = time.monotonic_ns()
                    self.assertTrue(all(task.done() for task in tasks))
                    selected = await proxy.first_completion(tasks)
                    self.assertEqual(selected, first)
                    self.assertEqual(selected.side, first_side)
                    self.assertEqual(selected.reason, "eof_observed")
                    self.assertLessEqual(before, first.observed_ns)
                    self.assertLessEqual(first.observed_ns, between)
                    self.assertLessEqual(between, second.observed_ns)
                    self.assertLessEqual(second.observed_ns, after)
                    await proxy.emit("CONNECTION_END", id=2, side=selected.side,
                                     reason=selected.reason,
                                     observed_ns=selected.observed_ns)
                    async with asyncio.timeout(2):
                        event = json.loads(await metadata_reader.readline())
                    self.assertEqual(event["observed_ns"], first.observed_ns)
                    self.assertLessEqual(after, event["emitted_ns"])
                    self.assertEqual(event["side"], first_side)
                finally:
                    for task in tasks:
                        task.cancel()
                    await asyncio.gather(*tasks, return_exceptions=True)
                    for writer in writers:
                        writer.close()
                        await writer.wait_closed()
                    server.close()
                    await server.wait_closed()

    async def test_observation_metadata_is_ordered(self) -> None:
        child, port = await self.start()
        reader, writer = await self.connect(port)
        writer.write(PAYLOAD)
        await writer.drain()
        await self.event(child, "HELD")
        await self.command(child, {"command": "release", "id": 1})
        await self.event(child, "RELEASED")
        async with asyncio.timeout(2):
            self.assertEqual(await reader.readexactly(len(PAYLOAD)), PAYLOAD)
        writer.close()
        await writer.wait_closed()
        ended = await self.event(child, "CONNECTION_END")
        self.assertEqual(ended["side"], "client")
        self.assertEqual(ended["reason"], "eof_observed")
        await self.command(child, {"command": "close"})
        await self.terminal(child, port, "CLOSED", 0)
        observed = [e["observed_ns"] for e in self.events]
        self.assertEqual(observed, sorted(observed))
        connection_events = [e for e in self.events if "id" in e]
        self.assertEqual([e["event"] for e in connection_events],
                         ["ACCEPTED", "CONNECTED", "HELD", "RELEASED", "CONNECTION_END"])
        for event in connection_events:
            self.assertEqual(event["id"], 1)
            self.assertTrue(event["side"])
            self.assertTrue(event["reason"])
        self.assertEqual(sum(e["event"] in ("CLOSED", "ERROR") for e in self.events), 1)
        self.assertEqual(sum(e["event"] == "CONNECTION_END" for e in self.events), 1)
        self.assertLessEqual(ended["observed_ns"], ended["emitted_ns"])

    async def test_byte_and_chunk_refusals(self) -> None:
        for declaration, reason in [({"max-bytes": 1}, "byte_limit"),
                                    ({"max-chunks": 1}, "chunk_limit")]:
            with self.subTest(reason=reason):
                child, port = await self.start(**declaration)
                await self.command(child, {"command": "release", "id": 1})
                _, writer = await self.connect(port)
                writer.write(PAYLOAD)
                await writer.drain()
                error = await self.event(child, "ERROR")
                self.assertEqual(error["reason"], reason)
                self.assertEqual(await child.wait(), 2)

    async def test_upstream_eof_observed_only_after_held_release(self) -> None:
        self.send_then_close = True
        child, port = await self.start()
        reader, _ = await self.connect(port)
        held = await self.event(child, "HELD")
        self.assertEqual(held["upstream_eof"], "unknown_while_held")
        before_release = time.monotonic_ns()
        await self.command(child, {"command": "release", "id": 1})
        async with asyncio.timeout(2):
            self.assertEqual(await reader.readexactly(len(PAYLOAD)), PAYLOAD)
            self.assertEqual(await reader.read(), b"")
        ended = await self.event(child, "CONNECTION_END")
        self.assertEqual(ended["side"], "upstream")
        self.assertEqual(ended["reason"], "eof_observed")
        self.assertLessEqual(before_release, ended["observed_ns"])
        self.assertLessEqual(ended["observed_ns"], ended["emitted_ns"])
        await self.command(child, {"command": "close"})
        await self.terminal(child, port, "CLOSED", 0)
        self.assertEqual(sum(e["event"] == "CONNECTION_END" for e in self.events), 1)

    async def test_upstream_eof_closes_client(self) -> None:
        self.close_upstream = True
        child, port = await self.start()
        reader, _ = await self.connect(port)
        async with asyncio.timeout(2):
            self.assertEqual(await reader.read(), b"")
        await self.command(child, {"command": "close"})
        await self.event(child, "CLOSED")
        self.assertEqual(await child.wait(), 0)

    async def test_missing_binary_stdio_refused_before_listening(self) -> None:
        args = argparse.Namespace(max_connections=4, chunk_bytes=64, max_chunks=32,
                                  max_bytes=4096, lifetime=4, io_timeout=0.5,
                                  upstream_port=1, listen_port=0)
        for name in ("stdin", "stdout"):
            with self.subTest(pipe=name), patch.object(sys, name, io.StringIO()):
                with self.assertRaisesRegex(native_open_proxy.ProxyError,
                                            "missing_binary_stdio"):
                    await native_open_proxy.main(args)

    async def test_invalid_limit_refused_before_listening(self) -> None:
        child = await asyncio.create_subprocess_exec(
            sys.executable, "-B", str(PROXY), "--upstream-port", "1",
            "--listen-port", "0", "--max-connections", "0", "--chunk-bytes", "64",
            "--max-chunks", "32", "--max-bytes", "4096",
            "--lifetime", "1", "--io-timeout", "0.5",
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE)
        self.children.append(child)
        async with asyncio.timeout(2):
            stdout, stderr = await child.communicate()
        self.assertEqual(child.returncode, 2)
        self.assertEqual(stdout, b"")
        self.assertEqual(json.loads(stderr)["event"], "ERROR")

    async def test_connection_refusal(self) -> None:
        child, port = await self.start(**{"max-connections": 1})
        await self.connect(port)
        await self.event(child, "CONNECTED")
        await self.connect(port)
        error = await self.event(child, "ERROR")
        self.assertEqual(error["reason"], "connection_limit")
        self.assertEqual(error["connections"], 2)
        self.assertEqual(await child.wait(), 2)

    async def test_lifetime_cleans_held_socket(self) -> None:
        child, port = await self.start(lifetime=0.8)
        reader, writer = await self.connect(port)
        writer.write(PAYLOAD)
        await writer.drain()
        await self.event(child, "HELD")
        error = await self.terminal(child, port, "ERROR", 2)
        self.assertEqual(error["reason"], "lifetime_limit")
        self.assertEqual(await reader.read(), b"")

    async def test_malformed_and_oversized_control_refused(self) -> None:
        for raw in (b"not-json\n", b"x" * 512 + b"\n",
                    b'{"command":"release","id":true}\n'):
            with self.subTest(size=len(raw)):
                child, _ = await self.start()
                stdin, _ = self.pipes(child)
                stdin.write(raw)
                await stdin.drain()
                error = await self.event(child, "ERROR")
                self.assertEqual(error["reason"], "invalid_control")
                self.assertEqual(await child.wait(), 2)


if __name__ == "__main__":
    unittest.main()
