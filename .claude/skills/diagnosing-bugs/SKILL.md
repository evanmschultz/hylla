---
name: diagnosing-bugs
description: Use when something is broken, throws, fails a test, or is slow, and the cause is not plain from one read.
---

# diagnosing-bugs

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**diagnosing-bugs: redact first.**
Before you show a command, output or captured file, replace every secret with `<REDACTED>`. Keep
credentials in the environment, never in a command line. Quote only the lines that carry the
signal. If the redacted output is not enough, say so on the card.

**diagnosing-bugs: build a feedback loop before any theory.**
This is the skill. With a tight pass/fail signal that goes red on this bug, you will find the
cause. Without one, reading code will not save you. Spend most of your effort here. Try, in about
this order:
1. A failing test at the seam that reaches the bug: nextest, vitest or Playwright.
2. A request against a running dev daemon or MCP tool, checking the reply.
3. The `hylla` command on a fixture input, compared with known-good output.
4. A headless Playwright script that drives the page in a browser engine and checks DOM, console or network.
5. A captured payload or event log, saved and replayed through the code path alone.
6. A throwaway harness: the smallest part of the system that reaches the bug in one call.
7. A property loop over many generated inputs, for "sometimes wrong output". A new crate for it
   needs the developer's approval.
8. Bisection between two known states: ask orch to run it, or for a worktree at each commit.
9. A differential loop: the same input through two versions or two settings, outputs compared.
   The other version comes from an orch worktree, never from the stable app.
10. A person in the loop, last. Drive the page headless yourself first; the real app does not run on this Mac (the shared rule "tests without the app"). If a step truly
    needs a person, put numbered steps and the exact values to report back on a `Q:` card.

**diagnosing-bugs: tighten the loop.**
Make it faster: narrow the test filter, skip unrelated set-up. Make the signal sharper: check the
exact symptom, not "did not crash". Make it deterministic: fix the clock, seed randomness, give it
its own folder and no network. A 30-second flaky loop is barely a loop; a 2-second steady one is
the goal.

**diagnosing-bugs: raise the rate of a flaky bug.**
Do not wait for a clean repro. Run the trigger many times, in parallel, under stress; narrow the
timing window; add tagged sleeps. 50% is debuggable; 1% is not. A repeated cargo or e2e run is a
heavy run, sent the way AGENTS.md "This Mac: build folders and heavy runs" says.

**diagnosing-bugs: say so when no loop is possible.**
Stop. List what you tried on the card. Ask the developer on a `Q:` card for one of: access to the
environment that shows it; a redacted capture (log, crash report, screen recording); or leave to
add temporary instrumentation. Never read his real data to get it. Form no hypothesis without a
loop.

**diagnosing-bugs: the loop is done when it is red-capable.**
Name one command you have already run, with its redacted output. It drives the real code path and
checks the user's exact symptom. It gives the same verdict every run, or a fixed high rate. It
takes seconds. It runs with no one watching. If you catch yourself reading code for a theory
before this command exists, stop.

**diagnosing-bugs: reproduce, then minimise.**
Watch it go red. Check it is the failure the user saw, not a nearby one; that it repeats; and
that you captured the exact symptom. Then cut inputs, callers, settings, data and steps one at a
time, rerunning after each cut. Stop when removing any remaining part turns it green. Do not go on
until it is reproduced and minimal.

**diagnosing-bugs: rank three to five falsifiable hypotheses.**
Write them before testing any. Each states its prediction: "If X is the cause, changing Y makes
the bug go away, and changing Z makes it worse." A hypothesis with no prediction is a vibe: sharpen
it or drop it. Post the ranked list on the piece's card as progress, then go on.

**diagnosing-bugs: probe one variable at a time.**
Each probe tests one prediction. Use a targeted log at the place that tells hypotheses apart.
Never log everything and grep. Tag every debug line with one unique prefix, such as
`[DEBUG-a4f2]`, so one search finds them all. For a slowdown, logs mislead: measure a baseline
first (a timing test, a profile, a query plan), then bisect. Measure first, fix second.

**diagnosing-bugs: regression test first, at a correct seam.**
A correct seam reproduces the real pattern as it occurs at the call site. A seam too shallow to
replicate the chain gives false confidence. If none exists, that is the finding: make a card for
improve-codebase-architecture and link it. With a correct seam: turn the minimal repro into a
failing test; watch it fail; if you forced the red by changing code or a fixture, prove the change
landed and restore it; fix; watch it pass; rerun the original loop on the full scenario.

**diagnosing-bugs: clean up before you call it done.**
- The original loop no longer reproduces it.
- The regression test passes, or the missing seam has its card.
- A search for the debug tag finds nothing.
- Every throwaway harness, script and capture is deleted.
- The card's outcome states the hypothesis that proved right, so the next person learns.

Adapted from "diagnosing-bugs" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
