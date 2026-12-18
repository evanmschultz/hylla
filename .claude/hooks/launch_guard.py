"""Refuse Bash commands that bring an app to the front, run an app's program from a shell,
install graphify's git hooks, reach the developer's simulators, change worktrees by hand, or run
pnpm at a checkout's root.

A CONVENIENCE FOR AGENTS, LIKE signal_guard.py, NOT A BOUNDARY: it catches the slip an agent
makes. It runs only for agents' tool calls; the developer's own shell never runs it. Each rule
comes from what the command does:

- open in the background: `open` that opens anything without `-g` (`--background`). `man open`
  says open works "just as if you had double-clicked the file's icon", and `-g` is the one option
  that does "not bring the application to the foreground". So a document, a URL, a folder, `-R`
  (Finder) and `-e`, `-t` or `-f` (an editor) come to the front as an app does, and are judged
  the same. `-j` hides the app, and nothing documents that it keeps focus, so it still needs
  `-g`. Options are read as getopt reads them: up to the first file, and `-i`, `-o`, `-a`,
  `-b`, `-s`, `-u` and their long forms take the next word. A `-g` after `--args` goes to the
  app. A bare `open` only prints its usage and passes.
- no app program from a shell: a command word inside `*.app/Contents/MacOS/`. It starts the
  program outside Launch Services, in front, as a child of the shell.
- no graphify git hook: `graphify hook install`, also as `python3 -m graphify`, `uvx graphify`
  and `pipx run graphify`. `graphify --help` says it installs post-commit and post-checkout git
  hooks; git keeps hooks in the folder every worktree shares, so every commit and checkout would
  run graphify. `hook uninstall` and `hook status` pass.
- never his simulators: a `simctl` command other than `list` and `help` that names
  `iPhone 17 Pro` or `iPhone 17e` (the device type of `create` aside); `booted` on any
  subcommand that is not read-only, since the booted simulator may be his; `all` for `shutdown`,
  `erase` and `delete`; `unavailable` for `delete`.
- only through the lane tool: every `wt` (worktrunk) command but the read-only ones, and every
  `git worktree` command but `list`. Lanes are cut, owned, synced and released through
  `/Volumes/HyllaBuild/lane-bin/lane`, which runs worktrunk as a child process of its own, not
  through an agent's shell, and records who owns each lane. Only the developer approves
  worktrunk's hooks. What passes: `wt list`, `wt config show` and `wt config approvals list`,
  with any options; `wt --version`; `git worktree list`; and a help form, a command whose words
  are only subcommand names and `-h` or `--help` (`wt switch --help`, `git worktree add -h`).
  Any other option in a help form may take `--help` as its value, so that form is refused.
  worktrunk's global options (`-C`, `--config`, `--config-set`, `-v`, `-y`) and git's (`-C`,
  `-c`, `--git-dir` and the rest) are read wherever worktrunk or git read them. Any other
  subcommand, an alias among them, is refused. Words handed in by `xargs` are refused unless the
  written words already make a `list` or `show`.
- pnpm runs in its package folder: a `pnpm` command (also `corepack pnpm`) whose project is a
  checkout's root. pnpm takes as its project the nearest folder, from where it runs up, that
  holds a `package.json`. The root holds one only so that corepack picks the pinned pnpm; it is
  no pnpm workspace, so pnpm writes a stray `pnpm-lock.yaml` and `node_modules` there. A
  checkout's root is a folder holding `.git` (a folder in the main checkout, a file in a lane);
  one that also holds `pnpm-workspace.yaml` is a workspace, and passes. Where pnpm runs is
  read from the hook's working directory, an earlier `cd` or `pushd` on the same line, and
  `--dir`, `-C` or `--prefix`. `pnpm --version`, `-v`, `--help`, `-h` and `pnpm help` only
  print, and pass.
- a subagent (a helper) uses read-only git: for a call that carries `agent_id`,
  `helper_git_refusal` refuses a plain git write, a `gh pr` that changes a pull request, and
  `lane` beyond its reads and help. It reads only plain spellings; see its docstring.

A word is judged where the shell runs it: in command position, behind launchers (`env`, `exec`,
`nohup`, `timeout`, `caffeinate`, `arch`, `xargs` and the like), inside `( )`, `$(...)`,
backticks, `sh -c`, `eval`, `find -exec`, a here-string or here-document fed to a shell, the
substitutions of an unquoted here-document, and a name the same command binds. Any other
here-document body is input, not commands, so a commit message may say these words. A shell or
`source` that reads its commands from a pipe (`echo "open -a X" | sh`) is refused when the line
holds a trigger word, since the text it runs cannot be read. Program names are compared without
case, as the macOS file system finds them: `OPEN` runs `/usr/bin/open`. A line holding a trigger
word that cannot be split into words is refused.

WHAT IT DOES NOT SEE:

- a program word built at run time other than by a name the command binds: `$X` set elsewhere,
  a substitution, a glob;
- a symlink to an app's program, or a `cd` into a bundle followed by a relative path: a word is
  judged as written, against the hook's working directory;
- a simulator of his named by its UDID;
- a program word handed over as a variable or substitution: `simctl boot "$DEV"`,
  `simctl boot $(cat udid)`;
- a script that does any of this itself, `osascript ... activate`, `env -S`, `script`, `watch`,
  `launchctl submit`, and graphify's other install commands (`graphify claude install` and the
  rest);
- a build that runs on a simulator, such as `xcodebuild -destination 'name=iPhone 17 Pro'`;
- where pnpm runs, when a `cd`, `pushd` or `--dir` target is built at run time (`$X`, a
  substitution, a glob) or is `cd -`: that pnpm passes, as a word built at run time passes the
  other rules. A `cd` inside `( ... )` is read as lasting past the `)`, a substitution's pnpm
  is judged from where the line began, and `env -C` is not followed;
- a git alias that runs `worktree` (`git -c alias.w=worktree w add`, or one in a config file),
  `git worktree` spelled through a variable, and worktrunk started as `git wt` or under
  another name.
"""

import json
import os
import re
import shlex
import sys

from shell_words import (HEREDOC_MARK, SUBST, Paren, _body_substitutions, _cut_heredocs,
                         _mask_substitutions, _prerender, _redirection_span, _segment_tokens,
                         bound_expansion, readings, shell_script, split_segments)

MAX_DEPTH = 6
# Only a command holding one of these words can break a rule; every other command leaves at once.
TRIGGER = re.compile(r"(?<![\w-])(?:open|simctl|graphify|wt|worktree|pnpm)(?![\w-])|\.app/")
BUNDLE_PROGRAM = ".app/contents/macos/"
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "mksh", "yash"})
KEYWORDS = frozenset({"!", "{", "do", "then", "else", "elif", "if", "while", "until", "coproc"})
# The words that name standard input as a file a shell reads its commands from.
STDIN_FILES = frozenset({"-", "/dev/stdin", "/dev/fd/0"})
# Launchers that run the rest of their words as a command, with the options that take a value.
# An option not listed is read as taking none, so the word after it may be read as the command:
# that can only find more commands, never fewer.
LAUNCHERS = {
    "env": {"-u", "-C", "-P", "-S", "--unset", "--chdir", "--split-string"},
    "command": set(), "builtin": set(), "exec": {"-a"}, "nohup": set(), "noglob": set(),
    "nocorrect": set(), "time": set(), "nice": {"-n", "--adjustment"},
    "stdbuf": {"-i", "-o", "-e"}, "setsid": set(), "caffeinate": {"-t", "-w"},
    "sudo": {"-u", "-g", "-C", "-h", "-p", "-U", "-D", "-R", "-T"}, "doas": {"-u", "-C"},
    "timeout": {"-s", "-k", "--signal", "--kill-after"},
    "xargs": {"-E", "-I", "-J", "-L", "-n", "-P", "-R", "-S", "-s", "-a", "-d", "--max-args",
              "--max-procs", "--arg-file", "--delimiter", "--replace", "--eof", "--max-chars",
              "--max-lines"},
    # `arch`'s options are whole words: `-arm64` is one flag, `-arch` takes a value.
    "arch": {"-arch", "-e", "-d"},
}
WHOLE_WORD_OPTIONS = frozenset({"arch"})
EXEC_ARGS = frozenset({"-exec", "-execdir", "-ok", "-okdir"})

# open(1), from its man page and the usage text in /usr/bin/open.
OPEN_VALUES = frozenset("absuio")
OPEN_LONG = {"--url": "u", "--stdin": "i", "--stdout": "o", "--stderr": "", "--env": "",
             "--arch": "", "--background": "g", "--hide": "j", "--fresh": "F",
             "--reveal": "R", "--wait-apps": "W", "--new": "n", "--header": "h"}
OPEN_LONG_VALUES = frozenset({"--url", "--stdin", "--stdout", "--stderr", "--env", "--arch"})
# Options that open something with no file named.
OPEN_OPENS = frozenset("abefhtuR")

XCRUN_VALUES = frozenset({"--sdk", "-sdk", "--toolchain", "-toolchain"})
XCRUN_RUNS_NOTHING = frozenset({"-f", "--find", "-h", "--help", "--version"})
SIMCTL_VALUES = frozenset({"--set", "--profiles"})
SIMCTL_HARMLESS = frozenset({"list", "help"})
SIMCTL_READ_ONLY = frozenset({"appinfo", "listapps", "get_app_container", "getenv", "diagnose"})
IO_READ_ONLY = frozenset({"screenshot", "enumerate"})
HIS_SIMULATORS = frozenset({"iphone 17 pro", "iphone 17e"})
# The words that reach every simulator, his among them, for each subcommand.
REACHES_ALL = {"shutdown": {"all"}, "erase": {"all"}, "delete": {"all", "unavailable"}}
PYTHON = re.compile(r"python(?:3(?:\.\d+)?)?")

# worktrunk's global options that take a value, read anywhere on its line, as clap reads them.
WT_VALUES = frozenset({"-C", "--config", "--config-set"})
# The worktrunk commands that only read, by their leading subcommand words.
WT_READ_ONLY = (("list",), ("config", "show"), ("config", "approvals", "list"))
# git's global options that take a value, before its subcommand.
GIT_VALUES = frozenset({"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                        "--super-prefix", "--list-cmds"})
HELP = frozenset({"-h", "--help"})

# The commands that move the shell, so a later pnpm is judged from where it lands.
MOVERS = frozenset({"cd", "pushd"})
GLOB_CHARS = re.compile(r"[*?\[]")
# pnpm's options that name the folder it runs in.
PNPM_DIR_OPTIONS = frozenset({"-C", "--dir", "--prefix"})
# pnpm's options that only print, given with no command.
PNPM_ONLY_PRINTS = frozenset({"-v", "--version", "-h", "--help"})
# The files pnpm reads as a project's manifest.
MANIFESTS = ("package.json", "package.yaml", "package.json5")

OWN_SIMULATOR = ("Create your own (`xcrun simctl create <name> <device type> <runtime>`) and pass "
                 "its UDID.")
REFUSED_OPEN = ("Refused: `open` without `-g` brings what it opens to the front, over the "
                "developer's work (rule: open in the background). Put `-g` before the first "
                "file: `open -g <the same arguments>`.")
REFUSED_APP = ("Refused: `{word}` starts an app's program from a shell, outside Launch Services "
               "and in front (rule: no app program from a shell). Start its bundle instead: "
               "`open -g {bundle} --args <its arguments>`.")
REFUSED_HOOK = ("Refused: `graphify hook install` adds post-commit and post-checkout git hooks "
                "that every worktree of the repository shares, so each commit and checkout then "
                "runs graphify (rule: no graphify git hook). Rebuild the graph yourself: "
                "`graphify update <absolute checkout>`.")
REFUSED_NAMED = ("Refused: `simctl {sub}` names `{name}`, one of the developer's own simulators "
                 "(rule: never his simulators). " + OWN_SIMULATOR)
REFUSED_BOOTED = ("Refused: `simctl {sub} booted` acts on whichever simulator is booted, which may "
                  "be the developer's iPhone 17 Pro or iPhone 17e (rule: never his simulators). "
                  + OWN_SIMULATOR)
REFUSED_ALL = ("Refused: `simctl {sub} {word}` reaches every simulator, the developer's iPhone 17 "
               "Pro and iPhone 17e among them (rule: never his simulators). " + OWN_SIMULATOR)
REFUSED_DEEP = ("Refused: this command nests shells more than {depth} deep, too deep to read "
                "(rule: the launch rules). Write it without nested shells.")
REFUSED_UNSPLIT = ("Refused: this command cannot be split into words, so its launches cannot be "
                   "read (rule: the launch rules). Write it plainly, with every quote closed.")
REFUSED_PIPED = ("Refused: `{name}` runs commands it reads from a pipe, which cannot be read "
                 "(rule: the launch rules). Write the commands on the line itself.")
REFUSED_WORKTREE = ("Refused: `{command}` changes worktrees, branches or worktrunk's settings by "
                    "hand (rule: only through the lane tool). Orch cuts, owns, syncs and releases "
                    "lanes through the lane tool: `/Volumes/HyllaBuild/lane-bin/lane "
                    "cut|own|sync|release --as <your board name> ...`; `lane --help` shows the "
                    "rest, and a builder asks its orch on the piece's card. Only the developer "
                    "approves worktrunk's hooks (`wt config approvals add`). `wt list`, `wt "
                    "config show`, `wt config approvals list`, `git worktree list` and `--help` "
                    "pass.")
REFUSED_PNPM = ("Refused: pnpm at a checkout's root writes a stray pnpm-lock.yaml there (rule: "
                "pnpm runs in its package folder). Run it in the package folder: "
                "`pnpm --dir app <the same arguments>` (or `mobile`), or `cd app` first.")
UNJUDGED_FIX = "Write the command plainly, or report the fault on your card."


# Mirrors the shipped board limit. This guard on agent tool calls is a convenience,
# not an authority boundary or daemon authentication.
TERMINAL_ROLE = "orch"
TERMINAL_TOOLS = {("launch",): "hylla_agent_launch",
                  ("terminal", "close"): "hylla_terminal_close",
                  ("terminal", "start"): "hylla_terminal_start"}


def refusal(command: str, cwd: str, *, helper: bool = False) -> str | None:
    """Why the launch rules refuse `command` run in `cwd`, as the whole deny reason, or None."""
    texts = [t for text in readings(command) for t in (text, bound_expansion(text)) if t]
    role = os.environ.get("HYLLA_AGENT_TYPE")
    restriction = ("a helper" if helper else "HYLLA_AGENT_TYPE is absent or empty" if not role
                   else f"agent type {role!r}" if role != TERMINAL_ROLE else None)
    if not (any(TRIGGER.search(plain) or (restriction and ("hylla" in plain or "cargo" in plain) and
                ("launch" in plain or "terminal" in plain)) for plain in map(_plain, texts))
            or ".app/" in cwd.casefold()):
        return None
    for text in texts:
        why = _judge(text, cwd, 0, {}, cwd, restriction)
        if why:
            return why
    return None


def _plain(text: str) -> str:
    """`text` as the shell reads its words, casefolded: quotes and backslashes removed, `$'...'`
    decoded."""
    return re.sub(r"[\\'\"]", "", _prerender(text)).casefold()


def _program(word: str) -> str:
    """The program a command word names: its file name, read past zsh's `=`, without case, as the
    macOS file system finds it."""
    return os.path.basename(word[1:] if word.startswith("=") and len(word) > 1 else word).casefold()


def _judge(text: str, cwd: str, depth: int, heredocs: dict, here: str, restriction: str | None) -> str | None:
    """`here` is where the shell stands, moved by each `cd`; "" when it cannot be read."""
    if depth > MAX_DEPTH:
        return REFUSED_DEEP.format(depth=MAX_DEPTH)
    masked, bodies = _mask_substitutions(_prerender(_cut_heredocs(text, heredocs)))
    for body in bodies:
        why = _judge(body, cwd, depth + 1, heredocs, here, restriction)
        if why:
            return why
    cursor = 0
    for segment in split_segments(masked):
        at = masked.find(segment, cursor)
        piped = at >= 0 and "|" in masked[cursor:at] and masked[cursor:at].strip() != "||"
        cursor = at + len(segment) if at >= 0 else cursor
        tokens = _segment_tokens(segment.strip())
        if tokens is None:
            return REFUSED_UNSPLIT
        for n, group in enumerate(_groups(tokens)):
            why = _judge_words(group, cwd, depth, heredocs, here, restriction, piped and n == 0)
            if why:
                return why
            here = _moved(group, here)
    return None


def _groups(tokens: list[str]) -> list[list[str]]:
    """The word lists between unquoted parens, each of which opens a command position."""
    groups, current = [], []
    for t in tokens:
        if isinstance(t, Paren):
            groups.append(current)
            current = []
        else:
            current.append(t)
    groups.append(current)
    return [g for g in groups if g]


def _past_options(words: list[str], i: int, values, whole: bool) -> int:
    """The index past the options at `i`, each value of one in `values` included."""
    while i < len(words):
        w = words[i]
        if w == "--":
            return i + 1
        if not w.startswith("-") or w == "-":
            return i
        if whole or w.startswith("--"):
            name, eq, _ = w.partition("=")
            i += 2 if name in values and not eq else 1
            continue
        step = 1
        for k, ch in enumerate(w[1:], 1):
            if "-" + ch in values:
                step = 2 if k == len(w) - 1 else 1
                break
        i += step
    return i


def _rustup_operand(words: list[str], i: int, *, global_options: bool = False) -> int:
    """Redirections belong to the shell, not to rustup's options or operands."""
    options = True
    while i < len(words):
        span = _redirection_span(words, i)
        if span is not None:
            i = span
        elif options and words[i].startswith(('-', '+') if global_options else '-'):
            options = words[i] != '--'
            i += 1
        else:
            break
    return i


def _command(words: list[str], *, terminal: bool = False):
    """(index of the command word, whether `xargs` feeds it more words), past assignments,
    redirections, keywords and launchers; (None, False) when no program runs."""
    i, fed = 0, False
    while i < len(words):
        w = words[i]
        if ASSIGNMENT.match(w) or w in KEYWORDS:
            i += 1
            continue
        if w == "function":
            # `function f { ...`: the name is no command.
            i += 2
            continue
        span = _redirection_span(words, i)
        if span is not None:
            i = span
            continue
        name = _program(w)
        if name == 'rustup':
            run = _rustup_operand(words, i + 1, global_options=True)
            if words[run:run + 1] == ['run']:
                if not terminal:
                    toolchain = _rustup_operand(words, run + 1)
                    i = _rustup_operand(words, toolchain + 1)
                    continue
                # A conservative guard rule, not a claim of observed rustup dispatch.
                target = next((j for j in range(run + 1, len(words))
                               if _program(words[j]) in ('cargo', 'hylla')), None)
                if target is not None:
                    return target, fed
                if run == i + 1 and run + 2 < len(words):
                    i = run + 2
                    continue
        values = LAUNCHERS.get(name)
        if values is None:
            return i, fed
        operand = _past_options(words, i + 1, values, name in WHOLE_WORD_OPTIONS)
        if name == "command" and any(
                not a.startswith("--") and ("v" in a or "V" in a)
                for a in words[i + 1:operand]):
            # `command -v` only describes the words after it.
            return None, False
        fed |= name == "xargs"
        i = operand
        if name == "timeout" and i < len(words):
            i += 1
    return None, False


_CARGO_VALUES = {'--config', '--color', '-Z', '-C', '--features', '-F', '--profile',
                 '--jobs', '-j', '--target', '--target-dir', '--message-format',
                 '--timings-format', '--example', '--manifest-path', '--package', '-p', '--bin'}


def _cargo_run(words: list[str]):
    """Split run options from program arguments; never read program options as Cargo's.

    Cargo Book: https://doc.rust-lang.org/cargo/commands/cargo-run.html (SYNOPSIS).
    Treat the first positional argument after run as program input even without `--`.
    """
    opts = {}
    run = False
    i = int(bool(words) and words[0].startswith('+'))
    while i < len(words):
        word = words[i]
        i += 1
        if word == '--':
            return (opts, words[i:]) if run else None
        if not word.startswith('-'):
            if run:
                return opts, words[i - 1:]
            if word not in ('run', 'r'):
                return None
            run = True
            continue
        key, eq, value = word.partition('=')
        if not word.startswith('--'):
            for j, ch in enumerate(word[1:], 1):
                if '-' + ch in _CARGO_VALUES:
                    key = '-' + ch
                    value = word[j + 1:].removeprefix('=')
                    eq = word[j + 1:]
                    break
        if key in _CARGO_VALUES:
            if not eq:
                if i == len(words):
                    return None
                value = words[i]
                i += 1
            opts['--package' if key == '-p' else key] = value
    return None


def _terminal_args(name: str, args: list[str], here: str) -> list[str]:
    if name == "hylla":
        return args
    parsed = _cargo_run(args) if name == 'cargo' else None
    if parsed is None:
        return []
    opts, program_args = parsed
    if '--example' in opts:
        return []
    if opts.get('--package', 'hylla-cli') != 'hylla-cli' or opts.get('--bin', 'hylla') != 'hylla':
        return []
    action = tuple(arg for arg in program_args if arg != '--json')
    if not any(action[:len(path)] == path for path in TERMINAL_TOOLS):
        return []
    here = _landed(opts.get('-C', '.'), here)
    manifest = _landed(opts['--manifest-path'], here) if '--manifest-path' in opts else None
    if manifest == '' or (manifest is None and not here):
        raise ValueError('cannot determine the Cargo workspace directory')
    if manifest is not None and os.path.basename(manifest) != 'Cargo.toml':
        return []
    # A same-named package in another workspace is not this CLI.
    directory = os.path.realpath(os.path.dirname(manifest) if manifest else here)
    while not os.path.exists(os.path.join(directory, "Cargo.toml")):
        parent = os.path.dirname(directory)
        if parent == directory:
            return []
        directory = parent
    root = os.path.realpath(os.path.join(os.path.dirname(__file__), "../.."))
    cli = os.path.join(root, 'crates/hylla-cli')
    if directory == cli:
        return program_args
    if '--package' not in opts and '--bin' not in opts:
        return []
    import tomllib
    import pathlib
    member = pathlib.Path(directory)
    workspace = pathlib.Path(root)
    if member == workspace:
        return program_args
    if not member.is_relative_to(workspace):
        return []
    with (workspace / 'Cargo.toml').open('rb') as file:
        layout = tomllib.load(file)['workspace']
    for field, result in [('exclude', []), ('members', program_args)]:
        if any(member == entry for pattern in layout.get(field, []) for entry in workspace.glob(pattern)):
            return result
    return []


def _judge_words(words: list[str], cwd: str, depth: int, heredocs: dict, here: str,
                 restriction: str | None, piped: bool = False) -> str | None:
    """Why one command's words break a rule, the text it hands to a shell included, or None.
    `piped` says the command reads a pipe on its standard input."""
    k, fed = _command(words)
    if k is None:
        return None
    word, args = words[k], words[k + 1:]
    name = _program(word)
    if piped and _reads_stdin(name, args):
        return REFUSED_PIPED.format(name=name)
    for text in _handed_text(words, name, args, heredocs):
        why = _judge(text, cwd, depth + 1, heredocs, here, restriction)
        if why:
            return why
    if name in ("find", "gfind", "bfs"):
        for j, a in enumerate(args):
            if a in EXEC_ARGS:
                sub = args[j + 1:]
                end = next((m for m, x in enumerate(sub) if x in (";", "+")), len(sub))
                why = _judge_words(sub[:end], cwd, depth + 1, heredocs, here, restriction)
                if why:
                    return why
    if restriction:
        target, _ = _command(words, terminal=True)
        commands = [arg for arg in _terminal_args(_program(words[target]), words[target + 1:], here)
                    if arg != '--json'] if target is not None else []
        for path, tool in TERMINAL_TOOLS.items():
            if tuple(commands[:len(path)]) == path:
                return f"Refused ({restriction}). Use the board tool {tool} instead."
    if name == "open":
        return _open_refusal(args, fed)
    bundle = _bundle(word, cwd)
    if bundle:
        return REFUSED_APP.format(word=word, bundle=shlex.quote(bundle))
    graphify = _graphify_args(name, args)
    if graphify is not None:
        operands = [a for a in graphify if not a.startswith("-")]
        return REFUSED_HOOK if operands[:2] == ["hook", "install"] else None
    simctl = _simctl_args(name, args)
    if simctl is not None:
        return _simctl_refusal(simctl)
    if name == "wt":
        return _wt_refusal(args, fed)
    if name == "git":
        return _git_worktree_refusal(args, fed)
    pnpm = args if name == "pnpm" else args[1:] if name == "corepack" and args[:1] == ["pnpm"] \
        else None
    if pnpm is not None:
        return _pnpm_refusal(pnpm, here)
    return None


def _landed(target: str, here: str) -> str:
    """The folder `target` names, judged from `here`; "" when it cannot be read."""
    if not target or target == "-" or "$" in target or SUBST in target \
            or GLOB_CHARS.search(target):
        return ""
    target = os.path.expanduser(target)
    if not os.path.isabs(target):
        if not here:
            return ""
        target = os.path.join(here, target)
    return os.path.normpath(target)


def _moved(words: list[str], here: str) -> str:
    """Where the shell stands after one command: moved by `cd` or `pushd`, else `here`."""
    k, _ = _command(words)
    if k is None or _program(words[k]) not in MOVERS:
        return here
    targets = [w for w in words[k + 1:] if w == "-" or not w.startswith("-")]
    return _landed(targets[0] if targets else "~", here)


def _pnpm_refusal(args: list[str], here: str) -> str | None:
    """Why a pnpm command is refused: its project is a checkout's root that is no workspace."""
    folder, operands, prints, i = here, [], False, 0
    while i < len(args):
        a = args[i]
        if a == "--":
            break
        name, eq, value = a.partition("=")
        if name in PNPM_DIR_OPTIONS:
            target = value if eq else (args[i + 1] if i + 1 < len(args) else "")
            folder = _landed(target, here)
            i += 1 if eq else 2
            continue
        if a.startswith("-C") and len(a) > 2:
            folder = _landed(a[2:], here)
        elif a in PNPM_ONLY_PRINTS:
            prints = True
        elif not a.startswith("-"):
            operands.append(a)
        i += 1
    if (prints and not operands) or operands[:1] == ["help"] or not folder:
        return None
    project = folder
    while not any(os.path.isfile(os.path.join(project, m)) for m in MANIFESTS):
        parent = os.path.dirname(project)
        if parent == project:
            return None
        project = parent
    if os.path.exists(os.path.join(project, ".git")) \
            and not os.path.exists(os.path.join(project, "pnpm-workspace.yaml")):
        return REFUSED_PNPM
    return None


def _help_form(words: list[str]) -> bool:
    """Whether `words` only ask for help: subcommand names and `-h` or `--help`, nothing else.
    An option of any other kind may take `--help` as its value, so it makes no help form."""
    return any(w in HELP for w in words) and all(w in HELP or not w.startswith("-")
                                                 for w in words)


def _wt_refusal(args: list[str], fed: bool) -> str | None:
    """Why a worktrunk command is refused: any but the read-only ones and help."""
    words, i = [], 0
    while i < len(args):
        a = args[i]
        if a == "--":
            words += args[i:]
            break
        name, eq, _ = a.partition("=")
        if name in WT_VALUES and not eq:
            i += 2
            continue
        if not (eq and name in WT_VALUES) and not (a.startswith("-C") and len(a) > 2) \
                and not re.fullmatch(r"-v+|--verbose|-y|--yes", a):
            words.append(a)
        i += 1
    operands = [w for w in words if not w.startswith("-")]
    if any(tuple(operands[:len(path)]) == path for path in WT_READ_ONLY):
        return None
    if not fed and (_help_form(words) or words in (["-V"], ["--version"])):
        return None
    shown = " ".join(["wt", *operands[:3]]) if operands else "wt"
    return REFUSED_WORKTREE.format(command=shown)


def _git_worktree_refusal(args: list[str], fed: bool) -> str | None:
    """Why a `git worktree` command is refused: any but `list` and help."""
    i = 0
    while i < len(args):
        a = args[i]
        if a in GIT_VALUES:
            # Read as a subcommand too: an option misread as taking a value must not hide it.
            if args[i + 1:i + 2] == ["worktree"]:
                i += 1
                break
            i += 2
        elif a.startswith("-") and a != "--":
            i += 1
        else:
            break
    if i >= len(args) or args[i] != "worktree":
        return None
    rest = args[i + 1:]
    operands = [w for w in rest if not w.startswith("-")]
    if operands[:1] == ["list"] or (not fed and (not rest or _help_form(rest))):
        return None
    shown = " ".join(["git worktree", *operands[:1]])
    return REFUSED_WORKTREE.format(command=shown)


# The git subcommands that always write: the work tree, the index, a ref, the store or a remote.
GIT_WRITES = frozenset({"checkout", "switch", "restore", "reset", "revert", "clean", "commit",
                        "merge", "rebase", "cherry-pick", "am", "apply", "pull", "push", "fetch",
                        "rm", "mv", "add", "gc", "prune", "update-ref", "update-index", "notes",
                        "filter-branch", "replace", "bisect", "read-tree", "checkout-index",
                        "init", "maintenance", "pack-refs", "repack", "rerere", "commit-tree",
                        "mktag", "mktree", "write-tree", "fast-import", "unpack-objects"})
# Subcommands that write unless their first operand is one of these reads ("" for none).
GIT_READ_FIRST = {"stash": {"list", "show"}, "remote": {"", "show", "get-url"},
                  "submodule": {"", "status", "summary"}, "sparse-checkout": {"list"}}
# `git tag` options that put it in list mode.
TAG_LISTS = frozenset({"-l", "--list", "--contains", "--no-contains", "--points-at", "--merged",
                       "--no-merged", "--sort", "--format"})
CONFIG_WRITES = frozenset({"--unset", "--unset-all", "--add", "--replace-all", "--rename-section",
                           "--remove-section", "-e", "--edit"})
BRANCH_WRITES = frozenset({"-d", "-D", "-m", "-M", "-c", "-C", "-f", "--delete", "--move",
                           "--copy", "--force", "-u", "--set-upstream-to", "--unset-upstream",
                           "--edit-description"})
# `git branch` options whose next word is a commit or a format, not a new branch's name.
BRANCH_READ_VALUES = frozenset({"--contains", "--no-contains", "--merged", "--no-merged",
                                "--points-at", "--format", "--sort"})
CONFIG_READS = frozenset({"--get", "--get-all", "--get-regexp", "--list", "-l"})
GH_PR_WRITES = frozenset({"create", "merge", "close", "update-branch", "checkout"})
LANE_READS = ([], ["status"], ["help"], ["--help"], ["-h"], ["--version"], ["-V"])
REFUSED_HELPER_GIT = ("Refused: `{command}` changes git state, and a subagent (a helper) uses "
                      "read-only git (shared rule: non-orch agents use read-only git). Leave the "
                      "change in the work tree, or name it in your report; your parent session "
                      "commits through the lane tool.")
REFUSED_HELPER_UNSPLIT = ("Refused: this command names git, gh or lane but cannot be split into "
                          "words, so a subagent's (a helper's) use of them cannot be read (shared "
                          "rule: non-orch agents use read-only git). Write it plainly, with every "
                          "quote closed.")


def _git_writes(sub: str, rest: list[str]) -> bool:
    """Whether `git <sub> <rest>` writes, read by its plain words. `git worktree` is not read
    here: `refusal` already refuses its every write, for every caller."""
    operands = [w for w in rest if not w.startswith("-")]
    keys = {w.partition("=")[0] for w in rest}
    if sub in GIT_WRITES:
        return True
    if sub in GIT_READ_FIRST:
        return (operands[0] if operands else "") not in GIT_READ_FIRST[sub]
    if sub == "hash-object":
        return "-w" in rest
    if sub == "reflog":
        return operands[:1] in (["expire"], ["delete"])
    if sub == "symbolic-ref":
        return len(operands) >= 2 or bool({"-d", "--delete"} & keys)
    if sub == "tag":
        return bool(rest) and not (TAG_LISTS & keys or any(w.startswith("-n") for w in rest))
    if sub == "config":
        return not (CONFIG_READS & keys or operands[:1] in (["get"], ["list"])
                    or (len(operands) == 1 and operands != ["edit"] and not CONFIG_WRITES & keys))
    if sub != "branch":
        return False
    if any(w.partition("=")[0] in BRANCH_WRITES for w in rest):
        return True
    if {"-l", "--list"} & set(rest):
        return False
    named = [w for j, w in enumerate(rest)
             if not w.startswith("-") and (j == 0 or rest[j - 1] not in BRANCH_READ_VALUES)]
    return bool(named)


def helper_git_refusal(command: str) -> str | None:
    """Why a subagent (a helper) may not run `command`: a plain git write, `gh pr` that changes a
    pull request, or `lane` beyond its reads and help. The caller asks only for a subagent's call.

    This catches a helper's honest slip, such as `git checkout -- <file>` to undo its own edit. It
    is no sandbox: it reads only the plain spellings, `git [global options] <sub>` at the start of
    a command, after `cd <dir> &&`, `;` or inside `( )`. Redirections and a `#` comment are
    dropped first. The real wall is a Rust guard or the OS sandbox (card "Tooling: remove five
    Python guards; keep three until a small Rust guard replaces them")."""
    # Only this complete literal command is a patch check. Match the original
    # input, not resolved shell words: no expansion, redirection, extra option
    # or second command can inherit the exception. Keep apply in GIT_WRITES.
    if re.fullmatch(r"git[ \t]+apply[ \t]+--check(?:[ \t]+[A-Za-z0-9_./][A-Za-z0-9_./-]*)+", command):
        return None
    texts = [_cut_heredocs(text, {}) for text in readings(command)]
    for segment in (s for text in texts for s in split_segments(text)):
        tokens = _segment_tokens(segment.strip())
        if tokens is None and re.search(r"(?<![\w-])(?:git|gh|lane)(?![\w-])", segment):
            return REFUSED_HELPER_UNSPLIT
        tokens = tokens or []
        if re.search(r"(?:^|\s)#", segment):
            tokens = tokens[:next((j for j, t in enumerate(tokens) if t.startswith("#")),
                                  len(tokens))]
        for group in _groups(tokens):
            words, j = [], 0
            while j < len(group):
                span = _redirection_span(group, j)
                words += [group[j]] if span is None else []
                j = j + 1 if span is None else span
            while words and (ASSIGNMENT.match(words[0]) or words[0] in KEYWORDS):
                words = words[1:]
            if not words:
                continue
            name, args = _program(words[0]), words[1:]
            if name == "git":
                i = 0
                while i < len(args) and args[i].startswith("-"):
                    i += 2 if args[i] in GIT_VALUES else 1
                rest = args[i + 1:]
                if i < len(args) and not (_help_form(rest) or HELP & set(args[:i])) \
                        and _git_writes(args[i], rest):
                    return REFUSED_HELPER_GIT.format(command=f"git {args[i]}")
            elif name == "gh":
                # `-R`/`--repo` may stand before `pr` and between `pr` and its subcommand.
                args = [a for j, a in enumerate(args) if not a.startswith(("-R", "--repo"))
                        and (j == 0 or args[j - 1] not in ("-R", "--repo"))]
                if args[:1] == ["pr"] and args[1:2] and args[1] in GH_PR_WRITES:
                    return REFUSED_HELPER_GIT.format(command=f"gh pr {args[1]}")
            elif name == "lane" and args[:1] not in LANE_READS and not _help_form(args):
                return REFUSED_HELPER_GIT.format(command=f"lane {args[0]}")
    return None


def _handed_text(words: list[str], name: str, args: list[str], heredocs: dict) -> list[str]:
    """The text a command runs as commands of its own: a shell's `-c` script, `eval`'s words, a
    here-string or here-document fed to a shell or `source`, and the substitutions of an unquoted
    here-document."""
    texts = []
    reads = name in SHELLS or name in ("source", ".")
    if name in SHELLS:
        script = shell_script(args)
        if script is not None:
            texts.append(script)
    elif name == "eval":
        texts.append(" ".join(args))
    for i, t in enumerate(words):
        op = t.lstrip("0123456789")
        if reads and op.startswith("<<<"):
            texts.append(op[3:] or (words[i + 1] if i + 1 < len(words) else ""))
        for mark in HEREDOC_MARK.finditer(t):
            quoted, body = heredocs.get(int(mark.group(1)), (True, ""))
            if not quoted:
                texts.extend(_body_substitutions(body))
            if reads:
                texts.append(body)
    return texts


def _reads_stdin(name: str, args: list[str]) -> bool:
    """Whether a shell or `source` reads the commands it runs from standard input."""
    if name in ("source", "."):
        return args[:1] == [] or args[0] in STDIN_FILES
    if name not in SHELLS or shell_script(args) is not None:
        return False
    i, stdin = 0, False
    while i < len(args):
        a = args[i]
        if a == "--":
            i += 1
            break
        if a in ("-o", "+o", "-O", "+O"):
            i += 2
            continue
        if a.startswith("--") or (a[:1] in "-+" and len(a) > 1):
            stdin |= not a.startswith("--") and "s" in a[1:]
            i += 1
            continue
        break
    return stdin or i >= len(args) or args[i] in STDIN_FILES


def _open_refusal(args: list[str], fed: bool) -> str | None:
    seen, opens, i = set(), fed, 0
    while i < len(args):
        a = args[i]
        if a == "--args":
            break
        if a == "--" or not a.startswith("-") or a == "-":
            # The first file ends the options, as getopt reads them.
            opens = opens or any(x != "--args" for x in args[i + (a == "--"):i + 2])
            break
        if a.startswith("--"):
            name, eq, _ = a.partition("=")
            seen.add(OPEN_LONG.get(name, ""))
            i += 2 if name in OPEN_LONG_VALUES and not eq else 1
            continue
        step = 1
        for k, ch in enumerate(a[1:], 1):
            seen.add(ch)
            if ch in OPEN_VALUES:
                step = 2 if k == len(a) - 1 else 1
                break
        i += step
    if "g" in seen or not (opens or seen & OPEN_OPENS):
        return None
    return REFUSED_OPEN


def _bundle(word: str, cwd: str) -> str | None:
    """The app bundle whose program `word` runs, or None. A word with no `/` is found on PATH,
    which is how an app ships its command-line tool, so it is not judged."""
    word = word[1:] if word.startswith("=") else word
    if "/" not in word or "$" in word or SUBST in word:
        return None
    path = os.path.normpath(os.path.join(cwd, os.path.expanduser(word)))
    at = path.casefold().find(BUNDLE_PROGRAM)
    return path[:at + len(".app")] if at >= 0 else None


def _graphify_args(name: str, args: list[str]) -> list[str] | None:
    """The words graphify is given, however it is started, or None when it is not started."""
    if name == "graphify":
        return args
    if PYTHON.fullmatch(name):
        for j, a in enumerate(args):
            if a == "-m" and args[j + 1:j + 2] == ["graphify"]:
                return args[j + 2:]
            if a == "-mgraphify":
                return args[j + 1:]
            if not a.startswith("-"):
                return None
        return None
    if (name == "uvx" or (name == "pipx" and args[:1] == ["run"])
            or (name == "uv" and (args[:1] == ["run"] or args[:2] == ["tool", "run"]))):
        # `--from graphify` and `--with graphify` name the package too, so the graphify word
        # that is given `hook install` is the one judged.
        found = None
        for j, a in enumerate(args):
            if re.split(r"[@=<>]", a, maxsplit=1)[0].casefold() == "graphify":
                rest = args[j + 1:]
                if [w for w in rest if not w.startswith("-")][:2] == ["hook", "install"]:
                    return rest
                found = rest if found is None else found
        return found
    return None


def _simctl_args(name: str, args: list[str]) -> list[str] | None:
    """The words simctl is given, through `xcrun` too, or None when simctl does not run."""
    if name == "simctl":
        return args
    if name != "xcrun":
        return None
    i = 0
    while i < len(args):
        a = args[i]
        if a in XCRUN_VALUES:
            i += 2
        elif a in XCRUN_RUNS_NOTHING or a.startswith("--show-"):
            return None
        elif a.startswith("-"):
            i += 1
        else:
            return args[i + 1:] if _program(a) == "simctl" else None
    return None


def _simctl_refusal(args: list[str]) -> str | None:
    i = 0
    while i < len(args) and args[i].startswith("-"):
        i += 2 if args[i] in SIMCTL_VALUES else 1
    if i >= len(args) or args[i] in SIMCTL_HARMLESS:
        return None
    sub, rest = args[i], args[i + 1:]
    operands = [w for w in rest if not w.startswith("-")]
    for j, w in enumerate(operands):
        # `create <name> <device type> <runtime>`: the type may be spelled as his device is.
        if sub == "create" and j == 1:
            continue
        if " ".join(w.split()).casefold() in HIS_SIMULATORS:
            return REFUSED_NAMED.format(sub=sub, name=w)
    lowered = [w.casefold() for w in rest]
    read_only = sub in SIMCTL_READ_ONLY or (sub == "io" and IO_READ_ONLY & set(lowered))
    if "booted" in lowered and not read_only:
        return REFUSED_BOOTED.format(sub=sub)
    for w in lowered:
        if w in REACHES_ALL.get(sub, ()):
            return REFUSED_ALL.format(sub=sub, word=w)
    return None


def main() -> int:
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not an object")
        why = None
        if event.get("tool_name") == "Bash":
            command = (event.get("tool_input") or {}).get("command", "")
            if not isinstance(command, str):
                raise ValueError("the shell command is not text")
            why = refusal(command, event.get("cwd") or os.getcwd(), helper="agent_id" in event)
    except Exception as e:  # noqa: BLE001 - a call this guard cannot judge is refused
        why = (f"Refused: the launch rules could not judge this call ({type(e).__name__}: {e}). "
               + UNJUDGED_FIX)
    if why is None:
        return 0
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                                             "permissionDecision": "deny",
                                             "permissionDecisionReason": why}}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
