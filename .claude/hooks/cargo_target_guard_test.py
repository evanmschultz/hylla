"""The guard must refuse every cargo build that lands off the declared root, and pass everything else.

Runs against a THROWAWAY scratch root with its own marker, declared for the child process only: the
real /Volumes root is never read and nothing here deletes anything.
"""

import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

GUARD = Path(__file__).with_name("cargo_target_guard.py")
TOOLS = GUARD.parent.parent / "tools"
sys.path.insert(0, str(TOOLS))
import reap  # noqa: E402


def scratch(prefix):
    path = os.path.realpath(tempfile.mkdtemp(prefix=prefix))
    atexit.register(shutil.rmtree, path, True)
    return path


BOX = scratch("cargo-guard-box-")
os.environ[reap.CONFINE_VAR] = BOX
reap.init_root(BOX)
OUTSIDE = scratch("cargo-guard-session-")
LANE = os.path.join(BOX, "hylla-gate-lane-probe")
IN_ROOT = f"{BOX}/hylla-gate-lane-inc"
OUT_ROOT = f"{OUTSIDE}/tgt"


def tree(files):
    """A throwaway project: {relative path: body} under a fresh dir. Returns the dir."""
    top = scratch("cargo-guard-inc-")
    for rel, body in files.items():
        path = os.path.join(top, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(body)
    return top


def target(value, key="target-dir"):
    return f'[build]\n{key} = "{value}"\n'


CFG = ".cargo/config.toml"
# A tree whose config redirects the default build into the root, and a nested dir inside it: cargo
# reads the config of every ANCESTOR of the cwd, so coverage is inherited.
COVERED = tree({CFG: target(f"{BOX}/hylla-gate-lane-covered"), "crates/hylla-model/.keep": ""})
COVERED_DEEP = os.path.join(COVERED, "crates", "hylla-model")
# The same shape pointed OUTSIDE the root: a config is only coverage when it lands inside.
ESCAPING = tree({CFG: target(OUT_ROOT)})

# CARGO MERGES `include` BEFORE THE FILE'S OWN KEYS, later includes over earlier ones, and paths are
# relative to the including file (Context7 /websites/doc_rust-lang_cargo, "Configuration > include").
INCLUDE_CASES = [
    ("include lands inside", "allow",
     {CFG: 'include = ["lane.toml"]\n', ".cargo/lane.toml": target(IN_ROOT)}),
    ("include escapes", "deny",
     {CFG: 'include = ["lane.toml"]\n', ".cargo/lane.toml": target(OUT_ROOT)}),
    ("own key beats an escaping include", "allow",
     {CFG: 'include = ["lane.toml"]\n' + target(IN_ROOT), ".cargo/lane.toml": target(OUT_ROOT)}),
    ("escaping own key beats an in-root include", "deny",
     {CFG: 'include = ["lane.toml"]\n' + target(OUT_ROOT), ".cargo/lane.toml": target(IN_ROOT)}),
    ("later include wins: out after in", "deny",
     {CFG: 'include = ["a.toml", "b.toml"]\n',
      ".cargo/a.toml": target(IN_ROOT), ".cargo/b.toml": target(OUT_ROOT)}),
    ("later include wins: in after out", "allow",
     {CFG: 'include = ["a.toml", "b.toml"]\n',
      ".cargo/a.toml": target(OUT_ROOT), ".cargo/b.toml": target(IN_ROOT)}),
    ("nested include is followed", "deny",
     {CFG: 'include = ["a.toml"]\n', ".cargo/a.toml": 'include = ["b.toml"]\n',
      ".cargo/b.toml": target(OUT_ROOT)}),
    ("table-form include is followed", "deny",
     {CFG: 'include = [{ path = "lane.toml" }]\n', ".cargo/lane.toml": target(OUT_ROOT)}),
    ("missing required include is unreadable", "deny",
     {CFG: 'include = ["absent.toml"]\n' + target(IN_ROOT)}),
    ("missing optional include is skipped", "allow",
     {CFG: 'include = [{ path = "absent.toml", optional = true }]\n' + target(IN_ROOT)}),
    ("unparseable include denies", "deny",
     {CFG: 'include = ["lane.toml"]\n' + target(IN_ROOT), ".cargo/lane.toml": "[build\n"}),
    ("non-.toml include denies", "deny",
     {CFG: 'include = ["lane.txt"]\n' + target(IN_ROOT), ".cargo/lane.txt": target(IN_ROOT)}),
    ("include that is not an array denies", "deny",
     {CFG: 'include = 3\n' + target(IN_ROOT)}),
    ("`build` that is not a table denies", "deny", {CFG: "build = 3\n"}),
    ("include cycle denies", "deny",
     {CFG: 'include = ["a.toml"]\n' + target(IN_ROOT), ".cargo/a.toml": 'include = ["b.toml"]\n',
      ".cargo/b.toml": 'include = ["a.toml"]\n'}),
]

# WHICH FILE, AND WHICH DEPTH. Cargo reads `config` over `config.toml` when a directory holds both
# (Context7 /websites/doc_rust-lang_cargo: "If both files exist, Cargo will use the file without the
# extension"; measured with cargo 1.98.1 `cargo metadata`), and the deepest config setting a key
# wins over every shallower one.
CONFIG_CASES = [
    ("`config` beats `config.toml`: out wins", "deny",
     {CFG: target(IN_ROOT), ".cargo/config": target(OUT_ROOT)}, ""),
    ("`config` beats `config.toml`: in wins", "allow",
     {CFG: target(OUT_ROOT), ".cargo/config": target(IN_ROOT)}, ""),
    ("`config` alone is read", "deny", {".cargo/config": target(OUT_ROOT)}, ""),
    ("deeper out-of-root under shallower in-root", "deny",
     {CFG: target(IN_ROOT), "deep/.cargo/config.toml": target(OUT_ROOT)}, "deep"),
    ("deeper in-root under shallower out-of-root", "allow",
     {CFG: target(OUT_ROOT), "deep/.cargo/config.toml": target(IN_ROOT)}, "deep"),
    ("build-dir outside the root", "deny",
     {CFG: target(IN_ROOT) + f'build-dir = "{OUT_ROOT}"\n'}, ""),
    ("build-dir inside the root", "allow",
     {CFG: target(IN_ROOT) + f'build-dir = "{IN_ROOT}-b"\n'}, ""),
    ("build-dir template", "deny",
     {CFG: target(IN_ROOT) + 'build-dir = "{cargo-cache-home}/b"\n'}, ""),
    ("artifact-dir outside the root", "deny",
     {CFG: target(IN_ROOT) + f'artifact-dir = "{OUT_ROOT}"\n'}, ""),
    ("shallower build-dir outside, deeper target-dir inside", "deny",
     {CFG: target(OUT_ROOT, "build-dir"), "deep/.cargo/config.toml": target(IN_ROOT)}, "deep"),
    ("build-dir alone is not coverage", "deny", {CFG: target(IN_ROOT, "build-dir")}, ""),
]


def decide(command, tool="Bash", env=None, cwd=None):
    child = dict(os.environ)
    for name in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR",
                 "CARGO_BUILD_ARTIFACT_DIR"):
        child.pop(name, None)
    child[reap.SCRATCH_VAR] = BOX
    child.pop(reap.REQUIRE_MOUNT_VAR, None)
    # CARGO_HOME is the SHALLOWEST config cargo reads, so this machine's own would decide cases here.
    child["CARGO_HOME"] = os.path.join(BOX, "cargo-home-without-a-config")
    child.update(env or {})
    # An UNCOVERED cwd by default, so every case states its own coverage.
    payload = {"tool_name": tool, "tool_input": {"command": command}, "cwd": cwd or OUTSIDE}
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=json.dumps(payload),
        capture_output=True, text=True, check=True, env=child,
    ).stdout
    if '"deny"' not in out:
        return "allow", ""
    return "deny", json.loads(out)["hookSpecificOutput"]["permissionDecisionReason"]


DENIED = [
    f"CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",
    f"env CARGO_TARGET_DIR={OUTSIDE}/rt cargo nextest run -p hylla-model",
    f"cd /somewhere && CARGO_TARGET_DIR={OUTSIDE}/gate cargo test",
    "cargo build",
    "cargo nextest run --workspace",
    "cargo clean",
    "CARGO_TARGET_DIR=tgt2 cargo build",
    "CARGO_TARGET_DIR=$NOT_SET_ANYWHERE cargo build",
    "CARGO_TARGET_DIR=$(mktemp -d) cargo build",
    f"CARGO_TARGET_DIR={BOX}/../elsewhere cargo build",
    f'bash -c "CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build"',
    "sh -c 'cargo test --workspace'",
    f'R="$(mktemp -d)" && CARGO_TARGET_DIR={BOX}$R/tgt cargo build',

    # THE FLAG OUTRANKS THE ENV VAR.
    f"CARGO_TARGET_DIR={LANE} cargo build --target-dir {OUTSIDE}/tgt",
    f"CARGO_TARGET_DIR={LANE} cargo build --target-dir={OUTSIDE}/tgt",
    f"cargo build --target-dir {OUTSIDE}/tgt",
    f"CARGO_TARGET_DIR={LANE} cargo build --build-dir {OUTSIDE}/bd",
    "cargo build --target-dir",

    # GLUED OPERATORS.
    "true;cargo build",
    "true&&cargo build",
    "echo x|cargo build",
    "(cargo build)",
    "sh -c 'true;cargo build'",

    f"CARGO_BUILD_TARGET_DIR={OUTSIDE}/tgt cargo build",
    f"CARGO_BUILD_BUILD_DIR={OUTSIDE}/bd cargo build",
    f"CARGO_TARGET_DIR={LANE} CARGO_BUILD_TARGET_DIR={OUTSIDE}/tgt cargo build",
    "CARGO_BUILD_TARGET_DIR=$(mktemp -d) cargo build",
    # A build-dir override alone leaves the FINAL artefacts in the default target dir.
    f"CARGO_BUILD_BUILD_DIR={LANE} cargo build",
    f"cargo build --artifact-dir {LANE}/out -Z unstable-options",

    f"cargo --config 'build.target-dir=\"{OUTSIDE}/tgt\"' build",
    f"cargo --config='build.target-dir=\"{OUTSIDE}/tgt\"' build",
    f"CARGO_TARGET_DIR={LANE} cargo --config 'build.target-dir=\"{OUTSIDE}/tgt\"' build",
    f"CARGO_TARGET_DIR={LANE} cargo --config /elsewhere/cargo.toml build",
    f"CARGO_TARGET_DIR={LANE} cargo --config 'build.target-dir=$SOMETHING' build",

    # COMMAND WRAPPERS.
    "time cargo build",
    "timeout 600 cargo build",
    "nohup cargo nextest run --workspace",
    "sudo cargo build",
    f"time CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",
    "timeout -s KILL 60 cargo build",
    "sudo -u root cargo build",
    "nice -n 5 cargo build",
    "xargs cargo build",
    "find . -name Cargo.toml -exec cargo build \\;",
    "rustup run stable cargo build",
    "command cargo build",
    # A wrapper option this cannot read might take the word that follows as its value.
    "nice --weird v cargo build",

    # RESERVED WORDS OPEN A COMMAND POSITION.
    "if [ -d x ]; then cargo build; fi",
    f"if true; then CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build; fi",
    "for n in 1 2; do cargo build; done",
    f"for n in 1; do CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build; done",
    "while true; do cargo build; done",
    "until false; do cargo build; done",
    "if false; then true; else cargo build; fi",
    "if false; then true; elif true; then cargo build; fi",
    "! cargo build",
    "f() { cargo build; }; f",

    "/usr/bin/env cargo build",
    f"/usr/bin/env CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",

    f"cargo build --artifact-dir {OUTSIDE}/out -Z unstable-options",
    f"cargo build --artifact-dir={OUTSIDE}/out",
    f"cargo build --out-dir {OUTSIDE}/out",
    f"CARGO_TARGET_DIR={LANE} cargo build --artifact-dir {OUTSIDE}/out",
    f"CARGO_BUILD_ARTIFACT_DIR={OUTSIDE}/out cargo build",
    f"cargo --config 'build.artifact-dir=\"{OUTSIDE}/out\"' build",

    "echo start\ncargo build",
    f"echo start\nCARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",
    "exec cargo build",
    "builtin cargo build",
    f"exec env CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",
    f'eval "CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build"',
    "eval \"$BUILD_COMMAND\"",
    "eval cargo build",

    # CARGO'S OWN SUBCOMMAND BINARIES, run directly, and cargo by path.
    "cargo-nextest nextest run --workspace",
    "cargo-clippy clippy",
    "~/.cargo/bin/cargo build",
    "/Users/someone/.cargo/bin/cargo-nextest nextest run",
    f"cargo-nextest nextest run --target-dir {OUTSIDE}/tgt",

    # SPELLINGS THAT HIDE THE WORD from a text match, but not from a shell's own reading.
    "c\\argo build",
    "ca''rgo build",
    'ca"rg"o build',
    "c=car; ${c}go build",
    "$'\\x63argo' build",
    '"$UNSET_COMMAND_NAME" build',

    # SUBSTITUTIONS RUN COMMANDS.
    'echo "$(cargo build)"',
    "echo `cargo build`",
    "diff <(cargo tree) x",
    "X=$(cargo build) true",
    "cat <<EOF\n$(cargo build)\nEOF",

    # A SHELL READING ITS SCRIPT FROM STDIN, in a string that names cargo.
    "echo 'cargo build' | sh",
    "echo 'cargo build' | bash -s",
    "bash <<EOF\ncargo build\nEOF",
    "bash <<< 'cargo build'",

    # A heredoc inside `$(...)` is text, but what follows it in the substitution still runs.
    "git commit -m \"$(cat <<'EOF'\nit's fine\nEOF\ncargo build)\"",
    'git commit -m "$(cat <<EOF\n$(cargo build)\nEOF\n)"',
    "echo \"$(true # it's a comment\ncargo build)\"",
    # A `${...}` default is a value, but a substitution inside it runs.
    "echo ${X:-$(cargo build)}",
    # A runtime value re-read as commands.
    'bash -c "$SCRIPT"',

    # macOS `arch` runs the command it is handed.
    "arch -arm64 cargo build",
    "arch -arch arm64 cargo build",
    "arch -x86_64 -e CARGO_BUILD_JOBS=2 cargo build",
    f"arch -e CARGO_TARGET_DIR={OUTSIDE}/tgt -arm64 cargo build",
    f"arch -e CARGO_HOME={OUTSIDE} -e CARGO_TARGET_DIR={LANE} cargo build",

    # A cargo alias defined on the command is the command it stands for (measured, cargo 1.98.1).
    "CARGO_ALIAS_FMT=build cargo fmt",
    f"CARGO_ALIAS_FMT='build --target-dir {OUTSIDE}/tgt' CARGO_TARGET_DIR={LANE} cargo fmt",
    f"CARGO_ALIAS_B2='build --target-dir {OUTSIDE}/tgt' CARGO_ALIAS_X=b2 "
    f"CARGO_TARGET_DIR={LANE} cargo x",
    f"CARGO_ALIAS_FOO_BAR='build --target-dir {OUTSIDE}/tgt' CARGO_TARGET_DIR={LANE} cargo foo-bar",
    "CARGO_ALIAS_FMT=$(mktemp) cargo fmt",
    "cargo --config 'alias.fmt=\"build\"' fmt",

    # A string that does not lex, and names cargo.
    'echo "unterminated cargo build',
    # A relocation the config cannot follow.
    "pushd /tmp && cargo build",
    "cargo -C /tmp build",
]

# SAFE ONLY BECAUSE A CONFIG CARRIES THEM: denied from an uncovered cwd, allowed from a covered one.
CONFIG_CARRIED = [
    "cargo build",
    "cargo nextest run --workspace",
    "cargo clean",
    "echo start\ncargo build",
    "exec cargo build",
    "builtin cargo build",
    "true;cargo build",
    "(cargo build)",
    "if [ -d x ]; then cargo build; fi",
    "for n in 1 2; do cargo build; done",
    "! cargo build",
    "time cargo build",
    "sudo -u root cargo build",
    "/usr/bin/env cargo build",
    "sh -c 'true;cargo build'",
    "cargo build && cargo test",
    "cargo-nextest nextest run --workspace",
    "cargo-clippy clippy --all-targets",
    "arch -arm64 cargo build",
    "CARGO_ALIAS_FMT=build cargo fmt",
]

ALLOWED = [
    f"CARGO_TARGET_DIR={LANE} cargo build",
    f"env CARGO_TARGET_DIR={LANE} cargo nextest run -p hylla-model",
    f"cd /x && CARGO_TARGET_DIR={LANE} cargo clippy --all-targets -- -D warnings",
    f"export CARGO_TARGET_DIR={LANE}; cargo build",
    f"T={LANE} && env CARGO_TARGET_DIR=$T cargo build",
    "cargo fmt --all -- --check",
    "cargo +stable fmt --all",
    "cargo-fmt --all",
    "cargo --version",
    f'bash -c "CARGO_TARGET_DIR={LANE} cargo build"',
    "bash /some/gate.sh",

    # NAMED HOLES: an in-root assignment is credited without proving it reaches every cargo.
    f"CARGO_TARGET_DIR={LANE}; cargo build",
    f"CARGO_TARGET_DIR={LANE} cargo build && cargo test",
    f"CARGO_TARGET_DIR={LANE} cargo build&&cargo test",
    f"(CARGO_TARGET_DIR={LANE} cargo build);cargo test",

    f"cargo build --target-dir {LANE}",
    f"cargo build --target-dir={LANE}",
    f"CARGO_TARGET_DIR={LANE} cargo build --target-dir {LANE}/sub",
    f"CARGO_BUILD_TARGET_DIR={LANE} cargo build",
    f"CARGO_TARGET_DIR={LANE} CARGO_BUILD_TARGET_DIR={LANE} cargo build",
    f"true;CARGO_TARGET_DIR={LANE} cargo build",
    f"true&&CARGO_TARGET_DIR={LANE} cargo build",
    f"(CARGO_TARGET_DIR={LANE} cargo build)",
    f"sh -c 'CARGO_TARGET_DIR={LANE} cargo build'",
    f"time CARGO_TARGET_DIR={LANE} cargo build",
    f"timeout 600 CARGO_TARGET_DIR={LANE} cargo build",
    f"cargo --config 'build.target-dir=\"{LANE}\"' build",
    f"export CARGO_TARGET_DIR={LANE} && cargo build",
    f"CARGO_TARGET_DIR={LANE} cargo --config 'net.retry=3' build",
    f"if true; then CARGO_TARGET_DIR={LANE} cargo build; fi",
    f"for n in 1 2; do CARGO_TARGET_DIR={LANE} cargo build; done",
    f"! CARGO_TARGET_DIR={LANE} cargo build",
    f"/usr/bin/env CARGO_TARGET_DIR={LANE} cargo build",
    f"CARGO_TARGET_DIR={LANE} cargo build --artifact-dir {LANE}/out -Z unstable-options",
    f"CARGO_TARGET_DIR={LANE} cargo build --out-dir {LANE}/out",
    f"CARGO_TARGET_DIR={LANE} cargo-nextest nextest run",
    f"cargo-clippy clippy --target-dir {LANE}",
    f"CARGO_TARGET_DIR={LANE} rustup run stable cargo build",
    f"cd sub && CARGO_TARGET_DIR={LANE} cargo build",
    f"c=car; CARGO_TARGET_DIR={LANE} ${{c}}go build",

    # MERELY NAMING CARGO IS NOT RUNNING IT (orchestrator ruling): passes from an UNCOVERED cwd.
    "rg -n cargo .",
    "true;rg -n cargo .",
    "time rg -n cargo .",
    "timeout 60 rg -n cargo .",
    "rg -l x | xargs rg -n cargo",
    "sudo ls /x/cargo",
    "nice -n 5 rg -n cargo .",
    'git commit -m "fix(xtask): cargo ci job"',
    'git commit -m "fix(xtask): cargo build lands off-root; CARGO_TARGET_DIR=/tmp/x cargo test"',
    "rg -n 'cargo build' .",
    "echo 'CARGO_TARGET_DIR=/tmp/tgt cargo build'",
    "cat <<'EOF'\ncargo build\nEOF",
    "cat <<EOF\ncargo build\nEOF",
    "command -v cargo",
    "which cargo cargo-nextest",
    "ls ~/.cargo/bin",
    f"CARGO_TARGET_DIR={OUTSIDE}/x rg cargo",
    "unset CARGO_TARGET_DIR; rg cargo",
    "echo hello | sh",
    'echo "unterminated',
    "gh run view 1 --log | rg cargo",
    "# cargo build\necho done",

    # THE COMMIT AND PR HEREDOC IDIOMS: an apostrophe or bracket in the body is text.
    "git commit -m \"$(cat <<'EOF'\nfix(guard): don't deny cargo mentions\nEOF\n)\"",
    "git commit -m \"$(cat <<'EOF'\nfix(guard): cargo build ( unbalanced\nEOF\n)\"",
    "gh pr create --title x --body \"$(cat <<'EOF'\nIt's the cargo guard [see #1\n\n"
    "- cargo build } stray\nEOF\n)\"",
    "git commit -m \"$(cat <<-'EOF'\n\tit's cargo\n\tEOF\n)\" && git log -1",
    'echo "$(cat <<EOF\nit\'s $HOME and cargo\nEOF\n)"',
    "echo \"$(true # it's cargo\n)\"",
    "echo $(( 1 << 2 ))",
    'echo "$(tr a b <<< cargo\n)"',
    "x=$(echo \"$(cat <<'EOF'\nit's cargo\nEOF\n)\")",

    # A `${...}` default is a value, never a command.
    "echo ${X:-/usr/local/bin/cargo}",
    "echo ${X:-cargo build}",

    f"arch -arm64 CARGO_TARGET_DIR={LANE} cargo build",
    f"arch -e CARGO_TARGET_DIR={LANE} -arm64 cargo build",
    "arch -arm64 cargo fmt --all",
    "arch -x86_64 rg cargo",

    # An alias that expands to a read-only command, or lands its build in the root.
    "CARGO_ALIAS_FMT='fmt --all' cargo fmt",
    f"CARGO_ALIAS_B='build --target-dir {LANE}' cargo b",
]

# An `[alias]` in the config cargo reads: (label, want, files, command).
ALIAS_OUT = f"build --target-dir {OUT_ROOT}"
ALIAS_CASES = [
    ("fmt aliased to an escaping build", "deny",
     {CFG: f'[alias]\nfmt = "{ALIAS_OUT}"\n'}, f"CARGO_TARGET_DIR={LANE} cargo fmt"),
    ("fmt aliased to a build, no override", "deny",
     {CFG: '[alias]\nfmt = "build"\n'}, "cargo fmt --all"),
    ("array alias escapes", "deny",
     {CFG: f'[alias]\nb = ["build", "--target-dir", "{OUT_ROOT}"]\n'},
     f"CARGO_TARGET_DIR={LANE} cargo b"),
    ("array alias lands inside", "allow",
     {CFG: f'[alias]\nb = ["build", "--target-dir", "{LANE}"]\n'}, "cargo b"),
    ("chained aliases escape", "deny",
     {CFG: f'[alias]\nx = "b2"\nb2 = "{ALIAS_OUT}"\n'}, f"CARGO_TARGET_DIR={LANE} cargo x"),
    ("alias from an include escapes", "deny",
     {CFG: 'include = ["a.toml"]\n', ".cargo/a.toml": f'[alias]\nfmt = "{ALIAS_OUT}"\n'},
     f"CARGO_TARGET_DIR={LANE} cargo fmt"),
    ("a built-in's alias is ignored, as cargo does", "allow",
     {CFG: f'[alias]\nbuild = "{ALIAS_OUT}"\n'}, f"CARGO_TARGET_DIR={LANE} cargo build"),
    ("self-alias of fmt stays read-only", "allow",
     {CFG: '[alias]\nfmt = "fmt --all"\n'}, "cargo fmt"),
    ("env alias beats the config's", "allow",
     {CFG: f'[alias]\nfmt = "{ALIAS_OUT}"\n'}, "CARGO_ALIAS_FMT='fmt --all' cargo fmt"),
    ("alias that is not a command denies", "deny",
     {CFG: '[alias]\nfmt = 3\n'}, "cargo fmt"),
    # Covered here, so only the relocation can refuse it.
    ("alias with -C relocates", "deny",
     {CFG: target(IN_ROOT) + '[alias]\nb = "-C /tmp build"\n'}, "cargo b"),
    # An array alias JOINS across files, shallowest first, then CARGO_ALIAS_* (measured, cargo
    # 1.98.1); a string is replaced.
    ("array alias joins an include's build half", "deny",
     {CFG: 'include = ["a.toml"]\n[alias]\nm = ["--quiet"]\n',
      ".cargo/a.toml": f'[alias]\nm = ["build", "--target-dir", "{OUT_ROOT}"]\n'},
     f"CARGO_TARGET_DIR={LANE} cargo m"),
    ("array alias joins across two includes", "deny",
     {CFG: 'include = ["a.toml", "b.toml"]\n',
      ".cargo/a.toml": f'[alias]\nm = ["build", "--target-dir", "{OUT_ROOT}"]\n',
      ".cargo/b.toml": '[alias]\nm = ["--quiet"]\n'},
     f"CARGO_TARGET_DIR={LANE} cargo m"),
    ("env string joins a config array", "deny",
     {CFG: f'[alias]\nm = ["build", "--target-dir", "{OUT_ROOT}"]\n'},
     f"CARGO_ALIAS_M=--quiet CARGO_TARGET_DIR={LANE} cargo m"),
    ("string alias in a config and an array in its include", "deny",
     {CFG: 'include = ["a.toml"]\n[alias]\nm = "fmt"\n', ".cargo/a.toml": '[alias]\nm = ["fmt"]\n'},
     "cargo m"),
]

# (label, want, files, cwd under the tree, CARGO_HOME config body or None, command)
M_OUT = f'[alias]\nm = ["build", "--target-dir", "{OUT_ROOT}"]\n'
MERGE_CASES = [
    ("parent array joins the project's", "deny",
     {CFG: M_OUT, "proj/.cargo/config.toml": '[alias]\nm = ["--quiet"]\n'}, "proj", None,
     f"CARGO_TARGET_DIR={LANE} cargo m"),
    ("CARGO_HOME array joins the project's", "deny",
     {CFG: '[alias]\nm = ["--quiet"]\n'}, "", M_OUT, f"CARGO_TARGET_DIR={LANE} cargo m"),
    ("deeper string replaces a shallower one", "allow",
     {CFG: f'[alias]\nm = "{ALIAS_OUT}"\n',
      "proj/.cargo/config.toml": '[alias]\nm = "fmt --all"\n'},
     "proj", None, "cargo m"),
    ("string and array in two files refuse", "deny",
     {CFG: '[alias]\nm = "fmt"\n', "proj/.cargo/config.toml": '[alias]\nm = ["fmt"]\n'},
     "proj", None, "cargo m"),
]


def main():
    failures = []
    for command in DENIED:
        verdict, _ = decide(command)
        if verdict != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in ALLOWED:
        verdict, why = decide(command)
        if verdict != "allow":
            failures.append(f"should ALLOW: {command!r} -> {why}")

    for command in CONFIG_CARRIED:
        for cwd in (COVERED, COVERED_DEEP):
            verdict, why = decide(command, cwd=cwd)
            if verdict != "allow":
                failures.append(f"should ALLOW from covered {cwd}: {command!r} -> {why}")

    # COVERAGE IS NOT A LAUNDRY. An override that escapes is refused wherever it is written.
    for command in (f'eval "CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build"',
                    f"cargo build --target-dir {OUTSIDE}/tgt",
                    "eval \"$BUILD_COMMAND\"",
                    # Moving the cwd leaves the config that covers this one behind.
                    "cd /tmp && cargo build",
                    "(cd /tmp; cargo build)",
                    "env -C /tmp cargo build",
                    "cargo -C /tmp build",
                    # Assigning CARGO_HOME moves the shallowest config cargo reads.
                    f"CARGO_HOME={OUTSIDE} cargo build",
                    f"CARGO_HOME={OUTSIDE} CARGO_TARGET_DIR={LANE} cargo build",
                    # An array alias hides a nested `--config <file>` from the raw-string scan.
                    "cargo --config 'alias.b=[\"build\",\"--config\",\"/tmp/x.toml\"]' b"):
        verdict, _ = decide(command, cwd=COVERED)
        if verdict != "deny":
            failures.append(f"should DENY from a covered cwd: {command!r}")
    if decide("cargo build", cwd=COVERED,
              env={"CARGO_TARGET_DIR": f"{OUTSIDE}/tgt"})[0] != "deny":
        failures.append("should DENY: a covered cwd must not launder an exported escaping var")
    if decide("cargo build", cwd=COVERED, env={"CARGO_TARGET_DIR": LANE})[0] != "allow":
        failures.append("should ALLOW: a covered cwd with an in-root exported var")

    # REMOVING THE VARIABLE THE GUARD CREDITS. With it exported in-root, each of these would let
    # cargo fall back to `<workspace>/target`.
    exported = {"CARGO_TARGET_DIR": LANE}
    if decide("cargo build", env=exported)[0] != "allow":
        failures.append("should ALLOW: exported CARGO_TARGET_DIR inside the root")
    for command in ("env -u CARGO_TARGET_DIR cargo build",
                    "env --unset=CARGO_TARGET_DIR cargo build",
                    "unset CARGO_TARGET_DIR; cargo build",
                    "unset CARGO_TARGET_DIR && cargo build",
                    "export -n CARGO_TARGET_DIR; cargo build",
                    "env -i PATH=$PATH cargo build",
                    "env - cargo build",
                    "env --ignore-environment cargo build",
                    f"env -i CARGO_TARGET_DIR={LANE} cargo build",
                    "unset CARGO_HOME; cargo build"):
        verdict, _ = decide(command, env=exported)
        if verdict != "deny":
            failures.append(f"should DENY with an exported in-root var: {command!r}")
    if decide("cargo build", env={"CARGO_TARGET_DIR": f"{OUTSIDE}/tgt"})[0] != "deny":
        failures.append("should DENY: exported CARGO_TARGET_DIR outside the root")

    # An override and a covering config are both read: the config's build-dir still binds.
    leaky = tree({CFG: f'[build]\nbuild-dir = "{OUT_ROOT}"\n'})
    if decide(f"CARGO_TARGET_DIR={LANE} cargo build", cwd=leaky)[0] != "deny":
        failures.append("should DENY: a config build-dir outside the root under a target override")

    verdict, why = decide("cargo build", cwd=ESCAPING)
    if verdict != "deny":
        failures.append("should DENY: a config whose target-dir escapes the root is not coverage")
    elif BOX not in why:
        failures.append(f"escaping-config denial must name the declared root: {why}")

    for env, label in (({reap.SCRATCH_VAR: ""}, "undeclared root"),
                       ({reap.SCRATCH_VAR: OUTSIDE}, "root with no marker")):
        verdict, why = decide(f"CARGO_TARGET_DIR={LANE} cargo build", env=env)
        if verdict != "deny":
            failures.append(f"should DENY: {label}")
        elif reap.SCRATCH_VAR not in why:
            failures.append(f"denial for {label} must name {reap.SCRATCH_VAR}: {why}")

    verdict, why = decide(f"CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build")
    if BOX not in why:
        failures.append(f"denial must name the declared root: {why}")

    if decide(f"CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build", tool="Read")[0] != "allow":
        failures.append("should ALLOW: non-Bash tool")

    for label, want, files in INCLUDE_CASES:
        verdict, why = decide("cargo build", cwd=tree(files))
        if verdict != want:
            failures.append(f"include: {label}: want {want}, got {verdict} {why}")
        elif label == "include cycle denies" and "includes itself" not in why:
            failures.append(f"include cycle must be named, not crash into a refusal: {why}")

    for label, want, files, sub in CONFIG_CASES:
        top = tree(files)
        cwd = os.path.join(top, sub)
        os.makedirs(cwd, exist_ok=True)
        verdict, why = decide("cargo build", cwd=cwd)
        if verdict != want:
            failures.append(f"config: {label}: want {want}, got {verdict} {why}")

    for label, want, files, command in ALIAS_CASES:
        verdict, why = decide(command, cwd=tree(files))
        if verdict != want:
            failures.append(f"alias: {label}: want {want}, got {verdict} {why}")

    for label, want, files, sub, home_body, command in MERGE_CASES:
        env = {"CARGO_HOME": tree({"config.toml": home_body})} if home_body else None
        verdict, why = decide(command, env=env, cwd=os.path.join(tree(files), sub))
        if verdict != want:
            failures.append(f"alias merge: {label}: want {want}, got {verdict} {why}")

    # An alias exported in the environment, and `arch` removing the variable the guard credits.
    # Exported, so no flag on the command can be what denies.
    escaping_alias = f"build --target-dir {OUT_ROOT}"
    for command, alias_var in (("cargo b", "CARGO_ALIAS_B"),
                               ("cargo foo-bar", "CARGO_ALIAS_FOO_BAR"),
                               ("cargo +stable fmt", "CARGO_ALIAS_FMT"),
                               ("cargo -q fmt", "CARGO_ALIAS_FMT"),
                               ("cargo -C /tmp fmt", "CARGO_ALIAS_FMT")):
        if decide(command, env={"CARGO_TARGET_DIR": LANE, alias_var: escaping_alias})[0] != "deny":
            failures.append(f"should DENY: exported {alias_var} escapes the root: {command!r}")
    for command in ("arch -c cargo build", "arch -d CARGO_TARGET_DIR cargo build"):
        if decide(command, env={"CARGO_TARGET_DIR": LANE})[0] != "deny":
            failures.append(f"should DENY with an exported in-root var: {command!r}")

    # A RELATIVE target-dir IN AN INCLUDED FILE resolves against the parent of THAT file's directory
    # (measured, cargo 1.98 `cargo metadata`).
    proj = os.path.join(BOX, "proj-rel")
    for rel, body in ((CFG, 'include = ["sub/x.toml"]\n'),
                      (".cargo/sub/x.toml", '[build]\ntarget-dir = "../../x"\n')):
        os.makedirs(os.path.dirname(os.path.join(proj, rel)), exist_ok=True)
        with open(os.path.join(proj, rel), "w", encoding="utf-8") as fh:
            fh.write(body)
    verdict, why = decide("cargo build", cwd=proj)
    if verdict != "allow":
        failures.append(f"include: relative target-dir must resolve from its own file: {why}")

    # CARGO_HOME from the environment is the shallowest config read.
    home = tree({"config.toml": target(OUT_ROOT)})
    if decide("cargo build", cwd=COVERED, env={"CARGO_HOME": home})[0] != "allow":
        failures.append("should ALLOW: a deeper covering config beats CARGO_HOME's")
    if decide("cargo build", env={"CARGO_HOME": home})[0] != "deny":
        failures.append("should DENY: CARGO_HOME's config escapes the root")
    home_in = tree({"config.toml": target(IN_ROOT)})
    if decide("cargo build", env={"CARGO_HOME": home_in})[0] != "allow":
        failures.append("should ALLOW: CARGO_HOME's config covers an otherwise uncovered cwd")

    sibling = BOX.rstrip("/") + "-evil"
    os.makedirs(sibling, exist_ok=True)
    atexit.register(shutil.rmtree, sibling, True)
    verdict, why = decide(f"CARGO_TARGET_DIR={sibling}/tgt cargo build")
    if verdict != "deny":
        failures.append(f"should DENY: a sibling of the root is outside it ({sibling}/tgt)")

    for line in failures:
        print(line)
    print(f"cargo_target_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
