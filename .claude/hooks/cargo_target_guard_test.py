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
    # Exported by default so the target-dir cases judge only the target dir; the job cases below
    # remove it (a None value) to state their own bound.
    child["CARGO_BUILD_JOBS"] = "1"
    for name, value in (env or {}).items():
        if value is None:
            child.pop(name, None)
        else:
            child[name] = value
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
    # An info flag with anything else, or past `--`, is the subcommand's own run: it may build.
    "cargo mutants --version --in-place",
    "cargo run -- --version",
    "cargo run --release --help-me",
    f"CARGO_TARGET_DIR={OUTSIDE}/tgt cargo build",
    f"env CARGO_TARGET_DIR={OUTSIDE}/rt cargo nextest run -p hylla-model",
    f"cd /somewhere && CARGO_TARGET_DIR={OUTSIDE}/gate cargo test",
    "cargo build",
    "cargo nextest run --workspace",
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
    # env reads every word holding `=` as an assignment, name shape or not, and runs what follows.
    "env 'X%%=1' cargo build",
    # `--` ends env's options, not its assignments.
    "env -- 'X%%=1' cargo build",
    "env -- X=1 'Y%%=2' sh -c 'cargo build'",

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
    # A subcommand asked only for its version or help builds nothing.
    "cargo mutants --version",
    "cargo +stable nextest -V",
    "cargo build --help",
    "cargo-mutants --version",
    "cargo clippy -h",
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

    # A `case` subject and its patterns are matched, never run, even when a runtime value shapes
    # them: the gh poll loop, verbatim.
    "for i in $(seq 1 60); do s=$(gh run view 123 --json status,conclusion -q '...' 2>/dev/null); "
    "case \"$s\" in completed*) echo \"$s\"; exit 0;; esac; sleep 60; done",
    "case \"$x\" in a|b) echo a;; (c) echo c;; *) echo d;; esac",
    "case $x in\n  a) echo a ;;\n  *) echo b ;;\nesac",
    "case $x\nin a) echo a;; esac",
    "if true; then case $(date) in Mon*) echo m;; esac; fi",
    "case x in a) case $y in b) echo;; esac;; esac",
    "case $x in a) echo a; esac",
    "case $x in a) echo a;& b) echo b;;& *) echo c;; esac",
    "case $x in cargo) echo;; esac",

    f"arch -arm64 CARGO_TARGET_DIR={LANE} cargo build",
    f"arch -e CARGO_TARGET_DIR={LANE} -arm64 cargo build",
    "arch -arm64 cargo fmt --all",
    "arch -x86_64 rg cargo",

    # An alias that expands to a read-only command, or lands its build in the root.
    "CARGO_ALIAS_FMT='fmt --all' cargo fmt",
    f"CARGO_ALIAS_B='build --target-dir {LANE}' cargo b",
]

# THE JOB BOUND, judged with NO CARGO_BUILD_JOBS exported: every command here lands in the root, so
# the bound alone decides.
# Counts derived from this host's cores, never spelled: a two-core CI runner must judge the same.
CORES = os.cpu_count() or 1
OK, OVER = 1, CORES + 1
IN = f"CARGO_TARGET_DIR={LANE}"
JOBS_DENIED = [
    f"{IN} cargo mutants --version --in-place",
    f"{IN} cargo run -- --version",
    f"{IN} cargo build",
    f"{IN} cargo test",
    f"{IN} cargo check --workspace --all-targets",
    f"{IN} cargo clippy --all-targets -- -D warnings",
    f"{IN} cargo nextest run --workspace --no-run",
    f"{IN} cargo run -p hylla-cli",
    f"{IN} cargo doc --no-deps",
    f"{IN} cargo +stable build",
    f"{IN} cargo-nextest nextest run",
    f"{IN} cargo-clippy clippy",
    # An alias or external subcommand may build: unknown counts as compiling.
    f"{IN} cargo xtask ci",
    f"{IN} cargo llvm-cov nextest",
    f"sh -c '{IN} cargo build'",
    f"time {IN} cargo build",
    # A job flag is checked, never credited: the rule names the variable.
    f"{IN} cargo build -j {OK}",
    # No bound at all: zero, cargo's "all cores but N", every core, more than the cores.
    f"{IN} CARGO_BUILD_JOBS=0 cargo build",
    f"{IN} CARGO_BUILD_JOBS=-2 cargo build",
    f"{IN} CARGO_BUILD_JOBS=default cargo build",
    f"{IN} CARGO_BUILD_JOBS={OVER} cargo build",
    f"{IN} CARGO_BUILD_JOBS= cargo build",
    f"{IN} CARGO_BUILD_JOBS=$(sysctl -n hw.ncpu) cargo build",
    f"{IN} CARGO_BUILD_JOBS=$NOT_SET_ANYWHERE cargo build",
    # The flag outranks the variable, so an unbounded flag defeats a bounded variable.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -j {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -j{OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build --jobs {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build --jobs=-1",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo nextest run --build-jobs {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo-nextest nextest run --build-jobs={OVER}",
    # `--config build.jobs` outranks CARGO_BUILD_JOBS (measured with cargo 1.98.1: env 0 plus
    # `--config build.jobs=4` builds; env 4 plus `--config build.jobs=0` errors on the 0).
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config build.jobs={OVER} build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build --config 'build.jobs=-1'",
    # clap reads `-j` inside a short-flag cluster (measured: `-rj0` errors on the 0, `-rj4`
    # overrides CARGO_BUILD_JOBS=0).
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -rj{OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -vj {OVER}",
    # llvm-cov forwards nextest's `--build-jobs` to cargo as `--jobs` (measured: `--build-jobs 0`
    # reaches `cargo test ... --jobs 0`).
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov nextest --build-jobs {OVER}",
    # The prefix exports the bound and `env -u` removes it before cargo starts.
    f"{IN} CARGO_BUILD_JOBS={OK} env -u CARGO_BUILD_JOBS cargo build",
    # Spellings of those four this cannot read are refused, not guessed.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config 'build={{jobs={OK}}}' build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config=build.jobs={OVER} build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -j=-1",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --release -j {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov nextest --build-jobs={OVER}",
    f"CARGO_BUILD_JOBS={OK} {IN} env --unset CARGO_BUILD_JOBS cargo build",
    f"{IN} CARGO_BUILD_JOBS={OK} sh -c 'unset CARGO_BUILD_JOBS; cargo build'",
    # llvm-cov takes its own options ahead of `nextest` and still hands `--build-jobs` on
    # (measured with cargo-llvm-cov: `--release nextest --build-jobs 0` reaches `--jobs 0`).
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --no-report nextest --build-jobs {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --release nextest --build-jobs={OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov -v nextest --build-jobs 0",
    # A `-j` ahead of `nextest` is not nextest's; `nextest` after an option this cannot read may be
    # that option's value, so a `-j` after it is checked too.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov -j {OVER} nextest",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --output-dir nextest -j {OVER}",
    # `--build-jobs` is read wherever it stands, ahead of `nextest` too.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --build-jobs {OVER} nextest",
    # `--config` is read only as KEY=VALUE with a key cargo documents; anything else may be a
    # config file (cargo tries the path first), whose `build.jobs` outranks the variable.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config j=.toml build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config=j=.toml build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config no-such.key=1 build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config build.jobs.x=1 build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config build=1 build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config 'unstable.x=true' build",
    # A quoted key segment is TOML cargo reads (`"build".jobs` is build.jobs), and is not read here.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config '\"build\".jobs={OVER}' build",
    # Un-exporting the variable removes the bound as `unset` does.
    f"export CARGO_BUILD_JOBS={OK}; declare +x CARGO_BUILD_JOBS; {IN} cargo build",
    f"export CARGO_BUILD_JOBS={OK}; typeset +x CARGO_BUILD_JOBS; {IN} cargo build",
    f"export CARGO_BUILD_JOBS={OK}; typeset +rx CARGO_BUILD_JOBS; {IN} cargo build",
    f"{IN} CARGO_BUILD_JOBS={OK} sh -c 'declare +x CARGO_BUILD_JOBS; cargo build'",
]
JOBS_ALLOWED = [
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build",
    f"CARGO_BUILD_JOBS={OK} {IN} cargo nextest run --workspace --all-features --no-run",
    f"env {IN} CARGO_BUILD_JOBS={OK} cargo clippy --all-targets -- -D warnings",
    f"export CARGO_BUILD_JOBS={OK}; {IN} cargo build",
    f"J={OK}; {IN} CARGO_BUILD_JOBS=$J cargo test",
    f"{IN} CARGO_BUILD_JOBS={CORES} cargo build",
    f"{IN} CARGO_BUILD_JOBS={CORES} cargo build -j {OK}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo xtask ci",
    # nextest's `-j` is its test thread count, not the build's.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo nextest run -j {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo nextest run --build-jobs {OK}",
    # After `--` the words belong to the test binary.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo test -- -j {OVER}",
    # The four spellings that must deny, each with a real bound, still pass.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config build.jobs={OK} build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build --config 'build.jobs = {OK}'",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -rj{OK}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -vj {OK}",
    # A `j` inside a value-taking short option's value is not the job flag.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo build -pj{OVER}",
    # llvm-cov hands nextest's `-j` through as test threads (measured: `cargo llvm-cov nextest -j 3
    # -v` runs `cargo nextest run ... -j 3`).
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov nextest -j {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov nextest --jobs {OVER} --build-jobs {OK}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov -j {OK}",
    # `nextest` after one of llvm-cov's flags is still the subcommand, so its `-j` is test threads.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --release nextest -j {OVER}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov --no-report nextest --build-jobs {OK}",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo llvm-cov -j {OK} nextest --build-jobs {OK}",
    # Documented keys, in the shapes cargo's reference shows.
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config profile.dev.package.image.opt-level=3 build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config \"net.git-fetch-with-cli = true\" build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config 'target.aarch64-apple-darwin.linker=\"cc\"' build",
    f"{IN} CARGO_BUILD_JOBS={OK} cargo --config env.x=1 --config term.progress.when=never build",
    # Exporting through `declare`, or un-exporting another name, keeps the bound.
    f"declare -x CARGO_BUILD_JOBS={OK}; {IN} cargo build",
    f"declare +x OTHER; {IN} CARGO_BUILD_JOBS={OK} cargo build",
    # Other env on the line is no reason to refuse.
    f"{IN} CARGO_BUILD_JOBS={OK} CARGO_INCREMENTAL=0 RUSTC_WRAPPER=sccache cargo build",
    # Nothing here starts rustc.
    f"{IN} cargo clean",
    f"{IN} cargo clean -p hylla-model",
    f"{IN} cargo metadata --format-version 1",
    f"{IN} cargo tree -d",
    f"{IN} cargo update -p serde --precise 1.0.0",
    "cargo fmt --all -- --check",
    "cargo --version",
    "cargo-fmt --all",
    f"{IN} cargo mutants --version",
    f"{IN} cargo-mutants --version",
    f"{IN} cargo nextest --help",
    "rg -n CARGO_BUILD_JOBS .",
    'git commit -m "fix(guard): cargo build needs CARGO_BUILD_JOBS"',
]


# `cargo clean` REMOVES the whole target dir, files cargo never wrote included (measured with
# `cargo clean --dry-run`), so it may run outside the root only on a dir that is cargo's: the default
# `<dir with a Cargo.toml>/target`, a dir cargo tagged, or one not there yet.
CACHEDIR_TAG = ("Signature: 8a477f597d28d172789f06886806bc55\n"
                "# This file is a cache directory tag created by cargo.\n")
WS = tree({"Cargo.toml": "[workspace]\n", "target/debug/.keep": ""})
WS_TARGET = f"{WS}/target"
TAGGED = f"{tree({'tgt/CACHEDIR.TAG': CACHEDIR_TAG})}/tgt"
PLAIN = tree({"notes.txt": "not cargo's\n"})
CLEAN_ALLOWED = [
    # The refused command, verbatim in shape: the workspace's own default target dir.
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean -p hylla-model",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo +stable clean --release",
    f"cargo clean --target-dir {WS_TARGET}",
    f"CARGO_BUILD_TARGET_DIR={WS_TARGET} cargo clean",
    f"cd {WS} && CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean && CARGO_TARGET_DIR={LANE} cargo clean",
    # No override: cargo cleans the default `target/` of the workspace it finds.
    "cargo clean",
    "cargo clean -p hylla-model",
    "cargo clean --doc",
    # A dir cargo itself built and tagged, and one that does not exist yet.
    f"CARGO_TARGET_DIR={TAGGED} cargo clean",
    f"CARGO_TARGET_DIR={OUTSIDE}/not-there-yet cargo clean",
]
CLEAN_DENIED = [
    # A dir that is not cargo's: clean would delete every file in it.
    f"CARGO_TARGET_DIR={PLAIN} cargo clean",
    f"cargo clean --target-dir {PLAIN}",
    f"cargo clean --target-dir={PLAIN}",
    f"CARGO_TARGET_DIR={WS} cargo clean",
    # A build on the same line is judged as a build.
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean && cargo build",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean -p hylla-model && CARGO_TARGET_DIR={WS_TARGET} "
    "cargo build",
    "cargo clean -p hylla-model; cargo build",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean; cargo test",
    # Every other subcommand on a target outside the root.
    f"CARGO_TARGET_DIR={WS_TARGET} cargo build",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo test",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo check --workspace",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo run -p hylla-cli",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo doc",
    f"CARGO_TARGET_DIR={TAGGED} cargo build",
    # An alias is the command it stands for, so one spelling `clean` is not exempt.
    f"CARGO_ALIAS_C=clean CARGO_TARGET_DIR={WS_TARGET} cargo c",
    f"CARGO_ALIAS_C='clean -p x' CARGO_TARGET_DIR={WS_TARGET} cargo c",
    # `clean` as a word is not the subcommand.
    f"CARGO_TARGET_DIR={WS_TARGET} cargo build -p clean",
    f"CARGO_TARGET_DIR={WS_TARGET} cargo run -- clean",
    # A line that can rename `cargo` may not run the clean it types (measured: bash with
    # expand_aliases ran `alias foo="echo X #"` for `X=1 foo clean`, the `#` eating `clean`).
    # The checker's two lines, verbatim in shape:
    f"bash -c $'shopt -s expand_aliases\\nalias cargo=\"cargo build #\"\\n"
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash -O expand_aliases -c 'alias cargo=\"cargo build #\"\n CARGO_TARGET_DIR={WS_TARGET} "
    "cargo clean'",
    # The same with an alias whose value names no cargo, so only the renaming itself refuses.
    f"bash -O expand_aliases -c $'alias cargo=\"rm -rf /x #\"\\n"
    f"CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"alias cargo=true; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"shopt -s expand_aliases; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"bash -O expand_aliases -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"cargo() {{ :; }}; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"function cargo {{ :; }}; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"bash -c 'cargo() {{ :; }}; CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"eval true; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"eval 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"source ./env.sh; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f". ./env.sh && CARGO_TARGET_DIR={WS_TARGET} cargo clean",
    f"bash -ic 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash -lc 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash --login -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash --rcfile ./rc -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    "alias cargo=true; cargo clean",
    # Spellings the lexer's own rename detection misses; the raw-text rule takes the exemption.
    f"bash --init-file=./rc -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash --rcfile=./rc -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"env BASH_FUNC_x=1 bash -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    # bash's own exported-function spelling, which is no shell name; env still passes it on.
    f"env 'BASH_FUNC_cargo%%=() {{ :; }}' bash -c 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash -c -i 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"bash -c -l 'CARGO_TARGET_DIR={WS_TARGET} cargo clean'",
    f"f ( ) {{ :; }}; CARGO_TARGET_DIR={WS_TARGET} cargo clean",
]
# A renaming line is judged as builds, so a clean inside the root still runs.
CLEAN_ALLOWED += [
    f"alias ll='ls -l'; CARGO_TARGET_DIR={LANE} cargo clean",
    f"eval true; CARGO_TARGET_DIR={LANE} cargo clean",
]
# (label, want, files, command) with the cwd at the tree's top.
CLEAN_CONFIG_CASES = [
    ("config target-dir on a plain dir", "deny", {CFG: target(PLAIN)}, "cargo clean"),
    ("config target-dir on a workspace target", "allow", {CFG: target(WS_TARGET)}, "cargo clean"),
    ("config alias spelling clean", "deny",
     {CFG: '[alias]\nc = "clean"\n'}, f"CARGO_TARGET_DIR={WS_TARGET} cargo c"),
]


SHELL_SYNTAX_DENIED = [
    # A quoted or escaped `case` is a command name, not the reserved word, so the next line runs.
    '"case" x in\ncargo build\n"esac"',
    "'case' x in\ncargo build\n'esac'",
    '\\case x in\ncargo build\n\\esac',
    'ca"se" x in\ncargo build\nesac',
    # A body that runs the loop variable, or any runtime value, as a command.
    'while IFS= read -r p; do "$p"; done < list.txt',
    'while IFS= read -r p; do $cmd "$p"; done < list.txt',
    'while IFS= read -r p; do case "$p" in a) "$p";; esac; done < list.txt',
    'while IFS= read -r p; do case "$p" in a) rm -- "$p";; *) $p --x;; esac; done < list.txt',
    # Cargo in a body, a substitution in a subject or pattern, or after the `case` ends.
    "case x in a) cargo build;; esac",
    "case x in a) echo;; b) cargo build;; esac",
    "case x in (a|b) echo;; esac; cargo build",
    "case x in a) echo;; esac\ncargo build",
    "case $(cargo build) in a) echo;; esac",
    'case x in "$(cargo build)") echo;; esac',
    "for x in a; do cargo build; done",
    "for x in $(cargo build); do echo; done",
    # The gh poll loop's twin, whose arm runs the polled value as a command.
    "for i in $(seq 1 60); do s=$(gh run view 123 --json status,conclusion -q '...' 2>/dev/null); "
    "case \"$s\" in completed*) $s build; exit 0;; esac; sleep 60; done",
    "case \"$s\" in a) echo;; *) \"$s\" build;; esac",
    "case $x in a) echo;; esac; $x build",
    "case $x in a) echo; cargo build; esac",
    "case $x in a) echo;& b) cargo build;; esac",
    "case $x in a) case y in b) echo;; esac; cargo build;; esac",
    "case $x in a) echo;; esac cargo build",
    # A `case` this cannot read to its end is refused, never guessed past.
    "case $x in a) echo",
    "case $x foo a) cargo build;; esac",
    "case $x in a; cargo build",
    # An operator where a pattern belongs is unreadable, even when an `esac` closes it.
    "case x in a; cargo build; esac",
    # After a redirect `case` is a command word, so bash runs the lines below it as commands.
    ">/dev/null case x in\ncargo build\nesac",
    "2>&1 case x in\ncargo build\nesac",
    "</dev/null case x in\ncargo build\nesac",
    "{ >/dev/null case x in\ncargo build\nesac\n}",
    "X=1 case x in\ncargo build\nesac",
    "bash -c $'>/dev/null case x in\\ncargo build\\nesac'",
    "sh -c '2>&1 case x in\ncargo build\nesac'",
    "bash -c '</dev/null case x in\ncargo build\nesac'",
    "sh -c '{ >/dev/null case x in\ncargo build\nesac\n}'",
    # A function or an alias is the command it stands for.
    "function f { cargo build; }; f",
    "bash -O expand_aliases -c $'alias x=\"cargo build\"\\nx'",
    "bash -O expand_aliases -c $'alias cargo=\"cargo build #\"\\ncargo fmt'",
    "alias -g X='cargo build'; echo X",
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


# FLAGS THAT ARE NOT CARGO'S. cargo-deny's `--config` is its own deny.toml, and it never compiles;
# after `--`, `run`/`test`/`bench` hand the words to the built program. Each case runs from a dir
# that holds every file it names, so a file-shaped `--config` is a real file. `{F}` is that dir.
FOREIGN_FILES = {"deny-bans.toml": "[bans]\nmultiple-versions = \"deny\"\n",
                 "settings.json": "{}\n", "x.toml": target(OUT_ROOT)}
BOUND = f"{IN} CARGO_BUILD_JOBS={OK}"
FOREIGN_ALLOWED = [
    # The shape xtask's ci job runs.
    f"{BOUND} cargo deny --manifest-path Cargo.toml --config deny-bans.toml check bans",
    f"{BOUND} cargo deny --manifest-path {{F}}/Cargo.toml --config {{F}}/deny-bans.toml check bans",
    f"{BOUND} cargo deny --config={{F}}/deny-bans.toml check bans",
    f"cd {{F}} && {BOUND} cargo deny --config deny-bans.toml check bans",
    f"{BOUND} cargo-deny deny --config deny-bans.toml check bans",
    # cargo-deny never starts rustc, so it needs no job bound.
    f"{IN} cargo deny --version",
    f"{IN} cargo deny --config deny-bans.toml check bans",
    # After `--` the built program owns the words.
    f"{BOUND} cargo run -p hylla-cli -- ingest --config settings.json",
    f"{BOUND} cargo run -p hylla-cli -- ingest --config=settings.json --out-dir {OUTSIDE}/o",
    f"{BOUND} cargo test -p hylla-cli -- --config settings.json",
    f"{BOUND} cargo bench -p hylla-cli -- --target-dir {OUTSIDE}/x",
    f"sh -c '{BOUND} cargo run -p hylla-cli -- ingest --config settings.json'",
    # A flag on ANOTHER command on the line is not cargo's.
    f"echo --target-dir {OUTSIDE}/x; {BOUND} cargo build",
    # A short cluster with no value-taking letter, or one whose value is glued on, leaves `deny`
    # the subcommand.
    f"{BOUND} cargo -vq deny --config deny-bans.toml check bans",
    f"{BOUND} cargo -vZunstable-options deny --config deny-bans.toml check bans",
]
FOREIGN_DENIED = [
    # A real cargo config file, wherever cargo itself reads `--config`.
    f"{BOUND} cargo --config x.toml build",
    f"{BOUND} cargo build --config x.toml",
    f"{BOUND} cargo --config x.toml deny check bans",
    f"{BOUND} cargo run --config x.toml -p y -- ingest",
    f"{BOUND} cargo-clippy clippy --config x.toml",
    # Cargo's own location flags before `--`.
    f"{BOUND} cargo run --target-dir {OUTSIDE}/x -p y",
    f"{BOUND} cargo test --target-dir {OUTSIDE}/x -- --config settings.json",
    # After `--`, rustc / clippy-driver / rustdoc still write where they are told.
    f"{BOUND} cargo rustc -- --out-dir {OUTSIDE}/x",
    f"{BOUND} cargo clippy -- --out-dir {OUTSIDE}/x",
    f"{BOUND} cargo clippy --config build.target-dir=/tmp",
    # An unknown external keeps today's reading.
    f"{BOUND} cargo nextest run -- --config x.toml",
    # Shell word-splitting and stdin can hand cargo a flag no word on the line shows.
    f"X='--target-dir {OUTSIDE}/x'; {BOUND} cargo build $X",
    f"{BOUND} cargo build $(echo --target-dir {OUTSIDE}/x)",
    f"echo --target-dir {OUTSIDE}/x | {BOUND} xargs cargo build",
    # cargo-deny still needs its target dir in the root.
    f"CARGO_BUILD_JOBS={OK} cargo deny check bans",
    f"CARGO_TARGET_DIR={OUTSIDE}/x cargo deny check bans",
    # In a short cluster clap gives `-C`/`-Z` the rest of the word, or else the NEXT word, as the
    # value: `deny` there is a directory and the word after it is the subcommand.
    f"{BOUND} cargo -Zunstable-options -vC deny build --target-dir {OUTSIDE}/x",
    f"{BOUND} cargo -qC deny build --target-dir {OUTSIDE}/x",
    f"{BOUND} cargo -vC deny run --target-dir {OUTSIDE}/x",
    f"{BOUND} cargo +nightly -Zunstable-options -vC deny build --target-dir {OUTSIDE}/x",
    f"{BOUND} cargo -vC deny build --config {{F}}/x.toml",
    f"{BOUND} cargo -vC run rustc -- --out-dir {OUTSIDE}/x",
    f"{BOUND} cargo -vZ deny build --target-dir {OUTSIDE}/x",
    # rustc reads RUSTFLAGS as its own arguments.
    f"RUSTFLAGS='--out-dir {OUTSIDE}/x' {BOUND} cargo build",
    f"RUSTDOCFLAGS='--out-dir {OUTSIDE}/x' {BOUND} cargo doc",
    f"CARGO_ENCODED_RUSTFLAGS='--out-dir\x1f{OUTSIDE}/x' {BOUND} cargo build",
    f"CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS='--out-dir={OUTSIDE}/x' {BOUND} cargo build",
    f"RUSTFLAGS=\"--out-dir {OUTSIDE}/x $(true)\" {BOUND} cargo build",
]
# Compiles, so a job bound is owed.
FOREIGN_JOBS_DENIED = [
    f"{IN} cargo nextest run",
    f"{IN} cargo run -p hylla-cli -- ingest --config settings.json",
    f"{IN} cargo deny check bans && {IN} cargo build",
]


def mutation_target_cases(failures):
    isolated = LANE + "-mutants"
    cases = [
        ("cargo mutants refuses baseline", "deny", f"CARGO_TARGET_DIR={LANE} cargo mutants --in-place"),
        ("direct cargo-mutants refuses baseline", "deny",
         f"CARGO_TARGET_DIR={LANE} cargo-mutants mutants --in-place"),
        ("cargo mutants accepts isolated target", "allow",
         f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place"),
        ("direct cargo-mutants accepts isolated target", "allow",
         f"CARGO_TARGET_DIR={isolated} cargo-mutants mutants --in-place"),
        ("forwarded cargo argument refuses baseline", "deny",
         f"CARGO_TARGET_DIR={isolated} cargo mutants --cargo-arg=--target-dir={LANE}"),
        ("forwarded cargo argument accepts isolated target", "allow",
         f"CARGO_TARGET_DIR={isolated} cargo mutants --cargo-arg=--target-dir={isolated}"),
        ("foreign mutation target refuses", "deny",
         f"CARGO_TARGET_DIR={BOX}/bage-gate-lane-probe-mutants cargo mutants --in-place"),
        ("normal build retains baseline", "allow", f"CARGO_TARGET_DIR={LANE} cargo build"),
        ("mutants version retains baseline", "allow", f"CARGO_TARGET_DIR={LANE} cargo mutants --version"),
        ("direct mutants help retains baseline", "allow", f"CARGO_TARGET_DIR={LANE} cargo-mutants --help"),
    ]
    for label, want, command in cases:
        verdict, why = decide(command)
        if verdict != want or (want == "deny" and "mut" not in why.lower()):
            failures.append(f"mutation target: {label}: want {want}, got {verdict} {why}")
    for path, want in ((LANE, "deny"), (isolated, "allow")):
        verdict, why = decide("cargo mutants --in-place", env={"CARGO_TARGET_DIR": path})
        if verdict != want:
            failures.append(f"mutation target: exported {path}: want {want}, got {verdict} {why}")
        verdict, why = decide("cargo mutants --in-place", cwd=tree({CFG: target(path)}))
        if verdict != want:
            failures.append(f"mutation target: cargo config {path}: want {want}, got {verdict} {why}")
    # A crate whose own config pins its baseline (app/src-tauri's .hylla/cargo-tauri.toml): the
    # variable outranks the file in cargo's order, so it alone is the destination judged.
    pinned = tree({CFG: target(LANE)})
    for label, command, env, want in (
        ("variable over a pinned baseline", f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place",
         None, "allow"),
        ("build variable over a pinned baseline",
         f"CARGO_BUILD_TARGET_DIR={isolated} cargo mutants --in-place", None, "allow"),
        ("exported variable over a pinned baseline", "cargo mutants --in-place",
         {"CARGO_TARGET_DIR": isolated}, "allow"),
        ("pinned baseline with no variable", "cargo mutants --in-place", None, "deny"),
        ("baseline variable over an isolated file", f"CARGO_TARGET_DIR={LANE} cargo mutants --in-place",
         None, "deny"),
        ("foreign variable over a pinned baseline",
         f"CARGO_TARGET_DIR={BOX}/hylla-gate-lane-other-mutants cargo mutants --in-place",
         {"CARGO_TARGET_DIR": LANE}, "deny"),
    ):
        cwd = pinned if "isolated file" not in label else tree({CFG: target(isolated)})
        verdict, why = decide(command, env=env, cwd=cwd)
        if verdict != want or (want == "deny" and "mut" not in why.lower()):
            failures.append(f"mutation target: {label}: want {want}, got {verdict} {why}")
    # The variable outranks only `build.target-dir`: cargo still writes to a file's explicit
    # `build-dir` or `artifact-dir`, so a pinned one of those stays a destination. And over a pinned
    # file, the baseline variable is refused on its own judgment.
    for label, files, command in (
        *((f"variable leaves a pinned {key}", {CFG: target(LANE, key)},
           f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place")
          for key in ("build-dir", "artifact-dir")),
        ("baseline variable over a pinned baseline", {CFG: target(LANE)},
         f"CARGO_TARGET_DIR={LANE} cargo mutants --in-place"),
    ):
        verdict, why = decide(command, cwd=tree(files))
        if verdict != "deny" or "mut" not in why.lower():
            failures.append(f"mutation target: {label}: want deny, got {verdict} {why}")
    for path, want in ((LANE, "deny"), (isolated, "allow")):
        for command in (f"CARGO_BUILD_TARGET_DIR={path} cargo mutants --in-place",
                        f"cargo --config 'build.target-dir=\"{path}\"' mutants --in-place"):
            verdict, why = decide(command)
            if verdict != want:
                failures.append(f"mutation target: override {command}: want {want}, got {verdict} {why}")
    for path, want in ((LANE, "deny"), (isolated, "allow")):
        config = f'additional_cargo_args = ["--target-dir={path}"]\n'
        verdict, why = decide(f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place",
                              cwd=tree({".cargo/mutants.toml": config}))
        if verdict != want:
            failures.append(f"mutation target: mutants config {path}: want {want}, got {verdict} {why}")

    # The inherited baseline names the current job; an unrelated fixture cwd does not.
    foreign = f"{BOX}/hylla-gate-lane-other-mutants"
    for invocation in ("cargo mutants", "cargo-mutants mutants"):
        for path, want in ((isolated, "allow"), (foreign, "deny")):
            verdict, why = decide(f"CARGO_TARGET_DIR={path} {invocation} --in-place",
                                  env={"CARGO_TARGET_DIR": LANE})
            if verdict != want or (want == "deny" and "mut" not in why.lower()):
                failures.append(f"mutation target: inherited job {invocation} {path}: "
                                f"want {want}, got {verdict} {why}")

    # The absent-file control leaves net.retry=3 as an inline setting, not a target override.
    for label, files, want in (("baseline file", {"net.retry=3": target(LANE)}, "deny"),
                               ("inline setting", {}, "allow")):
        cwd = tree(files)
        for flag in ("--cargo-arg", "--cargo-test-arg"):
            command = (f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place "
                       f"{flag}=--config {flag}=net.retry=3")
            verdict, why = decide(command, cwd=cwd)
            if verdict != want:
                failures.append(f"mutation target: forwarded config {flag} {label}: "
                                f"want {want}, got {verdict} {why}")
        for key in ("additional_cargo_args", "additional_cargo_test_args"):
            config = f'{key} = ["--config", "net.retry=3"]\n'
            cwd = tree({**files, ".cargo/mutants.toml": config})
            verdict, why = decide(f"CARGO_TARGET_DIR={isolated} cargo mutants --in-place",
                                  cwd=cwd)
            if verdict != want:
                failures.append(f"mutation target: mutants forwarded config {key} {label}: "
                                f"want {want}, got {verdict} {why}")


def main():
    failures = []
    mutation_target_cases(failures)
    foreign = tree(FOREIGN_FILES)
    unbounded = {"CARGO_BUILD_JOBS": None}
    for command in FOREIGN_ALLOWED:
        command = command.replace("{F}", foreign)
        verdict, why = decide(command, env=unbounded, cwd=foreign)
        if verdict != "allow":
            failures.append(f"should ALLOW, the flag is not cargo's: {command!r} -> {why}")
    for command in FOREIGN_DENIED:
        command = command.replace("{F}", foreign)
        if decide(command, env=unbounded, cwd=foreign)[0] != "deny":
            failures.append(f"should DENY, cargo reads that flag: {command!r}")
    for command in FOREIGN_JOBS_DENIED:
        verdict, why = decide(command, env=unbounded, cwd=foreign)
        if verdict != "deny" or "CARGO_BUILD_JOBS" not in why:
            failures.append(f"should DENY without a job bound: {command!r} -> {verdict} {why}")

    for command in DENIED:
        verdict, _ = decide(command)
        if verdict != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in CLEAN_ALLOWED:
        verdict, why = decide(command)
        if verdict != "allow":
            failures.append(f"should ALLOW, clean on a dir that is cargo's: {command!r} -> {why}")
    for command in CLEAN_DENIED:
        if decide(command)[0] != "deny":
            failures.append(f"should DENY, clean is not exempt here: {command!r}")
    for label, want, files, command in CLEAN_CONFIG_CASES:
        verdict, why = decide(command, cwd=tree(files))
        if verdict != want:
            failures.append(f"clean: {label}: want {want}, got {verdict} {why}")
    for command in SHELL_SYNTAX_DENIED:
        if decide(command)[0] != "deny":
            failures.append(f"should DENY, the body runs it: {command!r}")
    # An in-root build, so only the case reader's own refusal can deny it.
    for command in (f"case x in a; CARGO_TARGET_DIR={LANE} cargo build; esac",
                    f"case x in a) echo;; b; CARGO_TARGET_DIR={LANE} cargo build;; esac"):
        verdict, why = decide(command)
        if verdict != "deny" or "a `case` statement this cannot read" not in why:
            failures.append(f"should DENY as an unreadable case: {command!r} -> {verdict} {why}")
    for command in ALLOWED:
        verdict, why = decide(command)
        if verdict != "allow":
            failures.append(f"should ALLOW: {command!r} -> {why}")

    for command in JOBS_DENIED:
        verdict, why = decide(command, env=unbounded)
        if verdict != "deny":
            failures.append(f"should DENY without a job bound: {command!r}")
        elif "CARGO_BUILD_JOBS" not in why:
            failures.append(f"job denial must name CARGO_BUILD_JOBS: {command!r} -> {why}")
    for command in JOBS_ALLOWED:
        verdict, why = decide(command, env=unbounded)
        if verdict != "allow":
            failures.append(f"should ALLOW with its own job bound: {command!r} -> {why}")
    # The environment's bound counts, and removing it on the command does not.
    lane_build = f"{IN} cargo build"
    if decide(lane_build, env={"CARGO_BUILD_JOBS": str(CORES)})[0] != "allow":
        failures.append("should ALLOW: an exported CARGO_BUILD_JOBS bounds the build")
    for value in ("0", str(OVER), "-1", "lots"):
        if decide(lane_build, env={"CARGO_BUILD_JOBS": value})[0] != "deny":
            failures.append(f"should DENY: exported CARGO_BUILD_JOBS={value} is no bound")
    for command in (f"unset CARGO_BUILD_JOBS; {lane_build}",
                    f"env -u CARGO_BUILD_JOBS {lane_build}",
                    f"env --unset=CARGO_BUILD_JOBS {lane_build}"):
        if decide(command, env={"CARGO_BUILD_JOBS": str(OK)})[0] != "deny":
            failures.append(f"should DENY: the command removes the exported bound: {command!r}")
    for command in (f"declare +x CARGO_BUILD_JOBS; {lane_build}",
                    f"typeset +x CARGO_BUILD_JOBS; {lane_build}"):
        if decide(command, env={"CARGO_BUILD_JOBS": str(OK)})[0] != "deny":
            failures.append(f"should DENY: the command un-exports the bound: {command!r}")
    # A `--config` naming an EXISTING FILE is read as that file (measured: `j=.toml` holding
    # `[build] jobs = 0` failed on the 0 under CARGO_BUILD_JOBS=4), even in KEY=VALUE shape.
    files = tree({"j=.toml": "[build]\njobs = 0\n", "net.retry=3": target(OUT_ROOT)})
    bounded = f"{IN} CARGO_BUILD_JOBS={OK}"
    for command in (f"{bounded} cargo --config j=.toml build",
                    f"{bounded} cargo --config net.retry=3 build",
                    f"{bounded} cargo --config=net.retry=3 build",
                    f"{bounded} cargo --config {files}/net.retry=3 build",
                    f"{bounded} cargo --config net.retry=3 metadata"):
        if decide(command, env=unbounded, cwd=files)[0] != "deny":
            failures.append(f"should DENY: `--config` names an existing file: {command!r}")
    # Control: the same KEY=VALUE where no such file exists.
    if decide(f"{bounded} cargo --config net.retry=3 build", env=unbounded)[0] != "allow":
        failures.append("should ALLOW: `--config net.retry=3` with no file of that name")
    # After a relocation, the dir the path resolves against is not the one this can read.
    if decide(f"cd {files} && {bounded} cargo --config net.retry=3 build", env=unbounded)[0] \
            != "deny":
        failures.append("should DENY: `--config` after a relocation may name a file there")
    # THE APP'S OWN CONFIG, byte for byte: with the per-host pin `reap.py cargo-pin` writes, a build
    # from app/src-tauri lands in the root; without it nothing is pinned and the build is refused.
    app_config = (GUARD.parents[2] / "app" / "src-tauri" / ".cargo" / "config.toml").read_text()
    for pinned in (True, False):
        files = {"app/src-tauri/.cargo/config.toml": app_config}
        if pinned:
            files[".hylla/cargo-tauri.toml"] = target(f"{BOX}/hylla-gate-tauri")
        verdict, why = decide("cargo build", cwd=os.path.join(tree(files), "app", "src-tauri"))
        if verdict != ("allow" if pinned else "deny"):
            failures.append(f"app config with pin={pinned}: got {verdict} {why}")

    # A config-carried target dir does not carry a job bound.
    if decide("cargo build", cwd=COVERED, env=unbounded)[0] != "deny":
        failures.append("should DENY: a covering config is not a job bound")
    if decide(f"CARGO_BUILD_JOBS={OK} cargo build", cwd=COVERED, env=unbounded)[0] != "allow":
        failures.append("should ALLOW: a covering config plus a job bound")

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
                    "cargo -vC /tmp build",
                    "cargo -vC/tmp build",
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
                               ("cargo -C /tmp fmt", "CARGO_ALIAS_FMT"),
                               ("cargo -vC /tmp fmt", "CARGO_ALIAS_FMT"),
                               # Global options whose VALUE must not be read as the subcommand.
                               ("cargo --color never fmt", "CARGO_ALIAS_FMT"),
                               ("cargo -Z unstable-options fmt", "CARGO_ALIAS_FMT")):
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
