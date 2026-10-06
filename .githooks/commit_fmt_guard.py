#!/usr/bin/env python3
"""Refuse a commit while the tree is rustfmt-dirty or a changed frontend file is biome-dirty.

Run by `.githooks/pre-commit`, from the top of the worktree being committed to.

WHY: the gate's fmt step runs once, at the end, on the accumulated tree. A builder's output lands
fmt-dirty, it is committed, and the miss surfaces hours later attributed to whichever commit happens
to be under review. Binding the check to the commit puts the failure next to its cause.

WHY a git hook: git runs it for every commit, however the command is spelled and whoever runs it,
`land.py` included. `git commit --no-verify` is git's own escape and skips it.

TWO ARMS. Rust: `cargo fmt --all -- --check` over the whole tree. Frontend: the same check CI's
`frontend-static` runs — `biome format`, run from the directory that declares the biome config,
with that directory's own pinned binary — over every changed (staged, unstaged or untracked) file
rather than `.`. Every changed file is handed over, whatever its suffix: biome intersects the paths
with the config's `files.includes` and skips types it does not format, so this judges exactly the
files `biome format .` would judge, and cannot pass a file CI would fail. Both formatters read
working-tree bytes, so the changed set is the working tree's, like the Rust arm's. A directory with
no biome config declares no format to check against, so its files are named as unchecked, never
judged against biome's defaults.

REFUSES only on PARSED diffs — rustfmt's `Diff in`, biome's `<path> format` diagnostic. Every other
outcome — no manifest, absent rustfmt component, no biome binary, a file biome cannot parse, a
broken toolchain — ALLOWS and prints the real error. A refusal on an unrecognised failure would
block every commit and name a cause that is not the real one.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path

ERROR_LOG = Path(__file__).with_name("commit_fmt_guard_errors.log")
# git aborts the commit on any nonzero exit.
ALLOW, REFUSE = 0, 1


def _log(message: str) -> None:
    try:
        with ERROR_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"{message}\n")
    except OSError:
        pass


def _rustfmt_diffs(stdout: str) -> list[str]:
    return sorted({
        line.split("Diff in ", 1)[1].rsplit(":", 1)[0]
        for line in stdout.splitlines()
        if line.startswith("Diff in ")
    })


def _unknown(what: str, where: str, detail: list[str]) -> None:
    """Surface a non-dirt failure: the commit goes through and the reader sees why."""
    _log(f"{what} failed in {where} for a non-dirt reason: {detail[:2]}")
    print(
        f"commit-fmt-guard: could not determine {what} state in {where}; allowing the commit.\n"
        + "\n".join(f"  {line}" for line in detail[:3]),
        file=sys.stderr,
    )


def _rust_dirt(project: str) -> list[str]:
    try:
        result = subprocess.run(
            ["cargo", "fmt", "--all", "--", "--check"],
            cwd=project,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("rustfmt", project, [str(exc)])
        return []
    if result.returncode == 0:
        return []
    diffs = _rustfmt_diffs(result.stdout)
    if not diffs:
        # Nonzero WITHOUT parsed diffs is not dirt: no manifest, a missing rustfmt component, a
        # broken toolchain.
        _unknown("rustfmt", project, (result.stderr or result.stdout).strip().splitlines())
    return diffs


# The directories a biome config may govern. A config is what makes a
# directory's format a declaration; this list only says where to look for one.
FORMAT_ROOTS = ("app", "mobile")
BIOME_CONFIGS = ("biome.json", "biome.jsonc")
# biome's default reporter heads each formatter diagnostic `<path> format ━━━`;
# its run summary is headed `format ━━━` with no path, which this cannot match.
_BIOME_DIFF = re.compile(r"^(?P<p>\S.*?) format ━")
# A file biome cannot parse ALSO gets a `<path> format` header ("formatting
# aborted"), headed first by `<path>:<line>:<col> parse`. That is not dirt a
# `--write` can fix, so it is reported as unknown rather than refused.
_BIOME_PARSE = re.compile(r"^(?P<p>\S.*?):\d+:\d+ parse ━")


def _biome_diffs(output: str) -> tuple[list[str], list[str]]:
    """(format-dirty paths, unparseable paths) from biome's diagnostics."""
    lines = output.splitlines()
    unparseable = {m.group("p") for m in map(_BIOME_PARSE.match, lines) if m}
    dirty = {m.group("p") for m in map(_BIOME_DIFF.match, lines) if m} - unparseable
    return sorted(dirty), sorted(unparseable)


def _changed_paths(top: str) -> list[str] | None:
    """Every path git reports changed, staged or not, untracked included."""
    try:
        out = subprocess.run(
            ["git", "-C", top, "status", "--porcelain=v1", "-z", "--untracked-files=all"],
            capture_output=True,
            text=True,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("biome format", top, [str(exc)])
        return None
    if out.returncode:
        _unknown("biome format", top, out.stderr.strip().splitlines())
        return None
    paths, fields = [], out.stdout.split("\0")
    i = 0
    while i < len(fields):
        entry = fields[i]
        i += 1
        if len(entry) < 4:
            continue
        paths.append(entry[3:])
        if entry[0] in "RC":
            i += 1  # a rename or copy carries its source as the next field
    return paths


def _biome_dirt(top: str) -> list[str]:
    changed = _changed_paths(top)
    if not changed:
        return []
    dirt: list[str] = []
    for root in FORMAT_ROOTS:
        base = Path(top) / root
        # A deleted path is changed but has no bytes to format.
        files = [
            p[len(root) + 1:] for p in changed
            if p.startswith(root + "/") and (Path(top) / p).is_file()
        ]
        if not files:
            continue
        if not any((base / c).is_file() for c in BIOME_CONFIGS):
            print(
                f"commit-fmt-guard: {len(files)} changed file(s) under {root}/ not "
                f"format-checked: {root}/ declares no biome config.",
                file=sys.stderr,
            )
            continue
        biome = base / "node_modules" / ".bin" / "biome"
        try:
            result = subprocess.run(
                # `--files-ignore-unknown` skips what biome does not format, and
                # `--no-errors-on-unmatched` accepts a list the config's includes
                # empty entirely: both are what `.` does implicitly.
                [str(biome), "format", "--files-ignore-unknown=true",
                 "--no-errors-on-unmatched", *files],
                cwd=base,
                capture_output=True,
                text=True,
                timeout=120,
            )
        except (OSError, subprocess.SubprocessError) as exc:
            _unknown("biome format", str(base), [str(exc)])
            continue
        if result.returncode == 0:
            continue
        # biome prints the run summary to stdout and each diagnostic to stderr,
        # so a stdout-only parse finds no diff and the arm never refuses.
        diffs, unparseable = _biome_diffs(result.stdout + "\n" + result.stderr)
        if unparseable:
            _unknown("biome format", str(base),
                     [f"cannot parse {root}/{p}" for p in unparseable])
        elif not diffs:
            # A config error, an unusable binary.
            _unknown("biome format", str(base),
                     (result.stderr or result.stdout).strip().splitlines())
        dirt += [f"{root}/{d}" for d in diffs]
    return dirt


def _top() -> str:
    """The worktree being committed to. git runs the hook from its top; asking git names it even
    when a caller runs this from a subdirectory."""
    try:
        top = subprocess.run(
            ["git", "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            timeout=60,
        ).stdout.strip()
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("the worktree", os.getcwd(), [str(exc)])
        top = ""
    return top or os.getcwd()


def main() -> int:
    top = _top()
    rust, biome = _rust_dirt(top), _biome_dirt(top)
    if not rust and not biome:
        return ALLOW

    lines = ["DENIED: this commit would carry unformatted bytes into history."]
    if rust:
        lines += ["rustfmt-dirty:"] + [f"  {name}" for name in rust]
        lines.append("Run `cargo fmt --all`, re-run the affected tests.")
    if biome:
        lines += ["biome-dirty (changed files):"] + [f"  {name}" for name in biome]
        lines.append("Run `biome format --write <file>` from the file's app dir.")
    lines.append("Then commit.")
    print("\n".join(lines), file=sys.stderr)
    return REFUSE


if __name__ == "__main__":
    sys.exit(main())
