"""The queue guard judges executable positions, not mentions."""
import json
import os
import subprocess
import sys
import unittest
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

    def test_light_controls(self):
        for command in ('git status', 'rg "cargo test" .', 'cargo fmt --check',
                        'python3 -B lanes_test.py', 'cargo --version'):
            self.assertIsNone(queue_guard.reason(command, False), command)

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
