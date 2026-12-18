---
name: testing
description: Use before you write, run or judge a test: red then green, seams, the case table, skips, a failing test, mutation survivors, and tests run on this Mac.
---

# testing

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

Where the testing rules live. Every one of them is a limit, so it is in an always-loaded home; this skill points to them.

- A failing test, a time-out, a re-run: the shared rule "a failing test means we built something wrong".
- Where a test lives, its edges, case tables and `tests/it/`: the shared rule "test the way good Rust projects do".
- How a test ends its processes: the shared rule "protect stable and exact process ownership".
- A rare edge case set aside, the skip forms, jobs that fail every skip: the shared rule "preserve explicit temporary-order homes" (the MVP order).
- Red then green on real data, seams, skips and counts, mutation runs, iOS devices, bounded waits: the builder rules. A verifier judges mutation survivors by its own rule.
- What may run on this Mac (no app, no test copy, no Tauri suite; Playwright headless): the shared rule "tests without the app".
- A test in doubt run on this Mac first: AGENTS.md "Heavy runs"; its steps: skill `heavy-runs`.
