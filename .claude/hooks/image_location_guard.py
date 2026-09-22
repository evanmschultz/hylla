#!/usr/bin/env python3
"""Deny a `git commit` that introduces an image outside the places images belong.

WHY: development screenshots reach history and stay there. An image is committed
in seconds and is permanent, and nothing downstream ever asks what it was for.
The prior control was a single `.gitignore` line, `/hylla-*.png` — root-anchored
and name-specific, so it listed the spellings someone had already seen and
matched none of the captures that actually landed. A list of bad names can only
ever be one entry behind.

So the predicate is inverted. A small, stable set of locations is allowed and
the open-ended rest is refused, which needs no foresight about what the next
capture will be called.

THE UNDECIDABLE CASE DENIES. An image in a documentation location that no
committed document names is not readable from its bytes: it may be evidence for
a live claim or a leftover capture, and only a citation can tell them apart. The
refusal names the citation as what would decide it. An unreadable git index
denies for the same reason — knowing nothing is not knowing it is clean.

LIMITS, as the holes that have been LOOKED FOR rather than a proof there are no
others:
  - It reads a command string, so a shell alias or function wrapping `git` is
    invisible to it, exactly as `subagent_gate.py` and `commit_fmt_guard.py` are.
    This is a convenience at the point of the write, never a capability boundary.
  - It gates ADDED paths only. An image already tracked in a refused location
    stays committable, because blocking every future commit that touches it
    would be a hard-stop with no way to clear it. Those are removed by hand.
  - Extension-keyed: a capture committed as `shot.bin` passes. Sniffing magic
    bytes would close that and has not been built.
  - `git commit -a` stages modifications, not new files, so it cannot introduce
    an image; an untracked image reaches a commit only through `git add`, which
    this sees as a staged addition.
  - A reference is a basename appearing in a committed text file. A document
    that names an image and is itself dead still counts as a citation.
"""

from __future__ import annotations

import enum
import json
import os
import subprocess
import sys
from pathlib import Path, PurePosixPath

sys.path.insert(0, str(Path(__file__).parent))

# Reused rather than re-derived: this lexer survived an adversarial review that
# refuted an earlier version of it, and a second copy would not inherit that.
from commit_fmt_guard import _commit_repo, _is_commit  # noqa: E402


class Verdict(enum.Enum):
    ALLOW = 0
    DENY = 2


ALLOW = Verdict.ALLOW
DENY = Verdict.DENY

IMAGE_SUFFIXES = frozenset(
    {".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ico", ".icns", ".bmp", ".avif", ".tiff"}
)

# Locations a platform toolchain loads by convention. Allowed on location alone
# because no document will ever name an Android mipmap or an iOS appiconset
# member, so a citation rule would refuse every shipped icon.
APP_ASSET_PREFIXES = (
    "app/src-tauri/icons/",
    "mobile/src-tauri/icons/",
    "app/src-tauri/gen/",
    "mobile/src-tauri/gen/",
    "app/public/",
    "app/assets/",
    "mobile/assets/",
)

# A path segment that marks a documentation or evidence location. Images here
# are allowed only WITH a citation.
DOC_SEGMENT = "docs"


def _normalize(path: str) -> str | None:
    """Repo-relative POSIX path, or None when it escapes the repository.

    `..` is resolved before any prefix test, so a traversal cannot spell its way
    into an allowed prefix.
    """
    cleaned = os.path.normpath(path).replace(os.sep, "/")
    if cleaned.startswith("../") or cleaned == ".." or cleaned.startswith("/"):
        return None
    return cleaned


def classify(path: str, referenced: bool) -> tuple[Verdict, str]:
    """Verdict for one path, given whether a committed document names it."""
    normalized = _normalize(path)
    if normalized is None:
        return DENY, "path escapes the repository"

    posix = PurePosixPath(normalized)
    if posix.suffix.lower() not in IMAGE_SUFFIXES:
        return ALLOW, "not an image"

    if normalized.startswith(APP_ASSET_PREFIXES):
        return ALLOW, "shipped application asset"

    if DOC_SEGMENT in posix.parent.parts:
        if referenced:
            return ALLOW, "documentation image, cited by a committed file"
        return DENY, "in a docs location but no committed file names it"

    return DENY, "not an application asset location and not a docs location"


def staged_images(repo: str) -> list[str]:
    """Image paths this commit would ADD.

    Raises rather than returning empty when the index cannot be read: an
    unreadable index is the undecidable environment, and an empty list would be
    indistinguishable from a clean one.
    """
    try:
        result = subprocess.run(
            ["git", "diff", "--cached", "--name-only", "--diff-filter=A", "-z"],
            cwd=repo,
            capture_output=True,
            text=True,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        raise RuntimeError(f"could not read the staged file list: {exc}") from exc
    if result.returncode != 0:
        raise RuntimeError(
            f"could not read the staged file list: {(result.stderr or '').strip()[:200]}"
        )
    return [
        p
        for p in result.stdout.split("\0")
        if p and PurePosixPath(p).suffix.lower() in IMAGE_SUFFIXES
    ]


def is_referenced(repo: str, path: str) -> bool:
    """Does a committed text file name this image's basename?

    Searched over the INDEX, which is the content the commit will carry, so an
    image and the document citing it can land together. `-I` skips binary files,
    so an image named only by another image does not count as cited.
    """
    basename = PurePosixPath(path).name
    try:
        result = subprocess.run(
            ["git", "grep", "--cached", "-I", "-l", "-F", "--", basename],
            cwd=repo,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        raise RuntimeError(f"could not search for references to {basename}: {exc}") from exc
    if result.returncode not in (0, 1):
        raise RuntimeError(
            f"could not search for references to {basename}: "
            f"{(result.stderr or '').strip()[:200]}"
        )
    return any(line.strip() for line in result.stdout.splitlines())


def _refusal(refused: list[tuple[str, str]]) -> str:
    lines = ["DENIED: this commit adds images that do not belong in the repository.", ""]
    for path, reason in refused:
        lines.append(f"  {path}")
        lines.append(f"    {reason}")
    lines += [
        "",
        "Where an image may live:",
        "  A shipped icon or app asset -> app/ or mobile/ src-tauri icons, public, assets.",
        "  A documentation image -> a docs/ folder, AND a committed file that names it.",
        "",
        "If it is a development screenshot: delete it. Do not commit it.",
        "",
        "If it genuinely belongs:",
        "  Move it into a docs/ folder.",
        "  Add a line in a committed .md that names the file.",
        "  Stage both, then commit again.",
    ]
    return "\n".join(lines)


def main() -> int:
    try:
        payload = json.load(sys.stdin)
    except (json.JSONDecodeError, ValueError):
        # No payload is no evidence of a commit at all, so there is nothing to
        # refuse; the hook was not asked about anything.
        return ALLOW.value

    if (payload.get("tool_name") or payload.get("tool")) != "Bash":
        return ALLOW.value

    command = (payload.get("tool_input") or {}).get("command") or ""
    if not isinstance(command, str) or not _is_commit(command):
        return ALLOW.value

    repo = _commit_repo(command) or payload.get("cwd") \
        or os.environ.get("CLAUDE_PROJECT_DIR") or "."

    try:
        candidates = staged_images(repo)
        refused = [
            (path, reason)
            for path in candidates
            for verdict, reason in [classify(path, is_referenced(repo, path))]
            if verdict is DENY
        ]
    except RuntimeError as exc:
        print(
            "DENIED: cannot tell what this commit adds, so it is refused.\n"
            f"  {exc}\n"
            "\n"
            "Run `git status` in the repository this commit targets, then commit again.",
            file=sys.stderr,
        )
        return DENY.value

    if not refused:
        return ALLOW.value

    print(_refusal(refused), file=sys.stderr)
    return DENY.value


if __name__ == "__main__":
    sys.exit(main())
