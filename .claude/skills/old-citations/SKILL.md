---
name: old-citations
description: Use when a file you touch cites SPEC.md, HYLLA.md, a SPEC or INV number, a bare §, or a DL- number.
---

# old-citations

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How old citations are cleaned. No behaviour changes.

## old-citations: clean what you touch

When to clean, and the whole crate on its first touch: AGENTS.md "Where things live". In any crate or the front end, clean every citation of HYLLA.md and SPEC.md in the file you touch (`SPEC INV-…`, `SPEC §…`, `HYLLA §…`, a bare `§…`, the file names): name where the rule lives now (a constitution rule or a skill), or drop a bare pointer and keep the sentence true. Find them with `git grep -nE 'SPEC\.md|HYLLA\.md|SPEC (INV|DES|REQ)|INV-[0-9]+|§' -- <path>`. The list by area is on card docs-second-pass-bare-spec-citations-2026-11-12.

Clean `DL-` citations the same way: name the rule or the board answer that holds it now, or drop the bare pointer and keep the sentence true.
