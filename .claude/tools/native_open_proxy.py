"""Test-owned opaque loopback relay. It never decodes or records relayed bytes.

stdin is an owned JSON-lines control pipe; stdout contains metadata only.
Release: {"command":"release","id":1}. Stop: {"command":"close"}.
Stall: {"command":"stall","id":N}. Resume: {"command":"resume","id":N}.
Only the first accepted connection's first upstream chunk waits for release.
A stall stops relaying from the client side of one live connection, so its reader and then the
kernel buffers fill and the client's writes block. The upstream-to-client direction keeps flowing.
Refused with CONTROL_REFUSED, relay up: an id never accepted, an ended id, or a stall or resume
that changes nothing.
All limits are required declarations. EOF on either socket closes that connection;
control EOF closes the entire relay. No app, device or daemon lifecycle is owned here.
Times are monotonic relay observations, not wire times. Upstream EOF timing is
unknown while held because the upstream pump does not read until release. Client EOF
timing is unknown while stalled for the same reason.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import math
import sys
import time
from dataclasses import dataclass


class ProxyError(Exception):
    """A bounded test instrument refused to continue."""


@dataclass(frozen=True)
class Limits:
    connections: int
    chunk_bytes: int
    chunks: int
    total_bytes: int
    lifetime: float
    io_timeout: float

    def validate(self) -> None:
        for value in (self.connections, self.chunk_bytes, self.chunks, self.total_bytes):
            if type(value) is not int or value <= 0:
                raise ProxyError("invalid_limit")
        for value in (self.lifetime, self.io_timeout):
            if not math.isfinite(value) or value <= 0:
                raise ProxyError("invalid_limit")


@dataclass(frozen=True)
class Completion:
    side: str
    reason: str
    observed_ns: int


class Proxy:
    def __init__(self, port: int, limits: Limits, output: asyncio.StreamWriter,
                 *, listen_port: int):
        limits.validate()
        if not 1 <= port <= 65535:
            raise ProxyError("invalid_upstream_port")
        if type(listen_port) is not int or not 0 <= listen_port <= 65535:
            raise ProxyError("invalid_listen_port")
        self.listen_port = listen_port
        self.port, self.limits, self.output = port, limits, output
        self.stop = asyncio.Event()
        self.release = asyncio.Event()
        self.accepted = self.chunks = self.byte_count = 0
        self.failure: str | None = None
        self.tasks: set[asyncio.Task[None]] = set()
        self.writers: set[asyncio.StreamWriter] = set()
        # Live connections by id; an event that is clear means that connection is stalled.
        self.flowing: dict[int, asyncio.Event] = {}

    async def emit(self, event: str, **fields: int | str) -> None:
        try:
            emitted_ns = time.monotonic_ns()
            self.output.write((json.dumps({"event": event,
                                          "observed_ns": emitted_ns,
                                          **fields,
                                          "emitted_ns": emitted_ns}) + "\n").encode())
            async with asyncio.timeout(self.limits.io_timeout):
                await self.output.drain()
        except (OSError, TimeoutError):
            self.fail("observer_error")
            raise ProxyError("observer_error")

    def fail(self, reason: str) -> None:
        if self.failure is None:
            self.failure = reason
        self.stop.set()

    def accept(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        self.writers.add(writer)
        self.accepted += 1
        if self.stop.is_set() or self.accepted > self.limits.connections:
            writer.close()
            self.fail("connection_limit")
            return
        self.flowing[self.accepted] = asyncio.Event()
        self.flowing[self.accepted].set()
        task = asyncio.create_task(self.connection(self.accepted, reader, writer))
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)

    async def pump(self, ident: int, reader: asyncio.StreamReader,
                   writer: asyncio.StreamWriter, upstream: bool) -> Completion:
        first = True
        side = "upstream" if upstream else "client"
        flowing = None if upstream else self.flowing.get(ident)
        try:
            while True:
                data = await reader.read(self.limits.chunk_bytes)
                if flowing is not None:
                    # After the read, so a read already waiting when the stall came stops too.
                    await flowing.wait()
                if not data:
                    return Completion(side, "eof_observed", time.monotonic_ns())
                self.chunks += 1
                self.byte_count += len(data)
                if self.chunks > self.limits.chunks:
                    raise ProxyError("chunk_limit")
                if self.byte_count > self.limits.total_bytes:
                    raise ProxyError("byte_limit")
                if upstream and ident == 1 and first:
                    if self.release.is_set():
                        await self.emit("BYPASSED", id=ident, side=side,
                                        reason="released_before_bytes", bytecount=len(data))
                    else:
                        # No read occurs during the hold, so remote EOF time is unknown.
                        await self.emit("HELD", id=ident, side=side,
                                        reason="awaiting_release", bytecount=len(data),
                                        upstream_eof="unknown_while_held")
                        await self.release.wait()
                first = False
                writer.write(data)
                await writer.drain()
        except OSError:
            return Completion(side, "socket_error", time.monotonic_ns())
        except ProxyError as error:
            observed_ns = time.monotonic_ns()
            self.fail(str(error))
            return Completion("relay", str(error), observed_ns)

    async def first_completion(self, pumps: list[asyncio.Task[Completion]]) -> Completion:
        done, _ = await asyncio.wait(pumps, return_when=asyncio.FIRST_COMPLETED)
        return min((task.result() for task in done), key=lambda end: end.observed_ns)

    async def close_writer(self, writer: asyncio.StreamWriter) -> None:
        writer.close()
        try:
            async with asyncio.timeout(self.limits.io_timeout):
                await writer.wait_closed()
        except (OSError, TimeoutError):
            # An owned transport must not extend the declared cleanup bound.
            writer.transport.abort()
        finally:
            self.writers.discard(writer)

    async def connection(self, ident: int, reader: asyncio.StreamReader,
                         writer: asyncio.StreamWriter) -> None:
        pumps: list[asyncio.Task[Completion]] = []
        remote: asyncio.StreamWriter | None = None
        side, reason = "relay", "relay_stopped"
        completion: Completion | None = None
        try:
            await self.emit("ACCEPTED", id=ident, side="client", reason="accepted")
            side = "upstream"
            async with asyncio.timeout(self.limits.io_timeout):
                source, remote = await asyncio.open_connection(
                    "127.0.0.1", self.port, limit=self.limits.chunk_bytes)
            self.writers.add(remote)
            await self.emit("CONNECTED", id=ident, side="upstream", reason="connected")
            pumps = [asyncio.create_task(self.pump(ident, reader, remote, False)),
                     asyncio.create_task(self.pump(ident, source, writer, True))]
            completion = await self.first_completion(pumps)
        except ProxyError as error:
            side, reason = "relay", str(error)
            self.fail(reason)
        except (OSError, TimeoutError):
            side, reason = "upstream", "connect_error"
        except asyncio.CancelledError:
            side, reason = "relay", "relay_stopped"
            raise
        finally:
            self.flowing.pop(ident, None)
            terminal = completion or Completion(side, reason, time.monotonic_ns())
            for task in pumps:
                task.cancel()
            await asyncio.gather(*pumps, return_exceptions=True)
            observations = [task.result() for task in pumps
                            if not task.cancelled() and task.exception() is None]
            terminal = min([terminal, *observations], key=lambda end: end.observed_ns)
            owned = [writer] if remote is None else [writer, remote]
            await asyncio.gather(*(self.close_writer(w) for w in owned))
            try:
                await self.emit("CONNECTION_END", id=ident, side=terminal.side,
                                reason=terminal.reason, observed_ns=terminal.observed_ns)
            except ProxyError:
                # emit records observer failure; cleanup must still finish.
                pass

    async def set_stall(self, command: str, ident: int) -> None:
        flowing = self.flowing.get(ident)
        if flowing is None:
            refusal = "ended_id" if 1 <= ident <= self.accepted else "unknown_id"
        elif command == "stall" and flowing.is_set():
            flowing.clear()
            await self.emit("STALLED", id=ident, side="client", reason="stall_command")
            return
        elif command == "resume" and not flowing.is_set():
            flowing.set()
            await self.emit("RESUMED", id=ident, side="client", reason="resume_command")
            return
        else:
            refusal = "already_stalled" if command == "stall" else "not_stalled"
        await self.emit("CONTROL_REFUSED", id=ident, side="control", command=command,
                        reason=refusal)

    async def control(self, reader: asyncio.StreamReader) -> None:
        try:
            while line := await reader.readline():
                command = json.loads(line)
                if command == {"command": "close"}:
                    self.stop.set()
                    return
                if (type(command) is dict and set(command) == {"command", "id"}
                        and command["command"] == "release"
                        and type(command["id"]) is int and command["id"] == 1
                        and not self.release.is_set()):
                    self.release.set()
                    await self.emit("RELEASED", id=1, side="control",
                                    reason="release_command")
                elif (type(command) is dict and set(command) == {"command", "id"}
                        and command["command"] in ("stall", "resume")
                        and type(command["id"]) is int):
                    await self.set_stall(command["command"], command["id"])
                else:
                    raise ProxyError("invalid_control")
            self.stop.set()
        except (ValueError, ProxyError):
            self.fail("invalid_control")
        except (OSError, TimeoutError):
            self.fail("control_error")

    async def run(self, control: asyncio.StreamReader) -> int:
        server = await asyncio.start_server(self.accept, "127.0.0.1", self.listen_port,
                                            limit=self.limits.chunk_bytes,
                                            backlog=self.limits.connections)
        actual_port = server.sockets[0].getsockname()[1]
        if self.listen_port and actual_port != self.listen_port:
            server.close()
            await server.wait_closed()
            raise ProxyError("listen_port_mismatch")
        control_task = asyncio.create_task(self.control(control))
        try:
            async with asyncio.timeout(self.limits.lifetime):
                await self.emit("READY", port=actual_port)
                await self.stop.wait()
        except TimeoutError:
            self.fail("lifetime_limit")
        except ProxyError as error:
            self.fail(str(error))
        finally:
            # Python waits for accepted transports as well as the listening socket.
            server.close()
            control_task.cancel()
            tasks = list(self.tasks)
            for task in tasks:
                task.cancel()
            await asyncio.gather(control_task, *tasks, return_exceptions=True)
            await asyncio.gather(*(self.close_writer(w) for w in list(self.writers)))
            try:
                async with asyncio.timeout(self.limits.io_timeout):
                    await server.wait_closed()
            except TimeoutError:
                server.abort_clients()
                self.fail("listener_cleanup_timeout")
        try:
            await self.emit("ERROR" if self.failure else "CLOSED",
                            reason=self.failure or "control_closed",
                            connections=self.accepted, chunks=self.chunks,
                            bytecount=self.byte_count)
        except ProxyError:
            # A broken observer cannot receive a second terminal record.
            pass
        return 2 if self.failure else 0


async def main(args: argparse.Namespace) -> int:
    limits = Limits(args.max_connections, args.chunk_bytes, args.max_chunks,
                    args.max_bytes, args.lifetime, args.io_timeout)
    limits.validate()
    stdin = getattr(sys.stdin, "buffer", None)
    stdout = getattr(sys.stdout, "buffer", None)
    if stdin is None or stdout is None:
        raise ProxyError("missing_binary_stdio")
    loop = asyncio.get_running_loop()
    control = asyncio.StreamReader(limit=256)
    transport, _ = await loop.connect_read_pipe(
        lambda: asyncio.StreamReaderProtocol(control), stdin)
    try:
        output_transport, protocol = await loop.connect_write_pipe(
            asyncio.streams.FlowControlMixin, stdout)
    except BaseException:
        transport.close()
        raise
    output = asyncio.StreamWriter(output_transport, protocol, None, loop)
    try:
        return await Proxy(args.upstream_port, limits, output,
                           listen_port=args.listen_port).run(control)
    finally:
        transport.close()
        output_transport.close()


def cli() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--upstream-port", type=int, required=True)
    parser.add_argument("--listen-port", type=int, required=True)
    for flag in ("max-connections", "chunk-bytes", "max-chunks", "max-bytes"):
        parser.add_argument("--" + flag, type=int, required=True)
    parser.add_argument("--lifetime", type=float, required=True)
    parser.add_argument("--io-timeout", type=float, required=True)
    args = parser.parse_args()
    try:
        return asyncio.run(main(args))
    except (ProxyError, OSError, TimeoutError):
        # Exception text can include transport details; only typed metadata leaves here.
        print(json.dumps({"event": "ERROR", "reason": "setup_or_output_error",
                          "observed_ns": time.monotonic_ns()}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(cli())
