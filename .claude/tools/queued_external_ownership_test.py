"""External children need explicit launch bindings; lease-only bystanders stay kept.

Real fixtures exit through private stop files, including on failed assertions.
Every signal call is intercepted; no fixture requires Xcode, a simulator, or git.
"""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

import lanes
import lanetest
import reap


SLEEPER = r"""
#include <stdio.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc != 3) return 2;
    FILE *ready = fopen(argv[1], "w");
    if (!ready) return 3;
    fprintf(ready, "%d", getpid());
    fclose(ready);
    for (int n = 0; n < 3000; ++n) {
        if (access(argv[2], F_OK) == 0) return 0;
        usleep(20000);
    }
    return 4;
}
"""

COMMAND = """
import json, pathlib, subprocess, sys, time
exe, folder, bound = sys.argv[1:]
folder = pathlib.Path(folder)
import lanes
children = []
for name, closed in [('inherited', False), ('closed', True)]:
    argv = [exe, str(folder / name), str(folder / ('owned-stop' if name == 'inherited' else 'stop'))]
    opts = dict(start_new_session=True, stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if bound == 'bound' and name == 'inherited':
        child = lanes.launch_slot_child(argv, **opts)
    else:
        child = subprocess.Popen(argv, close_fds=closed, **opts)
    children.append(child)
(folder / 'children').write_text(json.dumps([p.pid for p in children]))
deadline = time.monotonic() + 30
while not (folder / 'command-go').exists():
    if time.monotonic() >= deadline:
        sys.exit(5)
    time.sleep(.02)
"""

RUNNER = """
import sys, json, pathlib, signal
from unittest import mock
sys.path.insert(0, sys.argv[1])
import lanes, os
root, job, exe, command, bound = sys.argv[2:]
os.environ['PYTHONPATH'] = sys.argv[1]
lanes.queue_cwd = lambda *a, **k: root
lanes.run_set = lambda *a, **k: 'workspace'
# PDFium is outside this process-ownership test; its normal locator invokes git.
lanes.pdfium_env = lambda *a, **k: {}
# Signal-free fixture: even a broadened cleanup selector cannot hit the host.
def no_signal(pid, sig):
    if sig == 0:
        if lanes.lanetest.identity(pid) is None:
            raise ProcessLookupError(pid)
        return
    children = json.loads(pathlib.Path(root, 'children').read_text())
    if bound != 'bound' or sig != signal.SIGTERM or pid != children[0]:
        raise AssertionError(('unexpected signal', pid, sig))
    pathlib.Path(root, 'owned-stop').touch()
with mock.patch.object(os, 'kill', side_effect=no_signal), \\
     mock.patch.object(os, 'killpg', side_effect=AssertionError('no group signals')):
    sys.exit(lanes.queued_run(job, [sys.executable, '-B', '-c', command, exe, root, bound],
                             root=root, load=lambda: (0, 0, 0), sample_s=.02))
"""


# A command read before its interpreter re-execs itself is recorded under the name it had then
# (Homebrew's framework `bin/python3.14` execs `Python.app` at start). The wrapper has no way to
# time this, so the record is made stale on purpose.
RUNNER_ANCHOR = "with mock.patch.object(os, 'kill', side_effect=no_signal)"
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


EARLY_EXIT_RUNNER = """
import sys
print('words on stdout')
print('words on stderr', file=sys.stderr)
sys.exit({code})
"""

# Counted in passes, not seconds: a stalled machine makes fewer passes, so this cannot flake on load.
# 750 passes is the whole deadline; a wrapper that only starts and exits takes a small part of that.
EARLY_EXIT_MOST_PASSES = 250


def written(path):
    """Whether a ready file holds its words. It exists from its open, before its one write lands."""
    try:
        return path.stat().st_size > 0
    except FileNotFoundError:
        return False


def assert_early_exit_is_named(case, module, run, code):
    """A wrapper gone before readiness can never make the files appear, so its waiter must say so at
    once, with the reason only the wrapper holds. Otherwise it reads as a slow start."""
    passes = []
    waiting = case.wait_for

    def counted(check, label, **options):
        def counted_check():
            passes.append(label)
            return check()
        return waiting(counted_check, label, **options)

    case.wait_for = counted
    with mock.patch.object(module, 'RUNNER', EARLY_EXIT_RUNNER.format(code=code)), \
         case.assertRaises(AssertionError) as caught:
        run()
    said = str(caught.exception)
    with case.subTest('the failure holds what the wrapper said'):
        case.assertIn(f'wrapper exited {code}', said)
        case.assertIn('words on stdout', said)
        case.assertIn('words on stderr', said)
    with case.subTest('the failure comes at once, not at the deadline'):
        # The first label is the bystander's; every other pass is the wait under test or cleanup.
        ready = [label for label in passes if label != 'bystander ready']
        case.assertLess(len(ready), EARLY_EXIT_MOST_PASSES)


class QueuedExternalOwnershipTest(unittest.TestCase):
    def setUp(self):
        box = tempfile.TemporaryDirectory(dir='/private/tmp', prefix='queued-external-')
        self.addCleanup(box.cleanup)
        self.box = Path(box.name).resolve()
        self.root = self.box / 'root'
        self.root.mkdir()
        env = {**os.environ, reap.CONFINE_VAR: str(self.box),
               reap.SCRATCH_VAR: str(self.root), reap.MIN_FREE_VAR: '0'}
        for name in (reap.REQUIRE_MOUNT_VAR, reap.SESSION_ROOT_VAR,
                     'CARGO_TARGET_DIR', *reap.CARGO_DIR_ENV):
            env.pop(name, None)
        self.enterContext(mock.patch.dict(os.environ, env, clear=True))
        self.signals = self.enterContext(mock.patch.object(os, 'kill'))
        self.enterContext(mock.patch.object(os, 'killpg',
                                           side_effect=AssertionError('no group signals')))
        reap.init_root(str(self.root), repo=str(self.box / 'no-repo'))
        # The RUNNER child reads the real sysctl: no host reading may hold back what is tested here.
        lanes.write_run_guards(str(self.root), {
            'load1_limit': 1000000., 'pressure_max': 4, 'free_memory_min_pct': 1,
            'app_memory_limit_bytes': 2 ** 60})
        lanes.show_queue(str(self.root), {'slots': 1, 'load_limit': 1000000.,
                                        'poll_s': .02, 'wait_s': 5.}, out=lambda _: None)

    def start_wrapper(self, argv):
        """Its output goes to files, never a PIPE: the run's keeper inherits a PIPE, so reading one
        can block after the wrapper has gone, and a live wrapper's words could not be read at all."""
        with open(self.box / 'wrapper.out', 'w') as out, open(self.box / 'wrapper.err', 'w') as err:
            return subprocess.Popen(argv, stdout=out, stderr=err)

    def wrapper_said(self):
        return ((self.box / 'wrapper.out').read_text(), (self.box / 'wrapper.err').read_text())

    def wait_for(self, check, label, wrapper=None):
        """`wrapper` is for a wait that only a live wrapper can satisfy. Leave it out of a wait that
        runs after the wrapper has rightly ended."""
        deadline = time.monotonic() + 15
        while not check():
            if wrapper is not None and wrapper.poll() is not None:
                if check():
                    return
                self.fail(f'{label}: wrapper exited {wrapper.returncode} first; '
                          f'stdout and stderr: {self.wrapper_said()}')
            if time.monotonic() >= deadline:
                said = f'; live wrapper stdout and stderr: {self.wrapper_said()}' if wrapper else ''
                self.fail(f'{label}: not within 15 s{said}')
            time.sleep(.02)

    def external_run(self, desired_cleanup=False, stale_name=False):
        runner = RUNNER
        if stale_name:
            self.assertIn(RUNNER_ANCHOR, runner)
            runner = runner.replace(RUNNER_ANCHOR, STALE_NAME + '\n' + RUNNER_ANCHOR)
        exe = self.box / 'external' / 'sleeper'
        exe.parent.mkdir()
        # Same compiled-sleeper boundary as lanes_test.build_dir_sleeper.
        subprocess.run(['cc', '-x', 'c', '-', '-o', str(exe)], input=SLEEPER,
                       text=True, capture_output=True, check=True)
        bystander = subprocess.Popen([str(exe), str(self.root / 'bystander'),
                                      str(self.root / 'stop')], close_fds=True)
        wrapper = None
        children = []
        try:
            self.wait_for((self.root / 'bystander').exists, 'bystander ready')
            wrapper = self.start_wrapper(
                [sys.executable, '-B', '-c', runner, str(Path(__file__).parent),
                 str(self.root), 'external-owner', str(exe), COMMAND,
                 'bound' if desired_cleanup else 'unbound'])
            self.wait_for(lambda: all(written(self.root / name)
                                     for name in ('children', 'inherited', 'closed')),
                          'both executable children ready', wrapper=wrapper)
            children = json.loads((self.root / 'children').read_text())
            inherited, closed = children
            self.assertEqual(int((self.root / 'inherited').read_text()), inherited)
            self.assertEqual(int((self.root / 'closed').read_text()), closed)
            identities = {pid: lanetest.identity(pid)
                          for pid in [*children, bystander.pid]}
            self.assertTrue(all(identities.values()), identities)
            self.assertEqual(lanetest.executable(inherited), str(exe))
            with lanes.queue_state(str(self.root)) as state:
                holder, = state['holders']
                holder = dict(holder)
            self.assertEqual(holder['pid'], wrapper.pid)
            self.assertEqual(holder['job'], 'external-owner')
            command_record = Path(lanes.slot_command_path(str(self.root), holder['slot']))
            self.wait_for(command_record.exists, 'queued command identity recorded', wrapper=wrapper)
            record = json.loads(command_record.read_text())
            self.assertEqual(record['token'], holder['token'])
            # The start alone, as `_gone` judges it: the record may hold the name from before the
            # interpreter re-exec'd itself, and only a different start is another process.
            self.assertEqual(lanetest.identity(record['pid'])[0], record['identity'][0])
            self.assertFalse(lanes._gone(record['pid'], record['identity']))
            lock = str(self.root / f".hylla-run-slot-{holder['slot']}.lock")
            holders = lanetest.lease_holders(lock)
            self.assertIn(record['pid'], holders)
            self.assertIn(inherited, holders)
            self.assertNotIn(closed, holders)
            self.assertNotIn(bystander.pid, holders)
            live_report = {'kept': [], 'failed': [], 'killed': []}
            self.assertEqual(lanetest.lease_leftovers('external-owner', lock,
                                                    str(self.root), live_report), [])
            self.assertTrue(any(f'pid {inherited} ' in label
                                for label, _ in live_report['kept']))
            self.assertTrue(all(call.args[1] == 0 for call in self.signals.call_args_list))
            self.signals.reset_mock()
            (self.root / 'command-go').touch()
            wrapper.wait(timeout=30)
            stdout, stderr = self.wrapper_said()
            self.assertEqual(wrapper.returncode, 0, (stdout, stderr))
            self.assertIsNone(lanetest.identity(record['pid']))
            report = {'kept': [], 'failed': [], 'killed': []}
            self.assertEqual(lanetest.lease_leftovers('external-owner', lock,
                                                    str(self.root), report), [])
            if desired_cleanup:
                self.assertEqual(report['kept'], [])
                self.assertIn('ended', stdout)
            else:
                kept, = report['kept']
                self.assertIn(f'pid {inherited} ', kept[0])
                self.assertIn("outside external-owner's build dirs", kept[1])
                self.assertIn('kept', stdout)
            self.assertEqual(report['failed'], [])
            self.assertIn(f'pid {inherited}', stdout)
            # The run's own witness holds the slot until the run is over, so it is no leftover.
            # Saying it was kept is how a real leftover's line comes to read as noise.
            self.assertNotIn(f"pid {record['witness']['pid']} ", stdout)
            for pid in (closed, bystander.pid):
                self.assertEqual(lanetest.identity(pid), identities[pid])
                self.assertFalse(any(f'pid {pid} ' in label for label, _ in report['kept']))
            self.signals.assert_not_called()
            if desired_cleanup:
                self.assertIsNone(lanetest.identity(inherited),
                                  'explicitly bound child exits through mocked TERM stop file')
            else:
                self.assertEqual(lanetest.identity(inherited), identities[inherited])
        finally:
            # Only private barrier files end fixtures. No TERM/KILL, groups, or host PID guesses.
            (self.root / 'command-go').touch()
            (self.root / 'stop').touch()
            (self.root / 'owned-stop').touch()
            if wrapper is not None:
                wrapper.wait(timeout=90)
            self.assertEqual(bystander.wait(timeout=65), 0)
            for pid in children:
                self.wait_for(lambda pid=pid: lanetest.identity(pid) is None,
                              f'owned child {pid} exited through stop barrier')

    def test_a_wrapper_gone_before_readiness_is_named_at_once(self):
        assert_early_exit_is_named(self, sys.modules[__name__], self.external_run, 7)

    def test_a_live_wrapper_past_the_deadline_is_read_out(self):
        """A true slow start: the wrapper is alive, so only its own words can say what it waits on.
        Catches: the words kept to the early exit."""
        stop = self.root / 'wrapper-stop'
        wrapper = self.start_wrapper([sys.executable, '-B', '-c', (
            "import pathlib, sys, time\n"
            "print('still waiting on the queue', flush=True)\n"
            "deadline = time.monotonic() + 60\n"
            "while not pathlib.Path(sys.argv[1]).exists() and time.monotonic() < deadline:\n"
            "    time.sleep(.02)\n"), str(stop)])
        try:
            self.wait_for(lambda: 'still waiting' in self.wrapper_said()[0], 'wrapper spoke',
                          wrapper=wrapper)
            with self.assertRaises(AssertionError) as caught:
                self.wait_for(lambda: False, 'never ready', wrapper=wrapper)
            self.assertIn('never ready: not within 15 s', str(caught.exception))
            self.assertIn('still waiting on the queue', str(caught.exception))
        finally:
            stop.touch()
            wrapper.wait(timeout=65)

    def test_new_external_launch_kept_closed_fds_and_bystander_unclaimed(self):
        self.external_run()

    def test_new_external_launch_cleanup_requires_ownership_binding(self):
        self.external_run(desired_cleanup=True)

    def test_a_command_recorded_before_its_reexec_is_read_as_live(self):
        """Exec keeps the pid and the start and changes the name. Catches: the record's name
        compared with the live one, which fails on a host whose interpreter re-execs at start."""
        self.external_run(stale_name=True)

    def test_launch_api_refuses_missing_context_and_non_command_caller(self):
        with mock.patch.object(subprocess, 'Popen') as launch:
            with mock.patch.dict(os.environ, {}, clear=True):
                with self.assertRaises(lanes.LaneError):
                    lanes.launch_slot_child(['/external/sleeper'])
            context = {'root': str(self.root), 'job': 'external-owner', 'slot': 0,
                       'token': 'run-one', 'fd': 9}
            holder = {'job': 'external-owner', 'slot': 0, 'token': 'run-one'}
            with mock.patch.dict(os.environ, {lanes.RUN_CHILD_ENV: json.dumps(context)}), \
                 mock.patch.object(lanes, '_queue_held') as held, \
                 mock.patch.object(lanetest, 'read_bound_command',
                                   return_value={'pid': os.getpid() + 1, 'identity': ['x', 'y']}):
                held.return_value.__enter__.return_value = {'holders': [holder]}
                with self.assertRaises(lanes.LaneError):
                    lanes.launch_slot_child(['/external/sleeper'])
            launch.assert_not_called()

    def test_a_marker_seen_before_its_words_are_written_is_waited_for(self):
        """A file exists from its open, before its write lands, so a reader that sees only that it
        exists can read nothing. The gap is widened here. Catches: a readiness wait on existence."""
        written = "(folder / 'children').write_text(json.dumps([p.pid for p in children]))"
        self.assertIn(written, COMMAND)
        slow = COMMAND.replace(written, (
            "marker = open(folder / 'children', 'w')\n"
            "time.sleep(.5)\n"
            "marker.write(json.dumps([p.pid for p in children]))\n"
            "marker.close()"))
        with mock.patch.object(sys.modules[__name__], 'COMMAND', slow):
            self.external_run()

    def test_launch_api_refuses_this_pid_under_another_start(self):
        """A reused pid: the record names an earlier process that held this number. Catches: the
        launch check keeping only the pid."""
        context = {'root': str(self.root), 'job': 'external-owner', 'slot': 0,
                   'token': 'run-one', 'fd': 9}
        holder = {'job': 'external-owner', 'slot': 0, 'token': 'run-one'}
        with mock.patch.object(subprocess, 'Popen') as launch, \
             mock.patch.dict(os.environ, {lanes.RUN_CHILD_ENV: json.dumps(context)}), \
             mock.patch.object(lanes, '_queue_held') as held, \
             mock.patch.object(lanetest, 'identity', return_value=('this start', '/python')), \
             mock.patch.object(lanetest, 'read_bound_command',
                               return_value={'pid': os.getpid(),
                                             'identity': ['an earlier start', '/python']}):
            held.return_value.__enter__.return_value = {'holders': [holder]}
            with self.assertRaisesRegex(lanes.LaneError, 'only the recorded queued command'):
                lanes.launch_slot_child(['/external/sleeper'])
        launch.assert_not_called()

    def test_a_process_that_cannot_be_read_is_not_gone(self):
        """`identity` gives None for a zombie or one past exit. Catches: `_gone` reading a field of
        None, which raises out of a release instead of counting the process as running."""
        with mock.patch.object(lanetest, 'identity', return_value=None):
            self.assertFalse(lanes._gone(os.getpid(), ['a start', '/python']))

    def test_bound_external_signal_boundary_rechecks_all_evidence(self):
        pid = 2147482900
        now = ('Thu Jan  1 00:00:00 1970', '/external/sleeper')
        exe = now[1]
        holder = {'job': 'external-owner', 'slot': 0, 'token': 'run-one',
                  'pid': 2147482901, 'identity': ['wrapper-start', '/wrapper']}
        child = {k: holder[k] for k in ('job', 'slot', 'token')}
        child.update(pid=pid, identity=list(now), exe=exe)
        command = {k: holder[k] for k in ('job', 'slot', 'token')}
        command.update(pid=2147482902, identity=['command-start', '/command'], children=[child])
        lock = str(self.root / '.hylla-run-slot-0.lock')
        sidecar = Path(lanes.slot_command_path(str(self.root), 0))
        queue = self.root / lanes.QUEUE_STATE
        queue.write_text(json.dumps({'holders': [holder]}))
        sent = set()
        self.signals.side_effect = lambda p, sig: sent.add(p)
        for defect in ('none', 'token', 'job', 'slot', 'pid', 'identity', 'exe',
                       'late-token', 'late-identity', 'late-exe', 'closed', 'live', 'malformed'):
            with self.subTest(defect=defect):
                sent.clear()
                self.signals.reset_mock()
                sidecar.write_text(json.dumps(command))
                def ident(p):
                    return None if p in sent else now
                with mock.patch.object(lanetest, 'identity', side_effect=ident), \
                     mock.patch.object(lanetest, 'executable', return_value=exe) as executable, \
                     mock.patch.object(lanetest, 'lease_holders', return_value=[pid]) as holders, \
                     mock.patch.object(lanes, '_run_gone', return_value=True) as gone:
                    if defect in ('token', 'job', 'slot', 'pid', 'identity', 'exe'):
                        damaged = json.loads(json.dumps(command))
                        damaged['children'][0][defect] = 'wrong'
                        sidecar.write_text(json.dumps(damaged))
                    elif defect == 'malformed':
                        sidecar.write_text('{')
                    elif defect == 'closed':
                        holders.return_value = []
                    elif defect == 'live':
                        gone.return_value = False
                    try:
                        binding = lanetest._external_guard('external-owner', lock, str(self.root),
                                                          pid, now, exe)
                    except lanetest.LaneTestError:
                        self.assertNotIn(defect, ('none', 'late-token', 'late-identity', 'late-exe'))
                        self.signals.assert_not_called()
                        continue
                    if defect == 'late-token':
                        damaged = json.loads(json.dumps(command))
                        damaged['token'] = 'later-run'
                        sidecar.write_text(json.dumps(damaged))
                    if defect == 'late-exe':
                        executable.return_value = '/external/replaced'
                    if defect == 'late-identity':
                        ident = lambda p: ('later-start', exe)
                    report = {'kept': [], 'failed': [], 'killed': []}
                    guard = lambda: lanetest._external_guard('external-owner', lock, str(self.root),
                                                             pid, now, exe, binding)
                    with mock.patch.object(lanetest, 'identity', side_effect=ident):
                        lanetest._term_all([(pid, now, 'owned external', guard)], report)
                    if defect == 'none':
                        self.signals.assert_called_once_with(pid, signal.SIGTERM)
                        self.assertEqual(report['killed'], ['owned external'])
                    else:
                        self.signals.assert_not_called()
                        self.assertTrue(report['failed'])

    def witnessed_case(self, count=1, invalidate=None, matched=True):
        job = 'external-owner'
        wrapper = os.getpid()
        witness, command_pid, launch_pid = range(2147482700, 2147482703)
        candidates = list(range(2147482710, 2147482710 + count))
        exe = '/external/sleeper'
        identities = {wrapper: ('wrapper-start', '/wrapper'),
                      witness: ('witness-start', '/witness')}
        identities.update({pid: ('candidate-start', exe) for pid in candidates})
        paths = {pid: identity[1] for pid, identity in identities.items()}
        holder = dict(job=job, slot=0, token='current-run', pid=wrapper,
                      identity=list(identities[wrapper]))
        child = dict(job=job, slot=0, token=holder['token'], pid=launch_pid,
                     identity=['launch-start', exe],
                     exe=exe if matched else '/external/other-program')
        command = dict(job=job, slot=0, token=holder['token'], pid=command_pid,
                       identity=['command-start', '/command'], children=[child],
                       session=witness,
                       witness=dict(pid=witness, session=witness, exe=paths[witness],
                                    identity=list(identities[witness])))
        with lanes.queue_state(str(self.root)) as state:
            state['holders'] = [holder]
            lanes.validate_queue_state(state, str(self.root / lanes.QUEUE_STATE))
        sidecar = Path(lanes.slot_command_path(str(self.root), 0))
        sidecar.write_text(json.dumps(command))
        original = sidecar.read_bytes()
        lock = str(self.root / '.hylla-run-slot-0.lock')
        report = {'kept': [], 'failed': [], 'killed': []}
        phase = 'selection'
        witness_reads = []
        sent = []
        ended_checks = []

        def identity(pid):
            self.assertIn(pid, identities)
            if pid == witness:
                witness_reads.append((phase, identities[pid]))
            return identities[pid]

        def executable(pid):
            self.assertIn(pid, paths)
            return paths[pid]

        def getsid(pid):
            self.assertIn(pid, [witness, *candidates])
            return witness

        def change_witness():
            identities[witness] = ('replacement-start', '/witness')

        def signal_probe(pid, sig):
            if sig == 0:
                self.assertEqual(pid, command_pid)
                ended_checks.append(phase)
                raise ProcessLookupError(pid)
            self.assertEqual(sig, signal.SIGTERM)
            self.assertIn(pid, candidates)
            self.assertNotIn(pid, sent)
            sent.append(pid)
            identities[pid] = None
            if invalidate == 'between' and len(sent) == 1:
                change_witness()

        self.signals.side_effect = signal_probe
        with mock.patch.object(lanetest, 'identity', side_effect=identity), \
             mock.patch.object(lanetest, 'executable', side_effect=executable), \
             mock.patch.object(os, 'getsid', side_effect=getsid), \
             mock.patch.object(lanetest, '_ps', return_value=subprocess.CompletedProcess(
                 [], 0, ''.join(f'{pid}\n' for pid in candidates), '')) as listing, \
             mock.patch.object(subprocess, 'run',
                               side_effect=AssertionError('unmocked process read')), \
             mock.patch.object(lanetest, '_witness_valid',
                               wraps=lanetest._witness_valid) as validate:
            self.assertEqual(lanetest.read_bound_command(str(self.root), holder), command)
            targets = lanetest.witnessed_leftovers(
                job, lock, str(self.root), report, lanetest.PassBound(job, report))
            listing.assert_called_once_with('-axo', 'pid=')
            self.assertEqual(validate.call_count, 1)
            self.assertEqual(witness_reads, [('selection', tuple(command['witness']['identity']))])
            self.assertEqual(ended_checks, ['selection'])
            self.assertEqual(report['failed'], [])
            self.assertEqual([target[0] for target in targets], candidates if matched else [])
            self.assertTrue(all(len(target) == 4 for target in targets))
            if matched:
                self.assertEqual(report['kept'], [])
            else:
                self.assertEqual(len(report['kept']), count)
                self.assertTrue(all(reason == 'no explicit launch binding for this program'
                                    for _, reason in report['kept']))
            phase = 'signal'
            if invalidate == 'before':
                change_witness()
            lanetest._term_all(targets, report)
            self.assertEqual(validate.call_count, 1 + (count if matched else 0))
        expected = [] if not matched or invalidate == 'before' else candidates
        if invalidate == 'between':
            expected = candidates[:1]
        self.assertEqual(sent, expected)
        self.assertEqual([call.args for call in self.signals.call_args_list
                          if call.args[1] != 0], [(pid, signal.SIGTERM) for pid in expected])
        self.assertEqual(len(report['killed']), len(expected))
        self.assertEqual(sidecar.read_bytes(), original)
        self.assertEqual(ended_checks, ['selection'] + (['signal'] * count if matched else []))
        self.assertEqual(len(witness_reads), 1 + (count if matched else 0))
        if invalidate:
            failed, = report['failed']
            refused = candidates[0] if invalidate == 'before' else candidates[1]
            self.assertIn(f'pid {refused} ', failed[0])
            self.assertIn('session witness start/program/session mismatch', failed[1])
            self.assertEqual(witness_reads[-1], ('signal', ('replacement-start', '/witness')))
        else:
            self.assertEqual(report['failed'], [])
            self.assertTrue(all(now == tuple(command['witness']['identity'])
                                for _, now in witness_reads))

    def test_session_witness_changed_after_selection_refuses_term(self):
        self.witnessed_case(invalidate='before')

    def test_session_witness_unchanged_after_selection_allows_one_term(self):
        self.witnessed_case()

    def test_session_witness_changed_after_first_term_refuses_second(self):
        self.witnessed_case(count=2, invalidate='between')

    def test_session_witness_valid_for_both_targets_allows_two_terms(self):
        self.witnessed_case(count=2)

    def test_session_candidate_without_program_binding_is_kept(self):
        self.witnessed_case(matched=False)

    def test_session_candidate_with_program_binding_allows_term(self):
        self.witnessed_case(matched=True)

    def own_witness_report(self, seen_start='witness-start', holder_pid=None,
                           own_start='wrapper-start', sidecar_token='current-run', also_holds=(),
                           holder_job='external-owner', damage=None, identity=None):
        """`lease_leftovers` over one external holder, the run's witness as recorded. This process
        is the slot's holder unless `holder_pid` says another, or `holder_job` names another job;
        `seen_start` is the start `ps` reports for the witness now, and `own_start` for this
        process. `also_holds` are this job's other slots. `damage` runs on the written files, and
        `identity` replaces the reader. The report, and whether the witness was named."""
        job = 'external-owner'
        witness = 2147482800
        lock = str(self.root / '.hylla-run-slot-0.lock')
        wrapper = holder_pid or os.getpid()
        holder = dict(job=holder_job, slot=0, token='current-run', pid=wrapper,
                      identity=['wrapper-start', '/wrapper'])
        others = [dict(job=job, slot=slot, token=f'other-run-{slot}', pid=2147482810 + slot,
                       identity=['other-start', '/other']) for slot in also_holds]
        with lanes.queue_state(str(self.root)) as state:
            state['holders'] = [holder, *others]
            lanes.validate_queue_state(state, str(self.root / lanes.QUEUE_STATE))
        sidecar = Path(lanes.slot_command_path(str(self.root), 0))
        sidecar.write_text(json.dumps(dict(
            job=holder_job, slot=0, token=sidecar_token, pid=2147482801, children=[],
            session=witness, identity=['command-start', '/command'],
            witness=dict(pid=witness, session=witness, exe='/python',
                         identity=['witness-start', '/python']))))
        if damage is not None:
            damage(sidecar)
        identities = {os.getpid(): (own_start, '/wrapper'), witness: (seen_start, '/python')}
        report = {'kept': [], 'failed': [], 'killed': []}
        with mock.patch.object(lanetest, 'lease_holders', return_value=[witness]), \
             mock.patch.object(lanetest, 'identity', side_effect=identity or identities.get), \
             mock.patch.object(lanetest, 'executable', return_value='/python'):
            targets = lanetest.lease_leftovers(job, lock, str(self.root), report)
        self.assertEqual(targets, [])
        return report, any(f'pid {witness} ' in label for label, _ in report['kept'])

    def test_a_holder_with_our_start_but_another_pid_does_not_vouch(self):
        """This process's start matches the holder's, so only the pid check can tell them apart.
        Catches: that check dropped."""
        report, named = self.own_witness_report(holder_pid=os.getpid() + 1)
        self.assertTrue(named, report)

    def test_a_holder_with_our_pid_but_another_start_does_not_vouch(self):
        """A reused pid: the record's holder is gone. Catches: the start check dropped."""
        report, named = self.own_witness_report(own_start='another-start')
        self.assertTrue(named, report)

    def test_a_slow_ps_in_the_own_witness_check_raises_and_says_no_kept_line(self):
        """A slow `ps` says nothing of the witness, and the caller's `could not end` line says so.
        Catches: the timeout swallowed, which brings the false kept line back."""
        witness = 2147482800

        def slow(pid):
            if pid == os.getpid():
                raise lanetest.PsTimeout('ps never answers')
            return ('witness-start', '/python') if pid == witness else None
        with self.assertRaises(lanetest.PsTimeout):
            self.own_witness_report(identity=slow)

    def test_a_sidecar_of_an_older_run_does_not_vouch(self):
        """Its witness is another run's. Catches: the sidecar read with no check of its token."""
        report, named = self.own_witness_report(sidecar_token='older-run')
        self.assertTrue(named, report)

    def test_the_jobs_other_slot_does_not_hide_its_own_witness(self):
        """A job may hold two slots. Catches: the holder chosen by job alone, which finds two and
        brings the false kept line back."""
        report, named = self.own_witness_report(also_holds=(1,))
        self.assertFalse(named, report)

    def test_another_jobs_holder_of_the_slot_does_not_vouch(self):
        """Catches: the holder chosen by slot alone."""
        report, named = self.own_witness_report(holder_job='another-job')
        self.assertTrue(named, report)

    def test_bad_state_or_sidecar_ends_the_pass_with_the_witness_named(self):
        """No proof means no skip, and never a pass that dies. Catches: any of these reads left to
        raise out of the release."""
        state_path = self.root / lanes.QUEUE_STATE

        def gone(_sidecar):
            state_path.unlink()

        def garbled(_sidecar):
            state_path.write_text('{')

        def no_holders(_sidecar):
            state_path.write_text('{}')

        def holder_not_a_record(_sidecar):
            state_path.write_text(json.dumps({'holders': [7]}))

        def no_witness(sidecar):
            command = json.loads(sidecar.read_text())
            del command['witness']
            sidecar.write_text(json.dumps(command))

        def witness_not_a_record(sidecar):
            command = json.loads(sidecar.read_text())
            command['witness'] = 7
            sidecar.write_text(json.dumps(command))
        good = state_path.read_text()
        for damage in (gone, garbled, no_holders, holder_not_a_record, no_witness,
                       witness_not_a_record):
            with self.subTest(damage.__name__):
                report, named = self.own_witness_report(damage=damage)
                self.assertTrue(named, report)
            state_path.write_text(good)

    def test_the_runs_own_witness_is_no_leftover(self):
        """Catches: every run ending on a false `kept pid`."""
        report, named = self.own_witness_report()
        self.assertFalse(named, report)
        self.assertEqual(report['failed'], [])

    def test_a_process_reusing_the_witness_pid_is_still_kept_and_said(self):
        """Catches: a skip by pid alone, which hides a real leftover that took the number."""
        report, named = self.own_witness_report(seen_start='another-start')
        self.assertTrue(named, report)

    def test_another_runs_witness_is_still_kept_and_said(self):
        """A release pass is not that run, and cannot vouch for its witness. Catches: a skip with no
        check that this process holds the slot."""
        report, named = self.own_witness_report(holder_pid=os.getpid() + 1)
        self.assertTrue(named, report)

    def session_scan_report(self, command_pid):
        """`witnessed_leftovers` for this process's own run, its command still reading as live, with
        `command_pid` as the sidecar's command."""
        job = 'external-owner'
        witness = 2147482800
        lock = str(self.root / '.hylla-run-slot-0.lock')
        wrapper = os.getpid()
        holder = dict(job=job, slot=0, token='current-run', pid=wrapper,
                      identity=['wrapper-start', '/wrapper'])
        with lanes.queue_state(str(self.root)) as state:
            state['holders'] = [holder]
            lanes.validate_queue_state(state, str(self.root / lanes.QUEUE_STATE))
        Path(lanes.slot_command_path(str(self.root), 0)).write_text(json.dumps(dict(
            job=job, slot=0, token='current-run', pid=command_pid, children=[], session=witness,
            identity=['command-start', '/command'],
            witness=dict(pid=witness, session=witness, exe='/python',
                         identity=['witness-start', '/python']))))
        identities = {wrapper: ('wrapper-start', '/wrapper'), witness: ('witness-start', '/python')}
        report = {'kept': [], 'failed': [], 'killed': []}
        with mock.patch.object(lanetest, 'identity', side_effect=identities.get), \
             mock.patch.object(lanes, '_gone', return_value=False):
            targets = lanetest.witnessed_leftovers(job, lock, str(self.root), report,
                                                   lanetest.PassBound(job, report))
        self.assertEqual(targets, [])
        return report

    def test_a_command_never_recorded_says_no_session_scan_ran(self):
        """When the second record fails the sidecar still names the witness as the command, and the
        witness outlives the command. Catches: a same-session leftover passing with no scan and no
        line."""
        report = self.session_scan_report(command_pid=2147482800)
        self.assertTrue(any('session scan' in why for _, why in report['kept']), report)

    def test_a_live_command_needs_no_line(self):
        """Control. Catches: every live run reporting a skipped scan."""
        report = self.session_scan_report(command_pid=2147482801)
        self.assertEqual(report, {'kept': [], 'failed': [], 'killed': []})

    def test_real_selector_signals_only_own_build_dir_lease_holder(self):
        own, external, closed, bystander = range(2147482900, 2147482904)
        own_exe = self.root / (reap.LANE_PREFIX + 'external-owner') / 'debug' / 'sleeper'
        paths = {own: str(own_exe), external: str(self.box / 'external' / 'sleeper'),
                 closed: str(own_exe), bystander: str(own_exe)}
        sent = set()
        queries = []
        lock = str(self.root / 'fixture-slot.lock')

        def query(argv, **kwargs):
            queries.append(argv)
            if argv == [lanetest.LSOF, '-t', lock]:
                text = f'{own}\n{external}\n'
            elif argv[:3] == [lanetest.PS, '-o', 'lstart=']:
                text = '' if int(argv[-1]) in sent else 'Thu Jan  1 00:00:00 1970\n'
            elif argv[:3] == [lanetest.PS, '-o', 'comm=']:
                text = paths[int(argv[-1])] + '\n'
            elif argv[:3] == [lanetest.PS, '-o', 'stat=']:
                text = 'S\n'
            elif argv[0] == lanetest.LSOF and argv[1:3] == ['-a', '-p']:
                pid = int(argv[3])
                self.assertEqual(argv[4:], ['-d', 'txt', '-Ffn'])
                text = f'p{pid}\nftxt\nn{paths[pid]}\n'
            else:
                raise AssertionError(f'unexpected process query: {argv!r}')
            return subprocess.CompletedProcess(argv, 0,
                                               text if kwargs.get('text') else text.encode(),
                                               '' if kwargs.get('text') else b'')

        report = {'kept': [], 'failed': [], 'killed': []}
        self.signals.side_effect = lambda pid, sig: sent.add(pid)
        with mock.patch.object(subprocess, 'run', side_effect=query):
            self.assertEqual(lanetest.stop_lease_leftovers('external-owner', lock,
                                                          str(self.root), report), 1)
        self.signals.assert_called_once_with(own, signal.SIGTERM)
        self.assertEqual(report['failed'], [])
        self.assertEqual(len(report['killed']), 1)
        self.assertIn(f'pid {own} ', report['killed'][0])
        kept, = report['kept']
        self.assertIn(f'pid {external} ', kept[0])
        self.assertIn('outside', kept[1])
        self.assertFalse(any(str(pid) in argv for pid in (closed, bystander)
                             for argv in queries))


if __name__ == '__main__':
    unittest.main()
