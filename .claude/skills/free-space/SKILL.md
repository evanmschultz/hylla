---
name: free-space
description: Use when a build disk or build folder runs short of space, or before you remove anything on a build volume.
---

# free-space

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How space is freed on this Mac. AGENTS.md "Never touch" applies.

## free-space: free your own folder in order

Free space yourself, in this order: `cargo xtask build-trim <build folder> --delete`; then `cargo xtask object-prune <build folder> --max-age-hours 24 --delete`; last, the owner of a build folder may empty it whole when `lsof +D <folder>` shows nothing and its piece is ready or landed.

For one broken crate: `cargo clean -p <crate>`, with no cargo running in that folder.

Every `cargo xtask ci-job` run applies one limit to its build folders, under cargo's locks: build output keeps the newest `XTASK_OBJECT_KEEP_PER_CRATE` (3) builds of each target, mode and feature set by write time, what those were built on, and what the run wrote; it runs at the start and at the end. `cargo xtask build-trim <build folder>` shows what it would remove; `--delete` removes it. A plain cargo run never trims build output until the next `ci-job` or `build-trim` run in that folder: old files in `debug/deps` fill a lane folder; remove those with `object-prune` as above. It refuses a folder a cargo build holds. Use no shorter age: this disk moves a file's read time only once. (card a4f70b51-495d-43cc-baa9-0a0f124a925c)

## free-space: removals on the build volumes

Who may remove what on `/Volumes/HyllaBuild`, `/Volumes/HyllaGate` and `/Volumes/Theseus`, never a full `cargo clean`, and the check before a removal: AGENTS.md "Build folders".
