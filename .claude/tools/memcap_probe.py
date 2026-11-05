"""Finite taskpolicy experiment; a failed allocation is not cap attribution.

Child-inheritance cases refuse before spawn: a killed intermediary cannot reap its
child, and a reported PID does not give this supervisor ownership of that child.
Do not enable those cases without an independently verified ownership mechanism.
"""

import argparse
from enum import IntEnum
import hashlib
import json
import os
from pathlib import Path
import selectors
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import focus  # noqa: E402

MIB = 1024 * 1024
BLOCK = 64 * MIB
MAX_TOUCHED = 640 * MIB
CAP_MIB = 512
TARGETS = {"under": 256 * MIB, "over": MAX_TOUCHED,
           "uncapped-over": MAX_TOUCHED, "control": MIB}
CASES = ("under", "over", "uncapped-over", "fork-child", "exec-child", "control")
DEADLINE = 60.0
CLEANUP_DEADLINE = 5.0
MAX_LINE = 256
MAX_OUTPUT = 8192
TASKPOLICY = "/usr/sbin/taskpolicy"
SAMPLE_INTERVAL = 0.1
MAX_SAMPLES = 602
MAX_TELEMETRY_BYTES = 256 * 1024
MAX_SAMPLE_ERROR = 200


def source_pins():
    pins = {}
    for name in ("memcap_probe.py", "memcap_probe_test.py", "focus.py"):
        data = Path(__file__).resolve().with_name(name).read_bytes()
        header = f"blob {len(data)}\0".encode()
        pins[name] = hashlib.sha1(header + data).hexdigest()
    return pins


class Telemetry:
    """Only observe the owned, unreaped child; these readings are not a true peak."""

    def __init__(self, process):
        self.process = process
        self.samples = []
        self.byte_count = 0
        self.maximum = None
        self.last_sampled_held_bytes = 0
        self.last_monotonic = None
        self.max_gap = None
        self.closed = False
        self.started = {"wall_time_ns": time.time_ns(), "monotonic": time.monotonic()}
        self.ended = None

    def sample(self, phase, *, force=False, held_bytes=None):
        if self.closed or self.process.returncode is not None:
            raise ProtocolError("cannot sample a closed window or reaped child")
        now = time.monotonic()
        if (not force and self.last_monotonic is not None
                and now - self.last_monotonic < SAMPLE_INTERVAL):
            return None
        if len(self.samples) >= MAX_SAMPLES:
            raise ProtocolError("telemetry sample count budget exceeded")
        gap = None if self.last_monotonic is None else now - self.last_monotonic
        row = {"wall_time_ns": time.time_ns(), "monotonic": now, "phase": phase,
               "gap_seconds": gap, "physical_footprint_bytes": None, "error": None,
               "forced": force, "held_bytes": held_bytes,
               "chunk_index": (None if held_bytes is None else
                               (held_bytes + BLOCK - 1) // BLOCK)}
        try:
            if sys.platform != "darwin":
                raise OSError("physical footprint requires macOS proc_pid_rusage")
            used = focus.read_app_footprint(self.process.pid)
            if type(used) is not int or used <= 0:
                raise ValueError("missing or invalid physical footprint")
            row["physical_footprint_bytes"] = used
        except (OSError, ValueError, focus.FocusError) as exc:
            text = str(exc) or type(exc).__name__
            row["error"] = text[:MAX_SAMPLE_ERROR]
            row["error_truncated"] = len(text) > MAX_SAMPLE_ERROR
        row["read_completed_monotonic"] = time.monotonic()
        size = len(json.dumps(row, separators=(",", ":")).encode())
        if self.byte_count + size > MAX_TELEMETRY_BYTES:
            raise ProtocolError("telemetry byte budget exceeded")
        self.samples.append(row)
        self.byte_count += size
        self.last_monotonic = now
        if gap is not None:
            self.max_gap = gap if self.max_gap is None else max(self.max_gap, gap)
        used = row["physical_footprint_bytes"]
        if used is not None:
            self.maximum = used if self.maximum is None else max(self.maximum, used)
            if held_bytes is not None:
                self.last_sampled_held_bytes = held_bytes
        return row

    def close(self):
        if not self.closed:
            self.ended = {"wall_time_ns": time.time_ns(), "monotonic": time.monotonic()}
            self.closed = True
        ended = self.ended
        if ended is None:
            raise ProtocolError("closed telemetry window has no end timestamp")
        tail = (None if self.last_monotonic is None else
                ended["monotonic"] - self.last_monotonic)
        return {"samples": self.samples, "sample_interval_seconds": SAMPLE_INTERVAL,
                "max_samples": MAX_SAMPLES, "max_sample_bytes": MAX_TELEMETRY_BYTES,
                "sample_bytes": self.byte_count, "max_gap_seconds": self.max_gap,
                "unsampled_tail_seconds": tail,
                "last_successfully_sampled_held_bytes": self.last_sampled_held_bytes,
                "last_sampled_checkpoint": {
                    "held_bytes": self.last_sampled_held_bytes,
                    "chunk_index": (self.last_sampled_held_bytes + BLOCK - 1) // BLOCK,
                },
                "next_chunk_scope": "a kill during the next chunk is an unsampled gap, not near-limit proof",
                "max_OBSERVED_physical_footprint_bytes": self.maximum,
                "observation_start": self.started, "observation_end": self.ended,
                "scope": "direct owned child only; not RSS, true peak, or limiter proof"}


class Exit(IntEnum):
    ACCEPTED_CONTROL = 0
    UNATTRIBUTED = 20
    CAP_IGNORED_OR_COMPLETED = 21
    SETUP_ERROR = 22
    TIMEOUT = 23
    MISSING_CLEANUP = 24


class ProtocolError(ValueError):
    pass


def chunks(case):
    """Keep the finite safety bound independent of whether taskpolicy works."""
    target = TARGETS[case]
    return tuple(min(BLOCK, target - offset) for offset in range(0, target, BLOCK))


def emit(event, **fields):
    print(json.dumps({"event": event, **fields}, separators=(",", ":")), flush=True)


class Transcript:
    """Reject malformed, reordered or oversized output instead of guessing progress."""

    def __init__(self, case, pid):
        self.case = case
        self.pid = pid
        self.ready = False
        self.touched = 0
        self.terminal = None
        self.count = 0
        self.awaiting_ack = False
        self.ack_sent_bytes = 0

    def record_ack_sent(self, held_bytes):
        if (not self.awaiting_ack or type(held_bytes) is not int
                or held_bytes != self.touched):
            raise ProtocolError("unexpected ACK count or order")
        self.awaiting_ack = False
        self.ack_sent_bytes = held_bytes

    def accept(self, raw):
        if len(raw) > MAX_LINE:
            raise ProtocolError("event too long")
        try:
            event = json.loads(raw)
        except (ValueError, UnicodeError) as exc:
            raise ProtocolError("invalid event JSON") from exc
        if not isinstance(event, dict) or self.terminal is not None:
            raise ProtocolError("event after terminal or non-object")
        kind = event.get("event")
        expected = {"ready": {"event", "pid", "target"},
                    "progress": {"event", "touched"},
                    "finished": {"event", "touched"},
                    "allocation_error": {"event", "touched"}}
        if not isinstance(kind, str) or kind not in expected or set(event) != expected[kind]:
            raise ProtocolError("unknown event or fields")
        if kind == "ready":
            if (self.ready or type(event["pid"]) is not int or event["pid"] != self.pid
                    or type(event["target"]) is not int
                    or event["target"] != TARGETS[self.case]):
                raise ProtocolError("invalid READY identity or target")
            self.ready = True
        else:
            touched = event["touched"]
            if not self.ready or type(touched) is not int or self.awaiting_ack:
                raise ProtocolError("missing READY, invalid held count, or pending ACK")
            if kind == "progress":
                plan = chunks(self.case)
                if self.count >= len(plan) or touched != self.touched + plan[self.count]:
                    raise ProtocolError("unexpected allocation progress")
                self.count += 1
                self.touched = touched
                self.awaiting_ack = True
            elif touched != self.touched:
                raise ProtocolError("terminal progress mismatch")
            elif kind == "finished" and touched != TARGETS[self.case]:
                raise ProtocolError("premature finish")
            else:
                self.terminal = kind
        return kind


def classify(case, transcript, returncode):
    if returncode < 0:
        return Exit.UNATTRIBUTED
    if not transcript.ready:
        return Exit.SETUP_ERROR
    if returncode == 0 and transcript.terminal == "finished":
        return Exit.CAP_IGNORED_OR_COMPLETED if case == "over" else Exit.ACCEPTED_CONTROL
    if returncode == 0:
        return Exit.SETUP_ERROR
    # Even SIGKILL after READY could have an unrelated cause.
    return Exit.UNATTRIBUTED


def command(case):
    if case not in TARGETS:
        raise ValueError("child cases blocked: safe orphan ownership is not proven")
    worker = [sys.executable, "-I", "-B", str(Path(__file__).resolve()), "--worker", case]
    if case in ("control", "uncapped-over"):
        return worker
    launcher = Path(TASKPOLICY).resolve(strict=True)
    if not launcher.is_file() or not os.access(launcher, os.X_OK):
        raise ValueError(f"taskpolicy launcher is not an executable file: {launcher}")
    return [str(launcher), "-m", str(CAP_MIB), *worker]


def read_command(fd, end):
    line = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(fd, selectors.EVENT_READ)
        while True:
            remaining = end - time.monotonic()
            if remaining <= 0 or not selector.select(remaining):
                raise ProtocolError("supervisor command deadline expired")
            data = os.read(fd, 1)
            if not data:
                raise ProtocolError("supervisor command EOF")
            line.extend(data)
            if len(line) > MAX_LINE:
                raise ProtocolError("supervisor command too long")
            if data == b"\n":
                return bytes(line)


def validate_ack(raw, held_bytes):
    if raw != f"ACK {held_bytes}\n".encode():
        raise ProtocolError("invalid or reordered supervisor ACK")


def worker(case):
    retained = []
    touched = 0
    end = time.monotonic() + DEADLINE
    emit("ready", pid=os.getpid(), target=TARGETS[case])
    try:
        fd = sys.stdin.fileno()
        if read_command(fd, end) != b"GO\n":
            raise ProtocolError("invalid supervisor GO")
        for size in chunks(case):
            if time.monotonic() >= end:
                raise ProtocolError("worker allocation deadline expired")
            block = bytearray(size)
            # Explicit writes defeat lazy zero-page allocation without a second buffer.
            for offset in range(0, size, 4096):
                block[offset] = 165
            block[-1] = 165
            retained.append(block)
            touched += size
            emit("progress", touched=touched)
            validate_ack(read_command(fd, end), touched)
    except MemoryError:
        emit("allocation_error", touched=touched)
        return 1
    except (OSError, ValueError) as exc:
        print(f"worker protocol error: {exc}", file=sys.stderr, flush=True)
        return int(Exit.SETUP_ERROR)
    emit("finished", touched=touched)
    return 0


def acknowledge_held(transcript, telemetry, stdin, end):
    if not transcript.awaiting_ack:
        raise ProtocolError("held observation without pending ACK")
    held = transcript.touched
    row = telemetry.sample("held_before_ack", force=True, held_bytes=held)
    if row is None or row["physical_footprint_bytes"] is None:
        raise ProtocolError("held physical footprint unreadable; ACK refused")
    if time.monotonic() >= end:
        raise ProtocolError("overall deadline expired; ACK refused")
    stdin.write(f"ACK {held}\n".encode())
    stdin.flush()
    transcript.record_ack_sent(held)


def cleanup(process):
    """Only the direct unreaped child handle can authorize a signal here."""
    if process.poll() is None:
        process.kill()
    try:
        process.wait(timeout=CLEANUP_DEADLINE)
    except subprocess.TimeoutExpired:
        return False
    return True


def supervise(case):
    result = {"case": case, "attribution_missing": True, "cap_proven": False,
              "cap_mib": CAP_MIB, "max_touched_bytes": MAX_TOUCHED,
              "pid": None, "popen_pid": None, "ready_pid": None,
              "returncode": None, "signal": None, "cleanup_complete": True,
              "go_sent": False, "baseline_physical_footprint_bytes": None,
              "supervisor_death_safety": "UNRESOLVED",
              "child_inheritance_cases": "HELD: ownership unproven"}
    if case not in TARGETS:
        result.update(exit_code=int(Exit.SETUP_ERROR),
                      error="BLOCKED: intermediary death leaves child wait/cleanup ownership unproven")
        return result
    process = None
    telemetry = None
    transcript = None
    selector = selectors.DefaultSelector()
    code = Exit.SETUP_ERROR
    try:
        result["source_git_blob_pins"] = source_pins()
        if sys.platform != "darwin":
            raise ProtocolError("physical footprint requires macOS proc_pid_rusage; GO refused")
        argv = command(case)
        result["declared_launch"] = {
            "argv": argv,
            "launcher_executable": str(Path(argv[0]).resolve()),
            "worker_interpreter": str(Path(sys.executable).resolve()),
            "identity_scope": "declared paths only; running executable not observed",
        }
        result["launch_before_popen"] = {"wall_time_ns": time.time_ns(),
                                         "monotonic": time.monotonic()}
        process = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, close_fds=True)
        result["launch_after_popen"] = {"wall_time_ns": time.time_ns(),
                                        "monotonic": time.monotonic()}
        result["pid"] = result["popen_pid"] = process.pid
        telemetry = Telemetry(process)
        transcript = Transcript(case, process.pid)
        stdout, stdin = process.stdout, process.stdin
        if stdout is None or stdin is None:
            raise ProtocolError("owned child pipes were not created")
        os.set_blocking(stdout.fileno(), False)
        selector.register(stdout, selectors.EVENT_READ)
        end = time.monotonic() + DEADLINE
        pending = b""
        total = 0
        eof = False
        while not eof:
            remaining = end - time.monotonic()
            if remaining <= 0:
                code = Exit.TIMEOUT
                break
            if result["go_sent"]:
                telemetry.sample("after_go")
            for key, _ in selector.select(min(remaining, SAMPLE_INTERVAL)):
                data = os.read(key.fd, 1024)
                if not data:
                    eof = True
                    break
                total += len(data)
                if total > MAX_OUTPUT:
                    raise ProtocolError("protocol byte budget exceeded")
                pending += data
                while b"\n" in pending:
                    line, pending = pending.split(b"\n", 1)
                    kind = transcript.accept(line)
                    if kind == "ready":
                        result["ready_pid"] = transcript.pid
                        baseline = telemetry.sample("baseline_after_ready_before_go")
                        if baseline is None or baseline["physical_footprint_bytes"] is None:
                            raise ProtocolError("physical footprint baseline unreadable; GO refused")
                        result["baseline_physical_footprint_bytes"] = baseline["physical_footprint_bytes"]
                        if time.monotonic() >= end:
                            raise ProtocolError("overall deadline expired; GO refused")
                        stdin.write(b"GO\n")
                        stdin.flush()
                        result["go_sent"] = True
                        result["go_time"] = {"wall_time_ns": time.time_ns(),
                                             "monotonic": time.monotonic()}
                    elif kind == "progress":
                        acknowledge_held(transcript, telemetry, stdin, end)
                        if transcript.ack_sent_bytes == TARGETS[case]:
                            stdin.close()
                    elif kind in ("finished", "allocation_error"):
                        if not stdin.closed:
                            stdin.close()
                if len(pending) > MAX_LINE:
                    raise ProtocolError("unterminated oversized event")
        if eof:
            if pending:
                raise ProtocolError("partial terminal event")
            remaining = end - time.monotonic()
            if remaining <= 0:
                code = Exit.TIMEOUT
            else:
                try:
                    telemetry.sample("before_wait")
                    result["telemetry"] = telemetry.close()
                    returncode = process.wait(timeout=remaining)
                    code = classify(case, transcript, returncode)
                except subprocess.TimeoutExpired:
                    code = Exit.TIMEOUT
        result.update(ready=transcript.ready, touched_bytes=transcript.touched,
                      terminal_event=transcript.terminal, protocol_bytes=total)
    except (OSError, ValueError) as exc:
        result["error"] = str(exc)
        code = Exit.SETUP_ERROR
    finally:
        selector.close()
        if process is not None and process.stdin is not None and not process.stdin.closed:
            try:
                process.stdin.close()
            except OSError as exc:
                result["stdin_close_error"] = str(exc)
                code = Exit.SETUP_ERROR
        if transcript is not None:
            result.update(ready=transcript.ready, touched_bytes=transcript.touched,
                          terminal_event=transcript.terminal,
                          last_ack_sent_checkpoint={
                              "held_bytes": transcript.ack_sent_bytes,
                              "chunk_index": (transcript.ack_sent_bytes + BLOCK - 1) // BLOCK,
                              "state": "ACK_SENT; child consumption not observed",
                          })
        if telemetry is not None:
            if not telemetry.closed:
                try:
                    telemetry.sample("before_cleanup")
                except (OSError, ValueError) as exc:
                    result["telemetry_error"] = str(exc)
                    code = Exit.SETUP_ERROR
                result["telemetry"] = telemetry.close()
        if process is not None:
            try:
                complete = cleanup(process)
            except OSError as exc:
                complete = False
                result["cleanup_error"] = str(exc)
            result["cleanup_complete"] = complete
            result["returncode"] = process.returncode
            if process.returncode is not None and process.returncode < 0:
                result["signal"] = -process.returncode
            result["cleanup_end"] = {"wall_time_ns": time.time_ns(),
                                     "monotonic": time.monotonic()}
            if not complete:
                code = Exit.MISSING_CLEANUP
            for stream in (process.stdin, process.stdout):
                if stream is not None and not stream.closed:
                    try:
                        stream.close()
                    except OSError as exc:
                        result.setdefault("stream_close_errors", []).append(str(exc))
                        if code != Exit.MISSING_CLEANUP:
                            code = Exit.SETUP_ERROR
    result["exit_code"] = int(code)
    return result


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--case", choices=CASES)
    group.add_argument("--worker", choices=tuple(TARGETS), help=argparse.SUPPRESS)
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(argv)
    if args.worker:
        return worker(args.worker)
    result = supervise(args.case)
    print(json.dumps(result, sort_keys=True), flush=True)
    return result["exit_code"]


if __name__ == "__main__":
    raise SystemExit(main())
