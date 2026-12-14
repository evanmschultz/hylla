"""shell_words tokenises and resolves the line the shell runs, not the line it looks like.

Direct tests of the parser eight hooks import, through the surfaces the guards use:
`split_segments` -> `_segment_tokens` -> `command_word_indices` over the MASKED text
(`_prerender` + `_mask_substitutions`), plus `bound_expansion`, `_mask_substitutions`
itself, and `_has_unquoted_heredoc`. Where the two could differ, the expectation is what
bash does, checked against bash itself, not what a hook happens to pass today.

The suite holds the rules named below, plus the cases its
boundaries are easiest to misread: the `&` glue rule scoped to fd prefixes, quoted
parentheses inside substitution bodies, nested substitutions, quoted heredoc
delimiters, and conditional assignment. A case a later probe shows the module gets
wrong becomes its own red group here, with the bash evidence in its comment.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from shell_words import (_has_unquoted_heredoc, _mask_substitutions, _prerender,
                         _segment_tokens, bound_expansion, command_word_indices,
                         split_segments)

SUBST = "\x01SUBST\x01"


def words(command: str) -> list:
    """The command words guards see: prerender, mask, split, tokenise, resolve.

    This is the subagent_gate/signal_guard shape, not an invention of this test."""
    masked, _ = _mask_substitutions(_prerender(command))
    out = []
    for segment in split_segments(masked):
        tokens = _segment_tokens(segment.strip())
        if tokens is None:
            continue
        out += [None if k is None else tokens[k]
                for k in command_word_indices(tokens)]
    return out


FAILURES: list[str] = []


def check(label: str, got, want) -> None:
    if got != want:
        FAILURES.append(f"{label}\n  got:  {got!r}\n  want: {want!r}")


def redirection_views():
    from shell_words import segment_view

    for text, args, redirects in [
        ("printf %s '>example'", ['printf', '%s', '>example'], []),
        (r'printf %s \>example', ['printf', '%s', '>example'], []),
        ('printf %s >example', ['printf', '%s'], [('>', 'example')]),
        ('printf %s word2>example', ['printf', '%s', 'word2'], [('>', 'example')]),
        ('printf 2>> "two words" %s', ['printf', '%s'], [('2>>', 'two words')]),
    ]:
        view = segment_view(text)
        check(text, None if view is None else (view.words, view.redirects), (args, redirects))


redirection_views()


def selection_cases():
    from shell_words import segment_view, launcher_walk

    for prefix, options, operand in [
        ('env', '-i -u EXAMPLE', ''), ('command', '-p', ''), ('builtin', '--', ''),
        ('exec', '-a example', ''), ('nohup', '--', ''), ('noglob', '--', ''),
        ('nocorrect', '--', ''), ('time', '-p', ''), ('nice', '-n 1', ''),
        ('stdbuf', '-o L', ''), ('setsid', '--', ''), ('caffeinate', '-t 1', ''),
        ('sudo', '-u example', ''), ('doas', '-u example', ''), ('timeout', '-s TERM', '1'),
        ('xargs', '-n 1', ''), ('arch', '-arch arm64', ''), ('rustup run', '--install', 'stable'),
        ('ionice', '-c 2', ''), ('gtimeout', '-s TERM', '1'), ('unbuffer', '--', ''),
        ('eval', '', ''), ('watch', '-n 1', ''), ('ssh', '-p 22', 'host'),
    ]:
        for flags in ([], options.split()):
            parts = [*prefix.split(), *flags, *operand.split()]
            for at in range(len(parts) + 1):
                text = ' '.join(parts[:at] + ['2>example'] + parts[at:] + ['git', 'status'])
                view = segment_view(text)
                assert view is not None
                words = view.words
                steps = list(launcher_walk(words))
                check(text, words[steps[-1].position] if steps and steps[-1].operand is None else None, 'git')


selection_cases()

# --- split_segments: separators a shell acts on, quoting as data ---

SEGMENTS = [
    ("echo hi; git push", ["echo hi", " git push"]),
    ("a && b || c", ["a ", " b ", " c"]),
    ("cat x & git push", ["cat x ", " git push"]),
    ("true | false", ["true ", " false"]),
    ("echo start\nrg x .", ["echo start", "rg x ."]),
    # A quoted separator is DATA, not a boundary.
    ("echo 'a; b'", ["echo 'a; b'"]),
    ('echo "a; b"', ['echo "a; b"']),
    ("echo a\\;b", ["echo a\\;b"]),
    # `>|` and `&>` are redirection operators: their `|`/`&` are not separators.
    ("echo a>|f", ["echo a>|f"]),
    ("echo a&>f", ["echo a&>f"]),
    ("echo a >> f", ["echo a >> f"]),
    # `\"` inside double quotes does not close the word.
    ('echo "a\\"; b"', ['echo "a\\"; b"']),
    ("git push", ["git push"]),
]

# --- command words over the masked text ---

WORDS = [
    # An argument that names a guarded program is not a command word.
    ("echo git push", ["echo"]),
    ("git push", ["git"]),
    ("git notes list", ["git"]),
    ("P=x git push", ["git"]),
    ("env -u X git push", ["git"]),
    # A wrapper option's VALUE is consumed with the option, never as the command.
    ("timeout -s cat 5 git notes list", ["git"]),
    # A reserved word is an argument outside command position.
    ("echo do git push", ["echo"]),
    # Loop variables and case patterns are data, never command words.
    ("for git in a b; do echo hi; done", ["echo"]),
    # Parens and brace grouping open command position.
    ("(git push)", ["git"]),
    ("{ git push; }", ["git"]),
    ("if true; then git push; fi", ["true", "git"]),
    # A masked substitution is an opaque WORD, not the command it hides.
    ("echo $(git push)", ["echo"]),
    ("git $(echo push)", ["git"]),
    # A substitution IN command position cannot be named.
    ("$(echo git) push", [None]),
    # An unbound variable, a brace list and a glob in command position cannot be named.
    ("$X git push", [None]),
    ("{git,push}", [None]),
    # `command -v` describes; it runs nothing, so it is itself the command word.
    ("command -v git", ["command"]),
    # xargs and sudo take their program off argv's beaten path: unnameable.
    ("echo notes list | xargs git", ["echo", None]),
    ("sudo git push", [None]),
    # A redirection before the command names no program; the command after it does.
    ("<&1 git status", ["git"]),
    # bash: `echo x>f&git push` == `echo x>f & git push` — the second command RUNS
    # (bash -c 'echo x>f&echo INNER-RAN' prints INNER-RAN on this host). The `&` glue
    # rule is for an fd prefix ENDING in > or < (`2>&1`), and `x>f` ends in `f`, so
    # the `&` stays a separator and `git` is judged.
    ("echo x>f&git push", ["echo", "git"]),
    ("echo a<b&git push", ["echo", "git"]),
    ("echo x>&f&git push", ["echo", "git"]),
    ("echo 2>&1; git push", ["echo", "git"]),
]

# --- _mask_substitutions: bodies judged separately, single quotes suppress ---

MASKS = [
    ('echo "$(git push)"', ["git push"]),
    ("echo '$(git push)'", []),
    # A paren inside quotes is data: the body runs to the BALANCING paren.
    ("echo \"$(echo \")\")\"", ["echo \")\""]),
    ("diff <(git status) x", ["git status"]),
    ("echo `git push`", ["git push"]),
    ("echo a", []),
    # Double quotes suppress neither $() nor `; single quotes suppress both,
    # and a single-quoted `>(` too.
    ('echo "<(x)"', []),
    ("echo '<(x)'", []),
    ('echo "$(x)" inside "quotes" $(y)', ["x", "y"]),
    # A single quote inside double quotes is DATA: it does not open a quote
    # region, so the body runs to its balancing paren.
    ("echo \"it's $(git push)\"", ["git push"]),
    # A nested substitution runs to the paren that BALANCES, and its body is
    # judged with the nest still in it.
    ("echo $(true $(true) ; git push)", ["true $(true) ; git push"]),
]

# --- _prerender: ANSI-C quoting and line continuations resolve ---

PRERENDER_WORDS = [
    ("$'git' push", ["git"]),
    ("echo $'a;b'", ["echo"]),
    ("printf $'\\147\\151\\164'", ["printf"]),
    ("gi\\\npush", ["gipush"]),
]

# --- bound_expansion: a name bound to a literal substitutes at its uses ---

EXPANSIONS = [
    # The assignment text STAYS: guards judge the written line AND the expanded
    # one, so the resolver replaces at the uses and drops nothing.
    ("P=pgrep; $P -fl x", "P=pgrep; pgrep -fl x"),
    ("P=git; $P push", "P=git; git push"),
    ("P=git; echo $P", "P=git; echo git"),
    ('P=git; echo "$P"', 'P=git; echo "git"'),
    ("P=git; $P push; Q=pgrep; $Q -fl x",
     "P=git; git push; Q=pgrep; pgrep -fl x"),
    # A binding in the FIRST segment stands before a `&&` that follows it: the
    # assignment always ran, so the use can only read the bound value.
    ("P=x && echo $P", "P=x && echo x"),
]

EXPANSIONS_NONE = [
    # A single-quoted use reads the name, not the value.
    "P=git; echo '$P'",
    # A shell-set name is assigned as a side effect elsewhere, so it never binds.
    "PATH=/usr/bin; echo $PATH",
    # Bound inside a pipeline (a subshell), or bound twice: another value exists.
    "true | P=x; echo $P",
    "P=git; $P push; P=pgrep; $P --force",
    # A value with a space is not a literal the shell must expand to.
    "P=git push; $P status",
    # A use before its binding.
    "echo $P; P=git",
    # Command substitution and here-documents leave nothing provable.
    "P=$(echo git); $P push",
    "P=git; $P push <<EOF\nhi\nEOF",
]

# --- heredocs: ANY unquoted `<<` voids bindings, delimiter quoting included ---
# The delimiter's quotes say the BODY is not expanded; the body is still lines
# the scanner would read as commands, so `L=x` in it must never look like a
# binding the shell makes. That is why `<<'EOF'` resolves nothing too.

HEREDOCS = [
    ("cat <<EOF", True),
    ("cat <<-EOF", True),
    ("cat <<'EOF'", True),
    ('cat <<"EOF"', True),
    ("cat <<EOF; git push", True),
]

# --- tokens: shlex plus the paren re-split shlex cannot do ---

TOKENS = [
    ("echo 'a b'", ["echo", "a b"]),
    ("(git push)", ["(", "git", "push", ")"]),
]


def main() -> int:
    for command, want in SEGMENTS:
        check(f"split_segments({command!r})", split_segments(command), want)
    for command, want in WORDS:
        check(f"words({command!r})", words(command), want)
    for command, want in MASKS:
        check(f"_mask_substitutions({command!r})",
              _mask_substitutions(command)[1], want)
    for command, want in PRERENDER_WORDS:
        check(f"prerendered words({command!r})", words(command), want)
    for command, want in EXPANSIONS:
        check(f"bound_expansion({command!r})", bound_expansion(command), want)
    for command in EXPANSIONS_NONE:
        check(f"bound_expansion({command!r}) resolves nothing",
              bound_expansion(command), None)
    for command, want in HEREDOCS:
        check(f"_has_unquoted_heredoc({command!r})",
              _has_unquoted_heredoc(command), want)
    for segment, want in TOKENS:
        check(f"_segment_tokens({segment!r})", _segment_tokens(segment), want)

    if FAILURES:
        for line in FAILURES:
            print(line)
    print(f"shell_words: {len(FAILURES)} failure(s)")
    return 1 if FAILURES else 0


if __name__ == "__main__":
    sys.exit(main())
