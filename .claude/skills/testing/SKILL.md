---
name: testing
description: Use before you write, run or judge a test: red then green, seams, the case table, skips, a failing test, mutation survivors, and tests run on this Mac.
---

# testing

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

- A failing test, a re-run, where a test lives, fakes and `tests/it/`: the shared rule "tests".
- What may run on this Mac: the shared rule "tests without the app". A test in doubt run here first: skill `heavy-runs`.
- Run Rust tests with `cargo nextest run --locked -p <crate>`, sent as a heavy run; never plain `cargo test`. Nextest gives each test its own process. Plain `cargo test` runs them as threads of one process, so an environment variable one test sets reaches the others and gives false reds. Doctests alone use `cargo test --doc --locked -p <crate>`.
- A test ends only a process it started and holds a handle to.
- A rare edge case set aside: the shared rule "standing orders". The skip forms: Rust `#[ignore = "…"]`, Playwright `test.fixme` or `test.skip`, vitest `it.skip`, each with the reason "turn back on and fix once the feature is built; card <key>". A declared skip counts as SKIP, never PASS. A job that fails every skip (the real-app suites, a tool suite under REQUIRE_REAL): stop and tell your orch.

## testing: red then green, at seams

Write the test first and watch it fail for the right reason, then make it pass. Use the real storage adapter, real bage and real data; a stand-in only at a true outside boundary.

Before any test, write the seams under test on the piece's card, each with one line on what it catches and what it misses. Work one seam at a time: one failing test, the least code that passes it, then the next. A refactor is its own commit after green, with no behaviour change.

Test behaviour through the public interface: call what a caller calls and check what a caller sees. Do not stub our own modules, test a private function, assert call counts or order, or check through a side channel such as a direct SQL read. Take expected values from a known literal, a worked example or the card, never computed the way the code computes them.

## testing: skips, counts and mutants

Unable to run means SKIP, not PASS. Report actual counts and omitted coverage; zero selected is not a pass. A name filter matches test names, not files: to run a test file, use `--test <file>`, and say which form ran and how many tests.

Before the ready call, run cargo-mutants on changed Rust code or StrykerJS on changed TypeScript, in your own lane, and restore mutated state. Mark every survivor "test added", "equivalent, because …" or "no test, because …". Add a test only for behaviour a caller relies on. A verifier judges the survivors; a mutation score is not a gate veto.

## testing: check-mine before the ready call

Commit everything, then run `cargo xtask check-mine` in your lane, on that commit. Start it plainly: it sends its own heavy parts and runs exactly what the gate's map says the change reaches. It must end with no FAIL line. A FAIL that says the run service refused a command names route 2 for that one command. Run no whole-workspace `cargo xtask ci-job lint` and no whole front-end suite. If you commit again, run it again. A run still queued or held is never sent again under a new key. In the ready call, name the commit it passed on and give its lines; the verifier reads the results and does not run them again.

## testing: iOS, waits and restarts

An iOS change is proved by the Rust tests on the Mac and the phone-sized browser specs. No builder starts a simulator: before a phone upload the uploading orch starts the release build once in a simulator (the shared rule "tests without the app"). What only a real device shows goes on the developer's list before the release.

A wait or hold that can stop every session's work has a time limit, and a test of that limit. A service that keeps state across a restart has a test that walks each state its code can leave at a restart.
