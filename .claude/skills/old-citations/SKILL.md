---
name: old-citations
description: Use when a file you touch cites SPEC.md, HYLLA.md, a SPEC or INV number, a bare §, or a DL- number.
---

# old-citations

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How old citations are cleaned. No behaviour changes.

## old-citations: clean what you touch

HYLLA.md and SPEC.md are deleted. Whenever you touch a file, in any crate or the front end, clean every citation of them in that file (`SPEC INV-…`, `SPEC §…`, `HYLLA §…`, a bare `§…`, the file names): name where the rule lives now (a constitution rule or a skill), or drop a bare pointer and keep the sentence true. No behaviour changes. The first piece to touch a crate also cleans the whole crate, as its own small change landed beside it. Find them with `git grep -nE 'SPEC\.md|HYLLA\.md|SPEC (INV|DES|REQ)|INV-[0-9]+|§' -- <path>`. The list by area is on card docs-second-pass-bare-spec-citations-2026-11-12.

`docs/MVP_DECISIONS_LOG.md` is deleted. Whenever you touch a file, clean its `DL-` citations the same way: name the rule or the board answer that holds it now, or drop the bare pointer and keep the sentence true.
