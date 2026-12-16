"""Deny Bash commands that carry a secret or print one back into the transcript.

Three things leak a key through a shell command:

1. The key is written into the command text. The model has already produced it,
   so it is in the transcript; stopping the run keeps it out of argv, process
   listings, logs and audit.db. It cannot un-leak it, so the message says rotate.
2. A command prints OTHER processes' command lines or environments (`pgrep -fl`,
   `ps aux`, `ps -E`, `/proc/<pid>/cmdline`). On macOS any user can read any
   process's argv, and the agent is the same user as every process it spawned,
   so a key passed on some other command line comes back through these.
3. A command prints a secret-named variable (`echo $OPENROUTER_API_KEY`) or a
   stored secret (`security find-generic-password -w`, `op read`, `gh auth token`)
   to output nothing captures. Captured into a variable or a file, it is allowed:
   that is how a key reaches a command without entering output or argv. A pipe
   counts as captured only when every reader holds what it reads: a counter
   (`wc`, `rg -c`), `curl -H @-`, or a command that takes a secret on stdin
   (`docker login --password-stdin`, `gh secret set`). Any other reader could
   print it, so it is denied. `cmd < <(read)` and `cmd <<< "$(read)"` feed stdin
   the same way and are judged the same way. A redirect to a terminal device
   prints, and a file redirect beside a pipe does not stop the pipe: zsh sends
   stdout to both. Two things print a secret AFTER expansion, on stderr, which no
   capture holds: verbose or tracing curl (`-v`, `--trace`) prints the request it
   sends, and xtrace (`set -x`, `bash -x`) prints each command. Either one beside
   a secret variable or a stored-secret read is denied.
4. A command puts a secret on a process's command line, where any process on
   the machine can read it (`ps`, `pgrep -fl`): a secret-named variable expanded
   into a program's words (`rg "$OPENROUTER_API_KEY"`, `env K="$KEY" cmd`,
   `eval`, `bash -c "... $KEY"`), a stored-secret read or environment-reading
   code substituted there (`"$(gh auth token)"`), or a secret piped into
   `xargs`. An assignment before the command (`K="$KEY" cmd`) goes into its
   environment and is allowed; so are builtins (`[ -n "$KEY" ]`, `printf`,
   `export`), whose words reach no process, and passing the variable's NAME.

This hook sees the command BEFORE shell expansion, so `$NAME` is never a key to
it: rule 4 judges where the shell WILL expand it. It is a heuristic: it
catches the common leak shapes and stays out of the way of ordinary commands.

KNOWN GAPS. Each needs the guard to know what a program does at run time, or to
read text it never sees; chasing them would deny ordinary commands.

- A secret passed as an argument to a command whose error prints it
  (`wc -c $(gh auth token)`): the guard cannot know which errors echo arguments.
- Descriptor duplication written as input (`gh auth token 1<&2 | wc -c`) points
  stdout at the terminal: the guard reads only the output forms of a stdout redirect.
- `env`, `printenv` with no name, `export -p`, `set` with no arguments, `declare -x`:
  each prints every variable, and forbidding them would forbid inspecting a shell.
- Interpreters that read the environment are judged only when code given on the
  command line names a secret variable beside an environment read
  (`python3 -c 'print(os.environ["API_KEY"])'`); a name built at run time, a
  script file, or code a program passes to a subprocess is not seen.
- A secret reaching argv through a variable holding it under a plain name
  (`K=$API_KEY; rg "$K"`) or a file (`xargs -a key`): the guard judges names,
  not data flow.
- Secret names come from the name's shape (`*_API_KEY`, `*_TOKEN`, `*_SECRET`,
  `*_PASSWORD`, ...). A secret settings.db holds under a name of another shape
  is not known to the hook.
- Function bodies: a definition prints nothing, and the call is judged by its
  name, not by the body it runs.
- Here-docs and here-strings of a secret variable into a reader that is not a
  shell (`cat <<EOF` with `$API_KEY`, `cat <<< "$API_KEY"`): the body is data.
- A `bash -x` heredoc script, and xtrace switched on inside a script file or by
  an exported `SHELLOPTS`: the guard reads only the command line.
- Variable names in camelCase or lowercase (`$apiKey`): only UPPER_CASE names are
  judged, since lowercase shell variables are mostly loop and local names.
- A curl config file (`-K`) that turns verbose on: the file is not read.
- Output after the command runs is never checked: redacting secrets from tool
  output would need a PostToolUse hook, which is not built.

Every scan is linear in the command's length, so no command is too long to read
and no value is too long to judge. One exception: a command that both assigns a
name and expands it is read a second time through the subagent gate's binding
resolver, whose shlex tokenizer is quadratic in a word's length. Command lines
nested deeper than the guard follows are denied, never skipped.

Every deny reason names the rule and a redacted form (prefix and length) and
never repeats the matched value, because the reason is returned to the model.

Provider shapes follow the gitleaks and trufflehog detectors. The Together AI
shape has no provider source; the DeepSeek shape is too generic without the word
"deepseek" near it. Both are best-effort.
"""

import json
import math
import re
import sys
from bisect import bisect_left
from collections import Counter
from dataclasses import dataclass, field
from functools import lru_cache

# The resolver every Bash hook shares, so a name bound to a program is read as
# that program here exactly as every other hook reads it.
from shell_words import bound_expansion, readings

# Command lines nested inside command lines: `$(...)`, `sh -c`, heredoc scripts.
# Each level re-reads its text, so an unbounded depth would make the scan quadratic.
MAX_DEPTH = 8

# ---------------------------------------------------------------------------
# Rule family 1: a literal secret in the command text.
# Each pattern names its random part `body`, which is what a fixture check reads.
# ---------------------------------------------------------------------------

END = r"(?![\w-])"

# Where an OpenAI key's random part starts. The key is found from here outward,
# because a pattern that starts at every `sk-` re-reads the rest of its run each time.
OPENAI_MARK = "T3BlbkFJ"
OPENAI = re.compile(
    r"\bsk-(?:(?:proj|svcacct|service|admin)-[A-Za-z0-9_-]+|[a-zA-Z0-9]+)"
    r"(?P<body>T3BlbkFJ[A-Za-z0-9_-]+)" + END
)
OPENAI_HEAD = re.compile(r"\bsk-(?:(?:proj|svcacct|service|admin)-[A-Za-z0-9_-]++|[a-zA-Z0-9]++)\Z")
KEY_CHARS = re.compile(r"[A-Za-z0-9_-]*")


def openai_keys(text: str):
    floor = 0  # no key can start before this: an earlier start would have reached a marker already tried
    mark = text.find(OPENAI_MARK)
    while mark >= 0:
        start = mark - len(KEY_CHARS.match(text[floor:mark][::-1]).group())
        head = OPENAI_HEAD.search(text, start, mark)
        # The tail is read only behind a head: it runs to the end of the run, past later markers.
        tail_end = KEY_CHARS.match(text, mark + len(OPENAI_MARK)).end() if head else 0
        if head is None or tail_end == mark + len(OPENAI_MARK):
            floor = mark
            mark = text.find(OPENAI_MARK, mark + 1)
            continue
        m = OPENAI.match(text, head.start(), tail_end)
        if m is not None:
            yield m
        floor = tail_end
        mark = text.find(OPENAI_MARK, tail_end)


# A variable-length tail is never followed by END: a tail that must end before a
# character it cannot hold would re-read the rest of its run from every start.
PROVIDER_RULES = [
    ("anthropic-api-key", "sk-ant-", r"\bsk-ant-(?:api03|admin01)-(?P<body>[\w-]{93}AA)" + END),
    # No merged gitleaks or trufflehog detector covers Claude OAuth tokens; this is
    # the shape proposed in gitleaks PR #2159, lengths left open.
    ("anthropic-oauth-token", "sk-ant-oat01-", r"\bsk-ant-oat01-(?P<body>[\w-]{40,})"),
    ("anthropic-oauth-refresh-token", "sk-ant-ort01-", r"\bsk-ant-ort01-(?P<body>[\w-]{40,})"),
    ("openai-api-key", "sk-", openai_keys),
    ("openrouter-api-key", "sk-or-v1-", r"\bsk-or-v1-(?P<body>[0-9a-f]{64})" + END),
    ("groq-api-key", "gsk_", r"\bgsk_(?P<body>[a-zA-Z0-9]{52})" + END),
    ("xai-api-key", "xai-", r"\bxai-(?P<body>[0-9a-zA-Z_]{80})" + END),
    ("huggingface-token", "hf_", r"\b(?:hf_|api_org_)(?P<body>[a-zA-Z0-9]{34})" + END),
    ("replicate-api-token", "r8_", r"\br8_(?P<body>[0-9A-Za-z_-]{37})" + END),
    ("together-api-key", "tgp_v1_", r"\btgp_v1_(?P<body>[A-Za-z0-9_-]{43})" + END),
    (
        "deepseek-api-key",
        "sk-",
        r"(?i:deepseek)[\s\S]{0,40}?\bsk-(?P<body>[a-z0-9]{32})" + END,
    ),
    ("github-token", "ghp_", r"\bgh[pousr]_(?P<body>[0-9a-zA-Z]{36})" + END),
    ("github-fine-grained-pat", "github_pat_", r"\bgithub_pat_(?P<body>\w{82})" + END),
    ("gitlab-token", "glpat-", r"\bgl(?:pat|cbt|rt|dt)-(?P<body>[\w-]{20,})"),
    ("slack-token", "xox", r"\bxox[bpe]-(?P<body>[0-9]{10,13}-[0-9]{10,13}[a-zA-Z0-9-]*+)"),
    ("slack-app-token", "xapp-", r"(?i)\bxapp-\d-(?P<body>[A-Z0-9]++-\d-[a-z0-9]++)"),
    (
        "slack-webhook",
        "hooks.slack.com/",
        r"hooks\.slack\.com/(?:services|workflows|triggers)/(?P<body>[A-Za-z0-9+/]{43,56})",
    ),
    (
        "aws-access-key-id",
        "AKIA",
        r"\b(?:A3T[A-Z0-9]|AKIA|ASIA|ABIA|ACCA)(?P<body>[A-Z2-7]{16})\b",
    ),
    ("gcp-api-key", "AIza", r"\bAIza(?P<body>[\w-]{35})" + END),
    ("stripe-key", "sk_live_", r"\b(?:sk|rk)_(?:test|live|prod)_(?P<body>[a-zA-Z0-9]{10,})\b"),
    ("npm-token", "npm_", r"(?i)\bnpm_(?P<body>[a-z0-9]{36})\b"),
    ("pypi-token", "pypi-", r"\bpypi-AgEIcHlwaS5vcmc(?P<body>[\w-]{50,})"),
    (
        "private-key",
        "BEGIN PRIVATE KEY",
        # `-{5}` rather than the literal dashes, so this file does not match itself.
        r"(?i)-{5}BEGIN[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-{5}"
        r"(?P<body>[\s\S-]{64,}?)KEY",
    ),
    (
        "jwt",
        "ey",
        r"\bey[a-zA-Z0-9]{17,}\.ey(?P<body>[a-zA-Z0-9/\\_-]{17,})\.(?:[a-zA-Z0-9/\\_-]{10,}={0,2})?",
    ),
]
PROVIDER_RULES = [
    (rid, label, rx if callable(rx) else re.compile(rx).finditer) for rid, label, rx in PROVIDER_RULES
]

# A bearer token written out, not `$VAR` or a `{{template}}`.
BEARER = re.compile(r"(?i)\bAuthorization:\s*Bearer\s+(?P<body>[^\s$'\"{`][^\s'\"`]{15,})")
# user:password@host, gated on the password looking random (postgres:postgres is a dev default).
# The scheme starts where a scheme-character run starts, so a long run is walked once.
URL_AUTH = re.compile(r"(?i)(?<![a-z0-9+.-])[a-z][a-z0-9+.-]*://[^/\s:@]+:(?P<body>[^/\s:@$'\"]{8,})@")
# curl -u user:password, --user user:password, with the same gate. The value starts
# after the cluster's first `u`, as getopt reads it; trying every `u` in a long
# cluster would re-read the rest of it from each one.
BASIC_AUTH = re.compile(
    r"(?<![\w-])(?:-(?>[A-Za-z]*?u)\s*+|--user(?:=|\s++))[\"']?[^\s:\"']*+:(?P<body>[^\s\"'`;|&<>()]+)"
)
# NAME=value, NAME: value, "name": "value", -Dname=value. A name starts where a
# name-character run starts, or after one or two dashes that start a word, so a long
# run is walked once. Only the name and its separator are matched: the value is read
# once, however many names it holds.
NAME_SEP = re.compile(
    r"(?:(?<![\w$.-])|(?<=(?<![\w$.-])-)|(?<=(?<![\w$.-])--))"
    r"(?P<name>[A-Za-z_][A-Za-z0-9_.-]*)[\"']?\s*(?::=|=|:)\s*[\"']?"
)
VALUE_END = re.compile(r"[\s\"'`;|&<>(){}\[\],]")
# --api-key value, --token=value.
FLAG = re.compile(r"(?<![\w-])--(?P<name>[A-Za-z0-9][A-Za-z0-9_-]*)(?:=|(?:\\\n|\s)+)[\"']?(?P<body>[^\s\"'`;|&<>()]+)")

# The run service's client names each run by a public label, `heavy run --key <label>`, which its
# log prints. Only a label the client itself reads is one: after the `--`, quoted or not, stands the
# command being run. A word the shell could still rewrite into `--` ends the search, as does a
# comment. Letters with at most one group of digits: a generated key mixes them throughout.
_GAP = r"(?:\\\n)*[ \t](?:[ \t]|\\\n)*"
_WORD = r"(?!(?:['\"]*-){2}['\"]*(?:[\s\\]|$))(?:[^\s;&|<>'\"`$()\\{}*?\[\]#~]|'[^'\n]*'|\"[^\"\n`$\\]*\")+"
RUN_LABEL = re.compile(
    r"(?<![\w./-])(?:/[\w.-]+){1,12}/heavy-bin/heavy" + _GAP + r"run" + _GAP
    + r"(?:" + _WORD + _GAP + r"){0,24}?(?P<flag>--key)(?:=|" + _GAP + r")"
    + r"(?P<quote>['\"]?)(?P<label>(?=[a-z0-9-]{1,24}(?![a-z0-9-]))[a-z][a-z-]*[0-9]*[a-z-]*)"
    + r"(?P=quote)(?=[\s;&|)]|$)"
)

SECRET_WORDS = {
    "key", "apikey", "token", "secret", "password", "passwd", "pass", "credential",
    "credentials", "auth", "bearer", "pat",
}
# A name ending in one of these holds a reference to the secret, not the secret.
REFERENCE_SUFFIXES = {
    "file", "path", "dir", "name", "id", "url", "env", "header", "sock", "host", "port",
    "type", "mode", "len", "length", "count", "set", "var", "ref", "cmd", "command",
}

# Named like a secret but public by protocol: the WebSocket handshake nonce and its echo.
PUBLIC_NAMES = {"sec-websocket-key", "sec-websocket-accept"}

# Before KEY, a word naming a data-structure or public-key role: that KEY is not a credential.
# Not `routing`: a PagerDuty routing key is the integration's secret.
KEY_QUALIFIERS = {
    "cache", "idempotency", "primary", "sort", "public", "partition", "foreign", "index",
    "lookup", "row", "range", "composite", "unique", "shard", "dedup", "dedupe",
    "object", "cursor", "surrogate", "candidate",
}

FIXTURE_MARKS = ("FAKE", "EXAMPLE")


@dataclass
class Finding:
    rule: str
    detail: str
    fix: str


def entropy(value: str) -> float:
    if not value:
        return 0.0
    n = len(value)
    return -sum(c / n * math.log2(c / n) for c in Counter(value).values())


def repeats(body: str) -> bool:
    """A short unit repeated: fake on purpose. The longest alphanumeric run is the random part."""
    core = max(re.findall(r"[A-Za-z0-9]+", body) or [""], key=len)
    if len(core) < 8:
        return False
    for period in range(1, min(16, len(core) // 2) + 1):
        if (core[:period] * (len(core) // period + 1))[: len(core)] == core:
            return True
    return False


def is_fixture(match_text: str, body: str) -> bool:
    """A value a person made fake on purpose: marked FAKE/EXAMPLE, or a short unit repeated."""
    return any(mark in match_text for mark in FIXTURE_MARKS) or repeats(body)


def looks_random(value: str, min_len: int = 20) -> bool:
    """A literal that reads like a generated key rather than a word, path, id or reference."""
    if len(value) < min_len or value[0] in "$/~.%{<":
        return False
    if not (re.search(r"[A-Za-z]", value) and re.search(r"[0-9]", value)):
        return False
    parts = [p for p in re.split(r"[-_.]", value) if p]
    if parts and all(p.isalpha() or p.isdigit() for p in parts):
        return False
    if len(value) >= 32 and re.fullmatch(r"[0-9a-fA-F]+", value):
        return entropy(value) >= 3.0
    need = min(4.0, math.log2(len(value)) - 0.7)
    # Entropy never exceeds log2 of the distinct-character count; skip the count when it cannot pass.
    if math.log2(len(set(value))) < need:
        return False
    return entropy(value) >= need


@lru_cache(maxsize=8192)
def secret_name(name: str) -> bool:
    if name.lower() in PUBLIC_NAMES:
        return False
    parts = [p.lower() for p in re.split(r"[-_.]", name) if p]
    if not parts or parts[-1] in REFERENCE_SUFFIXES:
        return False
    for j, p in enumerate(parts):
        if p == "key" and j and parts[j - 1] in KEY_QUALIFIERS:
            continue
        if p in SECRET_WORDS or p.endswith("apikey"):
            return True
    return False


def run_labels(command: str) -> set[tuple[int, str]]:
    """(position, label) of each run label, at `--key` and at `key`: the two ways it is found below."""
    found = set()
    for m in RUN_LABEL.finditer(command):
        found |= {(m.start("flag"), m.group("label")), (m.start("flag") + 2, m.group("label"))}
    return found


def redact(label: str, text: str) -> str:
    return f"{label}…({len(text)} chars)"


def assigned_values(command: str):
    """(secret name, value, position, marked fake) for each value under a secret name.

    A value runs from its separator to the next VALUE_END character and can hold
    further names: `https://x/?api_key=K`, `KEY=user:pass`. The first secret name in
    a value is judged on all of it; each later piece, up to the next name, is judged
    under the nearest secret name before it. Judging every later name on all of the
    value after it would read a value once per name it holds.
    """
    run_end = -1
    anchor: tuple[str, int] | None = None
    whole_done = False
    last_mark = -1
    matches = NAME_SEP.finditer(command)
    m = next(matches, None)
    while m is not None:
        nxt = next(matches, None)
        start = m.end()
        if start >= run_end:
            stop = VALUE_END.search(command, start)
            run_end = stop.start() if stop else len(command)
            anchor, whole_done = None, False
            last_mark = max(command.rfind(mark, start, run_end) for mark in FIXTURE_MARKS)
        name = m.group("name")
        if secret_name(name):
            anchor = (name, start)
            if not whole_done:
                whole_done = True
                yield name, command[start:run_end], m.start(), last_mark >= start
        if anchor is not None:
            piece_end = min(run_end, nxt.start()) if nxt is not None else run_end
            if piece_end < run_end or anchor[1] != start:
                yield anchor[0], command[start:piece_end], m.start(), last_mark >= anchor[1]
        m = nxt


def literal_secrets(command: str) -> list[Finding]:
    fix = (
        "Keep keys out of command text. Pass one by reference, e.g. "
        '`NAME="$OPENROUTER_API_KEY" cmd`, or read it from a file. '
        "A test fixture must look fake on purpose: include FAKE or EXAMPLE, or repeat a short pattern."
    )
    found = []
    for rid, label, find in PROVIDER_RULES:
        for m in find(command):
            if is_fixture(m.group(0), m.group("body")):
                continue
            found.append(Finding(rid, f"{redact(label, m.group(0))} at character {m.start()}", fix))
    for m in BEARER.finditer(command):
        body = m.group("body")
        if looks_random(body, 16) and not is_fixture(body, body):
            found.append(Finding("bearer-token", f"{redact('Bearer ', body)} at character {m.start()}", fix))
    for m in URL_AUTH.finditer(command):
        body = m.group("body")
        if looks_random(body, 8) and not is_fixture(body, body):
            found.append(Finding("url-password", f"{redact('://user:', body)} at character {m.start()}", fix))
    for m in BASIC_AUTH.finditer(command):
        body = m.group("body")
        if looks_random(body, 8) and not is_fixture(body, body):
            found.append(Finding("basic-auth-password", f"{redact('user:', body)} at character {m.start()}", fix))
    labels = run_labels(command)
    values = [(m.group("name"), m.group("body"), m.start(), False) for m in FLAG.finditer(command)]
    for name, body, at, marked in values + list(assigned_values(command)):
        if (at, body) in labels:
            continue
        if marked or not secret_name(name) or not looks_random(body) or is_fixture(body, body):
            continue
        found.append(Finding("secret-assignment", f"{name}={redact('', body)} at character {at}", fix))
    return found


# ---------------------------------------------------------------------------
# Rule families 2 and 3: commands that print argv, environments or secret variables.
# ---------------------------------------------------------------------------

# Repeated slashes name the same path.
PROC_ARGV = re.compile(r"/proc/+[^/\s'\"]+/+(?:task/+[^/\s'\"]+/+)?(?:cmdline|environ)\b")

SHELLS = {"sh", "bash", "zsh", "dash", "ksh", "fish"}
KEYWORDS = {"{", "}", "!", "then", "do", "else", "elif", "if", "while", "until", "time", "in"}
# Wrappers that run the command after them, with the options that take a separate value.
WRAPPERS = {
    "sudo": {"-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U"},
    "doas": {"-u", "-C"},
    "env": {"-u", "-C", "-S", "-P", "--unset", "--chdir"},
    "nohup": set(),
    "nice": {"-n"},
    "ionice": {"-c", "-n", "-p"},
    "timeout": {"-s", "-k", "--signal", "--kill-after"},
    "gtimeout": {"-s", "-k", "--signal", "--kill-after"},
    "stdbuf": {"-i", "-o", "-e"},
    "caffeinate": {"-t", "-w"},
    "exec": {"-a"},
    "command": set(),
    "builtin": set(),
    "xargs": {"-I", "-J", "-L", "-n", "-P", "-R", "-S", "-s", "-d", "-E", "-a"},
    "watch": {"-n", "-d", "--interval"},
    "unbuffer": set(),
    "time": set(),
    "eval": set(),
    "ssh": {"-p", "-i", "-l", "-o", "-F", "-J", "-L", "-R", "-D", "-b", "-c", "-E", "-e", "-m", "-O", "-Q", "-S", "-W", "-w", "-B", "-I"},
}
# Wrappers whose first operand is not the command.
LEADING_OPERAND = {"timeout": 1, "gtimeout": 1, "ssh": 1}
# Wrappers whose remaining words are joined into one shell command line.
JOINS = {"watch", "ssh", "eval"}
# A word the shell would split or read differently once joined: the joined line is lexed again.
RELEX = re.compile(r"[\s;&|()<>'\"\\`]")
# Wrappers that turn what they read on stdin into the command's arguments.
ARGV_FROM_STDIN = {"xargs"}

PS_ARGV_FIELDS = {"args", "command", "cmd"}

PS_FIX = (
    "Use `ps -o pid=,ppid=,stat=,etime=,comm= -p <pid>` (or `-ax`, `-U <user>`): "
    "comm is the program name only."
)
PGREP_FIX = "Use `pgrep -f PATTERN` (prints pids only), then `ps -o pid=,comm= -p <pid>`."
COMPLEX_FIX = "Split it into shorter commands, or put it in a script file and run that."


class TooComplex(Exception):
    """Nesting past what the guard follows: denied, because a skipped scan is a silent pass."""


class Op(str):
    """An operator token. A quoted `';'` is a word, so the kind is kept apart from the text."""


class Word(str):
    """A shell word with its quotes removed; `raw` keeps them, so `'$KEY'` is not an expansion."""

    def __new__(cls, value: str, raw: str):
        word = super().__new__(cls, value)
        word.raw = raw
        return word


def raw(word: str) -> str:
    return getattr(word, "raw", word)


def base(token: str) -> str:
    return token.strip("`").rsplit("/", 1)[-1]


def is_operator(token: str) -> bool:
    return isinstance(token, Op)


def is_redirect(token: str) -> bool:
    # `<(` and `>(` open a process substitution: a new command, not a file target.
    return isinstance(token, Op) and ("<" in token or ">" in token) and "(" not in token


SUBST_START = re.compile(r"[\\'\"`]|\$\((?!\()")
PAREN = re.compile(r"[()]")


def extract_substitutions(text: str) -> tuple[str, list[str]]:
    """Replace each outermost `$(...)` and backtick span with a placeholder word.

    Placeholder `__SUBSTn__` indexes the n-th body, so after lexing a caller can
    ask whether that substitution was printed (an echo argument) or a value.
    """
    out, bodies = [], []
    double = False
    i, n = 0, len(text)
    while i < n:
        m = SUBST_START.search(text, i)
        if m is None:
            out.append(text[i:])
            break
        out.append(text[i : m.start()])
        i, tok = m.start(), m.group()
        # A backslash makes the next character literal; single quotes make everything
        # literal up to the next one. A nested `sh -c '...'` is read again on its own.
        if tok == "\\":
            out.append(text[i : i + 2])
            i += 2
        elif tok == "'" and not double:
            j = text.find("'", i + 1)
            end = n if j < 0 else j + 1
            out.append(text[i:end])
            i = end
        elif tok in ("'", '"'):
            double ^= tok == '"'
            out.append(tok)
            i += 1
        elif tok == "`":
            j = text.find("`", i + 1)
            end = n if j < 0 else j
            out.append(f"__SUBST{len(bodies)}__")
            bodies.append(text[i + 1 : end])
            i = end + 1
        else:
            depth, j = 1, i + 2
            while depth and (p := PAREN.search(text, j)) is not None:
                depth += 1 if p.group() == "(" else -1
                j = p.end()
            if depth:
                j = n
            out.append(f"__SUBST{len(bodies)}__")
            bodies.append(text[i + 2 : j - 1 if depth == 0 else j])
            i = j
    return "".join(out), bodies


ASSIGN_WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=")


def is_assignment(token: str) -> bool:
    return ASSIGN_WORD.match(token) is not None


# POSIX shell words: quotes and backslashes join into one word, operators group into one token.
TOKEN = re.compile(
    r"""(?P<op>[;&|()<>\n]+)"""
    r"""|(?P<word>(?:[^ \t\r\n'"\\;&|()<>]|\\[\s\S]|'[^']*'|"(?:[^"\\]|\\[\s\S])*")+)"""
    r"""|(?P<space>[ \t\r]+)"""
    r"""|(?P<bad>[\s\S])"""
)
CRUDE_TOKEN = re.compile(r"(?P<op>[;&|()<>\n]+)|[^\s;&|()<>]+")
PIECE = re.compile(r"""\\([\s\S])|'([^']*)'|"((?:[^"\\]|\\[\s\S])*)"|([^'"\\]+)""")
DOUBLE_ESCAPE = re.compile(r'\\([\\"])')
QUOTING = re.compile(r"""['"\\]""")


def unquote(word: str) -> str:
    if QUOTING.search(word) is None:
        return word
    out = []
    for esc, single, double, plain in PIECE.findall(word):
        # findall gives "" for a group that did not take part; the pieces are disjoint.
        out.append(esc or single or DOUBLE_ESCAPE.sub(r"\1", double) or plain)
    return "".join(out)


def lex(command: str) -> list[str]:
    tokens = []
    for m in TOKEN.finditer(command):
        kind = m.lastgroup
        if kind == "op":
            tokens.append(Op(m.group()))
        elif kind == "word":
            tokens.append(Word(unquote(m.group()), m.group()))
        elif kind == "bad":
            # Unbalanced quotes: fall back to a crude split that never hides a word inside
            # quotes. Its raw form drops every quote, so every `$NAME` in it counts as expanded.
            return [
                Op(m.group())
                if m.lastgroup == "op"
                else Word(m.group().strip("'\""), m.group().translate(UNQUOTE_CHARS))
                for m in CRUDE_TOKEN.finditer(command)
            ]
    return tokens


HEREDOC = re.compile(r"<<-?\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\1")
OWNER_CUT = re.compile(r"[;&|(`]")
STAGE_END = re.compile(r";|&&|\)")
PIPE = re.compile(r"\|&?")


class HeredocLine:
    """One command line holding heredoc markers: which markers feed a shell.

    A marker's body is a script when the command owning the marker, or one it
    pipes into, is a shell. Every answer is computed once per line, so a line
    with many markers costs time linear in its length.
    """

    def __init__(self, line: str):
        self.line = line
        self.cuts = [m.start() for m in OWNER_CUT.finditer(line)]
        self.stage_ends = [m.start() for m in STAGE_END.finditer(line)]
        self.pipes = [(m.start(), m.end()) for m in PIPE.finditer(line)]
        self.pipe_starts = [s for s, _ in self.pipes]
        self.owners: dict[int, bool] = {}
        self.downstream: list[bool] | None = None

    def stage_end(self, pos: int) -> int:
        k = bisect_left(self.stage_ends, pos)
        return self.stage_ends[k] if k < len(self.stage_ends) else len(self.line)

    def feeds_shell(self, start: int, end: int) -> bool:
        k = bisect_left(self.cuts, start)
        owner_start = self.cuts[k - 1] + 1 if k else 0
        # Every marker between two cuts belongs to one simple command, so one answer serves all.
        if owner_start not in self.owners:
            self.owners[owner_start] = runs_script(self.line[owner_start:start])
        if self.owners[owner_start]:
            return True
        j = bisect_left(self.pipe_starts, end)
        if j == len(self.pipes) or self.pipes[j][0] >= self.stage_end(end):
            return False
        return self.pipes_into_shell()[j]

    def pipes_into_shell(self) -> list[bool]:
        """For each pipe: whether it, or a later pipe before the stage ends, feeds a shell."""
        if self.downstream is None:
            n = len(self.pipes)
            out = [False] * n
            for j in range(n - 1, -1, -1):
                stop = self.stage_end(self.pipes[j][1])
                nxt = self.pipes[j + 1][0] if j + 1 < n else len(self.line)
                reader = self.line[self.pipes[j][1] : min(stop, nxt)]
                out[j] = runs_script(reader) or (j + 1 < n and nxt < stop and out[j + 1])
            self.downstream = out
        return self.downstream


def split_heredocs(command: str) -> tuple[str, list[str]]:
    """Return the command without heredoc bodies, and the bodies fed to a shell."""
    if "<<" not in command:
        return command, []
    lines = command.split("\n")
    closers: dict[str, list[int]] = {}
    for k, line in enumerate(lines):
        closers.setdefault(line.strip(), []).append(k)
    kept, scripts = [], []
    i = 0
    while i < len(lines):
        line = lines[i]
        kept.append(line)
        i += 1
        if "<<" not in line:
            continue
        parsed = None
        for m in HEREDOC.finditer(line):
            if line[max(0, m.start() - 1) : m.start()] == "<":
                continue  # a here-string, `<<<`
            found = closers.get(m.group(2), [])
            k = bisect_left(found, i)
            if k == len(found):
                continue
            end = found[k]
            parsed = parsed or HeredocLine(line)
            if parsed.feeds_shell(m.start(), m.end()):
                scripts.append("\n".join(lines[i:end]))
            i = end + 1
    return "\n".join(kept), scripts


def runs_script(segment: str) -> bool:
    words = segment.split()
    if not words:
        return False
    argv = unwrap(words)
    if argv:
        return base(argv[0]) in SHELLS
    # A wrapper with no command after it runs a shell: `ssh host`, `sudo -s`.
    return base(words[0]) in WRAPPERS


# Terminal devices: writing to one prints. Standard input (`/dev/stdin`, fd 0) is where
# a reader takes its data from, so naming it is reading, not printing.
TERMINAL_PATH = r"/dev/(?:stdout|stderr|tty\w*|pts/\d+|console|fd/[1-9]\d*)|/proc/[^/\s]+/fd/[1-9]\d*"
TERMINAL_TARGET = re.compile(rf"(?:{TERMINAL_PATH})(?:$|/)")
TERMINAL_ARG = re.compile(rf"(?:^|[=:,])(?:{TERMINAL_PATH})(?:$|/)")
# `//` and `/./` name the same directory as `/`, so `/dev//stderr` is the terminal too.
SAME_DIR = re.compile(r"/(?:\.?/)+")


def device_path(path: str) -> str:
    return SAME_DIR.sub("/", path) if "/" in path else path


@dataclass(eq=False)
class Node:
    """A simple command or a `{ }` / `( )` group, and where its stdout goes.

    A node with no pipe or redirect of its own writes where its group writes.
    """

    # The enclosing Group. Typed `object` because dataclasses resolve string annotations
    # through sys.modules, which a hook loaded by path is not in.
    parent: object = None
    # stdout redirected to a file, and to a terminal (both can hold: zsh MULTIOS).
    to_file: bool = False
    to_terminal: bool = False
    # The Simple or Group reading this one's stdout through a pipe.
    reader: object = None
    # Inside a function body: defining it prints nothing, each call decides where output goes.
    in_function: bool = False
    # stdout goes into a file or a reader that holds all of it, not back to the transcript.
    captured: bool = False
    # stdout reaches a pipe, its own or its group's.
    piped: bool = False
    # As a pipe reader: whether it keeps what it reads out of the transcript.
    held: bool | None = None


@dataclass(eq=False)
class Simple(Node):
    words: list[str] = field(default_factory=list)
    # Here-string words, `<<< word`: fed to stdin, so the reader decides whether they print.
    stdin_words: list[str] = field(default_factory=list)


@dataclass(eq=False)
class Group(Node):
    items: list[Node] = field(default_factory=list)
    function: bool = False


PAREN_PARTS = re.compile(r"[<>]\(|\(|\)|[^()]+")


def split_parens(tokens: list[str]) -> list[str]:
    """Give each `(` and `)` its own token; `<(` and `>(` stay whole."""
    out = []
    for t in tokens:
        if type(t) is Op and ("(" in t or ")" in t):
            out += [Op(p) for p in PAREN_PARTS.findall(t)]
        else:
            out.append(t)
    return out


def stdout_target(fd: str | None, op: str, target: str) -> str | None:
    """Where a redirection sends stdout: "file", "terminal", or None when it leaves stdout alone."""
    if not (op in ("&>", "&>>") or (fd in (None, "1") and op in (">", ">>", ">|", ">&"))):
        return None
    if op == ">&" and target == "-":
        return "file"  # stdout closed
    if op == ">&" and target.isdigit():
        return "terminal"  # a copy of another descriptor, which may be the terminal
    if target.startswith((">(", "<(")) or TERMINAL_TARGET.match(device_path(target)):
        return "terminal"
    return "file"


def read_redirect(tokens: list[str], i: int, fd: str | None, node: Node) -> int:
    """Apply the redirection at tokens[i] to node and return the index after it."""
    target = tokens[i + 1] if i + 1 < len(tokens) else ""
    kind = stdout_target(fd, tokens[i], target)
    if kind == "terminal":
        node.to_terminal = True
    elif kind == "file":
        node.to_file = True
    # `> >(cmd)` hands stdout to a process substitution, which opens as a group.
    return i + 1 if target.startswith((">(", "<(")) else i + 2


def is_pipe(token: str) -> bool:
    # A newline after `|` continues the pipeline.
    return isinstance(token, Op) and token.replace("\n", "") in ("|", "|&")


def commands(tokens: list[str]) -> list[Simple]:
    """Split tokens into simple commands, argv words only, and settle where each one's stdout goes.

    Groups form a tree: a command without its own pipe or redirect writes where
    its group writes, so each node is settled once, from its own parts and its
    parent, however deep the nesting.
    """
    tokens = split_parens(tokens)
    out: list[Simple] = []
    # Every node, in the order its own pipe and redirects are known: readers and
    # enclosing groups always come after the nodes that depend on them.
    settled: list[Node] = []
    stack: list[tuple[Group, list[Node]]] = []  # open groups, with the nodes piping into each
    piping: list[Node] = []  # nodes whose stdout goes to the next command or group
    function_next = False
    # The command whose stdin the next `<(` feeds: `cmd < <(producer)` reads like a pipe.
    feed: Simple | None = None
    cur = Simple()
    i = 0

    def attach(node: Node):
        if stack:
            parent = stack[-1][0]
            node.parent = parent
            node.in_function = parent.function or parent.in_function
            parent.items.append(node)

    def flush():
        nonlocal cur, piping
        if cur.words:
            attach(cur)
            out.append(cur)
            settled.append(cur)
            for writer in piping:
                writer.reader = cur
            piping = []
        cur = Simple()

    def close(group: Group, writers: list[Node]):
        for writer in writers:
            writer.reader = group
        settled.append(group)

    while i < len(tokens):
        t = tokens[i]
        if type(t) is not Op and t not in ("{", "}"):
            cur.words.append(t)
            i += 1
            continue
        at_start = not cur.words
        if t == "(" and i + 1 < len(tokens) and tokens[i + 1] == ")" and cur.words:
            cur.words.pop()  # `name() {` defines a function
            function_next = True
            i += 2
            continue
        if (t == "{" and at_start) or (is_operator(t) and t in ("(", "<(", ">(")):
            flush()
            group = Group(function=function_next)
            if t == "<(" and feed is not None:
                group.reader = feed
            feed = None
            attach(group)
            stack.append((group, piping))
            piping = []
            function_next = False
            i += 1
            continue
        if (t == "}" and at_start) or (is_operator(t) and t == ")"):
            flush()
            i += 1
            if not stack:
                continue
            group, writers = stack.pop()
            close(group, writers)
            while i < len(tokens):
                fd = None
                if tokens[i].isdigit() and i + 1 < len(tokens) and is_redirect(tokens[i + 1]):
                    fd, i = tokens[i], i + 1
                if not is_redirect(tokens[i]):
                    break
                i = read_redirect(tokens, i, fd, group)
            if i < len(tokens) and is_pipe(tokens[i]):
                piping = [group]
                i += 1
            continue
        if is_redirect(t):
            fd = cur.words[-1] if cur.words and cur.words[-1].isdigit() else None
            if fd is not None:
                cur.words.pop()
            if fd in (None, "0") and i + 1 < len(tokens):
                target = tokens[i + 1]
                if t == "<" and is_operator(target) and target == "<(" and cur.words:
                    feed = cur
                elif t == "<<<" and not is_operator(target):
                    cur.stdin_words.append(target)
            i = read_redirect(tokens, i, fd, cur)
            continue
        if is_operator(t):
            writer = cur if cur.words else None
            flush()
            piping = [writer] if writer is not None and is_pipe(t) else []
            i += 1
            continue
        cur.words.append(t)
        i += 1
    flush()
    while stack:
        close(*stack.pop())
    for node in reversed(settled):
        if node.in_function or (isinstance(node, Group) and node.function):
            node.captured = True
        elif node.to_terminal:
            node.captured = False
        elif node.reader is not None:
            node.captured, node.piped = holds(node.reader), True
        elif node.to_file:
            node.captured = True
        elif node.parent is not None:
            node.captured, node.piped = node.parent.captured, node.parent.piped
    return out


def holds(reader: Node) -> bool:
    """Whether a pipe reader keeps what it reads out of the transcript: every command in it must."""
    if reader.held is None:
        if isinstance(reader, Simple):
            reader.held = simple_holds(reader)
        else:
            # A walk rather than recursion, so no nesting depth exhausts the stack.
            pending, order = [reader], []
            while pending:
                group = pending.pop()
                order.append(group)
                pending += [c for c in group.items if isinstance(c, Group) and c.held is None]
            for group in reversed(order):
                group.held = bool(group.items) and all(
                    c.held if isinstance(c, Group) else holds(c) for c in group.items
                )
    return reader.held


def simple_holds(reader: Simple) -> bool:
    # tee and friends also write to their file arguments; a terminal device there prints.
    if any(TERMINAL_ARG.search(device_path(w)) for w in reader.words):
        return False
    argv = unwrap(reader.words, stdin_argv=True)
    if argv and base(argv[0]) == "curl" and curl_reveals(argv[1:]):
        return False  # verbose output goes to stderr, which nothing here captures
    return reader.captured or absorbs(argv)


# Readers that take piped stdin and print nothing that carries it.
STDIN_SINKS = {"wc", "read", "pbcopy", "shasum", "sha1sum", "sha256sum", "sha512sum", "md5sum"}


def options(args: list[str], valued_short: str, valued_long: set[str]) -> list[tuple[str, str | None]]:
    """Parse getopt-style options into (option, value) pairs; operands come back as ("", word).

    A short option that takes a value ends its cluster: in `-tc`, `c` is the value of `-t`.
    """
    out = []
    i, operands_only = 0, False
    while i < len(args):
        a = args[i]
        if operands_only or a == "-" or not a.startswith("-"):
            out.append(("", a))
        elif a == "--":
            operands_only = True
        elif a.startswith("--"):
            name, eq, value = a.partition("=")
            if eq:
                out.append((name, value))
            elif name in valued_long and i + 1 < len(args):
                out.append((name, args[i + 1]))
                i += 1
            else:
                out.append((name, None))
        else:
            for k, c in enumerate(a[1:], start=1):
                if c not in valued_short:
                    out.append(("-" + c, None))
                    continue
                if k + 1 < len(a):
                    out.append(("-" + c, a[k + 1 :]))
                elif i + 1 < len(args):
                    out.append(("-" + c, args[i + 1]))
                    i += 1
                else:
                    out.append(("-" + c, ""))
                break
        i += 1
    return out


SEARCH_VALUED = {"rg": "ABCEefgjMmrTtd", "grep": "ABCDdefm", "egrep": "ABCDdefm", "fgrep": "ABCDdefm"}
SEARCH_VALUED_LONG = {
    "--regexp", "--file", "--glob", "--iglob", "--type", "--type-not", "--type-add", "--max-count",
    "--replace", "--encoding", "--max-columns", "--max-depth", "--threads", "--after-context",
    "--before-context", "--context", "--label", "--exclude", "--include", "--exclude-dir",
    "--exclude-from", "--color", "--colour", "--colors", "--binary-files", "--devices",
    "--directories", "--sort", "--sortr", "--pre", "--pre-glob", "--ignore-file", "--path-separator",
    "--context-separator", "--engine", "--max-filesize", "--group-separator",
}
COUNTS = {"-c", "-q", "--count", "--count-matches", "--quiet", "--silent"}
# Output modes that print matched text even beside a count.
SEARCH_PRINTS = {"--debug", "--trace", "--json", "--vimgrep"}

CURL_VALUED = "AbcCdDeEFHKmoPQrtTuUwxXyYz"
CURL_VALUED_LONG = {
    "--header", "--data", "--data-binary", "--data-raw", "--data-ascii", "--data-urlencode", "--json",
    "--form", "--form-string", "--upload-file", "--config", "--user", "--url", "--output", "--request",
    "--write-out", "--proxy", "--cookie", "--cookie-jar", "--referer", "--user-agent", "--max-time",
    "--connect-timeout", "--trace", "--trace-ascii", "--libcurl", "--dump-header", "--cert", "--key",
    "--cacert", "--resolve", "--retry", "--variable", "--url-query",
}
# Options under which curl prints what it sends; a config file can switch them on.
CURL_REVEALING = {"-v", "--verbose", "--trace", "--trace-ascii", "--trace-config", "--libcurl", "-K", "--config"}
# Options that can read stdin besides the header: a body read from stdin can be echoed back.
CURL_STDIN = {
    "-d", "--data", "--data-binary", "--data-ascii", "--data-urlencode", "--json", "-F", "--form",
    "-T", "--upload-file", "-b", "--cookie", "--variable", "--url-query",
}


def curl_reveals(args: list[str]) -> bool:
    return any(o in CURL_REVEALING for o, _ in options(args, CURL_VALUED, CURL_VALUED_LONG))


# Options under which curl itself prints the request, whatever its arguments carry.
# `--trace-config` only shapes output one of these turns on (curl docs, Context7 /curl/curl).
CURL_VERBOSE = {"-v", "--verbose", "--trace", "--trace-ascii"}


def curl_verbose(args: list[str]) -> bool:
    return any(o in CURL_VERBOSE for o, _ in options(args, CURL_VALUED, CURL_VALUED_LONG))


STDIN_PATHS = ("-", "/dev/stdin", "/dev/fd/0")


def curl_header_only(args: list[str]) -> bool:
    opts = options(args, CURL_VALUED, CURL_VALUED_LONG)
    if any(o in CURL_REVEALING for o, _ in opts):
        return False
    header = any(o in ("-H", "--header") and v in tuple("@" + p for p in STDIN_PATHS) for o, v in opts)
    other = any(
        o in CURL_STDIN
        and v is not None
        and (v in (*STDIN_PATHS, ".") or v.endswith(tuple(c + p for c in "@<" for p in STDIN_PATHS)))
        for o, v in opts
    )
    return header and not other


def debug_mode(args: list[str]) -> bool:
    for k, a in enumerate(args):
        if a in ("--debug", "--verbose", "--trace", "-D") or re.fullmatch(r"-v+|--?v=?\d+", a):
            return True
        if a.startswith(("--log-level=", "--loglevel=")) and a.split("=", 1)[1].lower() in ("debug", "trace"):
            return True
        if a in ("--log-level", "--loglevel") and k + 1 < len(args) and args[k + 1].lower() in ("debug", "trace"):
            return True
    return False


RUNNERS = {"npx", "bunx", "pnpx"}
# Registry clients whose `login` reads the password from stdin under these flags and prints none of it.
REGISTRY_LOGINS = {"docker", "podman", "helm", "oras", "skopeo", "buildah", "nerdctl", "crane", "finch", "cosign"}
STDIN_PASSWORD_FLAGS = {"--password-stdin", "--identity-token-stdin"}


def strip_runner(argv: list[str]) -> list[str]:
    """`npx wrangler ...`, `pnpm exec wrangler ...`: the package runner is not the reader."""
    name = base(argv[0]) if argv else ""
    if name in RUNNERS:
        rest = argv[1:]
    elif name in ("pnpm", "yarn", "npm") and len(argv) > 1 and argv[1] in ("exec", "dlx", "x"):
        rest = argv[2:]
    else:
        return argv
    while rest and rest[0].startswith("-"):
        rest = rest[1:]
    return rest


def takes_secret_on_stdin(argv: list[str]) -> bool:
    """A command documented to read a secret from stdin and keep it out of its output."""
    argv = strip_runner(argv)
    if not argv:
        return False
    name, args = base(argv[0]), argv[1:]
    if debug_mode(args):
        return False
    if name in REGISTRY_LOGINS and "login" in args:
        if "-d" in args:  # oras spells debug `-d`
            return False
        for a in args:
            flag, eq, value = a.partition("=")
            if flag in STDIN_PASSWORD_FLAGS and (not eq or value.lower() not in ("false", "0")):
                return True
        return False
    if name == "gh":
        return args[:2] == ["secret", "set"] or (args[:2] == ["auth", "login"] and "--with-token" in args)
    if name == "wrangler":
        return args[:2] in (["secret", "put"], ["secret", "bulk"])
    if name in ("docker", "podman"):
        return args[:2] == ["secret", "create"] and args[-1:] == ["-"]
    if name == "ssh-add":
        return "-" in args
    if name == "kubectl":
        return kubectl_secret_from_stdin(args)
    return False


def kubectl_secret_from_stdin(args: list[str]) -> bool:
    if not any(args[k : k + 2] == ["create", "secret"] for k in range(len(args))):
        return False
    # -o prints the object it would create, data included.
    if any(a in ("-o", "--output") or a.startswith(("-o", "--output=")) for a in args):
        return False
    for k, a in enumerate(args):
        flag, eq, value = a.partition("=")
        if flag not in ("--from-file", "--from-env-file"):
            continue
        if not eq:
            value = args[k + 1] if k + 1 < len(args) else ""
        if value.rsplit("=", 1)[-1] in ("/dev/stdin", "-"):
            return True
    return False


def absorbs(argv: list[str]) -> bool:
    """Whether this command, reading a pipe, keeps what it reads out of its output.

    Anything not known to is assumed to print it: `cat`, `head`, `tee`, `xargs`.
    """
    if not argv:
        return False
    name, args = base(argv[0]), argv[1:]
    if name == "wc":
        # --files0-from=- prints the names it reads.
        return not any(a.startswith("--files0-from") for a in args)
    if name in STDIN_SINKS:
        return True
    if name in SEARCH_VALUED:
        opts = {o for o, _ in options(args, SEARCH_VALUED[name], SEARCH_VALUED_LONG)}
        return bool(opts & COUNTS) and not opts & SEARCH_PRINTS
    if name == "curl":
        # A header read from stdin is sent, never printed.
        return curl_header_only(args)
    return takes_secret_on_stdin(argv)


def split_argv(words: list[str], stdin_argv: bool = False) -> tuple[int | None, list[str]]:
    """Strip assignments, keywords and wrappers, leaving the argv that actually runs.

    Returns where that argv starts in `words`, or None when a wrapper joined the
    rest into one shell command line. With `stdin_argv`, a wrapper that builds
    arguments from stdin (`xargs`) is the reader, not stripped.
    """
    i = 0
    relex_from = None
    while i < len(words):
        w = words[i]
        if is_assignment(w) or w in KEYWORDS:
            i += 1
            continue
        name = base(w)
        if name not in WRAPPERS or (stdin_argv and name in ARGV_FROM_STDIN):
            return i, words[i:]
        if name == "command" and i + 1 < len(words) and words[i + 1] in ("-v", "-V"):
            return None, []  # a lookup, nothing runs
        valued = WRAPPERS[name]
        i += 1
        while i < len(words) and (words[i].startswith("-") or is_assignment(words[i])):
            i += 2 if words[i] in valued else 1
        i += LEADING_OPERAND.get(name, 0)
        if name in JOINS and i < len(words):
            if relex_from is None:
                # The last word the shell would read differently once joined, found once.
                relex_from = max((k for k, x in enumerate(words) if RELEX.search(x)), default=-1)
            if relex_from >= i:
                return None, ["sh", "-c", " ".join(words[i:])]
            # Plain words join and split back to themselves: keep unwrapping in place.
    return None, []


def unwrap(words: list[str], stdin_argv: bool = False) -> list[str]:
    return split_argv(words, stdin_argv)[1]


def ps_leaks(args: list[str]) -> bool:
    """True unless ps is given an explicit field list with no command-line field."""
    fields, listed, adds_default = [], False, False
    i = 0
    while i < len(args):
        a = args[i]
        value = None
        if a in ("-o", "--format", "-O", "o", "O"):
            value = args[i + 1] if i + 1 < len(args) else ""
            adds_default |= a in ("-O", "O")
            i += 1
        elif a.startswith("--format="):
            value = a.split("=", 1)[1]
        elif re.match(r"^-[oO].+", a):
            value = a[2:]
            adds_default |= a[1] == "O"
        elif re.match(r"^-[A-Za-z]*[oO]$", a) or (i == 0 and re.match(r"^[A-Za-z]*[oO]$", a)):
            # A cluster ending in o/O (`-eo`, or BSD-style `axo` as the first word)
            # takes the next word as the list.
            value = args[i + 1] if i + 1 < len(args) else ""
            adds_default |= a.endswith("O")
            i += 1
        if value is not None:
            listed = True
            if "%a" in value:
                fields.append("args")  # procps AIX descriptor for args
            for part in re.split(r"[,\s]+", value):
                fields.append(part.split("=", 1)[0].strip().lower())
        i += 1
    if not listed or adds_default:
        return True
    return any(f in PS_ARGV_FIELDS for f in fields)


def pgrep_leaks(args: list[str]) -> bool:
    letters = set()
    for a in args:
        if a == "--":
            break
        if a == "--list-full":
            return True
        if a.startswith("-") and not a.startswith("--"):
            letters |= set(a[1:])
    # macOS: -l with -f prints the argument list. Linux: -a prints it. Deny the union.
    return ("f" in letters and "l" in letters) or "a" in letters


def prints_secret_var(argv: list[str]) -> str | None:
    name = base(argv[0])
    if name == "printenv":
        for a in argv[1:]:
            if re.fullmatch(r"[A-Z][A-Z0-9_]*", a) and secret_name(a):
                return a
        return None
    if name not in {"echo", "printf", "print"}:
        return None
    for a in argv[1:]:
        var = secret_ref(a)
        if var:
            return var
    return None


NAME_RUN = re.compile(r"[A-Z][A-Z0-9_]*+")
EXPAND_START = re.compile(r"[\\'\"$]")
DOLLAR = re.compile(r"\$")
# ${NAME+x}, ${NAME:+set} and ${#NAME} test presence or length, never the value.
PRESENCE_OPS = ("+", ":+")


def secret_expansion(text: str, quotes: bool = True) -> str | None:
    """The first secret-named variable `text` expands to its value.

    With `quotes`, text is read as the shell reads it: single-quoted spans and a
    backslash-escaped `$` stay literal. Without, every `$NAME` counts, which is
    the fail-closed reading for text whose quoting is already gone. An operator's
    words are read too, since `${A:-$KEY}` expands KEY. Each character is read
    once and the next `}` is found once per position, so the scan is linear.
    """
    if "$" not in text:
        return None
    starts = EXPAND_START if quotes else DOLLAR
    double = False
    close = -1
    i, n = 0, len(text)
    while (m := starts.search(text, i)) is not None:
        j = m.start()
        c = text[j]
        if c == "\\":
            i = j + 2
            continue
        if c == "'":
            k = -1 if double else text.find("'", j + 1)
            i = j + 1 if double else (n if k < 0 else k + 1)
            continue
        if c == '"':
            double = not double
            i = j + 1
            continue
        braced = text.startswith("{", j + 1)
        name = NAME_RUN.match(text, j + 2 if braced else j + 1)
        if name is None:
            i = j + 1
            continue
        i = name.end()
        if braced:
            if close < i:
                close = text.find("}", i)
                # Unclosed, the shell refuses the line; read it as an expansion all the same.
                close = n if close < 0 else close
            if text.startswith(PRESENCE_OPS, i) and i < close:
                continue
        if secret_name(name.group()):
            return name.group()
    return None


def secret_ref(word: str) -> str | None:
    """The first secret-named variable this unquoted word expands to its value."""
    return secret_expansion(word, quotes=False)


SECRET_READ_FIX = (
    'Use the captured form, straight into the command that needs it: '
    '`NAME="$(security find-generic-password -s <service> -w)" <command>`. '
    "Check presence without the value: `security find-generic-password -s <service> >/dev/null && echo set`."
)
PIPE_FIX = (
    "Pipe it only into a reader that takes it as a secret and prints none of it, instead: "
    "`docker login --password-stdin`, `gh auth login --with-token`, `gh secret set NAME`, "
    "`wrangler secret put NAME`, `kubectl create secret generic N --from-file=key=/dev/stdin`, "
    "`curl -H @-` (no -v, --trace or -K), or a counter (`wc -c`, `rg -c`). "
    'Or capture it: `NAME="$(...)" <command>`.'
)
ECHOES = {"echo", "printf", "print"}


def reads_secret(argv: list[str]) -> str | None:
    """A command whose output is a stored secret's value."""
    name, args = base(argv[0]), argv[1:]
    sub = args[0] if args else ""
    letters = {c for a in args if a.startswith("-") and not a.startswith("--") for c in a[1:]}
    if name == "security" and sub in ("find-generic-password", "find-internet-password"):
        # -w prints the password to stdout; -g prints it to stderr.
        if "w" in letters or "g" in letters:
            return f"security {sub} -w"
    if name == "security" and sub == "dump-keychain" and "d" in letters:
        return "security dump-keychain -d"
    if name == "git" and args[:2] == ["credential", "fill"]:
        return "git credential fill"
    if name == "op" and sub == "read":
        return "op read"
    if name == "op" and sub == "item" and "--reveal" in args:
        return "op item get --reveal"
    if name in ("pass", "gopass") and sub in ("show", "cat", ""):
        return f"{name} show"
    if name == "gh" and args[:2] == ["auth", "token"]:
        return "gh auth token"
    if name == "gh" and args[:2] == ["auth", "status"] and shows_token(args[2:]):
        return "gh auth status --show-token"
    if name == "aws" and (args[:2] == ["configure", "get"] or args[:2] == ["secretsmanager", "get-secret-value"]):
        return f"aws {' '.join(args[:2])}"
    if name == "aws" and args[:2] == ["ecr", "get-login-password"]:
        return "aws ecr get-login-password"
    if name == "gcloud" and "print-access-token" in args:
        return "gcloud auth print-access-token"
    if name == "vault" and sub in ("read", "kv") and ("get" in args or sub == "read"):
        return f"vault {sub}"
    if name == "doppler" and args[:2] == ["secrets", "get"]:
        return "doppler secrets get"
    return env_read(name, args)


# Interpreters given code on the command line, and the flags that carry it.
INTERPRETER = re.compile(r"(?:python|pypy)[0-9.]*|node(?:js)?|bun|deno|ruby|perl|php")
CODE_FLAGS = {"-c", "-e", "-E", "-p", "-r", "--eval", "--print"}
# How that code reads its environment.
ENV_ACCESS = re.compile(r"environ|getenv|process\.env|Deno\.env|Bun\.env|\bENV\b|\$ENV\b")
SECRET_IDENT = re.compile(r"(?<![A-Za-z0-9_$])[A-Z][A-Z0-9_]*+(?![a-z])")


def env_read(name: str, args: list[str]) -> str | None:
    """Code run from the command line that reads a secret-named variable: its output may be the value.

    A name built at run time is not seen; a script file or stdin script is not read.
    """
    if INTERPRETER.fullmatch(name) is None:
        return None
    code = [a for k, a in enumerate(args) if k and args[k - 1] in CODE_FLAGS or a.startswith(("-c", "-e"))]
    if name == "deno" and args[:1] == ["eval"]:
        code = args[1:]
    for a in code:
        if ENV_ACCESS.search(a) is None:
            continue
        for m in SECRET_IDENT.finditer(a):
            if secret_name(m.group()):
                return f"{name} code reading {m.group()} from the environment"
    return None


def shows_token(args: list[str]) -> bool:
    for opt, value in options(args, "hq", {"--hostname", "--json", "--jq", "--template"}):
        if opt == "-t" or (opt == "--show-token" and (value is None or value.lower() not in ("false", "0"))):
            return True
    return False


PLACEHOLDER = re.compile(r"__SUBST(\d+)__")

# Every command that can produce a finding, by the name it runs under.
TRIGGER_NAMES = SHELLS | ECHOES | {
    "ps", "pgrep", "printenv", "eval", "security", "op", "pass", "gopass", "gh", "aws", "gcloud",
    "vault", "doppler", "git", "curl", "set", "setopt",
}
TRIGGER = re.compile(r"(?<![\w.-])(?:" + "|".join(sorted(TRIGGER_NAMES, key=len, reverse=True)) + r")(?![\w.-])")
UNQUOTE_CHARS = str.maketrans("", "", "'\"\\")


def could_find(command: str) -> bool:
    """Whether any rule could fire: a command name the rules read, a /proc path, a
    secret-named expansion, or code reading the environment.

    Quotes and backslashes are dropped first, as the shell drops them, so `p''s` still reads as ps.
    """
    if "/proc/" in command or ENV_ACCESS.search(command) or secret_ref(command):
        return True
    return TRIGGER.search(command.replace("\\\n", "").translate(UNQUOTE_CHARS)) is not None


def xtrace_switch(argv: list[str]) -> bool | None:
    """Whether this command turns xtrace on (True) or off (False); None when it does neither."""
    name, args = base(argv[0]), argv[1:]
    if name in ("setopt", "unsetopt"):
        for a in args:
            opt = a.lower().replace("_", "")
            if opt in ("xtrace", "noxtrace"):
                return (name == "setopt") == (opt == "xtrace")
        return None
    if name != "set":
        return None
    state = None
    k = 0
    while k < len(args):
        a = args[k]
        if a == "-":
            return False  # POSIX: `set -` turns -x off
        if a == "--" or len(a) < 2 or a[0] not in "-+":
            break  # the rest are positional parameters
        if "x" in a[1:]:
            state = a[0] == "-"
        if "o" in a[1:]:
            if k + 1 < len(args) and args[k + 1] == "xtrace":
                state = a[0] == "-"
            k += 1
        k += 1
    return state


def shell_traces(opts: list[str]) -> bool:
    """A shell started with -x or `-o xtrace` prints each command it runs, expanded."""
    for j, a in enumerate(opts):
        if not a.startswith("-") or a.startswith("--"):
            continue
        if "x" in a[1:] or (a.endswith("o") and opts[j + 1 : j + 2] == ["xtrace"]):
            return True
    return False


def placeholders(word: str):
    return (int(m.group(1)) for m in PLACEHOLDER.finditer(word)) if "__SUBST" in word else ()


CURL_FIX = (
    "Drop -v/--trace, instead: `curl -sS -o /dev/null -w '%{http_code}'` shows the status. "
    "To debug headers, send one from stdin with `-H @-` and trace a request without it."
)
XTRACE_FIX = (
    "Turn xtrace off around it (`set +x` before the command), or drop -x, instead. "
    'Check presence without the value: `[ -n "${NAME+x}" ]`.'
)


ARGV_FIX = (
    "Pass it by environment or stdin, never on a command line: a shell assignment "
    '`NAME="$KEY" cmd` (not `env NAME=...` or `sudo NAME=...`: those words are argv), '
    "`docker run -e NAME`, `printf %s \"$KEY\" | cmd --password-stdin`, or "
    "`printf 'Authorization: Bearer %s' \"$KEY\" | curl -H @- URL`. "
    "To check a key is absent from files (failing if it is unset, since an empty pattern "
    "reads as absent): `: \"${KEY:?unset}\" && printf %s \"$KEY\" | rg -F -c -f - PATH`. "
    'Check presence: `[ -n "${KEY+x}" ]`.'
)

# Shell builtins and keywords: their words never become a process's command line.
IN_SHELL = {
    "[", "[[", "test", "echo", "printf", "print", "export", "local", "declare", "typeset", "readonly",
    "read", "set", "unset", ":", "true", "false", "cd", "shift", "return", "exit", "let", "for", "case",
    "select", "source", ".", "pushd", "popd", "wait", "getopts",
}
# `command printf` and `builtin echo` still run the builtin.
BUILTIN_PREFIX = {"command", "builtin"}
# Readers that turn what they read into another command's arguments.
ARGV_BUILDERS = {"xargs", "parallel"}


def argv_span(words: list[str]) -> tuple[int | None, int | None]:
    """Where the words a process receives as its command line start, and where they are re-read.

    The first is None for a builtin or a bare assignment. Assignments before the
    command go into its environment, not its argv. Every word after the first
    command word is argv, wrappers included: `env K=$V cmd` and `sudo K=$V cmd`
    put the value on env's and sudo's command lines. A function call is judged
    like any command, since its name alone cannot say it is not a program.

    The second is where a joining wrapper (`eval`, `ssh`, `watch`) starts the
    words it reads again as a command line, so quotes there no longer stop an
    expansion; None when no wrapper joins.
    """
    i = 0
    while i < len(words) and (is_assignment(raw(words[i])) or words[i] in KEYWORDS):
        i += 1
    while i < len(words) and words[i] in BUILTIN_PREFIX:
        i += 1
        while i < len(words) and words[i].startswith("-"):
            i += 1
    if i == len(words) or words[i] in IN_SHELL:
        return None, None
    first = i
    while i < len(words) and (name := base(words[i])) in WRAPPERS:
        i += 1
        while i < len(words) and (words[i].startswith("-") or is_assignment(words[i])):
            i += 2 if words[i] in WRAPPERS[name] else 1
        i += LEADING_OPERAND.get(name, 0)
        if name in JOINS:
            return first, i
    return first, None


def printers(command: str, depth: int = 0, captured: bool = False) -> list[Finding]:
    """`captured` is set for a command substitution's body: its stdout becomes a value.

    At the top level each reading of the command is judged twice: as written, and
    with every name it binds to a literal substituted, because `P=pgrep; $P -fl x`
    runs pgrep and the subagent gate allows a command word spelled that way.
    """
    try:
        if depth:
            return _printers(command, depth, captured, False, None)
        texts = (t for text in readings(command) for t in (text, bound_expansion(text)) if t)
        return [f for text in texts for f in _printers(text, depth, captured, False, None)]
    except TooComplex as e:
        return [Finding("command-too-complex", f"{e}, past what this guard reads", COMPLEX_FIX)]


def _printers(command: str, depth: int, captured: bool, xtrace: bool, reads: list | None) -> list[Finding]:
    """`xtrace` is set when the shell running this line prints each command, expanded.

    `reads` collects a mark when this line's output may be a secret, so the line
    that substitutes it knows whether a verbose curl or xtrace would print one.
    """
    found = []
    # Under xtrace any command that expands a variable can print a secret, whatever its name.
    if not (xtrace and "$" in command) and not could_find(command):
        return found
    if depth > MAX_DEPTH:
        raise TooComplex(f"it nests command lines more than {MAX_DEPTH} deep")
    for m in PROC_ARGV.finditer(command):
        kind = m.group(0).rsplit("/", 1)[-1]
        found.append(
            Finding(
                f"proc-{kind}",
                f"`/proc/<pid>/{kind}` holds a process's full {'command line' if kind == 'cmdline' else 'environment'}",
                "Use `/proc/<pid>/comm` (program name only).",
            )
        )
    text, scripts = split_heredocs(command)
    # A script runs in a new shell, which does not inherit xtrace.
    for script in scripts:
        found += _printers(script, depth + 1, captured, False, reads)
    # Substitutions span words and quotes, so they are read before lexing.
    text, bodies = extract_substitutions(text)
    # A substitution's output is a value, unless echo/printf prints it where nothing
    # captures, or it is run as the command itself, whose error names it, or it is a
    # here-string into a reader that may print it. One no command claims is checked as printed.
    printed = set(range(len(bodies)))
    simples = commands(lex(text))
    # Whether xtrace is on as each command runs; a substitution runs in a subshell, which keeps it.
    tracing = xtrace
    traced = []
    body_traced: dict[int, bool] = {}
    for simple in simples:
        start, argv = split_argv(simple.words)
        traced.append(tracing)
        echoes = start is not None and base(argv[0]) in ECHOES and not (captured or simple.captured)
        for k, word in enumerate(simple.words):
            for n in placeholders(word):
                body_traced.setdefault(n, tracing)
                if not (start is not None and (k == start or (echoes and k > start))):
                    printed.discard(n)
        held = None
        for word in simple.stdin_words:
            for n in placeholders(word):
                body_traced.setdefault(n, tracing)
                if held is None:
                    held = captured or simple_holds(simple)
                if held:
                    printed.discard(n)
        if argv and not simple.in_function:
            switch = xtrace_switch(argv)
            if switch is not None:
                tracing = switch
    secret_bodies = set()
    for n, body in enumerate(bodies):
        marks = []
        found += _printers(body, depth + 1, n not in printed, body_traced.get(n, xtrace), marks)
        if marks:
            secret_bodies.add(n)
            if reads is not None:
                reads.append(n)

    def carried(words: list[str]) -> str | None:
        """What secret these words carry once expanded: a secret variable or a secret read."""
        for w in words:
            var = secret_ref(w)
            if var:
                return f"${var}"
            if any(n in secret_bodies for n in placeholders(w)):
                return "a stored secret"
        return None

    def in_argv(words: list[str]) -> tuple[str, str] | None:
        """The program and the secret the shell expands onto its command line."""
        first, rejoined = argv_span(words)
        if first is None:
            return None
        for k in range(first, len(words)):
            w = words[k]
            if "$" in w:
                var = secret_ref(w) if rejoined is not None and k >= rejoined else secret_expansion(raw(w))
                if var:
                    return words[first], f"${var}"
            if secret_bodies and any(n in secret_bodies for n in placeholders(w)):
                return words[first], "a stored secret"
        return None

    readers: dict[int, Node | None] = {}

    def stdout_reader(node: Node) -> Node | None:
        """The pipe reader this node's stdout reaches, its own or an enclosing group's."""
        chain, target = [], None
        while node is not None:
            if id(node) in readers:
                target = readers[id(node)]
                break
            chain.append(node)
            if node.reader is not None:
                target = node.reader
                break
            if node.to_file or node.to_terminal:
                break
            node = node.parent
        for c in chain:
            readers[id(c)] = target
        return target

    builders: dict[int, str | None] = {}

    def builds_argv(node: Node | None) -> str | None:
        """The argv builder (`xargs`) reading this pipe, anywhere inside a reading group."""
        if node is None:
            return None
        if id(node) not in builders:
            found_builder, pending = None, [node]
            while pending and found_builder is None:
                n = pending.pop()
                if isinstance(n, Simple):
                    argv = unwrap(n.words, stdin_argv=True)
                    if argv and base(argv[0]) in ARGV_BUILDERS:
                        found_builder = base(argv[0])
                elif isinstance(n, Group):
                    pending += n.items
            builders[id(node)] = found_builder
        return builders[id(node)]

    def stdout_secret(simple: Simple, argv: list[str]) -> str | None:
        """What secret this command writes to stdout: echoed, printed by name, read, or passed through."""
        if not argv:
            return None
        if base(argv[0]) in ECHOES and (what := carried(argv[1:])):
            return what
        var = prints_secret_var(argv)
        if var:
            return f"${var}"
        if reads_secret(argv):
            return "a stored secret"
        return carried(simple.stdin_words)

    argv_found = []
    # Neither argv rule can fire without an expansion, a secret substitution, or an argv builder.
    expands = "$" in text or bool(secret_bodies)
    feeds_builder = any(b in text for b in ARGV_BUILDERS)
    for simple, on in zip(simples, traced):
        hit = in_argv(simple.words) if expands else None
        if hit:
            argv_found.append(
                Finding(
                    "secret-in-argv",
                    f"`{base(hit[0])}` gets the value of {hit[1]} on its command line, "
                    "which any process on this machine can read (`ps`)",
                    ARGV_FIX,
                )
            )
        # A here-string into xargs, or a secret written into a pipe xargs reads.
        builder = None
        if feeds_builder:
            builder = builds_argv(simple) if carried(simple.stdin_words) else None
            if builder is None and stdout_secret(simple, unwrap(simple.words)):
                builder = builds_argv(stdout_reader(simple))
        if builder:
            argv_found.append(
                Finding(
                    "secret-in-argv",
                    f"`{builder}` turns the secret it reads into command-line arguments, "
                    "which any process on this machine can read (`ps`)",
                    ARGV_FIX,
                )
            )
        what = carried(simple.words) if on else None
        if what:
            found.append(
                Finding(
                    "xtrace-prints-secret",
                    f"xtrace is on, so the shell prints this command expanded, with the value of {what}",
                    XTRACE_FIX,
                )
            )
        argv = unwrap(simple.words)
        if not argv:
            continue
        name = base(argv[0])
        out_captured = captured or simple.captured
        piped = simple.piped and not captured
        if name in SHELLS:
            for k, a in enumerate(argv[:-1]):
                if a.startswith("-") and not a.startswith("--") and a.endswith("c"):
                    found += _printers(argv[k + 1], depth + 1, out_captured, shell_traces(argv[1 : k + 1]), reads)
                    break
            continue
        if name == "curl" and curl_verbose(argv[1:]):
            # Verbose output goes to stderr, so no pipe, redirect or substitution of stdout holds it.
            what = carried(argv[1:])
            if what:
                found.append(
                    Finding(
                        "curl-prints-secret",
                        f"verbose or tracing curl prints the request it sends, and this one carries {what}",
                        CURL_FIX,
                    )
                )
        read = reads_secret(argv)
        if reads is not None and (read or prints_secret_var(argv)):
            reads.append(name)
        # -g writes to stderr, which neither a substitution nor a pipe captures.
        to_stderr = name == "security" and any(
            a.startswith("-") and not a.startswith("--") and "g" in a for a in argv[1:]
        )
        if read and (not out_captured or to_stderr):
            where = "a pipe reader that may print it" if piped and not to_stderr else "output nothing captures"
            found.append(
                Finding(
                    "prints-stored-secret",
                    f"`{read}` prints a stored secret into {where}",
                    PIPE_FIX if piped and not to_stderr else SECRET_READ_FIX,
                )
            )
        if name == "ps" and ps_leaks(argv[1:]):
            found.append(
                Finding(
                    "ps-command-line",
                    "this `ps` form prints full command lines, and with -E or e, environments",
                    PS_FIX,
                )
            )
        elif name == "pgrep" and pgrep_leaks(argv[1:]):
            found.append(
                Finding(
                    "pgrep-command-line",
                    "`pgrep -f -l` (and `-a` on Linux) prints each match's full command line",
                    PGREP_FIX,
                )
            )
        elif not out_captured:
            # Piped into a checker (`printf %s "$KEY" | rg -c -f - file`) or written to a
            # key file, the value never reaches the transcript.
            var = prints_secret_var(argv)
            if var:
                found.append(
                    Finding(
                        "prints-secret-variable",
                        f"this prints the value of ${var}",
                        PIPE_FIX
                        if piped
                        else f'Check presence instead: `[ -n "${{{var}+x}}" ] && echo set || echo unset`.',
                    )
                )
    # Printed-value findings lead: their fixes are the narrower ones.
    return found + argv_found


def reason(command: str) -> str | None:
    secrets = literal_secrets(command)
    shown = printers(command)
    if secrets:
        rules = ", ".join(sorted({f.rule for f in secrets}))
        first = secrets[0]
        return (
            f"Blocked: the command text holds what looks like a real secret.\n"
            f"Rule: {rules}. First match: {first.detail}.\n"
            f"If it is real, it is already in this transcript: rotate it.\n"
            f"Fix: {first.fix}"
        )
    if shown:
        first = shown[0]
        why = "" if first.rule == "command-too-complex" else " Those can carry API keys."
        return f"Blocked: {first.detail}.{why}\nRule: {first.rule}.\nFix: {first.fix}"
    return None


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    if not isinstance(command, str):
        return 0
    why = reason(command)
    if why is None:
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": why,
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
