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


class Guard(unittest.TestCase):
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
                        'bash scripts/selfpair/build-desktop-wdio.sh',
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
                        'python3 -B .claude/tools/lanes.py app -h'):
            with self.subTest(command=command):
                self.assertIsNone(queue_guard.reason(command, False))
        for command in ('cargo mutants --version --in-place', 'cargo run -- --version',
                        'python3 -B .claude/tools/lanes.py sim job --help'):
            with self.subTest(command=command):
                self.assertIsNotNone(queue_guard.reason(command, True))

    def test_wrapper_and_background(self):
        command = 'python3 -B .claude/tools/lanes.py run arbitrary-job -- cargo test'
        self.assertIsNone(queue_guard.reason(command, True))
        self.assertIn('run_in_background', queue_guard.reason(command, False))
        self.assertIsNotNone(queue_guard.reason(command + ' && cargo build', True))
        self.assertIsNotNone(queue_guard.reason('printf lanes.py run job --; cargo test', True))
        self.assertIsNotNone(queue_guard.reason('python3 lanes.py run job -- "$(cargo test)"', True))

    def test_run_main_is_a_queued_run(self):
        command = 'python3 -B .claude/tools/lanes.py run --main seed-job -- cargo test'
        self.assertIsNone(queue_guard.reason(command, True))
        self.assertIn('run_in_background', queue_guard.reason(command, False))
        for broken in ('run --main -- cargo test', 'run --main Bad_Job -- cargo test',
                       'run --main seed-job'):
            with self.subTest(broken=broken):
                self.assertIsNotNone(queue_guard.reason(
                    f'python3 -B .claude/tools/lanes.py {broken}', True))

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
                for global_options in ([], ['--repo', '.'], ['--repo=.']):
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
                self.assertIn('bash -c ' + shlex.quote(command), message)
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
