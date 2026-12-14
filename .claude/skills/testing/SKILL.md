---
name: testing
description: Use before you write, run or judge a test: red then green, seams, the case table, skips, a failing test, mutation survivors, and tests run on this Mac.
---

# testing

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How we test.

## testing: a failing test means we built something wrong

A failing test means we built something wrong. Test only what changed. When a test fails, find the cause, even under load. Never run a test again to make it pass, never raise a time-out, never wait for a quiet machine. One thing may be run again: a hosted job that failed before any test or check of ours ran (a tool install, a download, a runner fault); the landing note names it.

## testing: prove red then green on real data

Write the test first and watch it fail for the right reason, then make it pass. Use the real storage adapter, real bage and real data; a stand-in only at a true outside boundary.

## testing: test at agreed seams through the public interface

A seam is the public place where you observe behaviour without reaching inside. Before any test, write the seams under test on the piece's card, each with one line on what it catches and what it misses. If the card names none, propose them there and get the planner's agreement. Write no test at a seam not on the card.

Work in vertical slices: one seam, one failing test, the least code that passes it, then the next. Do not write all tests first: bulk tests check imagined behaviour. Refactoring is not part of red-green: it is its own commit after green, with no behaviour change, and the unchanged tests prove it.

Test behaviour through the public interface: a test calls what a caller calls and checks what a caller sees. An implementation-coupled test stubs one of our own modules, tests a private function, asserts call counts or call order, or checks through a side channel such as a direct SQL read; its tell is that it breaks on a refactor that kept behaviour. A tautological test computes the expected value the way the code computes it, so it passes by construction; take expected values from a known literal, a worked example or the card's stated behaviour.

Fixture bytes come from exact locked revisions through the declared preparation steps and config; missing fails loud, no local-folder fallback.

## testing: test the way good Rust projects do

New logic gets unit tests inside its crate, in `mod tests`. Put each slow edge (a process, a terminal, the daemon's socket, the clock, the network) behind a trait. Logic tests use a small hand-written fake of that trait. Each edge keeps a few tests against the real thing. Use no mocking library. Write near-identical cases as one test over a case table: a plain loop that names each case. A crate has one integration test program: a new integration test is a module under `tests/it/`, never a new file directly in `tests/`. Each file in `tests/` is linked as its own program, and that linking was most of our build time. A test has no retry loop of its own: it passes or fails on its first try.

## testing: tests own their processes

A test ends only a process it started and holds a handle to. A process a test's daemon started ends through the fixture (a rollback, or a channel the test closes), never by a signal to a process number found in a list. Test apps never steal focus.

## testing: report skips and name what ran

Unable to run means SKIP, not PASS. Required real prerequisites fail when missing. Report actual counts, logs and omitted coverage. Check the counts actually selected and run; zero selected is not a pass.

A name filter matches test names, not files. To run a test file, name it with `--test <file>`, and say in the ready call which form ran and how many tests.

## testing: set a rare edge case aside

Under the MVP order, a rare edge case does not block. For one: find it; comment it in the code naming its card; turn its test off as a declared skip, "turn back on and fix once the feature is built; card <key>"; make it a child card of release card [7a432ca1-cb4b-43d5-b346-1298c5c4215a](./ref/7a432ca1-cb4b-43d5-b346-1298c5c4215a); make sure it fails no hosted check; move on.

The skip forms: Rust `#[ignore = "…"]`, Playwright `test.fixme`/`test.skip` with that reason, vitest `it.skip` with that comment. A declared skip counts as SKIP, never PASS. Some jobs fail every skip: the real-app suites run `#[ignore]` tests on purpose (`--run-ignored only`) and fail a skipped spec, and tool suites under REQUIRE_REAL (the setting that makes a suite require its real tool) fail a skip. There, stop and tell your orch; never bypass the tier. If the fix needs a cut, you and your orch bring it to the developer on your Q card. Foundation tests and tests of normal core behaviour are never turned off.

## testing: run mutation tools and explain survivors

Before the ready call, the builder runs cargo-mutants for changed Rust code or StrykerJS for changed TypeScript code. Mark every surviving mutant “test added”, “equivalent, because …” or “no test, because …”, with its reason. Write only tests that guard behaviour a person or caller relies on; never add a test just because a mutant survived, unless it is clear, obvious and not an anti-pattern. Use your own lane and restore mutated state.

## testing: a test in doubt may run here first

A test we are unsure of may run here first, through the run service, so that the hosted run is green the first time: mainly a macOS-specific test of a big, uncertain change, such as a session hand-over, where the new daemon takes over the processes the old one owned. Run only the tests of the crate in doubt (`cargo nextest run --locked -p <crate>`, or one named test), never a whole-workspace or gate round. The builder or its orch decides, and says so on the piece's card with the reason, so that we can count how often we need it. Use this seldom: this Mac's load and space are first for builds and for the tests builders run. A green run here never replaces the hosted check. (card eacfb7db-49c5-4d2b-8c5f-10d410f3207a)
