#!/usr/bin/env python3
"""Falsifier for the image location check.

Locks the DISCRIMINATION of `classify`, and locks that the UNDECIDABLE case
refuses. The two failure directions cost differently and each case says which it
is: a FALSE ALLOW puts a development screenshot in history forever, a FALSE DENY
blocks a legitimate app icon or documentation image.

`ALLOW_REFERENCED` cases are only allowed BECAUSE a committed document names
them; the same paths appear in `DENY_UNREFERENCED` with the reference withdrawn,
so a check that ignores its `referenced` argument fails here rather than passing
both halves.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from image_location_guard import ALLOW, DENY, classify, staged_images  # noqa: E402

# Shipped application assets. Allowed on LOCATION alone: a platform toolchain
# loads these by convention and no document will ever name them.
ALLOW_UNCONDITIONAL = [
    "app/src-tauri/icons/128x128.png",
    "app/src-tauri/icons/Square107x107Logo.png",
    "app/src-tauri/icons/android/mipmap-hdpi/ic_launcher_round.png",
    "app/src-tauri/icons/ios/AppIcon-512@2x.png",
    "mobile/src-tauri/icons/icon.png",
    "mobile/src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset/AppIcon-60x60@3x.png",
    "app/public/logo.png",
    "app/assets/brand/hylla-mark.svg",
]

# A documentation or evidence location, WITH a committed document naming it.
ALLOW_REFERENCED = [
    "app/docs/themes.png",
    "docs/evidence/HM-P1/c_nokey_board.png",
    "docs/diagrams/architecture.svg",
]

# The same documentation locations with NO document naming them. Undecidable
# from the bytes alone, so it refuses and says what would decide it.
DENY_UNREFERENCED = [
    "app/docs/themes.png",
    "docs/evidence/HM-P1/c_nokey_board.png",
    "docs/evidence/MOBILE_UX/portrait-8-ls.png",
    "docs/diagrams/architecture.svg",
]

# Refused on LOCATION, whatever any document says — a reference cannot promote a
# capture out of a place images do not belong. Each is passed referenced=True so
# the location arm is what has to refuse it.
DENY_BY_LOCATION = [
    "graph-dark.png",                              # repo root: the measured leak
    "palette.png",
    "sbdesign-01-desktop.png",                     # root, and a doc DOES name it
    "app/test-results/run-x/failure.png",          # playwright outputDir
    "app/.hylla/fe3b-evidence/fe3b-pan.png",       # canonical-run outputDir, NOT gitignored
    "app/.playwright-mcp/page.png",
    "app/src/components/screenshot.png",           # source tree is not an asset dir
    "crates/hylla-cli/tests/capture.png",
    "app/tests/e2e/shot.png",
    "scratch/debug.jpeg",
    "docs/evidence/MOBILE_UX/../../../escape.png",  # traversal must not reach an allowed prefix
]

# Not images. The check must not reach for them at all.
NOT_IMAGES = [
    "src/main.rs",
    "docs/HANDOFF.md",
    "app/src-tauri/icons/notes.txt",
    "app/public/logo.png.md",
]


def main() -> int:
    failures: list[str] = []

    for path in ALLOW_UNCONDITIONAL:
        verdict, reason = classify(path, referenced=False)
        if verdict is not ALLOW:
            failures.append(f"FALSE DENY (shipped asset blocked): {path} -> {reason}")

    for path in ALLOW_REFERENCED:
        verdict, reason = classify(path, referenced=True)
        if verdict is not ALLOW:
            failures.append(f"FALSE DENY (cited doc image blocked): {path} -> {reason}")

    for path in DENY_UNREFERENCED:
        verdict, reason = classify(path, referenced=False)
        if verdict is not DENY:
            failures.append(f"FALSE ALLOW (undecidable image admitted): {path} -> {reason}")

    for path in DENY_BY_LOCATION:
        verdict, reason = classify(path, referenced=True)
        if verdict is not DENY:
            failures.append(f"FALSE ALLOW (capture admitted by location): {path} -> {reason}")

    for path in NOT_IMAGES:
        verdict, reason = classify(path, referenced=False)
        if verdict is not ALLOW:
            failures.append(f"FALSE DENY (not an image): {path} -> {reason}")

    # The undecidable ENVIRONMENT, distinct from the undecidable PATH above: with
    # no readable index the check knows nothing about what is being committed,
    # and knowing nothing must not read as knowing it is clean.
    try:
        staged_images("/nonexistent-directory-for-this-falsifier")
    except RuntimeError:
        pass
    else:
        failures.append("FALSE ALLOW: an unreadable git index returned a clean answer")

    total = (
        len(ALLOW_UNCONDITIONAL)
        + len(ALLOW_REFERENCED)
        + len(DENY_UNREFERENCED)
        + len(DENY_BY_LOCATION)
        + len(NOT_IMAGES)
        + 1
    )
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{total}")
        return 1
    print(f"PASS {total}/{total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
