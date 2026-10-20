"""Known admission bypasses must fail before commands can start."""
import os
import unittest
import queue_guard

RUNNER = os.path.realpath(os.path.join(os.path.dirname(__file__), '../tools/lanes.py'))


class Bypasses(unittest.TestCase):
    def test_lane_build_entrypoints(self):
        for action in ('cli', 'app', 'gate-backend', 'gate-tier', 'sim', 'pair'):
            with self.subTest(action=action):
                self.assertIsNotNone(queue_guard.reason(f'python3 -B {RUNNER} {action} job', True))
        # It compiles main's e2e binaries when main moved or one is missing.
        for command in (f'python3 -B {RUNNER} shared-e2e',
                        f'python3 -B {RUNNER} shared-e2e --base x'):
            with self.subTest(command=command):
                self.assertIn('run queue', queue_guard.reason(command, True) or '')
                queued = f'python3 -B {RUNNER} run job -- ' + command
                self.assertIsNone(queue_guard.reason(queued, True))

    def test_actual_run_syntax_requires_background(self):
        for prefix in ('', '--repo /some/repo ', '--repo=/some/repo ', '--rep=/some/repo '):
            for separator, flag in (('', ''), ('-- ', ''), ('-- ', '--main ')):
                command = f'python3 -B {RUNNER} {prefix}run {flag}job {separator}cargo test'
                with self.subTest(command=command):
                    self.assertIsNotNone(queue_guard.reason(command, False))
                    self.assertIsNone(queue_guard.reason(command, True))

    def test_xcode_default_and_archive(self):
        for command in ('xcodebuild -scheme App', 'xcodebuild archive -scheme App'):
            self.assertIsNotNone(queue_guard.reason(command, True), command)

    def test_unread_shell_input(self):
        for command in ('bash < script.sh', "printf 'cargo test' | sh",
                        "bash <<'EOF'\ncargo test\nEOF", 'sh -s', 'bash <<< "$COMMAND"'):
            self.assertIsNotNone(queue_guard.reason(command, True), command)

    def test_impostor_runner(self):
        self.assertIsNotNone(queue_guard.reason(
            'python3 /untrusted/lanes.py run job -- cargo test', True))

    def test_relocation_and_unparsed_interpreter_options(self):
        for command in (f'cd /untrusted && python3 .claude/tools/lanes.py run job -- cargo test',
                        f'python3 -X dev {RUNNER} cli job',
                        f'alias python3=impostor; python3 {RUNNER} run job -- cargo test'):
            self.assertIsNotNone(queue_guard.reason(command, True), command)

    def test_python_option_forms_preserve_lane_detection(self):
        for options in ('--', '-X dev -B', '-BB', '-W ignore -B'):
            with self.subTest(options=options):
                self.assertIsNotNone(queue_guard.reason(
                    f'python3 {options} {RUNNER} cli job', True))
                self.assertIsNotNone(queue_guard.reason(
                    f'python3 {options} {RUNNER} run job -- cargo test', False))
                self.assertIsNotNone(queue_guard.reason(
                    f'python3 {options} {RUNNER} run job -- cargo test', True))

    def test_subagent_foreground_route(self):
        command = f'python3 -B {RUNNER} run job -- cargo test'
        self.assertIsNone(queue_guard.reason(command, False, subagent=True))
        message = queue_guard.reason('cargo test', False)
        self.assertIn('return it to your parent', message)


if __name__ == '__main__':
    unittest.main()
