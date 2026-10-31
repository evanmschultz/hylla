"""External lease holders stay unclaimed until a launch-ownership binding exists.

Real fixtures exit through private go files, including on failed assertions. All
signal calls are intercepted; no fixture requires Xcode, a simulator, or git.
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
exe, folder = sys.argv[1:]
folder = pathlib.Path(folder)
children = [subprocess.Popen([exe, str(folder / name), str(folder / 'stop')],
                            close_fds=closed, start_new_session=True,
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL)
            for name, closed in [('inherited', False), ('closed', True)]]
(folder / 'children').write_text(json.dumps([p.pid for p in children]))
deadline = time.monotonic() + 30
while not (folder / 'command-go').exists():
    if time.monotonic() >= deadline:
        sys.exit(5)
    time.sleep(.02)
"""

RUNNER = """
import sys
from unittest import mock
sys.path.insert(0, sys.argv[1])
import lanes, os
root, job, exe, command = sys.argv[2:]
lanes.queue_cwd = lambda *a, **k: root
lanes.run_set = lambda *a, **k: 'workspace'
# PDFium is outside this process-ownership test; its normal locator invokes git.
lanes.pdfium_env = lambda *a, **k: {}
# Signal-free fixture: even a broadened cleanup selector cannot hit the host.
def no_signal(pid, sig):
    if sig != 0:
        raise AssertionError(('unexpected signal', pid, sig))
with mock.patch.object(os, 'kill', side_effect=no_signal):
    sys.exit(lanes.queued_run(job, [sys.executable, '-B', '-c', command, exe, root],
                             root=root, load=lambda: (0, 0, 0), sample_s=.02))
"""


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
        reap.init_root(str(self.root), repo=str(self.box / 'no-repo'))
        lanes.show_queue(str(self.root), {'slots': 1, 'load_limit': 1000000.,
                                        'poll_s': .02, 'wait_s': 5.}, out=lambda _: None)

    def wait_for(self, check, label):
        deadline = time.monotonic() + 15
        while not check():
            self.assertLess(time.monotonic(), deadline, label)
            time.sleep(.02)

    def external_run(self, desired_cleanup=False):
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
            wrapper = subprocess.Popen(
                [sys.executable, '-B', '-c', RUNNER, str(Path(__file__).parent),
                 str(self.root), 'external-owner', str(exe), COMMAND],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.wait_for(lambda: all((self.root / name).exists()
                                     for name in ('children', 'inherited', 'closed')),
                          'both executable children ready')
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
            self.wait_for(command_record.exists, 'queued command identity recorded')
            record = json.loads(command_record.read_text())
            self.assertEqual(record['token'], holder['token'])
            self.assertEqual(lanetest.identity(record['pid']), tuple(record['identity']))
            lock = str(self.root / f".hylla-run-slot-{holder['slot']}.lock")
            holders = lanetest.lease_holders(lock)
            self.assertIn(record['pid'], holders)
            self.assertIn(inherited, holders)
            self.assertNotIn(closed, holders)
            self.assertNotIn(bystander.pid, holders)
            (self.root / 'command-go').touch()
            stdout, stderr = wrapper.communicate(timeout=30)
            self.assertEqual(wrapper.returncode, 0, (stdout, stderr))
            self.assertIsNone(lanetest.identity(record['pid']))
            report = {'kept': [], 'failed': [], 'killed': []}
            self.assertEqual(lanetest.lease_leftovers('external-owner', lock,
                                                    str(self.root), report), [])
            kept, = report['kept']
            self.assertIn(f'pid {inherited} ', kept[0])
            self.assertIn("outside external-owner's build dirs", kept[1])
            self.assertEqual(report['failed'], [])
            self.assertIn(f'pid {inherited}', stdout)
            self.assertIn('kept', stdout)
            for pid in (closed, bystander.pid):
                self.assertEqual(lanetest.identity(pid), identities[pid])
                self.assertFalse(any(f'pid {pid} ' in label for label, _ in report['kept']))
            self.signals.assert_not_called()
            if desired_cleanup:
                self.assertIsNone(lanetest.identity(inherited),
                                  'STEP1 desired red: external new-launch cleanup needs '
                                  'a production ownership binding; lease alone keeps it')
            else:
                self.assertEqual(lanetest.identity(inherited), identities[inherited])
        finally:
            # Only private barrier files end fixtures. No TERM/KILL, groups, or host PID guesses.
            (self.root / 'command-go').touch()
            (self.root / 'stop').touch()
            if wrapper is not None:
                wrapper.communicate(timeout=90)
            self.assertEqual(bystander.wait(timeout=65), 0)
            for pid in children:
                self.wait_for(lambda pid=pid: lanetest.identity(pid) is None,
                              f'owned child {pid} exited through stop barrier')

    def test_new_external_launch_kept_closed_fds_and_bystander_unclaimed(self):
        self.external_run()

    def test_new_external_launch_cleanup_requires_ownership_binding(self):
        self.external_run(desired_cleanup=True)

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
