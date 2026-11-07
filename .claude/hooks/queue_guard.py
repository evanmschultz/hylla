"""Keep heavy Bash work in the machine queue, without granting any tool permission.

A convenience against honest mistakes, not a boundary. A line that means to get past it can: a
script path built from a variable or a glob, `-execdir`, zsh's `chdir`, `hash`, `PATH=` and more.
Card queue-guard-bypass-forms-2026-11-01 lists them."""
import json
import os
import re
import shlex
import subprocess
import sys

import cargo_target_guard as shell

sys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'tools'))
import worktrees  # noqa: E402

# One registry owns the heavy command vocabulary. Unknown cargo work is heavy too.
HEAVY = {
    'cargo_light': {'fmt', 'clean', 'metadata', 'tree', 'search', 'info', '--version', '-V',
                    '--help', '-h', 'locate-project', 'fetch'},
    'executables': {'nextest', 'clippy', 'playwright', 'wdio', 'tauri', 'vitest'},
    'scripts': {'gate.sh', 'pre-push.sh', 'self-pair.sh', 'pre-push', 'gate.py',
                'sim-run.ts', 'ios-build-sim-signed.ts'},
    'interpreters': {'python3', 'python', 'node', 'tsx', 'ts-node'},
    'package_managers': {'pnpm', 'npm', 'npx', 'yarn', 'bun', 'bunx'},
    'package_actions': {'build', 'test', 'test:e2e', 'e2e', 'test:unit', 'test:wdio'},
}


GUIDANCE = ('Use Bash run_in_background:true; subagents: run this in the foreground of a '
            'session that outlives the wait, or return it to your parent. '
            'Do not return while owning a pending background run.')
RUNNER = os.path.realpath(os.path.join(os.path.dirname(__file__), '../tools/lanes.py'))
_CHECKOUT = os.path.dirname(os.path.dirname(os.path.dirname(RUNNER)))


def trusted_runners():
    """This checkout's runner and the main checkout's, main as git records it
    (`worktrees.primary_checkout`): main is the queue entrypoint while a lane is under repair.
    Asked only for a `run` or a `seed refresh` help, so no other command pays for the git read;
    unreadable, only this checkout's runner is trusted."""
    try:
        main = worktrees.primary_checkout(_CHECKOUT)
    except (OSError, worktrees.WorktreeError):
        return {RUNNER}
    return {RUNNER, os.path.realpath(os.path.join(main, '.claude', 'tools', 'lanes.py'))}


# `shared-e2e` compiles main's e2e binaries when main moved or one is missing.
HEAVY['lane_actions'] = {'cli', 'app', 'gate-backend', 'gate-tier', 'sim', 'pair',
                         'reseed', 'after-merge', 'graph', 'shared-e2e'}
# `new` is left out: `lanes.py run <job>` refuses a job whose lane does not exist yet, so a
# queued mint could never start. `new` keeps its own disk and seed checks.
# Only a flag alone: any other word might be a job or a program the flag belongs to.
HELP_ONLY = (['--help'], ['-h'])


def runner_file(path, cwd):
    """The file a runner path names for the shell that will run it, which starts in the payload's
    `cwd`, never in this hook's directory. None when that cwd cannot say, which no trusted runner
    equals."""
    if os.path.isabs(path):
        return os.path.realpath(path)
    if isinstance(cwd, str) and os.path.isabs(cwd) and os.path.isdir(cwd):
        return os.path.realpath(os.path.join(cwd, path))
    return None


def boots_simulator(argv):
    """Whether one simple command boots a simulator: `xcrun [opts] simctl boot …`, or
    `simctl bootstatus … -b`, which boots a device that is not booted."""
    words = argv[1:]
    if os.path.basename(argv[0]) == 'xcrun':
        if 'simctl' not in words:
            return False
        words = words[words.index('simctl') + 1:]
    sub = next((w for w in words if not w.startswith('-')), None)
    return sub == 'boot' or (sub == 'bootstatus' and '-b' in words)


def lane_args(argv):
    base = os.path.basename(argv[0])
    if base == 'lanes.py':
        return argv[0], argv[1:]
    if base.startswith('python'):
        args = argv[1:]
        i = 0
        while i < len(args) and args[i] in {'-B', '-I', '-E', '-s', '-S', '-u', '-O', '-OO'}:
            i += 1
        while i < len(args) and args[i].startswith('-'):
            if args[i] in {'-X', '-W', '--check-hash-based-pycs'}:
                i += 2
            else:
                break
        if i < len(args) and os.path.basename(args[i]) == 'lanes.py':
            return args[i], args[i + 1:]
    return None


def from_main(cwd):
    """True when `cwd` is in the main checkout: there `run <job>` names no lane, so the queue
    suggestion must be `run --main <job>`. Anything unreadable keeps the lane form."""
    try:
        top = subprocess.run(['git', '-C', cwd, 'rev-parse', '--show-toplevel'],
                             capture_output=True, text=True, timeout=10)
        if top.returncode:
            return False
        top = os.path.realpath(top.stdout.strip())
        return top == worktrees.primary_checkout(top)
    except (OSError, subprocess.TimeoutExpired, worktrees.WorktreeError):
        return False


def reason(command, background, subagent=False, cwd=None):
    out = shell.Analysis()
    # `verified`: every call whose verdict rests on the runner's path naming the file that runs.
    heavy, queued, verified, lane_runs, visited = [], [], [], [], []

    def visit(argv):
        visited.append(argv)
        base, args = os.path.basename(argv[0]), argv[1:]
        if base.startswith('python') and any(os.path.basename(arg) == 'lanes.py' for arg in args):
            if len(args) < 2 or args[0] != '-B' or os.path.basename(args[1]) != 'lanes.py':
                raise shell.Undecidable(
                    'Non-canonical lanes.py invocation; use python3 -B <path>/lanes.py <verb> …')
        lane = lane_args(argv)
        if lane:
            path, rest = lane
            if rest and rest[0].startswith('--'):
                option, equals, _ = rest[0].partition('=')
                if '--repo'.startswith(option) and len(option) > 2:
                    rest = rest[1:] if equals else rest[2:]
            # argparse drops one `--` before the verb, so the line still runs that verb.
            if rest[:1] == ['--']:
                rest = rest[1:]
            if rest[:1] == ['run']:
                # `--main` changes only where the command starts; the queue admits it the same.
                words = rest[2:] if rest[1:2] == ['--main'] else rest[1:]
                trusted = runner_file(path, cwd) in trusted_runners()
                # A verb asked only for its help prints and exits. Only this tool's own runner is
                # known to, so any other `lanes.py` stays heavy.
                if trusted and words in HELP_ONLY:
                    verified.append(argv)
                    return True
                lane_runs.append(argv)
                if not trusted:
                    heavy.append(argv)
                elif len(words) >= 2 and re.fullmatch('[a-z0-9][a-z0-9-]*', words[0]):
                    queued.append(argv)
                    verified.append(argv)
                else:
                    heavy.append(argv)
                return True
            if rest[:2] == ['seed', 'refresh']:
                if rest[2:] in HELP_ONLY and runner_file(path, cwd) in trusted_runners():
                    verified.append(argv)
                else:
                    heavy.append(argv)
                return True
            if rest and rest[0] in HEAVY['lane_actions'] and rest[1:] not in HELP_ONLY:
                heavy.append(argv)
                return True
        if (base == 'cargo' or base.startswith('cargo-')) and shell.info_only(base, args):
            pass
        elif base == 'cargo' or base.startswith('cargo-'):
            # Options with values are deliberately conservative: queue rather than guess.
            words = [a for a in args if not a.startswith('-')]
            if base != 'cargo' or not (words and words[0] in HEAVY['cargo_light']) \
                    and not (args and args[0] in HEAVY['cargo_light']):
                heavy.append(argv)
        elif base in HEAVY['executables'] or base in HEAVY['scripts']:
            heavy.append(argv)
        elif base in HEAVY['package_managers'] and any(
                a in HEAVY['executables'] | HEAVY['package_actions'] or a.startswith('test:')
                for a in args):
            heavy.append(argv)
        elif base in ('xcrun', 'simctl') and boots_simulator(argv):
            # A boot is heavy: one took load1 into the hundreds. Queued, the run also takes the
            # machine's one boot slot (`lanes.boots_simulator`).
            heavy.append(argv)
        elif base == 'xcodebuild' and not any(a in {'-version', '-help', '-showsdks',
                '-list', '-showBuildSettings', '-showdestinations'} for a in args):
            heavy.append(argv)
        elif base in shell.SHELLS | HEAVY['interpreters'] and any(
                os.path.basename(a) in HEAVY['scripts'] for a in args):
            heavy.append(argv)
        return False

    out.visitor = visit
    try:
        shell._analyze(command, {}, out, 0)
    except shell.Undecidable as error:
        return f'Cannot inspect command for queued heavy work: {error}'
    if out.undecidable:
        return 'Cannot inspect command for queued heavy work: ' + '; '.join(out.undecidable)
    if verified and (out.defines or out.relocates):
        return 'Cannot verify queue runner after shell definitions or directory changes; use an absolute runner in a separate call.'
    if out.stdin_shell:
        return 'Cannot inspect shell input for heavy work; put the entire shell inside the queue. ' + GUIDANCE
    if heavy:
        try:
            main = worktrees.primary_checkout(_CHECKOUT)
            runner = os.path.realpath(os.path.join(main, '.claude', 'tools', 'lanes.py'))
        except (OSError, worktrees.WorktreeError):
            runner = RUNNER
        verb = ' run --main <job> -- ' if from_main(cwd or os.getcwd()) else ' run <job> -- '
        wrapped = 'python3 -B ' + shlex.quote(runner) + verb + 'bash -c ' + shlex.quote(command)
        # Only rewrite one literal simple command. Shell operations and expansions must stay
        # intact; normalized wrapper argv alone cannot reproduce their source semantics.
        lane = lane_args(heavy[0]) if len(heavy) == 1 else None
        tokens = shell.lex(command)
        if lane and heavy[0] in lane_runs and all(
                isinstance(token, shell.Word) and not token.dynamic and not token.subs
                and not any(char in token.text for char in '*?[]{}~')
                and shell._word_value(token, {}) == token.text for token in tokens):
            source = [token.text for token in tokens]
            argv = heavy[0]
            if source == visited[0] and source[-len(argv):] == argv:
                script = len(source) - len(lane[1]) - 1
                source[script] = runner
                wrapped = shlex.join(source)
                return f'Heavy work must use the run queue. Use {wrapped}. ' + GUIDANCE
        if lane_runs:
            return ('Heavy work must use the run queue. Use the trusted absolute runner '
                    f'{shlex.quote(runner)} with a usable absolute checkout cwd. '
                    'Repair the existing run invocation in a separate call; do not wrap it '
                    'inside another queue. ' + GUIDANCE)
        return f'Heavy work must use the run queue. Use {wrapped}. ' + GUIDANCE
    if queued and background is not True and not subagent:
        return 'Queued runs must use Bash run_in_background:true. ' + GUIDANCE
    return None


def main():
    payload = json.load(sys.stdin)
    if payload.get('tool_name') != 'Bash':
        return
    data = payload.get('tool_input', {})
    denied = reason(data.get('command', ''), data.get('run_in_background'),
                    subagent=bool(payload.get('agent_id') or payload.get('agent_type')),
                    cwd=payload.get('cwd'))
    if denied:
        print(json.dumps({'hookSpecificOutput': {'hookEventName': 'PreToolUse',
              'permissionDecision': 'deny', 'permissionDecisionReason': denied}}))


if __name__ == '__main__':
    main()
