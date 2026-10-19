"""Admission must keep waiters alive and respect declared priority without preemption."""
import os
import json
import math
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(__file__))
import lanes
import lanes_test as existing
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(__file__)), 'hooks'))
from queue_guard_test import Guard
from queue_guard_regression_test import Bypasses


class Admission(unittest.TestCase):
    def setUp(self):
        # Admission tests use synthetic job names; cwd enforcement has its own real CLI test.
        if self._testMethodName != 'test_run_folder_is_confined_to_the_registered_job_lane':
            resolver = patch.object(lanes, 'queue_cwd', return_value=existing.BOX)
            resolver.start()
            self.addCleanup(resolver.stop)

    def test_run_folder_is_confined_to_the_registered_job_lane(self):
        lane = lanes._lane_path(lanes.reap.REPO, 'queueguard')
        app = os.path.join(lane, 'app')
        with patch.object(lanes.worktrees, 'list_worktrees', return_value=[{'worktree': lane}]), \
                patch.object(lanes.os.path, 'isdir', return_value=True):
            self.assertEqual(lanes.queue_cwd('queueguard', caller=lanes.reap.REPO), os.path.realpath(lane))
            self.assertEqual(lanes.queue_cwd('queueguard', caller=app), os.path.realpath(app))
            self.assertEqual(lanes.queue_cwd('queueguard', caller=lanes._lane_path(lanes.reap.REPO, 'other')), os.path.realpath(lane))
        with patch.object(lanes.worktrees, 'list_worktrees', return_value=[]):
            with self.assertRaises(lanes.LaneError):
                lanes.queue_cwd('queueguard')

    def test_legacy_schema_survives_policy_writes(self):
        root = existing.queue_root()
        lanes.queue_priority('urgent', 8, root=root, out=lambda _: None)
        with open(os.path.join(root, lanes.QUEUE_STATE)) as source:
            state = json.load(source)
        self.assertEqual(set(state), {'settings', 'holders', 'waiters'})
        self.assertTrue(all(type(v) in (int, float) and math.isfinite(v) and v > 0
                            for v in state['settings'].values()))
        lanes.show_queue(root, {'wait_s': None}, out=lambda _: None)
        with open(os.path.join(root, lanes.QUEUE_STATE)) as source:
            state = json.load(source)
        self.assertIsInstance(state['settings']['wait_s'], (int, float))
        old_source = subprocess.run(['git', '-C', os.path.dirname(lanes.__file__),
            'show', 'HEAD:.claude/tools/lanes.py'], check=True, capture_output=True, text=True).stdout
        namespace = {'__name__': 'legacy_queue_probe', '__file__': lanes.__file__}
        exec(compile(old_source, 'legacy_lanes.py', 'exec'), namespace)
        with namespace['queue_state'](root) as state:
            namespace['queue_settings'](state['settings'])
        self.assertEqual(lanes.queue_policy(root),
                         {'priorities': {'urgent': 8}, 'no_deadline': True})

    def test_default_wait_survives_two_hours(self):
        import tempfile
        root = tempfile.mkdtemp(dir=existing.BOX, prefix='new-queue-')
        lanes.reap.init_root(root)
        os.environ[lanes.reap.SCRATCH_VAR] = root
        lanes.show_queue(root, out=lambda _: None)
        self.assertTrue(lanes.queue_policy(root)['no_deadline'])
        ticks = [0]
        result = lanes.queued_run('longwait', [sys.executable, '-c', 'exit(7)'], root=root,
            load=lambda: (40 if ticks[0] < 8000 else 0, 0, 0),
            sleep=lambda _: ticks.__setitem__(0, ticks[0] + 4000),
            clock=lambda: ticks[0], out=lambda _: None)
        self.assertEqual((result, ticks[0]), (7, 8000))

    def test_priority_overtakes_live_head_but_equal_stays_fifo(self):
        root = existing.queue_root()
        identity = list(lanes.lanetest.identity(os.getpid()))
        head = {'pid': os.getpid(), 'identity': identity, 'job': 'head', 'token': 'priority-v1:head'}
        with lanes.queue_state(root) as state:
            state['waiters'].append(head)
        lanes.queue_priority('urgent', 10, root=root, out=lambda _: None)
        self.assertEqual(lanes.queued_run('urgent', [sys.executable, '-c', 'exit(0)'],
            root=root, load=lambda: (0, 0, 0), out=lambda _: None), 0)
        with lanes.queue_state(root) as state:
            self.assertEqual(state['waiters'], [head])
        lanes.queue_priority('head', 10, root=root, out=lambda _: None)
        ticks = [0]
        with self.assertRaises(lanes.LaneError):
            lanes.queued_run('urgent', ['never-start'], root=root, load=lambda: (0, 0, 0),
                sleep=lambda _: ticks.__setitem__(0, 20), clock=lambda: ticks[0],
                out=lambda _: None)

    def test_priority_change_while_waiting_and_load_limit(self):
        root = existing.queue_root()
        with lanes.queue_state(root) as state:
            state['waiters'].append({'pid': os.getpid(),
                'identity': list(lanes.lanetest.identity(os.getpid())),
                'job': 'head', 'token': 'priority-v1:head'})
        ticks = [0]
        def sleep(_):
            ticks[0] += 1
            if ticks[0] == 1:
                lanes.queue_priority('promoted', 99, root=root, out=lambda _: None)
        result = lanes.queued_run('promoted', [sys.executable, '-c', 'exit(0)'],
            root=root, load=lambda: (40 if ticks[0] < 2 else 0, 0, 0),
            sleep=sleep, clock=lambda: ticks[0], out=lambda _: None)
        self.assertEqual((result, ticks[0]), (0, 2))

    def test_legacy_ticket_forces_fifo_and_breaks_mixed_version_cycle(self):
        low = {'job': 'new-low', 'token': 'priority-v1:low'}
        old = {'job': 'old-high', 'token': 'legacy-token'}
        state = {'waiters': [low, old]}
        policy = {'priorities': {'old-high': 99}}
        self.assertEqual(lanes.queue_order(state, policy), [low, old])
        state['waiters'] = [old, low]
        self.assertEqual(lanes.queue_order(state, {'priorities': {'new-low': 100}}), [old, low])
        old['token'] = 'priority-v1:high'
        self.assertEqual(lanes.queue_order(state, {'priorities': {'new-low': 100}}), [low, old])

    def test_live_slot_increase_admits_waiter(self):
        root = existing.queue_root()
        held = lanes.queue_slot(root, 0)
        ticks = [0]
        def sleep(_):
            ticks[0] += 1
            lanes.show_queue(root, {'slots': 2, 'load_limit': 50}, out=lambda _: None)
        try:
            with patch.object(lanes, 'queue_cwd', return_value=os.getcwd()):
                result = lanes.queued_run('live-settings', [sys.executable, '-c', 'exit(0)'],
                    root=root, load=lambda: (40, 0, 0), sleep=sleep,
                    clock=lambda: ticks[0], out=lambda _: None)
            self.assertEqual((result, ticks[0]), (0, 1))
            self.assertIsNone(lanes.queue_slot(root, 0))
        finally:
            held.close()

    def test_live_load_limit_change_admits_waiter(self):
        root = existing.queue_root()
        ticks = [0]
        def sleep(_):
            ticks[0] += 1
            lanes.show_queue(root, {'load_limit': 50}, out=lambda _: None)
        result = lanes.queued_run('load-live', [sys.executable, '-c', 'exit(0)'],
            root=root, load=lambda: (40, 0, 0), sleep=sleep,
            clock=lambda: ticks[0], out=lambda _: None)
        self.assertEqual((result, ticks[0]), (0, 1))

    def test_live_slot_decrease_keeps_high_holder_and_blocks_overadmission(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'slots': 3}, out=lambda _: None)
        leases = [lanes.queue_slot(root, n) for n in (0, 2)]
        identity = list(lanes.lanetest.identity(os.getpid()))
        with lanes.queue_state(root) as state:
            state['holders'] = [{'pid': os.getpid(), 'identity': identity,
                'job': f'holder-{n}', 'token': f'holder-{n}', 'slot': n} for n in (0, 2)]
        lanes.show_queue(root, {'slots': 1}, out=lambda _: None)
        ticks = [0]
        def sleep(_):
            ticks[0] += 1
            state = existing.queue_snapshot(root)
            self.assertEqual(len(state['holders']), 3 - ticks[0])
            self.assertEqual(state['holders'][-1]['slot'], 2)
            self.assertIsNone(lanes.queue_slot(root, 2))
            leases[ticks[0] - 1].close()
        try:
            result = lanes.queued_run('after-decrease', [sys.executable, '-c', 'exit(0)'],
                root=root, load=lambda: (0, 0, 0), sleep=sleep,
                clock=lambda: ticks[0], out=lambda _: None)
            self.assertEqual((result, ticks[0]), (0, 2))
            self.assertFalse(existing.queue_snapshot(root)['holders'])
        finally:
            for lease in leases:
                lease.close()

    def test_existing_finite_setting_is_preserved(self):
        root = existing.queue_root()
        lanes.queue_priority('any-job', -2, root=root, out=lambda _: None)
        with lanes.queue_state(root) as state:
            self.assertEqual(state['settings']['wait_s'], 15)

    def test_holder_inspection_only_on_notes(self):
        root = existing.queue_root()
        ticks = [0]
        lease = lanes.queue_slot(root, 0)
        try:
            with lanes.queue_state(root) as state:
                state['holders'].append({'pid': os.getpid(),
                    'identity': list(lanes.lanetest.identity(os.getpid())),
                    'job': 'holder', 'token': 'holder', 'slot': 0})
                state['settings']['wait_s'] = 125
            with patch.object(lanes, 'queue_holder', return_value='holder') as inspect:
                with self.assertRaises(lanes.LaneError):
                    lanes.queued_run('waiter', ['never-start'], root=root,
                        load=lambda: (0, 0, 0), clock=lambda: ticks[0],
                        sleep=lambda _: ticks.__setitem__(0, ticks[0] + 5),
                        out=lambda _: None)
                self.assertEqual(inspect.call_count, 4)
        finally:
            lease.close()


class RegisteredCwd(unittest.TestCase):
    def test_real_cli_child_uses_assigned_lane_and_missing_lane_never_runs(self):
        import shutil
        import tempfile
        base = tempfile.mkdtemp(dir=existing.BOX, prefix='cwd-cli-')
        repo = os.path.join(base, 'main')
        os.makedirs(repo)
        tools = os.path.join(repo, '.claude', 'tools')
        shutil.copytree(existing.TOOLS, tools, ignore=shutil.ignore_patterns('__pycache__'))
        existing.write(os.path.join(repo, 'app', 'fixture'), 'cwd fixture\n')
        existing.git('init', '-q', '-b', 'main', cwd=repo)
        existing.git('config', 'user.name', 'Queue Test', cwd=repo)
        existing.git('config', 'user.email', 'test@example.invalid', cwd=repo)
        existing.git('add', '.claude/tools', 'app/fixture', cwd=repo)
        existing.git('commit', '-q', '-m', 'test: queue cwd fixture', cwd=repo)
        lane = lanes._lane_path(repo, 'assigned')
        other = lanes._lane_path(repo, 'other')
        for path in (lane, other):
            existing.git('worktree', 'add', '--detach', path, 'HEAD', cwd=repo)
        root = existing.queue_root()
        lanes.show_queue(root, {'load_limit': 1000000}, out=lambda _: None)
        env = {**os.environ, lanes.reap.SCRATCH_VAR: root}
        for caller, expected in ((repo, lane), (os.path.join(lane, 'app'),
                                  os.path.join(lane, 'app')), (other, lane)):
            with self.subTest(caller=caller):
                result = subprocess.run([sys.executable, '-B', os.path.join(tools, 'lanes.py'),
                    'run', 'assigned', '--', sys.executable, '-c',
                    'import os; print("CHILD_CWD=" + os.getcwd())'], cwd=caller,
                    env=env, capture_output=True, text=True, timeout=15)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn('CHILD_CWD=' + os.path.realpath(expected), result.stdout.splitlines())
        marker = os.path.join(root, 'must-not-run')
        result = subprocess.run([sys.executable, '-B', os.path.join(tools, 'lanes.py'),
            'run', 'missing', '--', sys.executable, '-c',
            f'import pathlib; pathlib.Path({marker!r}).touch()'], cwd=repo,
            env=env, capture_output=True, text=True, timeout=15)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('no registered lane', result.stderr)
        self.assertFalse(os.path.exists(marker))
        self.assertFalse(existing.queue_snapshot(root)['waiters'])


if __name__ == '__main__':
    unittest.main()
