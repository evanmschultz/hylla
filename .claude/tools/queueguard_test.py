"""Admission must keep waiters alive and respect declared priority without preemption."""
import os
import json
import math
import shlex
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(__file__))
import lanes
import lanes_test as existing
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(__file__)), 'hooks'))
import queue_guard
from queue_guard_test import Guard
from queue_guard_regression_test import Bypasses

# A run refuses a target dir outside its root, and the suite's own (the lane's) is outside every
# case's root; the budget vars are the run's to set.
for _name in lanes._hook('cargo_target_guard').TARGET_VARS + lanes.BUDGET_VARS:
    os.environ.pop(_name, None)


def legacy_reader():
    source = subprocess.run(['git', '-C', os.path.dirname(lanes.__file__), 'show',
        '7a0ba1278ac4f46b748e97ac3dfc191dc5ef3129:.claude/tools/lanes.py'],
        check=True, capture_output=True, text=True).stdout
    namespace = {'__name__': 'legacy_queue_probe', '__file__': lanes.__file__}
    exec(compile(source, 'legacy_lanes.py', 'exec'), namespace)
    return namespace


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
        namespace = legacy_reader()
        with namespace['queue_state'](root) as state:
            namespace['queue_settings'](state['settings'])
        self.assertEqual(lanes.queue_policy(root),
                         {'priorities': {'urgent': 8}, 'no_deadline': True})

    def test_budget_capacity_public_roundtrip_and_run(self):
        root = existing.queue_root()
        # A host of 48 cores, so 24 is a capacity the host could run.
        with patch.object(lanes.reap, '_root', return_value=root), \
                patch.object(lanes.os, 'cpu_count', return_value=48):
            self.assertEqual(lanes.main(['queue', '--budget-capacity', '24']), 0)
        lines = []
        lanes.show_queue(root, out=lines.append)
        self.assertTrue(any('"budget_capacity": 24' in line for line in lines))
        self.assertEqual(lanes.budget_capacity(root, cores=12), 24)
        self.assertEqual(lanes.run_budget(6, capacity=24), 4)
        for holders, capacity, expected in ((1, 24, 24), (2, 24, 12), (25, 24, 1),
                                             (3, 1, 1), (3, 8, 2)):
            self.assertEqual(lanes.run_budget(holders, capacity=capacity), expected)
        command, dump = existing.env_probe(root)
        self.assertEqual(lanes.queued_run('capacity', command, root=root,
            load=lambda: (0, 0, 0), cores=12, environ={'PATH': os.environ['PATH']},
            out=lambda _: None), 0)
        with open(dump) as source:
            env = json.load(source)
        self.assertEqual(env['CARGO_BUILD_JOBS'], '24')
        self.assertEqual(env['PLAYWRIGHT_WORKERS'], '6')
        with lanes.queue_history(root) as history:
            self.assertEqual(history['rows'][-1]['budget'], 24)
        self.assertEqual(existing.queue_snapshot(root)['settings']['slots'], 1)
        lanes.show_queue(root, {'slots': 2}, out=lambda _: None)
        leases = existing.held_by(root, 1)
        try:
            self.assertEqual(lanes.queued_run('capacity', command, root=root,
                load=lambda: (0, 0, 0), cores=12, environ={'PATH': os.environ['PATH']},
                out=lambda _: None), 0)
            with lanes.queue_history(root) as history:
                self.assertEqual(history['rows'][-1]['budget'], 12)
        finally:
            for lease in leases:
                lease.close()

    def test_budget_uses_the_recorded_holder_share(self):
        self.assertEqual(lanes.run_budget(7, capacity=24), 3)
        self.assertEqual(lanes.run_budget(1, capacity=24), 24)
        self.assertEqual(lanes.run_budget(2, capacity=24), 12)
        self.assertEqual(lanes.run_budget(30, capacity=3), 1)

    def test_admission_line_says_the_budget_and_why(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 24, 'slots': 4}, out=lambda _: None,
                         cores=48)
        command, _ = existing.env_probe(root)
        lines = []
        self.assertEqual(lanes.queued_run('capacity', command, root=root,
            load=lambda: (0, 0, 0), cores=12, environ={'PATH': os.environ['PATH']},
            out=lines.append), 0)
        admitted = [line for line in lines if ': admitted;' in line]
        self.assertTrue(any('budget 24 (capacity 24 / 1 holder(s) = 24)' in line
                            for line in admitted), lines)

    def test_admission_with_more_holders_than_slots_waits_and_a_last_slot_gets_its_share(self):
        # Admission needs every holder in a slot, so seven holders on four slots admit no run.
        # The last of four slots gets capacity // slots through the real admission path.
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 12, 'slots': 4, 'load_limit': 1000000.0},
                         out=lambda _: None)
        command, _ = existing.env_probe(root)
        leases = existing.held_by(root, 7)
        ticks = [0]
        try:
            with self.assertRaisesRegex(lanes.LaneError, 'waited 15s'):
                lanes.queued_run('capacity', command, root=root, load=lambda: (0, 0, 0),
                    sleep=lambda _: ticks.__setitem__(0, ticks[0] + 20),
                    clock=lambda: ticks[0], cores=12,
                    environ={'PATH': os.environ['PATH']}, out=lambda _: None)
        finally:
            for lease in leases:
                lease.close()
        leases = existing.held_by(root, 3)
        try:
            self.assertEqual(lanes.queued_run('capacity', command, root=root,
                load=lambda: (0, 0, 0), cores=12, environ={'PATH': os.environ['PATH']},
                out=lambda _: None), 0)
            with lanes.queue_history(root) as history:
                self.assertEqual(history['rows'][-1]['budget'], 3)
        finally:
            for lease in leases:
                lease.close()

    def test_slot_share_refuses_changes_before_writing_any_declaration(self):
        for changes in (
            {'budget_capacity': 3, 'slots': 4, 'wait_s': None},
            {'budget_capacity': 3, 'wait_s': None},
            {'slots': 5, 'wait_s': None},
        ):
            with self.subTest(changes=changes):
                root = existing.queue_root()
                lanes.show_queue(root, {'budget_capacity': 12, 'slots': 4},
                                 cores=12, out=lambda _: None)
                paths = [os.path.join(root, name) for name in
                         (lanes.QUEUE_STATE, lanes.QUEUE_BUDGET)]
                before = {}
                for path in paths:
                    with open(path, 'rb') as source:
                        before[path] = source.read()
                policy = lanes.queue_policy(root)
                with self.assertRaisesRegex(lanes.LaneError, 'slots'):
                    lanes.show_queue(root, changes, cores=12, out=lambda _: None)
                for path in paths:
                    with open(path, 'rb') as source:
                        self.assertEqual(source.read(), before[path])
                self.assertEqual(lanes.queue_policy(root), policy)

    def test_slot_share_accepts_the_boundary_and_a_joint_reduction(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 12, 'slots': 4},
                         cores=12, out=lambda _: None)
        lanes.show_queue(root, {'budget_capacity': 3, 'slots': 1},
                         cores=12, out=lambda _: None)
        self.assertEqual(lanes.budget_capacity(root, cores=12), 3)
        self.assertEqual(existing.queue_snapshot(root)['settings']['slots'], 1)

    def test_budget_capacity_above_the_cores_is_refused_at_the_queue_command(self):
        root = existing.queue_root()
        cores = os.cpu_count() or 1
        with patch.object(lanes.reap, '_root', return_value=root):
            with self.assertRaisesRegex(lanes.LaneError, rf'{cores} cores'):
                lanes.main(['queue', '--budget-capacity', str(cores + 1)])
            self.assertEqual(lanes.budget_capacity(root, cores=cores), cores)
            self.assertEqual(lanes.main(['queue', '--budget-capacity', str(cores)]), 0)
        self.assertEqual(lanes.budget_capacity(root, cores=cores), cores)

    def test_budget_capacity_defaults_and_rejects_invalid_data(self):
        root = existing.queue_root()
        self.assertEqual(lanes.budget_capacity(root, cores=12), 12)
        self.assertEqual(lanes.run_budget(6, cores=12), 2)
        with patch.object(lanes.os, 'cpu_count', return_value=8):
            self.assertEqual(lanes.budget_capacity(root), 8)
        with patch.object(lanes.os, 'cpu_count', return_value=None):
            self.assertEqual(lanes.budget_capacity(root), 1)
        for value in (True, 0, -1, 1.5, '24'):
            with self.assertRaises(lanes.LaneError):
                lanes.run_budget(2, capacity=value)
        for value in (None, True, 0, -1, 1.5, '24', float('inf'), float('nan')):
            with self.subTest(value=value):
                with self.assertRaises(lanes.LaneError):
                    lanes.show_queue(root, {'budget_capacity': value}, out=lambda _: None)
        for data in ({}, {'budget_capacity': 0}, {'budget_capacity': True},
                     {'budget_capacity': 24, 'unknown': 1}):
            with open(os.path.join(root, lanes.QUEUE_BUDGET), 'w') as target:
                json.dump(data, target)
            with self.assertRaises(lanes.LaneError):
                lanes.budget_capacity(root, cores=12)

    def test_budget_capacity_rejects_malformed_persisted_json(self):
        root = existing.queue_root()
        path = os.path.join(root, lanes.QUEUE_BUDGET)
        with open(path, 'w') as target:
            target.write('{"budget_capacity":')
        with self.assertRaisesRegex(lanes.LaneError, 'cannot read run budget capacity'):
            lanes.budget_capacity(root, cores=12)
        with open(path, 'w') as target:
            json.dump({'budget_capacity': 24}, target)
        self.assertEqual(lanes.budget_capacity(root, cores=12), 24)

    def test_budget_capacity_refuses_change_with_only_waiters(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 24}, out=lambda _: None, cores=48)
        waiter = {'pid': os.getpid(),
                  'identity': list(lanes.lanetest.identity(os.getpid())),
                  'job': 'capacity-waiter', 'token': 'priority-v1:capacity-waiter'}
        with lanes.queue_state(root) as state:
            self.assertEqual(state['holders'], [])
            state['waiters'].append(waiter)
        with self.assertRaisesRegex(lanes.LaneError, 'only while the queue is idle'):
            lanes.show_queue(root, {'budget_capacity': 48}, out=lambda _: None, cores=48)
        self.assertEqual(lanes.budget_capacity(root, cores=12), 24)
        with lanes.queue_state(root) as state:
            self.assertEqual(state['holders'], [])
            self.assertEqual(state['waiters'], [waiter])
            state['waiters'].clear()
        lanes.show_queue(root, {'budget_capacity': 48}, out=lambda _: None, cores=48)
        self.assertEqual(lanes.budget_capacity(root, cores=12), 48)

    def test_budget_capacity_bounds_explicit_commands_before_wait(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 3}, out=lambda _: None)
        def must_not_wait():
            self.fail('over-capacity command reached admission')
        with self.assertRaisesRegex(lanes.LaneError, 'before the wait'):
            lanes.queued_run('capacity', ['env', 'CARGO_BUILD_JOBS=4',
                sys.executable, '-c', 'exit(0)'], root=root, load=must_not_wait,
                cores=12, environ={'PATH': os.environ['PATH']}, out=lambda _: None)
        lanes.show_queue(root, {'budget_capacity': 24}, out=lambda _: None, cores=48)
        self.assertEqual(lanes.queued_run('capacity', ['env', 'CARGO_BUILD_JOBS=24',
            sys.executable, '-c', 'exit(0)'], root=root, load=lambda: (0, 0, 0),
            cores=12, environ={'PATH': os.environ['PATH']}, out=lambda _: None), 0)

    def test_budget_capacity_keeps_legacy_readers_and_active_runs(self):
        root = existing.queue_root()
        lanes.show_queue(root, {'budget_capacity': 24}, out=lambda _: None, cores=48)
        namespace = legacy_reader()
        self.assertNotIn('budget_capacity', namespace)
        self.assertEqual(namespace['run_budget'](1, cores=12), 12)
        with namespace['queue_state'](root) as state:
            self.assertEqual(state, {'settings': {'load_limit': 36.0, 'slots': 1,
                'wait_s': 15.0, 'poll_s': 0.02}, 'holders': [], 'waiters': []})
            self.assertIsNone(namespace['queue_settings'](state['settings']))
        self.assertEqual(namespace['queue_policy'](root),
                         {'priorities': {}, 'no_deadline': False})
        with patch.dict(os.environ):
            incompatible = existing.queue_root()
        with lanes.queue_state(incompatible) as state:
            state['settings']['budget_capacity'] = 24
        with self.assertRaisesRegex(namespace['LaneError'],
                'settings must declare load_limit, slots, wait_s and poll_s'):
            with namespace['queue_state'](incompatible):
                self.fail('legacy reader accepted capacity in its strict settings schema')
        self.assertEqual(lanes.budget_capacity(root, cores=12), 24)
        leases = existing.held_by(root, 1)
        try:
            with self.assertRaises(lanes.LaneError):
                lanes.show_queue(root, {'budget_capacity': 48}, out=lambda _: None, cores=48)
            self.assertEqual(lanes.budget_capacity(root, cores=12), 24)
        finally:
            for lease in leases:
                lease.close()

    def test_default_wait_survives_two_hours(self):
        import tempfile
        root = tempfile.mkdtemp(dir=existing.BOX, prefix='new-queue-')
        lanes.reap.init_root(root)
        os.environ[lanes.reap.SCRATCH_VAR] = root
        existing.permissive_guards(root)
        lanes.show_queue(root, out=lambda _: None)
        self.assertTrue(lanes.queue_policy(root)['no_deadline'])
        ticks = [0]
        result = lanes.queued_run('longwait', [sys.executable, '-c', 'exit(7)'], root=root,
            load=lambda: (0, 40 if ticks[0] < 8000 else 0, 0),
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
            root=root, load=lambda: (0, 40 if ticks[0] < 2 else 0, 0),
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
                    root=root, load=lambda: (0, 40, 0), sleep=sleep,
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
            root=root, load=lambda: (0, 40, 0), sleep=sleep,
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

    def test_a_free_slot_waits_until_the_newest_holder_has_run_one_admission_gap(self):
        # The herd: load5 lags a burst, so with free slots and a low load5 every waiter used to
        # start within a few polls. A holder admitted moments ago keeps the next waiter out until
        # load5 has had one gap to see it.
        root = existing.queue_root()
        lanes.show_queue(root, {'slots': 6, 'budget_capacity': 18},
                             cores=18, out=lambda _: None)
        lease = lanes.queue_slot(root, 0)
        base = 1_800_000_000
        ticks = [0]
        try:
            with lanes.queue_state(root) as state:
                state['holders'].append({'pid': os.getpid(),
                    'identity': list(lanes.lanetest.identity(os.getpid())),
                    'job': 'fresh', 'token': 'priority-v1:fresh', 'slot': 0})
            lanes.history_write(root, {'token': 'priority-v1:fresh', 'job': 'fresh',
                'admitted_at': lanes._stamp(base)})
            result = lanes.queued_run('next', [sys.executable, '-c', 'exit(0)'], root=root,
                load=lambda: (0, 0, 0), clock=lambda: ticks[0],
                sleep=lambda _: ticks.__setitem__(0, ticks[0] + 1),
                wall=lambda: base + 10 * ticks[0], cores=18, out=lambda _: None)
            self.assertEqual((result, 10 * ticks[0]), (0, 60))
        finally:
            lease.close()

    def test_a_holder_admitted_one_gap_ago_or_with_no_record_or_an_ended_run_keeps_no_waiter_out(self):
        base = 1_800_000_000
        # Each scenario: the holders' jobs, and the history rows by job and age in seconds.
        # A run that started a moment ago and has already ended holds no slot.
        for holders, rows in ((('unrecorded',), {}),
                              (('aged',), {'aged': 60, 'ended': 0})):
            root = existing.queue_root()
            lanes.show_queue(root, {'slots': 6, 'budget_capacity': 18},
                             cores=18, out=lambda _: None)
            leases = [lanes.queue_slot(root, n) for n in range(len(holders))]
            try:
                with lanes.queue_state(root) as state:
                    for n, job in enumerate(holders):
                        state['holders'].append({'pid': os.getpid(),
                            'identity': list(lanes.lanetest.identity(os.getpid())),
                            'job': job, 'token': f'priority-v1:{job}', 'slot': n})
                for job, age in rows.items():
                    lanes.history_write(root, {'token': f'priority-v1:{job}', 'job': job,
                        'admitted_at': lanes._stamp(base - age)})
                self.assertEqual(lanes.queued_run('next', [sys.executable, '-c', 'exit(0)'],
                    root=root, load=lambda: (0, 0, 0), sleep=lambda _: self.fail(f'waited: {holders}'),
                    wall=lambda: base, cores=18, out=lambda _: None), 0)
            finally:
                for lease in leases:
                    lease.close()

    def test_reading_the_admission_gap_never_rewrites_the_history(self):
        # Every waiter reads the gap on each poll; a rewrite per poll is a file event per poll.
        root = existing.queue_root()
        lanes.history_write(root, {'token': 'priority-v1:held', 'job': 'held',
            'admitted_at': lanes._stamp(1_800_000_000)})
        path = os.path.join(root, lanes.QUEUE_HISTORY)
        before = os.stat(path)
        held = [{'token': 'priority-v1:held'}]
        self.assertEqual(lanes.admit_gap_left(root, held, 1_800_000_010), 50)
        after = os.stat(path)
        self.assertEqual((after.st_ino, after.st_mtime_ns), (before.st_ino, before.st_mtime_ns))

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


def tool_repo(prefix):
    """(base, repo, tools): a committed repository carrying this checkout's tools, so a real CLI
    run resolves ITS worktrees and never this machine's."""
    import shutil
    import tempfile
    base = tempfile.mkdtemp(dir=existing.BOX, prefix=prefix)
    repo = os.path.join(base, 'main')
    os.makedirs(repo)
    tools = os.path.join(repo, '.claude', 'tools')
    shutil.copytree(existing.TOOLS, tools, ignore=shutil.ignore_patterns('__pycache__'))
    # A queued run judges its cargo by the hooks' own rule.
    shutil.copytree(os.path.join(os.path.dirname(existing.TOOLS), 'hooks'),
                    os.path.join(repo, '.claude', 'hooks'),
                    ignore=shutil.ignore_patterns('__pycache__'))
    existing.write(os.path.join(repo, 'app', 'fixture'), 'cwd fixture\n')
    existing.git('init', '-q', '-b', 'main', cwd=repo)
    existing.git('config', 'user.name', 'Queue Test', cwd=repo)
    existing.git('config', 'user.email', 'test@example.invalid', cwd=repo)
    existing.git('add', '.claude/tools', '.claude/hooks', 'app/fixture', cwd=repo)
    existing.git('commit', '-q', '-m', 'test: queue cwd fixture', cwd=repo)
    return base, repo, tools


PROBE = 'import os; print("CHILD_CWD=" + os.getcwd())'


def cli_run(tools, cwd, root, words, code=PROBE):
    env = {**os.environ, lanes.reap.SCRATCH_VAR: root}
    return subprocess.run([sys.executable, '-B', os.path.join(tools, 'lanes.py'), *words, '--',
                           sys.executable, '-B', '-c', code], cwd=cwd, env=env, capture_output=True,
                          text=True, timeout=15)


def admitting_root():
    root = existing.queue_root()
    lanes.show_queue(root, {'load_limit': 1000000}, out=lambda _: None)
    return root


class MainRun(unittest.TestCase):
    """`run --main <job>` runs in the main checkout; no job name ever reaches it without the flag."""

    def test_guard_suggestion_from_main_is_admitted_and_runs_in_main(self):
        base, repo, tools = tool_repo('main-run-')
        message = queue_guard.reason(f'python3 -B {queue_guard.RUNNER} seed refresh', True,
                                     cwd=os.path.join(repo, 'app'))
        self.assertIsNotNone(message)
        words = shlex.split(message.split('Use ', 1)[1].split('. Use Bash', 1)[0])
        runner_at = next(i for i, w in enumerate(words) if os.path.basename(w) == 'lanes.py')
        self.assertEqual(words[runner_at + 1:runner_at + 4], ['run', '--main', '<job>'], message)
        suggested = words[runner_at + 1:]
        suggested[2] = 'seedrefresh'
        # The suggestion as typed is admitted as a queued run, exactly as `run <job>` is.
        self.assertIsNone(queue_guard.reason(shlex.join(['python3', '-B', queue_guard.RUNNER,
                                                         *suggested]), True))
        root = admitting_root()
        result = cli_run(tools, repo, root, suggested[:suggested.index('--')])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('CHILD_CWD=' + os.path.realpath(repo), result.stdout.splitlines())
        inside = os.path.join(repo, 'app')
        result = cli_run(tools, inside, root, ['run', '--main', 'seedrefresh'])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('CHILD_CWD=' + os.path.realpath(inside), result.stdout.splitlines())
        # Without the flag a job still needs its registered lane, as before.
        result = cli_run(tools, repo, root, ['run', 'seedrefresh'])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('no registered lane', result.stderr)

    def test_bare_layout_main_is_the_worktree_on_the_default_branch(self):
        base, repo, tools = tool_repo('main-bare-')
        bare = os.path.join(base, 'bare')
        existing.git('clone', '-q', '--bare', repo, bare, cwd=base)
        main = os.path.join(bare, 'main')
        existing.git('worktree', 'add', '-q', main, 'main', cwd=bare)
        lane = lanes._lane_path(main, 'assigned')
        existing.git('worktree', 'add', '-q', '--detach', lane, 'main', cwd=bare)
        self.assertEqual(lanes.worktrees.primary_checkout(lane), os.path.realpath(main))
        self.assertEqual(lanes.queue_cwd('anyjob', caller=main, repo=main, main=True),
                         os.path.realpath(main))
        self.assertEqual(lanes.queue_cwd('assigned', caller=main, repo=main),
                         os.path.realpath(lane))
        root = admitting_root()
        result = cli_run(os.path.join(main, '.claude', 'tools'), main, root,
                         ['run', '--main', 'seedrefresh'])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('CHILD_CWD=' + os.path.realpath(main), result.stdout.splitlines())

    def test_bare_layout_with_two_checkouts_of_main_names_none(self):
        # `worktree add --force` lets a second worktree hold the default branch; either could be
        # the main checkout, so neither is.
        base, repo, tools = tool_repo('main-twice-')
        bare = os.path.join(base, 'bare')
        existing.git('clone', '-q', '--bare', repo, bare, cwd=base)
        main = os.path.join(bare, 'main')
        existing.git('worktree', 'add', '-q', main, 'main', cwd=bare)
        existing.git('worktree', 'add', '-q', '--force', os.path.join(bare, 'again'), 'main',
                     cwd=bare)
        with self.assertRaises(lanes.worktrees.WorktreeError) as caught:
            lanes.worktrees.primary_checkout(main)
        self.assertIn('no single worktree', str(caught.exception))

    def test_no_lane_name_resolves_to_main(self):
        base, repo, tools = tool_repo('main-names-')
        main = os.path.realpath(repo)
        lanes_dir = lanes.worktrees.lanes_root(repo)
        os.makedirs(lanes_dir, exist_ok=True)
        # A lane path that is an alias of main: registered (main is) and a dir, so only the
        # identity check can refuse it.
        os.symlink(repo, lanes._lane_path(repo, 'main'))
        refused = (lanes.LaneError, lanes.lanetest.LaneTestError, lanes.reap.ReapError)
        for name in ('main', 'wt-main', '..', '../main', '.', '', 'Main', 'main/..', '/'):
            with self.subTest(name=name):
                try:
                    got = lanes.queue_cwd(name, caller=repo, repo=repo)
                except refused:
                    continue
                self.assertNotEqual(os.path.realpath(got), main)
        with self.assertRaises(lanes.LaneError) as caught:
            lanes.queue_cwd('main', caller=repo, repo=repo)
        self.assertIn('main checkout', str(caught.exception))
        root = admitting_root()
        marker = os.path.join(root, 'must-not-run')
        result = cli_run(tools, repo, root, ['run', 'main'],
                         f'import pathlib; pathlib.Path({marker!r}).touch()')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(os.path.exists(marker))

    def test_main_flag_from_inside_a_lane_is_refused_naming_it(self):
        base, repo, tools = tool_repo('main-lane-')
        lane = lanes._lane_path(repo, 'busy')
        existing.git('worktree', 'add', '-q', '--detach', lane, 'HEAD', cwd=repo)
        root = admitting_root()
        marker = os.path.join(root, 'must-not-run')
        for caller in (lane, os.path.join(lane, 'app')):
            with self.subTest(caller=caller):
                result = cli_run(tools, caller, root, ['run', '--main', 'seedrefresh'],
                                 f'import pathlib; pathlib.Path({marker!r}).touch()')
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(os.path.realpath(lane), result.stderr)
                self.assertFalse(os.path.exists(marker))
        self.assertFalse(existing.queue_snapshot(root)['waiters'])

    def test_main_flag_after_the_job_is_refused_before_queueing(self):
        # After the job, argparse hands `--main` to the command, which would wait for a slot and
        # then try to run a program named `--main`.
        base, repo, tools = tool_repo('main-late-')
        lane = lanes._lane_path(repo, 'busy')
        existing.git('worktree', 'add', '-q', '--detach', lane, 'HEAD', cwd=repo)
        root = admitting_root()
        marker = os.path.join(root, 'must-not-run')
        result = cli_run(tools, lane, root, ['run', 'busy', '--main'],
                         f'import pathlib; pathlib.Path({marker!r}).touch()')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('--main goes before the job', result.stderr)
        self.assertNotIn('command folder', result.stdout)
        self.assertFalse(os.path.exists(marker))


class RegisteredCwd(unittest.TestCase):
    def test_real_cli_child_uses_assigned_lane_and_missing_lane_never_runs(self):
        base, repo, tools = tool_repo('cwd-cli-')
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
