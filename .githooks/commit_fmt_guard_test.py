#!/usr/bin/env python3
"""The commit fmt check, driven through the real `.githooks/pre-commit` by real `git commit`s.

Each case is a throwaway repository whose `core.hooksPath` is this directory, so git itself runs
the hook the way it runs it for every commit here. The two failure directions cost differently and
the labels say which is which: a FALSE REFUSAL blocks the only actor permitted to commit, a FALSE
ALLOW lets unformatted bytes into history.

    python3 -B .githooks/commit_fmt_guard_test.py

The biome arm needs the pinned biome: `app/node_modules/.bin/biome` beside this checkout, or the
binary named by COMMIT_FMT_TEST_BIOME. Without one it is a named SKIPPED TIER, never a pass.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent

# The real pinned biome and the real app config, so the arm is proven against
# the formatter and the declaration a commit actually faces.
BIOME = Path(os.environ.get("COMMIT_FMT_TEST_BIOME")
             or REPO / "app" / "node_modules" / ".bin" / "biome")
APP_CONFIG = REPO / "app" / "biome.json"

UNFORMATTED = "const a = {b:1,c:2}\nexport default a\n"
FORMATTED = "const a = { b: 1, c: 2 };\nexport default a;\n"
UNPARSEABLE = "const = ;\n"

CARGO_TOML = '[package]\nname = "scratch"\nversion = "0.0.0"\nedition = "2024"\n\n[workspace]\n'
RUST_UNFORMATTED = "pub fn f( )->u8{1}\n"
RUST_FORMATTED = "pub fn f() -> u8 {\n    1\n}\n"

# A hook inherits git's own GIT_* variables; a scratch repository must not.
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def _git(repo: Path, *args: str) -> None:
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, env=ENV)


def _config_with_includes(includes: list[str]) -> str:
    """The real app config with only its `files.includes` replaced."""
    config = json.loads(APP_CONFIG.read_text(encoding="utf-8"))
    config["files"]["includes"] = includes
    return json.dumps(config)


def _scratch_repo(base: dict[str, str], branch: str = "work") -> Path:
    """A throwaway repo with `base` committed on main, then `branch` checked out and this
    directory's hooks switched on. The base is committed before the hooks, so it is never
    itself under judgement."""
    repo = Path(tempfile.mkdtemp(prefix="commit_fmt_guard_"))
    _git(repo, "init", "-q", "-b", "main")
    # The hook asks git which branch is the default; a host's global answer must not decide it.
    _git(repo, "config", "init.defaultBranch", "main")
    _git(repo, "config", "user.name", "t")
    _git(repo, "config", "user.email", "t@t.invalid")
    for rel, text in base.items():
        path = repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    (repo / "seed.txt").write_text("seed\n", encoding="utf-8")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", "base")
    if branch != "main":
        _git(repo, "checkout", "-q", "-b", branch)
    _git(repo, "config", "core.hooksPath", str(HERE))
    return repo


def _app_repo(config: str | None) -> Path:
    """Shaped like this repository: app/ with the real config and the real biome."""
    repo = _scratch_repo({
        # The real config sets `vcs.useIgnoreFile`, which refuses to run without one here.
        "app/.gitignore": "node_modules/\n",
        "app/biome.json": config if config is not None
        else APP_CONFIG.read_text(encoding="utf-8"),
    })
    (repo / "app" / "node_modules" / ".bin").mkdir(parents=True)
    (repo / "app" / "node_modules" / ".bin" / "biome").symlink_to(BIOME.resolve())
    return repo


def _write(repo: Path, files: dict[str, str], staged: bool) -> None:
    for rel, text in files.items():
        path = repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    if staged:
        _git(repo, "add", "-A")


def _commit(repo: Path, command: str) -> tuple[int, str]:
    """`command` run by a shell in the repo, exactly as typed. A commit needs something to
    commit, so a marker file is always staged; it is plain text and judged by nothing."""
    marker = repo / "marker.txt"
    marker.write_text(marker.read_text(encoding="utf-8") + "x\n" if marker.exists() else "x\n",
                      encoding="utf-8")
    _git(repo, "add", "marker.txt")
    r = subprocess.run(["/bin/sh", "-c", command], cwd=repo, capture_output=True, text=True,
                       env=ENV, timeout=300)
    return r.returncode, r.stderr


def _report(failures: list[str], ok: bool, label: str, code: int, err: str) -> None:
    print(f"{'ok  ' if ok else 'FAIL'}  {label}")
    if not ok:
        failures.append(f"{label}: exit={code} stderr={err.strip()[:400]!r}")


# (label, files, staged, config, refused?, text the stderr must carry,
#  text the stderr must NOT carry)
BIOME_CASES = [
    ("a staged unformatted app TS file is REFUSED and named",
     {"app/src/bad.ts": UNFORMATTED}, True, None, True, "app/src/bad.ts", None),
    ("a staged formatted app TS file is allowed",
     {"app/src/good.ts": FORMATTED}, True, None, False, "", None),
    # Both formatters read working-tree bytes, so the changed set is the working tree's.
    ("an unstaged unformatted app TS file is REFUSED too",
     {"app/src/bad.ts": UNFORMATTED}, False, None, True, "app/src/bad.ts", None),
    ("only the dirty file is named, not its clean neighbour",
     {"app/src/bad.ts": UNFORMATTED, "app/src/good.ts": FORMATTED}, True, None, True,
     "biome-dirty (changed files):\n  app/src/bad.ts\n", None),
    # Allow-on-unknown: no parsed format diff means no refusal, and says why.
    ("a file biome cannot parse is allowed with the reason shown",
     {"app/src/broken.ts": UNPARSEABLE}, True, None, False,
     "could not determine biome format state", None),
    ("a directory with no biome config is named as unchecked, not judged",
     {"mobile/scripts/x.ts": UNFORMATTED}, True, None, False,
     "mobile/ declares no biome config", None),
    ("a TS file outside the config's includes is not judged",
     {"app/scripts/x.ts": UNFORMATTED}, True, None, False, "",
     "could not determine biome"),
    # THE CONFIG DECIDES, as it does for CI's `biome format .`: a non-TS file the
    # includes admit is judged. A suffix list in the check would pass this file
    # while CI fails it.
    ("a JS file the config includes is judged, like `biome format .` judges it",
     {"app/src/bad.js": UNFORMATTED}, True,
     "js-included", True, "app/src/bad.js", None),
    # A file type biome does not format, under an includes that admits it, is
    # skipped rather than reported as a failure to determine.
    ("an unformattable type the includes admit is skipped, not a failure",
     {"app/src/notes.txt": "x\n"}, True,
     "all-included", False, "", "could not determine biome"),
]

CONFIGS = {
    "js-included": lambda: _config_with_includes(["src/**/*.js"]),
    "all-included": lambda: _config_with_includes(["src/**"]),
}


def biome_arm(failures: list[str]) -> tuple[int, str | None]:
    if not BIOME.exists() or not APP_CONFIG.exists():
        return 0, f"{BIOME} or {APP_CONFIG} absent; run `pnpm install` in app/"
    for label, files, staged, config, refused, want_text, not_text in BIOME_CASES:
        repo = _app_repo(CONFIGS[config]() if config else None)
        try:
            _write(repo, files, staged)
            code, err = _commit(repo, "git commit -q -m x")
        finally:
            shutil.rmtree(repo, ignore_errors=True)
        ok = ((code != 0) == refused and want_text in err
              and (not_text is None or not_text not in err))
        _report(failures, ok, f"BIOME: {label}", code, err)
    return len(BIOME_CASES), None


def _rustfmt_runs() -> bool:
    """A `cargo fmt` that prints no rustfmt version exits 0 without formatting anything (a
    shadowing Homebrew cargo), so every Rust case below would pass for the wrong reason."""
    try:
        r = subprocess.run(["cargo", "fmt", "--version"], capture_output=True, text=True,
                           env=ENV, timeout=60)
    except OSError:
        return False
    return r.stdout.startswith("rustfmt ")


def _rust_repo() -> Path:
    return _scratch_repo({"Cargo.toml": CARGO_TOML, "src/lib.rs": RUST_FORMATTED})


# Spellings of a commit, each run as typed by a shell. A check that read the command text missed
# some of these; git runs the hook for every one of them.
SPELLINGS = [
    "git commit -q -m x",
    "git -C \"$PWD\" commit -q -m x",
    "git -c core.quotepath=off commit -q -m x",
    "env GIT_AUTHOR_NAME=y git commit -q -m x",
    "G=git; $G commit -q -m x",
    "echo x | xargs git commit -q -m",
    "(git commit -q -m x)",
    "command git commit -q -m x",
    "git commit -q -m 'subject\n\nbody'",
    "git commit -q -F - <<'EOF'\nsubject\n\nit's the body\nEOF",
    "git status --short >/dev/null; git commit -q -m x",
    "/usr/bin/env git commit -q -m x",
]


def rust_arm(failures: list[str]) -> tuple[int, str | None]:
    if not _rustfmt_runs():
        return 0, "`cargo fmt --version` prints no rustfmt version on this PATH"
    total = 0

    repo = _rust_repo()
    try:
        _write(repo, {"src/lib.rs": RUST_UNFORMATTED}, staged=True)
        for command in SPELLINGS:
            code, err = _commit(repo, command)
            total += 1
            _report(failures, code != 0 and "src/lib.rs" in err and "rustfmt-dirty" in err,
                    f"RUST: refused, spelled {command!r}", code, err)
        # The control: git's own escape skips the hook, so the refusals above were the hook's.
        code, err = _commit(repo, "git commit -q --no-verify -m x")
        total += 1
        _report(failures, code == 0, "RUST: `--no-verify` skips the hook (control)", code, err)
    finally:
        shutil.rmtree(repo, ignore_errors=True)

    repo = _rust_repo()
    try:
        code, err = _commit(repo, "git commit -q -m x")
        total += 1
        _report(failures, code == 0 and "DENIED" not in err,
                "RUST: a formatted tree commits", code, err)
    finally:
        shutil.rmtree(repo, ignore_errors=True)
    return total, None


def default_branch(failures: list[str]) -> int:
    """The default-branch refusal fires before either check, and only off a merge."""
    repo = _scratch_repo({}, branch="main")
    try:
        code, err = _commit(repo, "git commit -q -m x")
        _report(failures, code != 0 and "direct commit on main" in err,
                "MAIN: a direct commit on the default branch is refused", code, err)
    finally:
        shutil.rmtree(repo, ignore_errors=True)
    return 1


def main() -> int:
    failures: list[str] = []
    skipped: list[str] = []
    total = default_branch(failures)
    for name, arm in (("rust arm", rust_arm), ("biome arm", biome_arm)):
        count, skip = arm(failures)
        total += count
        if skip:
            skipped.append(f"{name} — {skip}")
    for line in skipped:
        # A skipped tier is named, never folded into a pass.
        print(f"SKIPPED TIER: {line}")
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{total}")
        return 1
    print(f"PASS {total}/{total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
