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


if __name__ == '__main__':
    unittest.main()
