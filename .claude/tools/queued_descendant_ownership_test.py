"""Red anchor for a bound launch whose grandchild closes the run lease.

Signals stay mocked. Private stop files and finite bounds own fixture lifetime.
"""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import unittest
from unittest import mock

import lanes
import lanetest
import queued_external_ownership_test as external_fixture


FORKER = r"""
#include <stdio.h>
#include <unistd.h>
static int ready(const char *path) {
    FILE *file = fopen(path, "w");
    if (!file) return 3;
    fprintf(file, "%d", getpid());
    return fclose(file) == 0 ? 0 : 3;
}
static int barrier(const char *path) {
    for (int n = 0; n < 3000; ++n) {
        if (access(path, F_OK) == 0) return 0;
        usleep(20000);
    }
    return 4;
}
int main(int argc, char **argv) {
    if (argc != 5) return 2;
    pid_t child = fork();
    if (child < 0) return 5;
    if (child == 0) {
        long limit = sysconf(_SC_OPEN_MAX);
        if (limit < 0) return 6;
        for (long fd = 3; fd < limit; ++fd) close((int)fd);
        if (ready(argv[2])) return 3;
        return barrier(argv[4]);
    }
    if (ready(argv[1])) return 3;
    return barrier(argv[3]);
}
"""

COMMAND = """
import json, pathlib, subprocess, sys, time
import lanes
exe, sleeper, root = sys.argv[1:]
root = pathlib.Path(root)
parent = lanes.launch_slot_child(
    [exe, str(root / 'parent'), str(root / 'grandchild'),
     str(root / 'parent-go'), str(root / 'owned-stop')],
    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
detached = subprocess.Popen(
    [sleeper, str(root / 'detached'), str(root / 'stop')], close_fds=True,
    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
(root / 'launched').write_text(json.dumps([parent.pid, detached.pid]))
deadline = time.monotonic() + 30
while not (root / 'command-go').exists():
    if time.monotonic() >= deadline:
        sys.exit(5)
    time.sleep(.02)
if parent.wait(timeout=65) != 0:
    sys.exit(6)
"""

RUNNER = """
import json, os, pathlib, signal, sys
from unittest import mock
sys.path.insert(0, sys.argv[1])
import lanes
root, exe, sleeper, command = sys.argv[2:]
os.environ['PYTHONPATH'] = sys.argv[1]
lanes.queue_cwd = lambda *a, **k: root
lanes.run_set = lambda *a, **k: 'workspace'
lanes.pdfium_env = lambda *a, **k: {}
def no_signal(pid, sig):
    if sig == 0:
        if lanes.lanetest.identity(pid) is None:
            raise ProcessLookupError(pid)
        return
    target = int(pathlib.Path(root, 'grandchild').read_text())
    if pid != target or sig != signal.SIGTERM:
        raise AssertionError(('unexpected signal', pid, sig))
    pathlib.Path(root, 'signals').write_text(json.dumps([pid, int(sig)]))
    pathlib.Path(root, 'owned-stop').touch()
with mock.patch.object(os, 'kill', side_effect=no_signal), \\
     mock.patch.object(os, 'killpg', side_effect=AssertionError('no group signals')):
    sys.exit(lanes.queued_run('external-owner',
        [sys.executable, '-B', '-c', command, exe, sleeper, root],
        root=root, load=lambda: (0, 0, 0), sample_s=.02))
"""


TAMPER = """
original_end = lanes.end_leftovers
def end_with_stale_witness(job, lock, root, out):
    holder = json.loads(pathlib.Path(root, lanes.QUEUE_STATE).read_text())['holders'][0]
    path = pathlib.Path(lanes.slot_command_path(root, holder['slot']))
    record = json.loads(path.read_text())
    if MODE == 'missing':
        record.pop('witness')
    else:
        record['witness']['identity'][0] += ' mismatched'
    path.write_text(json.dumps(record))
    return original_end(job, lock, root, out)
lanes.end_leftovers = end_with_stale_witness
"""


# A command read before its interpreter re-execs itself is recorded under the name it had then.
# The wrapper has no way to time this, so the record is made stale on purpose.
STALE_NAME = """
original_record = lanes.record_slot_command
def record_before_reexec(root, slot, pid, token, job=None, witness=None):
    original_record(root, slot, pid, token, job, witness=witness)
    path = pathlib.Path(lanes.slot_command_path(root, slot))
    record = json.loads(path.read_text())
    if record['pid'] != record['witness']['pid']:
        record['identity'][1] = '/name/before/its/re-exec'
        path.write_text(json.dumps(record))
lanes.record_slot_command = record_before_reexec
"""


class QueuedDescendantOwnershipTest(unittest.TestCase):
    setUp = external_fixture.QueuedExternalOwnershipTest.setUp
    wait_for = external_fixture.QueuedExternalOwnershipTest.wait_for
    start_wrapper = external_fixture.QueuedExternalOwnershipTest.start_wrapper
    wrapper_said = external_fixture.QueuedExternalOwnershipTest.wrapper_said

    def test_bound_parent_exit_stops_closed_fd_grandchild(self):
        self.descendant_run()

    def test_real_missing_witness_sends_no_signals(self):
        self.descendant_run('missing')

    def test_real_witness_start_mismatch_sends_no_signals(self):
        self.descendant_run('mismatch')

    def test_a_command_recorded_before_its_reexec_runs_and_ends_as_usual(self):
        """Exec keeps the pid and the start and changes the name. Catches: the name compared, which
        refuses the run's own launch, and reads a live command as ended."""
        self.descendant_run(stale_name=True)

    def test_a_marker_seen_before_its_words_are_written_is_waited_for(self):
        """The same gap as the external suite's row, on this suite's own ready files."""
        written = "(root / 'launched').write_text(json.dumps([parent.pid, detached.pid]))"
        self.assertIn(written, COMMAND)
        slow = COMMAND.replace(written, (
            "marker = open(root / 'launched', 'w')\n"
            "time.sleep(.5)\n"
            "marker.write(json.dumps([parent.pid, detached.pid]))\n"
            "marker.close()"))
        with mock.patch.object(sys.modules[__name__], 'COMMAND', slow):
            self.descendant_run()

    def test_a_live_command_under_another_name_is_not_gone(self):
        """A real live process. Catches: `_gone` comparing the name, which lets a release take a live
        run as ended."""
        stop = self.root / 'live-stop'
        live = subprocess.Popen([sys.executable, '-B', '-c', (
            "import pathlib, sys, time\n"
            "deadline = time.monotonic() + 60\n"
            "while not pathlib.Path(sys.argv[1]).exists() and time.monotonic() < deadline:\n"
            "    time.sleep(.02)\n"), str(stop)])
        try:
            start, name = lanetest.identity(live.pid)
            self.assertFalse(lanes._gone(live.pid, [start, name]))
            self.assertFalse(lanes._gone(live.pid, [start, '/name/before/its/re-exec']))
            # Another start is another process that took the number.
            self.assertTrue(lanes._gone(live.pid, ['Thu Jan  1 00:00:00 1970', name]))
        finally:
            stop.touch()
            live.wait(timeout=65)

    def test_a_wrapper_refused_before_readiness_is_named_at_once(self):
        external_fixture.assert_early_exit_is_named(self, sys.modules[__name__],
                                                    self.descendant_run, 7)

    def test_a_wrapper_ending_clean_before_readiness_is_named_at_once(self):
        """Exit 0 still leaves the files absent. Catches: only a non-zero exit counted as gone."""
        external_fixture.assert_early_exit_is_named(self, sys.modules[__name__],
                                                    self.descendant_run, 0)

    def descendant_run(self, mode=None, stale_name=False):
        runner = RUNNER
        anchor = "with mock.patch.object(os, 'kill', side_effect=no_signal)"
        if mode:
            runner = runner.replace(anchor, f'MODE = {mode!r}\n' + TAMPER + '\n' + anchor)
        if stale_name:
            runner = runner.replace(anchor, STALE_NAME + '\n' + anchor)
        self.enterContext(mock.patch.object(os, 'killpg',
                                           side_effect=AssertionError('no group signals')))
        external = self.box / 'external'
        external.mkdir()
        exe, sleeper = external / 'forker', external / 'sleeper'
        for path, source in ((exe, FORKER), (sleeper, external_fixture.SLEEPER)):
            subprocess.run(['cc', '-x', 'c', '-', '-o', str(path)], input=source,
                           text=True, capture_output=True, check=True)
        bystander = subprocess.Popen([str(sleeper), str(self.root / 'bystander'),
                                      str(self.root / 'stop')], close_fds=True)
        wrapper = None
        pids = []
        try:
            self.wait_for((self.root / 'bystander').exists, 'bystander ready')
            wrapper = self.start_wrapper(
                [sys.executable, '-B', '-c', runner, str(Path(__file__).parent),
                 str(self.root), str(exe), str(sleeper), COMMAND])
            self.wait_for(lambda: all(external_fixture.written(self.root / name) for name in
                                     ('launched', 'parent', 'grandchild', 'detached')),
                          'bound parent, closed-fd grandchild and detached control ready',
                          wrapper=wrapper)
            parent, detached = json.loads((self.root / 'launched').read_text())
            grandchild = int((self.root / 'grandchild').read_text())
            pids = [parent, grandchild, detached]
            self.assertEqual(int((self.root / 'parent').read_text()), parent)
            self.assertEqual(int((self.root / 'detached').read_text()), detached)
            identities = {pid: lanetest.identity(pid) for pid in [*pids, bystander.pid]}
            self.assertTrue(all(identities.values()), identities)
            self.assertEqual(lanetest.executable(grandchild), str(exe))
            with lanes.queue_state(str(self.root)) as state:
                holder, = state['holders']
                holder = dict(holder)
            self.assertEqual(holder['pid'], wrapper.pid)
            record = lanetest.read_bound_command(str(self.root), holder)
            witness = lanetest._witness_valid(record)
            self.assertEqual(os.getsid(grandchild), witness['session'])
            self.assertEqual(os.getsid(parent), witness['session'])
            self.assertNotEqual(os.getsid(bystander.pid), witness['session'])
            self.assertEqual(record['children'], [
                {'job': 'external-owner', 'slot': holder['slot'], 'token': holder['token'],
                 'pid': parent, 'identity': list(identities[parent]), 'exe': str(exe)}])
            lock = str(self.root / f".hylla-run-slot-{holder['slot']}.lock")
            holders = lanetest.lease_holders(lock)
            self.assertIn(parent, holders)
            self.assertIn(record['pid'], holders)
            for pid in (grandchild, detached, bystander.pid):
                self.assertNotIn(pid, holders)
            (self.root / 'parent-go').touch()
            self.wait_for(lambda: lanetest.identity(parent) is None, 'bound parent exited',
                          wrapper=wrapper)
            self.assertEqual(lanetest.identity(grandchild), identities[grandchild],
                             'grandchild must outlive its bound parent before queue cleanup')
            (self.root / 'command-go').touch()
            wrapper.wait(timeout=30)
            stdout, stderr = self.wrapper_said()
            self.assertEqual(wrapper.returncode, 0, (stdout, stderr))
            self.assertIsNone(lanetest.identity(record['pid']))
            for pid in (detached, bystander.pid):
                self.assertEqual(lanetest.identity(pid), identities[pid],
                                 'unbound control must remain untouched')
            self.assertTrue(all(call.args[1] == 0 for call in self.signals.call_args_list))
            if mode:
                self.assertEqual(lanetest.identity(grandchild), identities[grandchild],
                                 'unproven witness must leave the real same-session child alive')
                self.assertFalse((self.root / 'signals').exists())
                self.assertIn('witness', stdout)
            else:
                self.assertIsNone(
                    lanetest.identity(grandchild),
                    'bound closed-FD grandchild must exit through mocked TERM and private stop')
                self.assertEqual(json.loads((self.root / 'signals').read_text()),
                                 [grandchild, int(signal.SIGTERM)])
        finally:
            for name in ('parent-go', 'command-go', 'owned-stop', 'stop'):
                (self.root / name).touch()
            if wrapper is not None:
                wrapper.wait(timeout=90)
            self.assertEqual(bystander.wait(timeout=65), 0)
            # Read ready files even when a setup assertion fails before the launch list is read.
            for name in ('parent', 'grandchild', 'detached'):
                path = self.root / name
                if external_fixture.written(path):
                    pids.append(int(path.read_text()))
            for pid in set(pids):
                self.wait_for(lambda pid=pid: lanetest.identity(pid) is None,
                              f'fixture {pid} exited through private barrier')

    def test_unbound_app_stable_detached_and_stale_token_controls_stay_untouched(self):
        parent, lane_app, stable, detached = range(2147482800, 2147482804)
        paths = {
            parent: '/external/forker',
            lane_app: '/synthetic/Hylla Test slot1.app/Contents/MacOS/Hylla',
            stable: '/synthetic/Hylla.app/Contents/MacOS/Hylla',
            detached: '/external/sleeper',
        }
        identities = {pid: ('Thu Jan  1 00:00:00 1970', exe)
                      for pid, exe in paths.items()}
        holder = {'job': 'external-owner', 'slot': 0, 'token': 'current-run',
                  'pid': 2147482804, 'identity': ['wrapper-start', '/wrapper']}
        command = {key: holder[key] for key in ('job', 'slot', 'token')}
        command.update(pid=2147482805, identity=['command-start', '/command'], children=[
            {'job': 'external-owner', 'slot': 0, 'token': 'stale-run',
             'pid': parent, 'identity': list(identities[parent]), 'exe': paths[parent]}])
        with lanes.queue_state(str(self.root)) as state:
            state['holders'] = [holder]
            lanes.validate_queue_state(state, str(self.root / lanes.QUEUE_STATE))
        Path(lanes.slot_command_path(str(self.root), 0)).write_text(json.dumps(command))
        lock = str(self.root / '.hylla-run-slot-0.lock')
        report = {'kept': [], 'failed': [], 'killed': []}
        with mock.patch.object(lanetest, 'lease_holders', return_value=[parent, lane_app, stable]), \
             mock.patch.object(lanetest, 'identity', side_effect=identities.get), \
             mock.patch.object(lanetest, 'executable', side_effect=paths.get) as executable, \
             mock.patch.object(lanes, '_run_gone', return_value=True), \
             mock.patch.object(os, 'killpg') as groups:
            self.assertEqual(lanetest.stop_lease_leftovers('external-owner', lock,
                                                         str(self.root), report), 0)
        self.assertEqual(report['failed'], [])
        self.assertEqual(report['killed'], [])
        for pid in (parent, lane_app, stable):
            self.assertTrue(any(f'pid {pid} ' in label for label, _ in report['kept']))
        self.assertEqual(len([label for label, _ in report['kept']
                              if label.startswith('pid ')]), 3)
        self.assertNotIn(mock.call(detached), executable.call_args_list)
        self.signals.assert_not_called()
        groups.assert_not_called()


if __name__ == '__main__':
    unittest.main()
