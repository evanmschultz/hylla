"""The queue guard judges executable positions, not mentions."""
import contextlib
import io
import json
import os
import shlex
import subprocess
import sys
import unittest
from unittest.mock import patch
import queue_guard

CHECKOUT = queue_guard._CHECKOUT
RELATIVE = 'python3 -B .claude/tools/lanes.py'
HOOKS = os.path.dirname(os.path.abspath(queue_guard.__file__))
# A suite's runs of the fail-closed runner never reach the machine's own timing log.
NO_LOG_ENV = {k: v for k, v in os.environ.items() if k != 'CASCADE_SCRATCH_ROOT'}


class Guard(unittest.TestCase):
    def _hook_says(self, command, run_from, **payload):
        """The deny reason of the real hook process started in `run_from`, or None when it allows.
        A queued run is background here, so only the runner's trust decides it."""
        request = {'tool_name': 'Bash', **payload,
                   'tool_input': {'command': command, 'run_in_background': True}}
        done = subprocess.run([sys.executable, '-B', os.path.join(HOOKS, 'queue_guard.py')],
                              input=json.dumps(request), capture_output=True, text=True,
                              cwd=run_from, env=NO_LOG_ENV, timeout=60)
        self.assertEqual(done.returncode, 0, done.stderr)
        if not done.stdout:
            return None
        return json.loads(done.stdout)['hookSpecificOutput']['permissionDecisionReason']

    def _temp_dir(self):
        import shutil
        import tempfile
        path = os.path.realpath(tempfile.mkdtemp(prefix='queue-guard-cwd-'))
        self.addCleanup(shutil.rmtree, path, True)
        return path

    def test_the_payload_cwd_names_a_relative_runner(self):
        """The shell starts in the payload's cwd, so that is where a relative runner points,
        wherever the hook process itself happens to run."""
        box = self._temp_dir()
        os.makedirs(os.path.join(box, '.claude', 'tools'))
        with open(os.path.join(box, '.claude', 'tools', 'lanes.py'), 'w') as impostor:
            impostor.write('')
        elsewhere = self._temp_dir()
        for words in ('run --help', 'run -h', 'run --main --help', 'seed refresh --help',
                      'seed refresh -h', 'run job -- cargo test', 'run --main job -- cargo test'):
            command = f'{RELATIVE} {words}'
            with self.subTest(command=command, hook='lane', cwd='fake box'):
                self.assertIn('run queue', self._hook_says(command, CHECKOUT, cwd=box) or '')
            with self.subTest(command=command, hook='elsewhere', cwd='lane'):
                self.assertIsNone(self._hook_says(command, elsewhere, cwd=CHECKOUT))
            with self.subTest(command=command, hook='elsewhere', cwd='elsewhere'):
                self.assertIn('run queue', self._hook_says(command, elsewhere, cwd=elsewhere) or '')
        with self.subTest('a relative runner from a folder inside the checkout'):
            inside = os.path.join(CHECKOUT, '.claude')
            self.assertIsNone(self._hook_says('python3 -B tools/lanes.py run --help', elsewhere,
                                              cwd=inside))
        with self.subTest('an absolute runner needs no cwd'):
            self.assertIsNone(self._hook_says(f'python3 -B {queue_guard.RUNNER} run --help',
                                              elsewhere, cwd=box))

    def test_relative_queued_runs_from_main_and_lane_roots_are_accepted(self):
        main = queue_guard.worktrees.primary_checkout(CHECKOUT)
        elsewhere = self._temp_dir()
        for cwd in dict.fromkeys((main, CHECKOUT)):
            runner = os.path.realpath(os.path.join(cwd, '.claude', 'tools', 'lanes.py'))
            self.assertTrue(os.path.isfile(runner), runner)
            for options in ('', '--main '):
                tail = f'run {options}heavyhook -- cargo test'
                for command in (f'{RELATIVE} {tail}',
                                f'python3 -B {shlex.quote(runner)} {tail}'):
                    with self.subTest(cwd=cwd, command=command):
                        self.assertIsNone(self._hook_says(command, elsewhere, cwd=cwd))

    def test_unverified_queued_runs_are_denied_without_a_second_queue(self):
        elsewhere = self._temp_dir()
        for runner, payload in ((RELATIVE, {}), (RELATIVE, {'cwd': None}),
                                (RELATIVE, {'cwd': elsewhere}),
                                ('python3 -B /untrusted/lanes.py', {'cwd': CHECKOUT})):
            command = f'{runner} run heavyhook -- cargo test && git status'
            with self.subTest(command=command, payload=payload):
                message = self._hook_says(command, CHECKOUT, **payload)
                self.assertIsNotNone(message)
                assert message is not None
                self.assertIn('run queue', message)
                self.assertIn('trusted absolute runner', message)
                self.assertIn('usable absolute checkout cwd', message)
                self.assertNotIn('bash -c ' + shlex.quote(command), message)
                self.assertNotIn(' run <job> -- ', message)
                self.assertNotIn(' run --main <job> -- ', message)

    def test_a_relative_runner_with_no_usable_cwd_cannot_be_verified(self):
        """The hook's own directory is never a stand-in, even when a runner sits under it."""
        unreachable = '/queue-guard-no-such-box/..' + CHECKOUT
        for payload in ({}, {'cwd': None}, {'cwd': ''}, {'cwd': '.'}, {'cwd': '.claude/..'},
                        {'cwd': unreachable}):
            for words in ('run --help', 'seed refresh --help', 'run job -- cargo test'):
                command = f'{RELATIVE} {words}'
                with self.subTest(command=command, payload=payload):
                    self.assertIn('run queue', self._hook_says(command, CHECKOUT, **payload) or '')
            with self.subTest('an absolute runner needs no cwd', payload=payload):
                self.assertIsNone(self._hook_says(f'python3 -B {queue_guard.RUNNER} run --help',
                                                  CHECKOUT, **payload))
        # These stop in the deny path's own git call; the fail-closed runner makes that a deny.
        for bad in (5, ['/'], '/tmp/a\0b'):
            request = {'tool_name': 'Bash', 'cwd': bad,
                       'tool_input': {'command': f'{RELATIVE} run --help'}}
            with self.subTest(cwd=bad):
                done = subprocess.run([sys.executable, '-B', os.path.join(HOOKS, 'fail_closed.py'),
                                       'queue_guard.py'], input=json.dumps(request),
                                      capture_output=True, text=True, cwd=CHECKOUT,
                                      env=NO_LOG_ENV, timeout=60)
                self.assertEqual(done.returncode, 2, done.stdout + done.stderr)

    def test_a_double_dash_before_the_verb_is_that_verb(self):
        """argparse drops one `--` before the verb, so the line runs that verb, with or without
        `--repo` in front."""
        for before in ('-- ', '--repo . -- ', '--repo=. -- '):
            for words in ('seed refresh', 'seed refresh --base main --help', 'sim job', 'cli job',
                          'app job', 'shared-e2e', 'run', 'run --main'):
                for command in (f'{RELATIVE} {words}', f'{RELATIVE} {before}{words}'):
                    with self.subTest(command=command):
                        self.assertIn('run queue',
                                      queue_guard.reason(command, True, cwd=CHECKOUT) or '')
            for words in ('run job -- cargo test', 'run --main job -- cargo test', 'run job --help'):
                for command in (f'{RELATIVE} {words}', f'{RELATIVE} {before}{words}'):
                    with self.subTest(command=command):
                        self.assertIn('run_in_background',
                                      queue_guard.reason(command, False, cwd=CHECKOUT) or '')
                        self.assertIsNone(queue_guard.reason(command, True, cwd=CHECKOUT))
                        self.assertIsNone(queue_guard.reason(command, False, subagent=True,
                                                             cwd=CHECKOUT))
            for words in ('run --help', 'run -h', 'run --main --help', 'seed refresh --help',
                          'seed refresh -h', 'sim --help', 'seed status', 'queue'):
                for command in (f'{RELATIVE} {words}', f'{RELATIVE} {before}{words}'):
                    with self.subTest(command=command):
                        self.assertIsNone(queue_guard.reason(command, False, cwd=CHECKOUT))
        for command, want in (
                ('python3 -B /elsewhere/lanes.py -- run job -- cargo test', 'run queue'),
                ('python3 -B /elsewhere/lanes.py -- run --help', 'run queue'),
                ('python3 -B /elsewhere/lanes.py -- seed refresh --help', 'run queue'),
                (f'cd /tmp/evil && {RELATIVE} -- run --help', 'Cannot verify queue runner'),
                (f'cd /tmp/evil && {RELATIVE} -- run job -- cargo test',
                 'Cannot verify queue runner')):
            with self.subTest(command=command):
                self.assertIn(want, queue_guard.reason(command, True, cwd=CHECKOUT) or '')

    def test_a_double_dash_elsewhere_changes_nothing(self):
        for command in ('git log -- seed refresh', 'python3 -B other.py -- seed refresh',
                        'python3 -B other.py -- run job -- cargo test',
                        'printf "%s" -- sim job', f'{RELATIVE} --'):
            with self.subTest(command=command):
                self.assertIsNone(queue_guard.reason(command, False, cwd=CHECKOUT))

    def test_only_one_double_dash_reaches_a_verb(self):
        """Why the guard strips one: the second is a word argparse refuses as a verb."""
        tools = os.path.join(os.path.dirname(HOOKS), 'tools')
        done = subprocess.run([sys.executable, '-B', os.path.join(tools, 'lanes.py'),
                               '--', '--', 'seed', 'refresh', '--help'], capture_output=True,
                              text=True, env=NO_LOG_ENV, timeout=60)
        self.assertEqual(done.returncode, 2, done.stdout + done.stderr)
        self.assertIn('invalid choice', done.stderr)

    def test_fail_closed_wiring_pipe(self):
        here = os.path.dirname(__file__)
        settings = os.path.join(os.path.dirname(here), 'settings.json')
        with open(settings) as source:
            hooks = json.load(source)['hooks']['PreToolUse']
        self.assertTrue(any('queue_guard.py' in h['command']
            for entry in hooks if entry.get('matcher') == 'Bash' for h in entry['hooks']))
        for command, denied in [('cargo test', True), ('git status', False)]:
            result = subprocess.run([sys.executable, '-B', os.path.join(here, 'fail_closed.py'),
                'queue_guard.py'], input=json.dumps({'tool_name': 'Bash',
                'tool_input': {'command': command}}), capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            if denied:
                self.assertEqual(json.loads(result.stdout)['hookSpecificOutput']
                                 ['permissionDecision'], 'deny')
            else:
                self.assertEqual(result.stdout, '')

    def test_heavy_forms(self):
        for command in ('cargo test', 'cargo nextest run', 'cargo clippy',
                        'cargo xtask gate', 'cargo xtask ci', 'bash scripts/gate.sh',
                        'pnpm test:real-app', 'node mobile/scripts/sim-run.ts',
                        'pnpm exec playwright test', 'pnpm wdio run config.ts',
                        'pnpm tauri build', 'xcodebuild test -scheme App',
                        'pnpm exec vitest run', 'nice -n 10 cargo build',
                        "sh -c 'cargo test'", 'cargo-nextest run'):
            with self.subTest(command=command):
                self.assertIsNotNone(queue_guard.reason(command, True))

    def test_simulator_boot_is_heavy(self):
        for command in ('xcrun simctl boot ABC', '/usr/bin/xcrun simctl boot ABC',
                        'xcrun --sdk iphonesimulator simctl boot ABC',
                        "bash -c 'xcrun simctl boot ABC'", 'xcrun simctl bootstatus ABC -b',
                        'simctl boot ABC'):
            with self.subTest(command=command):
                self.assertIsNotNone(queue_guard.reason(command, True))
        for command in ('xcrun simctl list devices', 'xcrun simctl bootstatus ABC',
                        'xcrun simctl shutdown ABC', 'xcrun simctl io ABC screenshot x.png',
                        'rg "simctl boot" .'):
            with self.subTest(command=command):
                self.assertIsNone(queue_guard.reason(command, False))

    def test_light_controls(self):
        for command in ('git status', 'rg "cargo test" .', 'cargo fmt --check',
                        'python3 -B lanes_test.py', 'cargo --version'):
            self.assertIsNone(queue_guard.reason(command, False), command)

    def test_a_version_or_help_flag_alone_is_not_heavy(self):
        for command in ('cargo mutants --version', 'cargo nextest -V', 'cargo build --help',
                        'cargo-mutants --version', 'cargo +stable clippy -h',
                        'python3 -B .claude/tools/lanes.py sim --help',
                        'python3 -B .claude/tools/lanes.py app -h',
                        'python3 -B .claude/tools/lanes.py run --help',
                        'python3 -B .claude/tools/lanes.py run -h',
                        'python3 -B .claude/tools/lanes.py run --main --help',
                        'python3 -B .claude/tools/lanes.py --repo . run --help',
                        'python3 -B .claude/tools/lanes.py seed refresh --help',
                        'python3 -B .claude/tools/lanes.py seed refresh -h'):
            with self.subTest(command=command):
                self.assertIsNone(queue_guard.reason(command, False, cwd=CHECKOUT))
        for command in ('cargo mutants --version --in-place', 'cargo run -- --version',
                        'python3 -B .claude/tools/lanes.py sim job --help',
                        'cargo test -- --help', 'pnpm test --help', 'bash scripts/gate.sh --help',
                        'pnpm exec vitest run --help', 'xcodebuild test --help',
                        'python3 -B .claude/tools/lanes.py run --help && cargo test',
                        'python3 -B .claude/tools/lanes.py run --help; cargo test',
                        'python3 -B .claude/tools/lanes.py run',
                        'python3 -B .claude/tools/lanes.py run --help extra',
                        'python3 -B .claude/tools/lanes.py run --main',
                        'python3 -B .claude/tools/lanes.py seed refresh',
                        'python3 -B .claude/tools/lanes.py seed refresh --base main --help',
                        'python3 -B .claude/tools/lanes.py seed refresh --help extra',
                        'python3 -B /elsewhere/lanes.py run --help'):
            with self.subTest(command=command):
                self.assertIsNotNone(queue_guard.reason(command, True, cwd=CHECKOUT))

    def test_a_queued_run_holding_a_help_flag_is_still_a_run(self):
        """`--help` after the job is the run's own argument, so the run still owes the queue's
        background rule."""
        for words in ('run job --help', 'run job -- cargo test --help', 'run --main job --help'):
            command = f'python3 -B .claude/tools/lanes.py {words}'
            with self.subTest(command=command):
                self.assertIn('run_in_background', queue_guard.reason(command, False, cwd=CHECKOUT))
                self.assertIsNone(queue_guard.reason(command, True, cwd=CHECKOUT))

    def test_help_is_refused_where_the_runner_cannot_be_verified(self):
        """A relative runner names a file under the payload's cwd, so anything that moves the
        shell or renames `python3` makes the file that really runs unknown."""
        runner = 'python3 -B .claude/tools/lanes.py'
        for words in ('run --help', 'run -h', 'run --main --help', 'seed refresh --help',
                      'seed refresh -h'):
            for before in ('cd /tmp/evil && ', 'env -C /tmp/evil ', 'pushd /tmp/evil; ',
                           'alias python3=/tmp/evil/x; ', 'python3() { /tmp/evil/x; }; '):
                command = before + runner + ' ' + words
                with self.subTest(command=command):
                    self.assertIn('Cannot verify queue runner',
                                  queue_guard.reason(command, False, cwd=CHECKOUT) or '')
        for before in ('cd /tmp/evil && ', 'alias python3=/tmp/evil/x; '):
            command = before + runner + ' run job -- cargo test'
            with self.subTest(command=command):
                self.assertIn('Cannot verify queue runner',
                              queue_guard.reason(command, True, cwd=CHECKOUT) or '')
        for words in ('seed refresh --help', 'seed refresh -h'):
            command = 'python3 -B /elsewhere/lanes.py ' + words
            with self.subTest(command=command):
                self.assertIn('Heavy work', queue_guard.reason(command, True) or '')

    def test_honest_help_still_passes(self):
        """The refusals above must not reach help on a line that moves nothing, or help after an
        unrelated command. A line holding a move or a definition anywhere stays refused, as a
        queued run is, even where that move cannot reach the runner."""
        for runner in ('.claude/tools/lanes.py', queue_guard.RUNNER):
            for words in ('run --help', 'run --main --help', '--repo . run --help',
                          'seed refresh --help', 'seed refresh -h'):
                for before in ('', 'git status && ', 'FOO=bar '):
                    command = f'{before}python3 -B {runner} {words}'
                    with self.subTest(command=command):
                        self.assertIsNone(queue_guard.reason(command, False, cwd=CHECKOUT))

    def test_each_help_the_guard_passes_only_prints(self):
        """Passing rests on these exiting before any queue or seed work."""
        tools = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'tools')
        env = {k: v for k, v in os.environ.items() if k != 'CASCADE_SCRATCH_ROOT'}
        for words in (['run', '--help'], ['run', '-h'], ['run', '--main', '--help'],
                      ['seed', 'refresh', '--help'], ['seed', 'refresh', '-h'],
                      ['--', 'run', '--help'], ['--', 'run', '-h'],
                      ['--', 'run', '--main', '--help'], ['--', 'sim', '--help'],
                      ['--', 'seed', 'refresh', '--help'], ['--', 'seed', 'refresh', '-h'],
                      ['--repo', '.', '--', 'run', '--help'],
                      ['--repo', '.', '--', 'seed', 'refresh', '--help']):
            with self.subTest(words=words):
                done = subprocess.run([sys.executable, '-B', os.path.join(tools, 'lanes.py'), *words],
                                      capture_output=True, text=True, env=env, timeout=60)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertIn('usage: lanes.py', done.stdout)
                self.assertEqual(done.stderr, '')

    def test_wrapper_and_background(self):
        command = 'python3 -B .claude/tools/lanes.py run arbitrary-job -- cargo test'
        self.assertIsNone(queue_guard.reason(command, True, cwd=CHECKOUT))
        self.assertIn('run_in_background', queue_guard.reason(command, False, cwd=CHECKOUT))
        self.assertIsNotNone(queue_guard.reason(command + ' && cargo build', True, cwd=CHECKOUT))
        self.assertIsNotNone(queue_guard.reason('printf lanes.py run job --; cargo test', True,
                                                cwd=CHECKOUT))
        self.assertIsNotNone(queue_guard.reason('python3 lanes.py run job -- "$(cargo test)"', True,
                                                cwd=CHECKOUT))

    def test_run_main_is_a_queued_run(self):
        command = 'python3 -B .claude/tools/lanes.py run --main seed-job -- cargo test'
        self.assertIsNone(queue_guard.reason(command, True, cwd=CHECKOUT))
        self.assertIn('run_in_background', queue_guard.reason(command, False, cwd=CHECKOUT))
        for broken in ('run --main -- cargo test', 'run --main Bad_Job -- cargo test',
                       'run --main seed-job'):
            with self.subTest(broken=broken):
                self.assertIsNotNone(queue_guard.reason(
                    f'python3 -B .claude/tools/lanes.py {broken}', True, cwd=CHECKOUT))

    def test_main_runner_is_the_main_checkout_git_records(self):
        """A lane trusts main's runner as the queue entrypoint: main as git records it, never the
        `main` folder beside the lanes dir. Here the default branch's worktree is `trunk`."""
        import shutil
        import tempfile
        base = os.path.realpath(tempfile.mkdtemp(prefix='queue-guard-trunk-'))
        self.addCleanup(shutil.rmtree, base, True)
        seed, bare = os.path.join(base, 'seed'), os.path.join(base, 'bare')
        for args in (['init', '-q', '-b', 'main', seed],
                     ['-C', seed, '-c', 'user.name=Q', '-c', 'user.email=q@example.invalid',
                      'commit', '-q', '--allow-empty', '-m', 'test: guard fixture'],
                     ['clone', '-q', '--bare', seed, bare],
                     ['-C', bare, 'worktree', 'add', '-q', os.path.join(bare, 'trunk'), 'main'],
                     ['-C', bare, 'worktree', 'add', '-q', '--detach',
                      os.path.join(bare, 'lanes', 'wt-x'), 'main']):
            subprocess.run(['git', *args], check=True, capture_output=True)
        saved = queue_guard._CHECKOUT
        queue_guard._CHECKOUT = os.path.join(bare, 'lanes', 'wt-x')
        try:
            for main, trusted in (('trunk', True), ('main', False)):
                runner = os.path.join(bare, main, '.claude', 'tools', 'lanes.py')
                with self.subTest(main=main):
                    got = queue_guard.reason(f'python3 -B {runner} run job -- cargo test', True)
                    self.assertEqual(got is None, trusted, got)
        finally:
            queue_guard._CHECKOUT = saved

        main = os.path.join(bare, 'trunk')
        lane = os.path.join(bare, 'lanes', 'wt-x')
        runner = os.path.join(main, '.claude', 'tools', 'lanes.py')
        saved_runner = queue_guard.RUNNER
        queue_guard._CHECKOUT, queue_guard.RUNNER = main, runner
        self.addCleanup(setattr, queue_guard, '_CHECKOUT', saved)
        self.addCleanup(setattr, queue_guard, 'RUNNER', saved_runner)
        payload = ['env', 'LABEL=two words', 'python3', '-B', 'suite.py', 'arg with spaces']
        for options in ([], ['--main']):
            for prefix in ([], ['env', 'LABEL=two words']):
                for global_options in ([], ['--repo', '.'], ['--repo=.'], ['--'],
                                       ['--repo', '.', '--']):
                    args = [*global_options, 'run', *options, 'same-job', '--', *payload]
                    command = shlex.join([*prefix, 'python3', '-B',
                                          '.claude/tools/lanes.py', *args])
                    expected = shlex.join([*prefix, 'python3', '-B', runner, *args])
                    with self.subTest(options=options, prefix=prefix,
                                      global_options=global_options), contextlib.chdir(lane):
                        message = queue_guard.reason(command, True, cwd=lane)
                        self.assertIsNotNone(message)
                        self.assertIn('Use ' + expected + '. ', message)
                        self.assertNotIn('bash -c', message)
                        self.assertNotIn('<job>', message)
                        self.assertIsNone(queue_guard.reason(expected, True, cwd=lane))
                        request = {'tool_name': 'Bash', 'cwd': lane,
                                   'tool_input': {'command': command, 'run_in_background': True}}
                        output = io.StringIO()
                        with patch('sys.stdin', io.StringIO(json.dumps(request))), \
                                contextlib.redirect_stdout(output):
                            queue_guard.main()
                        result = json.loads(output.getvalue())['hookSpecificOutput']
                        self.assertEqual(result['hookEventName'], 'PreToolUse')
                        self.assertEqual(result['permissionDecision'], 'deny')
                        self.assertEqual(result['permissionDecisionReason'], message)
        for tail in (' && git status', '; git status', ' | tee output', ' > output',
                     '\n git status', ' *.py', ' ~', ' {one,two}', ' "$HOME"'):
            command = ('env LABEL=two python3 -B .claude/tools/lanes.py --repo . '
                       'run same-job -- python3 -B suite.py' + tail)
            with self.subTest(tail=tail), contextlib.chdir(lane):
                message = queue_guard.reason(command, True, cwd=lane)
                self.assertIn('trusted absolute runner', message)
                self.assertIn('usable absolute checkout cwd', message)
                self.assertNotIn('bash -c ' + shlex.quote(command), message)
                self.assertNotIn(' run <job> -- ', message)
                self.assertNotIn(' run --main <job> -- ', message)
        with contextlib.chdir(lane):
            message = queue_guard.reason('cargo test', True, cwd=lane)
            self.assertIn('python3 -B ' + runner + ' run <job> -- bash -c', message)
            queue_guard._CHECKOUT = base
            control = 'python3 -B ' + os.path.join(base, 'main', '.claude/tools/lanes.py')
            self.assertIsNotNone(queue_guard.reason(control + ' run job -- cargo test', True))
            self.assertIsNotNone(queue_guard.reason(
                'python3 -B .claude/tools/lanes.py run job -- cargo test', True, cwd=lane))
            message = queue_guard.reason('cargo test', True, cwd=base)
            self.assertIn('python3 -B ' + runner + ' run <job> -- bash -c', message)

    def test_message_from_main_names_run_main(self):
        import tempfile
        base = tempfile.mkdtemp(prefix='queue-guard-main-')
        repo = os.path.join(base, 'main')
        os.makedirs(os.path.join(repo, 'sub'))
        for args in (['init', '-q', '-b', 'main'], ['config', 'user.name', 'Queue Test'],
                     ['config', 'user.email', 'test@example.invalid'],
                     ['commit', '-q', '--allow-empty', '-m', 'test: guard fixture'],
                     ['worktree', 'add', '-q', '--detach', os.path.join(base, 'lane'), 'HEAD']):
            subprocess.run(['git', '-C', repo, *args], check=True, capture_output=True)
        for command in ('python3 -B .claude/tools/lanes.py seed refresh', 'cargo test'):
            for cwd in (repo, os.path.join(repo, 'sub')):
                with self.subTest(command=command, cwd=cwd):
                    self.assertIn(' run --main <job> -- ', queue_guard.reason(command, True, cwd=cwd))
            with self.subTest(command=command, cwd='lane'):
                message = queue_guard.reason(command, True, cwd=os.path.join(base, 'lane'))
                self.assertIn(' run <job> -- ', message)
                self.assertNotIn('--main', message)
            with self.subTest(command=command, cwd='outside any repository'):
                self.assertIn(' run <job> -- ', queue_guard.reason(command, True, cwd=base))


if __name__ == '__main__':
    unittest.main()
