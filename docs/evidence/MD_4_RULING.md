# DEV RULING 2026-09-10 — REMOVE the public feature route to the test doubles

**The question escalated:** should we remove the public switches that let other programs compile
Hylla's test helpers, or keep the existing check that merely excludes them from Hylla's own releases?

**RULED: REMOVE THE PUBLIC ROUTE.** Keeping the release boundary was the cheap option and it was
refused. The deliverable makes the fake UNREACHABLE from a production build BY CONSTRUCTION, and a
test fails if it ever becomes reachable again.

**THE DEFECT, stated so the work is scoped to the real thing.** `test-doubles` is a PUBLIC cargo
feature gating a `pub mod testing` that carries the fake embedder. **Cargo has no stable private-feature
mechanism**, so any downstream crate can enable it and compile the fake into a production artifact.
The shipped `xtask test-doubles-guard` keeps it out of OUR releases and does nothing about that.

**WHY ADVISORY WAS NOT ENOUGH, and this was already ruled once.** The record states it plainly:
documentation alone is not acceptable, because a comment asking downstreams not to enable a feature is
the same instrument that already failed — it is advisory, and the reachability it exists to prevent
stays compileable. This ruling is the second time that answer has been reached; it does not get
re-opened by a planner or a builder.

**SCOPE, as the re-check measured it:** move the shared fixtures onto the test-support substrate and
migrate the legitimate test consumers. API/constructor and test-wiring changes land across **ingest,
llm, fe-api, enrich, mcp and Tauri** — six surfaces, three crates minimum. `MD-4` is already marked a
sub-plan rather than a droplet, which is correct for that span.

**WHAT THIS CANNOT ACHIEVE, and the record must say so rather than overclaim.** Closing the supplied
feature route does NOT prevent someone explicitly depending on the test-support crate, nor copying the
source. The honest claim after this work is *"Hylla ships no public switch that compiles a double into
a production build"* — not *"no outside consumer can obtain one."* An acceptance clause asserting the
latter is unfalsifiable and must not be written.

**STANDING RULES THAT STILL BIND THE SHAPE.** DL-113 permits faithful test substrates and DL-190
deliberately makes the shared fixture available to integration consumers — neither is repealed here.
The point is WHERE the substrate lives and WHAT can reach it, not whether it may exist. And HYLLA §1
still governs: nothing about this becomes a compiled policy a user cannot override by declaration.

*Falsifiable: a downstream crate compiling the fake embedder through a Hylla-published feature after
this lands; an acceptance clause claiming no external consumer can obtain a double; the guard being
replaced by a comment.*
