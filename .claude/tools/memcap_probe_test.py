"""Author-only tests. The real taskpolicy tier remains a separate owned experiment.

The real controls allocate 1 MiB each, sequentially, with no limiter claim.
Process-boundary stubs cover cleanup failures without signaling a live process.
"""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest import mock

import memcap_probe as probe


def event(kind, **fields):
    return json.dumps({"event": kind, **fields}).encode()


def ready(case="under", pid=123):
    transcript = probe.Transcript(case, pid)
    transcript.accept(event("ready", pid=pid, target=probe.TARGETS[case]))
    return transcript


def finished(case):
    transcript = ready(case)
    touched = 0
    for size in probe.chunks(case):
        touched += size
        transcript.accept(event("progress", touched=touched))
        transcript.record_ack_sent(touched)
    transcript.accept(event("finished", touched=touched))
    return transcript


class Bounds(unittest.TestCase):
    def test_finite_global_bound_independent_of_limiter(self):
        self.assertEqual(probe.MAX_TOUCHED, 640 * 1024 * 1024)
        self.assertEqual(probe.BLOCK, 64 * 1024 * 1024)
        self.assertEqual(probe.CAP_MIB, 512)
        self.assertEqual(sum(probe.chunks("under")), 256 * probe.MIB)
        self.assertEqual(len(probe.chunks("over")), 10)
        self.assertEqual(probe.chunks("uncapped-over"), probe.chunks("over"))
        for case, target in probe.TARGETS.items():
            with self.subTest(case=case):
                sizes = probe.chunks(case)
                self.assertEqual(sum(sizes), target)
                self.assertLessEqual(target, probe.MAX_TOUCHED)
                self.assertTrue(all(0 < size <= probe.BLOCK for size in sizes))
        self.assertLessEqual(probe.TARGETS["control"], probe.MIB)
        self.assertEqual(probe.DEADLINE, 60.0)
        self.assertEqual(probe.CLEANUP_DEADLINE, 5.0)

    def test_no_arbitrary_command_or_allocation_arguments(self):
        for argv in ([], ["--case", "no"], ["--case", "under", "echo"],
                     ["--case", "over", "--bytes", "2000000000"],
                     ["--case", "under", "--worker", "over"],
                     ["--worker", "fork-child"]):
            with self.subTest(argv=argv), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    probe.parse_args(argv)
        self.assertEqual(probe.parse_args(["--case", "over"]).case, "over")

    def test_fixed_external_boundary_and_uncapped_supervisor(self):
        argv = probe.command("over")
        self.assertEqual(argv[:3], ["/usr/sbin/taskpolicy", "-m", "512"])
        self.assertEqual(argv[3:6], [sys.executable, "-I", "-B"])
        self.assertEqual(argv[-2:], ["--worker", "over"])
        source_file = probe.__file__
        assert source_file is not None
        self.assertEqual(Path(argv[6]), Path(source_file).resolve())
        self.assertEqual(probe.command("control")[0], sys.executable)
        matching = probe.command("uncapped-over")
        self.assertEqual(matching[0], sys.executable)
        self.assertEqual(matching[1:4], argv[4:7])
        self.assertEqual(matching[-2:], ["--worker", "uncapped-over"])
        self.assertEqual(probe.classify("uncapped-over", finished("uncapped-over"), 0),
                         probe.Exit.ACCEPTED_CONTROL)

    def test_real_taskpolicy_availability_without_spawning(self):
        launcher = Path(probe.TASKPOLICY).resolve(strict=True)
        self.assertTrue(launcher.is_file())
        self.assertTrue(probe.os.access(launcher, probe.os.X_OK))
        self.assertEqual(probe.command("under")[0], str(launcher))

    def test_missing_or_nonexecutable_launcher_refuses_before_spawn(self):
        for failure in ("missing", "not_file", "not_executable"):
            with self.subTest(failure=failure), \
                    mock.patch.object(subprocess, "Popen") as spawn, \
                    mock.patch.object(probe.Path, "resolve") as resolve, \
                    mock.patch.object(probe.os, "access", return_value=False):
                launcher = mock.Mock()
                launcher.is_file.return_value = failure != "not_file"
                if failure == "missing":
                    resolve.side_effect = FileNotFoundError("missing taskpolicy")
                else:
                    resolve.return_value = launcher
                with self.assertRaises((OSError, ValueError)):
                    probe.command("under")
                spawn.assert_not_called()

    def test_missing_launcher_supervisor_reports_setup_without_spawn(self):
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(probe, "TASKPOLICY", "/missing/taskpolicy"), \
                mock.patch.object(subprocess, "Popen") as spawn:
            result = probe.supervise("under")
        spawn.assert_not_called()
        self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
        self.assertFalse(result["go_sent"])
        self.assertIsNone(result["popen_pid"])
        self.assertTrue(result["attribution_missing"])

    def test_uncapped_cases_do_not_require_taskpolicy(self):
        with mock.patch.object(probe, "TASKPOLICY", "/missing/taskpolicy"):
            self.assertEqual(probe.command("control")[0], sys.executable)
            self.assertEqual(probe.command("uncapped-over")[0], sys.executable)

    def test_unproven_child_ownership_refuses_before_any_spawn(self):
        with mock.patch.object(subprocess, "Popen") as spawn:
            for case in ("fork-child", "exec-child"):
                result = probe.supervise(case)
                self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
                self.assertIn("BLOCKED", result["error"])
                self.assertTrue(result["attribution_missing"])
                self.assertFalse(result["cap_proven"])
                with self.assertRaises(ValueError):
                    probe.command(case)
            spawn.assert_not_called()


class Protocol(unittest.TestCase):
    def test_complete_protocol_and_small_control(self):
        for case in probe.TARGETS:
            transcript = finished(case)
            self.assertEqual(transcript.touched, probe.TARGETS[case])
            self.assertEqual(transcript.terminal, "finished")

    def test_bad_events_fail_closed(self):
        invalid = (b"{", b"[]", b"x" * (probe.MAX_LINE + 1),
                   event("spawned", pid=123), event("ready", pid=999, target=256 * probe.MIB),
                   event("ready", pid=True, target=256 * probe.MIB),
                   event("ready", pid=123, target=1),
                   event("ready", pid=123, target=256 * probe.MIB, extra=1),
                   event("progress", touched=probe.BLOCK))
        for raw in invalid:
            with self.subTest(raw=raw[:100]), self.assertRaises(probe.ProtocolError):
                probe.Transcript("under", 123).accept(raw)

    def test_progress_cannot_skip_repeat_or_finish_early(self):
        for raw in (event("progress", touched=2 * probe.BLOCK),
                    event("progress", touched=True), event("finished", touched=0),
                    event("allocation_error", touched=probe.BLOCK),
                    event("ready", pid=123, target=256 * probe.MIB)):
            with self.subTest(raw=raw), self.assertRaises(probe.ProtocolError):
                ready().accept(raw)
        transcript = finished("control")
        with self.assertRaises(probe.ProtocolError):
            transcript.accept(event("finished", touched=probe.MIB))

    def test_missing_attribution_never_accepts_sigkill_or_allocation_error(self):
        transcript = ready("over")
        self.assertEqual(probe.classify("over", transcript, -9), probe.Exit.UNATTRIBUTED)
        transcript.accept(event("allocation_error", touched=0))
        self.assertEqual(probe.classify("over", transcript, 1), probe.Exit.UNATTRIBUTED)
        self.assertEqual(probe.classify("over", finished("over"), 0),
                         probe.Exit.CAP_IGNORED_OR_COMPLETED)
        self.assertEqual(probe.classify("under", finished("under"), 0),
                         probe.Exit.ACCEPTED_CONTROL)
        self.assertEqual(probe.classify("under", ready(), 0), probe.Exit.SETUP_ERROR)
        self.assertEqual(probe.classify("over", probe.Transcript("over", 123), -9),
                         probe.Exit.UNATTRIBUTED)

    def test_held_ack_order_and_duplicate_counts(self):
        transcript = ready()
        with self.assertRaises(probe.ProtocolError):
            transcript.record_ack_sent(probe.BLOCK)
        transcript.accept(event("progress", touched=probe.BLOCK))
        for raw in (event("progress", touched=probe.BLOCK),
                    event("progress", touched=2 * probe.BLOCK),
                    event("allocation_error", touched=probe.BLOCK),
                    event("finished", touched=probe.BLOCK)):
            with self.subTest(raw=raw), self.assertRaises(probe.ProtocolError):
                transcript.accept(raw)
        for count in (0, True, 2 * probe.BLOCK):
            with self.subTest(count=count), self.assertRaises(probe.ProtocolError):
                transcript.record_ack_sent(count)
        transcript.record_ack_sent(probe.BLOCK)
        with self.assertRaises(probe.ProtocolError):
            transcript.record_ack_sent(probe.BLOCK)
        with self.assertRaises(probe.ProtocolError):
            transcript.accept(event("progress", touched=probe.BLOCK))
        transcript.accept(event("progress", touched=2 * probe.BLOCK))

    def test_worker_ack_requires_exact_count_and_syntax(self):
        probe.validate_ack(b"ACK 67108864\n", probe.BLOCK)
        for raw in (b"ACK 0\n", b"ACK 134217728\n", b"ACK True\n",
                    b"ACK 067108864\n", b"GO\n", b"", b"ACK 67108864"):
            with self.subTest(raw=raw), self.assertRaises(probe.ProtocolError):
                probe.validate_ack(raw, probe.BLOCK)

    def test_command_wait_is_bounded_and_eof_or_errors_fail_loud(self):
        selector = mock.MagicMock()
        selector.__enter__.return_value = selector
        selector.select.return_value = [(object(), 1)]
        with mock.patch.object(probe.selectors, "DefaultSelector", return_value=selector), \
                mock.patch.object(probe.time, "monotonic", return_value=1):
            for outcome in (b"", OSError("read failed")):
                with self.subTest(outcome=outcome), \
                        mock.patch.object(probe.os, "read") as read:
                    if isinstance(outcome, Exception):
                        read.side_effect = outcome
                    else:
                        read.return_value = outcome
                    with self.assertRaises((probe.ProtocolError, OSError)):
                        probe.read_command(7, 2)
            with mock.patch.object(probe.os, "read", side_effect=[b"G", b"O", b"\n"]):
                self.assertEqual(probe.read_command(7, 2), b"GO\n")
            selector.select.return_value = []
            with mock.patch.object(probe.os, "read") as read:
                with self.assertRaisesRegex(probe.ProtocolError, "deadline"):
                    probe.read_command(7, 2)
                read.assert_not_called()
            selector.select.assert_called_with(1)
            selector.select.reset_mock()
            with self.assertRaisesRegex(probe.ProtocolError, "deadline"):
                probe.read_command(7, 1)
            selector.select.assert_not_called()

    def test_non_string_event_kind_is_a_protocol_error(self):
        for kind in ([], {}, None, 1):
            with self.subTest(kind=kind), self.assertRaises(probe.ProtocolError):
                ready().accept(event(kind))


class Telemetry(unittest.TestCase):
    def child(self):
        child = mock.Mock(spec=subprocess.Popen)
        child.pid = 123
        child.returncode = None
        return child

    def test_maximum_unreadable_and_observed_gaps(self):
        child = self.child()
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(probe.time, "monotonic", side_effect=[0, 1, 1.01, 1.3, 1.31,
                                                                       1.8, 1.81, 2]), \
                mock.patch.object(probe.focus, "read_app_footprint",
                                  side_effect=[100, OSError("gone"), 80]) as reader:
            telemetry = probe.Telemetry(child)
            first = telemetry.sample("baseline")
            missing = telemetry.sample("after_go")
            telemetry.sample("after_go")
            result = telemetry.close()
        self.assertEqual(first["physical_footprint_bytes"], 100)
        self.assertIsNone(missing["physical_footprint_bytes"])
        self.assertEqual(missing["error"], "gone")
        self.assertEqual(result["max_OBSERVED_physical_footprint_bytes"], 100)
        self.assertAlmostEqual(result["max_gap_seconds"], .5)
        self.assertAlmostEqual(result["unsampled_tail_seconds"], .2)
        self.assertTrue(all(row["wall_time_ns"] > 0 for row in result["samples"]))
        self.assertEqual(reader.call_args_list, [mock.call(123)] * 3)
        child.poll.assert_not_called()
        child.wait.assert_not_called()
        with self.assertRaises(probe.ProtocolError):
            telemetry.sample("closed")

    def test_interval_count_and_byte_budgets(self):
        child = self.child()
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(probe.time, "monotonic", return_value=1), \
                mock.patch.object(probe.focus, "read_app_footprint", return_value=42) as reader:
            telemetry = probe.Telemetry(child)
            telemetry.sample("baseline")
            self.assertIsNone(telemetry.sample("too_soon"))
            reader.assert_called_once_with(123)
            with mock.patch.object(probe.time, "monotonic", return_value=2), \
                    mock.patch.object(probe, "MAX_SAMPLES", 1):
                with self.assertRaisesRegex(probe.ProtocolError, "count budget"):
                    telemetry.sample("count")
            with mock.patch.object(probe.time, "monotonic", return_value=2), \
                    mock.patch.object(probe, "MAX_TELEMETRY_BYTES", 1):
                with self.assertRaisesRegex(probe.ProtocolError, "byte budget"):
                    telemetry.sample("bytes")
            self.assertEqual(len(telemetry.samples), 1)

    def test_forced_held_samples_share_budgets_and_preserve_last_success(self):
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(probe.time, "monotonic", return_value=1), \
                mock.patch.object(probe.focus, "read_app_footprint",
                                  side_effect=[42, 43, None, 44]) as reader:
            telemetry = probe.Telemetry(self.child())
            telemetry.sample("baseline")
            row = telemetry.sample("held_before_ack", force=True, held_bytes=probe.BLOCK)
            self.assertTrue(row["forced"])
            self.assertEqual(row["held_bytes"], probe.BLOCK)
            missing = telemetry.sample("held_before_ack", force=True, held_bytes=2 * probe.BLOCK)
            self.assertIsNone(missing["physical_footprint_bytes"])
            self.assertEqual(telemetry.last_sampled_held_bytes, probe.BLOCK)
            with mock.patch.object(probe, "MAX_SAMPLES", 3):
                with self.assertRaisesRegex(probe.ProtocolError, "count budget"):
                    telemetry.sample("held_before_ack", force=True, held_bytes=2 * probe.BLOCK)
            self.assertEqual(reader.call_count, 3)
            with mock.patch.object(probe, "MAX_TELEMETRY_BYTES", telemetry.byte_count):
                with self.assertRaisesRegex(probe.ProtocolError, "byte budget"):
                    telemetry.sample("held_before_ack", force=True, held_bytes=2 * probe.BLOCK)
            self.assertEqual(len(telemetry.samples), 3)
            self.assertEqual(telemetry.close()["last_successfully_sampled_held_bytes"], probe.BLOCK)

    def test_invalid_readings_are_not_zero_and_errors_are_bounded(self):
        for value in (None, 0, -1, True, "12", OSError("x" * 1000)):
            with self.subTest(value=value), \
                    mock.patch.object(probe.sys, "platform", "darwin"):
                with mock.patch.object(probe.focus, "read_app_footprint") as reader:
                    if isinstance(value, Exception):
                        reader.side_effect = value
                    else:
                        reader.return_value = value
                    telemetry = probe.Telemetry(self.child())
                    row = telemetry.sample("baseline")
                self.assertIsNone(row["physical_footprint_bytes"])
                self.assertTrue(row["error"])
                self.assertLessEqual(len(row["error"]), probe.MAX_SAMPLE_ERROR)
                self.assertIsNone(telemetry.close()["max_OBSERVED_physical_footprint_bytes"])

    def test_reaped_child_and_unsupported_platform(self):
        child = self.child()
        child.returncode = 0
        with mock.patch.object(probe.focus, "read_app_footprint") as reader:
            with self.assertRaisesRegex(probe.ProtocolError, "reaped"):
                probe.Telemetry(child).sample("bad")
            reader.assert_not_called()
        with mock.patch.object(probe.sys, "platform", "linux"), \
                mock.patch.object(subprocess, "Popen") as spawn:
            result = probe.supervise("control")
        spawn.assert_not_called()
        self.assertFalse(result["go_sent"])
        self.assertIn("requires macOS", result["error"])


class ExternalBoundary(unittest.TestCase):
    def run_owned_boundary(self, footprint, *, held_footprint: object = 12345, pipe_failure=False):
        child = mock.Mock(spec=subprocess.Popen)
        child.pid = 123
        child.returncode = None
        child.stdin = mock.Mock()
        child.stdout = mock.Mock()
        child.stdin.closed = child.stdout.closed = False
        child.stdout.fileno.return_value = 7
        order = []

        def read_footprint(pid):
            self.assertEqual(pid, child.pid)
            child.poll.assert_not_called()
            child.wait.assert_not_called()
            value = held_footprint if "GO" in order else footprint
            order.append("sample")
            if isinstance(value, Exception):
                raise value
            return value

        def write(data):
            if data == b"GO\n":
                self.assertEqual(order, ["sample"])
                order.append("GO")
                self.assertFalse(child.stdin.closed)
            else:
                self.assertEqual(data, f"ACK {probe.MIB}\n".encode())
                self.assertEqual(order, ["sample", "GO", "sample"])
                self.assertFalse(child.stdin.closed)
                order.append("ACK")

        def wait(timeout):
            order.append("wait")
            child.returncode = 0
            return 0

        child.stdin.write.side_effect = write
        if pipe_failure:
            child.stdin.flush.side_effect = BrokenPipeError("flush failed")
            child.stdin.close.side_effect = BrokenPipeError("close failed")
        child.wait.side_effect = wait
        child.poll.side_effect = lambda: order.append("poll") or child.returncode
        selector = mock.Mock()
        selector.select.return_value = [(mock.Mock(fd=7), 1)]
        output = (event("ready", pid=123, target=probe.MIB) + b"\n" +
                  event("progress", touched=probe.MIB) + b"\n" +
                  event("finished", touched=probe.MIB) + b"\n")
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(subprocess, "Popen", return_value=child), \
                mock.patch.object(probe.selectors, "DefaultSelector", return_value=selector), \
                mock.patch.object(probe.os, "set_blocking"), \
                mock.patch.object(probe.os, "read", side_effect=[output, b""]), \
                mock.patch.object(probe.time, "monotonic", return_value=1), \
                mock.patch.object(probe.focus, "read_app_footprint", side_effect=read_footprint):
            result = probe.supervise("control")
        return child, order, result

    def test_baseline_failure_refuses_go_and_keeps_owned_cleanup(self):
        for value in (None, 0, OSError("baseline unreadable")):
            with self.subTest(value=value):
                child, order, result = self.run_owned_boundary(value)
                child.stdin.write.assert_not_called()
                child.kill.assert_called_once_with()
                self.assertEqual(order, ["sample", "poll", "wait"])
                self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
                self.assertFalse(result["go_sent"])
                self.assertTrue(result["cleanup_complete"])
                self.assertEqual(result["ready_pid"], result["popen_pid"])
                self.assertIsNone(result["telemetry"]["samples"][0]["physical_footprint_bytes"])
                self.assertIn("GO refused", result["error"])

    def test_baseline_precedes_go_and_all_sampling_precedes_reaping(self):
        child, order, result = self.run_owned_boundary(12345)
        self.assertEqual(order, ["sample", "GO", "sample", "ACK", "wait", "poll", "wait"])
        self.assertEqual(result["telemetry"]["last_successfully_sampled_held_bytes"], probe.MIB)
        held = result["telemetry"]["samples"][1]
        self.assertEqual(held["phase"], "held_before_ack")
        self.assertTrue(held["forced"])
        self.assertEqual(held["held_bytes"], probe.MIB)
        self.assertEqual(held["chunk_index"], 1)
        self.assertEqual(result["last_ack_sent_checkpoint"]["held_bytes"], probe.MIB)
        self.assertEqual(result["last_ack_sent_checkpoint"]["chunk_index"], 1)
        self.assertIn("consumption not observed", result["last_ack_sent_checkpoint"]["state"])
        self.assertEqual(result["telemetry"]["last_sampled_checkpoint"]["chunk_index"], 1)
        self.assertEqual(held["gap_seconds"], 0)
        child.stdin.close.assert_called()
        self.assertEqual(result["exit_code"], probe.Exit.ACCEPTED_CONTROL)
        self.assertTrue(result["go_sent"])
        self.assertEqual(result["baseline_physical_footprint_bytes"], 12345)
        self.assertEqual(result["popen_pid"], 123)
        self.assertEqual(result["ready_pid"], 123)
        self.assertEqual(result["telemetry"]["max_OBSERVED_physical_footprint_bytes"], 12345)
        self.assertEqual(set(result["source_git_blob_pins"]),
                         {"memcap_probe.py", "memcap_probe_test.py", "focus.py"})
        self.assertTrue(all(len(pin) == 40 for pin in result["source_git_blob_pins"].values()))
        child.kill.assert_not_called()

    def test_unreadable_held_sample_refuses_ack_and_cleans_up(self):
        for value in (None, 0, -1, True, "12", OSError("held unreadable")):
            with self.subTest(value=value):
                child, order, result = self.run_owned_boundary(12345, held_footprint=value)
                self.assertEqual(child.stdin.write.call_args_list, [mock.call(b"GO\n")])
                self.assertEqual(order, ["sample", "GO", "sample", "poll", "wait"])
                child.kill.assert_called_once_with()
                child.stdin.close.assert_called()
                self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
                self.assertIn("ACK refused", result["error"])
                self.assertTrue(result["cleanup_complete"])
                self.assertFalse(result["cap_proven"])
                self.assertTrue(result["attribution_missing"])
                self.assertEqual(result["telemetry"]["last_successfully_sampled_held_bytes"], 0)

    def test_flush_and_close_failure_cannot_skip_owned_cleanup(self):
        child, order, result = self.run_owned_boundary(12345, pipe_failure=True)
        child.kill.assert_called_once_with()
        child.wait.assert_called()
        self.assertTrue(result["cleanup_complete"])
        self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
        self.assertIn("flush failed", result["error"])
        self.assertIn("close failed", result["stdin_close_error"])
        self.assertIn("poll", order)
        self.assertIn("wait", order)

    def test_ack_write_error_or_deadline_does_not_advance_state(self):
        with mock.patch.object(probe.sys, "platform", "darwin"), \
                mock.patch.object(probe.time, "monotonic", return_value=1), \
                mock.patch.object(probe.focus, "read_app_footprint", return_value=12345):
            for failure in ("write", "flush", "deadline", "count", "bytes"):
                with self.subTest(failure=failure):
                    child = mock.Mock(spec=subprocess.Popen)
                    child.pid, child.returncode = 123, None
                    telemetry = probe.Telemetry(child)
                    transcript = ready("control")
                    transcript.accept(event("progress", touched=probe.MIB))
                    stdin = mock.Mock()
                    if failure in ("write", "flush"):
                        getattr(stdin, failure).side_effect = BrokenPipeError("ACK pipe closed")
                    with mock.patch.object(probe, "MAX_SAMPLES", 0 if failure == "count" else 602), \
                            mock.patch.object(probe, "MAX_TELEMETRY_BYTES",
                                              1 if failure == "bytes" else 256 * 1024):
                        with self.assertRaises((OSError, probe.ProtocolError)):
                            probe.acknowledge_held(transcript, telemetry, stdin,
                                                   1 if failure == "deadline" else 2)
                    self.assertTrue(transcript.awaiting_ack)
                    self.assertEqual(transcript.ack_sent_bytes, 0)
                    if failure not in ("write", "flush"):
                        stdin.write.assert_not_called()

    def test_loader_error_is_not_an_accepted_control(self):
        with mock.patch.object(subprocess, "Popen", side_effect=FileNotFoundError("loader")):
            result = probe.supervise("under")
        self.assertEqual(result["exit_code"], probe.Exit.SETUP_ERROR)
        self.assertTrue(result["attribution_missing"])
        self.assertFalse(result["cap_proven"])

    def test_owned_live_child_is_killed_and_waited_not_pid_scanned(self):
        child = mock.Mock(spec=subprocess.Popen)
        child.poll.return_value = None
        child.wait.return_value = -9
        self.assertTrue(probe.cleanup(child))
        child.kill.assert_called_once_with()
        child.wait.assert_called_once_with(timeout=probe.CLEANUP_DEADLINE)

    def test_reaped_child_is_not_signaled(self):
        child = mock.Mock(spec=subprocess.Popen)
        child.poll.return_value = 0
        self.assertTrue(probe.cleanup(child))
        child.kill.assert_not_called()
        child.wait.assert_called_once()

    def test_missing_wait_is_a_cleanup_failure(self):
        child = mock.Mock(spec=subprocess.Popen)
        child.poll.return_value = None
        child.wait.side_effect = subprocess.TimeoutExpired("owned", probe.CLEANUP_DEADLINE)
        self.assertFalse(probe.cleanup(child))


class RealSelfProtocol(unittest.TestCase):
    def test_real_sequential_uncapped_control(self):
        result = probe.supervise("control")
        self.assertEqual(result["exit_code"], probe.Exit.ACCEPTED_CONTROL, result)
        self.assertEqual(result["touched_bytes"], probe.MIB)
        self.assertEqual(result["terminal_event"], "finished")
        self.assertEqual(result["returncode"], 0)
        self.assertTrue(result["cleanup_complete"])
        self.assertTrue(result["attribution_missing"])
        self.assertFalse(result["cap_proven"])
        self.assertLessEqual(result["protocol_bytes"], probe.MAX_OUTPUT)
        declared = result["declared_launch"]
        self.assertEqual(declared["launcher_executable"], str(Path(sys.executable).resolve()))
        self.assertEqual(declared["worker_interpreter"], str(Path(sys.executable).resolve()))
        self.assertIn("not observed", declared["identity_scope"])
        before = result["launch_before_popen"]
        after = result["launch_after_popen"]
        self.assertLessEqual(before["monotonic"], after["monotonic"])
        self.assertLessEqual(after["monotonic"], result["go_time"]["monotonic"])
        self.assertLessEqual(result["go_time"]["monotonic"], result["cleanup_end"]["monotonic"])
        self.assertIsInstance(before["wall_time_ns"], int)
        self.assertIsInstance(after["wall_time_ns"], int)

    def test_real_worker_refuses_growth_without_go(self):
        argv = probe.command("control")
        child = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, close_fds=True)
        try:
            output, _ = child.communicate(input=b"NO\n", timeout=probe.CLEANUP_DEADLINE)
            self.assertEqual(child.returncode, probe.Exit.SETUP_ERROR)
            lines = output.splitlines()
            self.assertEqual(len(lines), 2)
            self.assertIn(b"worker protocol error: invalid supervisor GO", lines[1])
            transcript = probe.Transcript("control", child.pid)
            self.assertEqual(transcript.accept(lines[0]), "ready")
            self.assertEqual(transcript.touched, 0)
        finally:
            self.assertTrue(probe.cleanup(child))


if __name__ == "__main__":
    unittest.main()
