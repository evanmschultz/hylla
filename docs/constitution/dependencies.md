# Constitution detail — §2 stack and dependency policy

> Detail tier of `HYLLA.md`, same authority. `HYLLA.md` §2 states each rule in brief and points here;
> "this file" below means the constitution. Read this before adding, moving or pinning any
> dependency, toolchain, action or FE package.

## Stack

Rust stable latest edition · tokio · cargo workspace (crate-per-bounded-domain, root glob
members) · embedded stock SQLite with FTS5 and vector search (RULED, DL-363; the engine in the tree
is in `Cargo.toml`) · `hylla-io/bage` tree-sitter parsing, **pinned
to a RELEASE TAG, never `@main`** — `cargo xtask owned-pins` fails the pre-push gate when that pin
lags its newest upstream release, so the tag itself is machine-checked and is not restated here ·
pdfium-render + bundled pdfium · rmcp stdio MCP · clap CLI (`--json`) · **FE = Tauri v2 +
React 19 + TS (terax v0.8.5 hard-fork in `app/`, Apache-2.0 attribution kept; xterm.js,
CodeMirror 6, Tailwind v4, shadcn, Zustand)** · Playwright e2e · rquickjs workflow hooks ·
ONE `hylla-config` crate = sole reader of env/config (fail-loud, provenance-tracked cascade).

## Exact pins

**EVERY DEPENDENCY IS PINNED EXACTLY, BY US, IN EVERY MANIFEST (dev-ruled 2026-09-21, DL-357).**
`=X.Y.Z` in Cargo; the exact version, no `^` or `~` or `>`, in `package.json` and any pnpm catalog.
A held-back FE pin belongs in a pnpm catalog in `app/pnpm-workspace.yaml`, beside its `WHY`
(DL-323 item 1); whether that catalog exists is state — read the file.
**A BARE VERSION STRING IS A RANGE, NOT A PIN** — Cargo reads `"0.9.3"` as `^0.9.3`, so it silently
accepts every later 0.9.x, and npm's `^`/`~` do the same. **WE decide when a version moves; a package
manager never decides for us.** *Broken if: any manifest entry in this repository that resolves to
more than one version.*
**THIS RULE OUTRANKS "take the latest" WHEREVER THE TWO MEET.** The freshness rule below governs
WHICH version we may choose and WHEN; it never licenses a manifest that lets the choice happen
without us. A range defeats §2 silently, because it can deliver a version nobody verified, on someone
else's machine, at resolve time — with no `WHY`, no release-date check, no yank check, no advisory
check. **Pin to what the lockfile already resolves and nothing moves; any version that DOES move is a
separate decision owing the full verification below.** `cargo check --locked` is the oracle that
nothing moved.

## Freshness

**Dependency-freshness policy:** when we DO choose to move, latest STABLE of every dep **that is >72h
old** is the default (younger = supply-chain/fresh-regression window → take previous stable, note
pending bump).

**THE 72h RULE BINDS EVERY PINNED THING, NOT JUST CARGO DEPS (dev-ruled 2026-09-10).** It governs
**GitHub Actions versions, the Rust toolchain, Node, pnpm, and the FE dependency tree** exactly as it
governs `Cargo.toml`. The bar is the same in both directions: **never OLDER than we have a reason for,
and never YOUNGER than 72 hours** — the only exception being an explicit security patch we need, which
is taken immediately and recorded with its advisory. A forced runtime upgrade — hosted CI running
Node-20 actions on Node 24 — is the platform telling us a pin has rotted, and a deprecation warning
that nobody owns becomes a broken build on somebody else's schedule.
**A GREEN CI DOES NOT MEAN CURRENT.** Annotations are not failures, so staleness accumulates silently
behind a passing run — read the annotations, not just the conclusion. The developer's own machine is
in scope too: a toolchain that drifts from CI produces failures that reproduce nowhere.
*Broken if: a pinned action, toolchain or FE dependency more than one stable release behind with no
`WHY` recording the reason; a bump taken inside the 72h window that is not a named security patch.*

## Owned packages and the terax fork

**WE OWN `lagom` AND `bage`, SO A DEFECT IN EITHER IS FIXED AT THE PACKAGE, NEVER WORKED AROUND IN
HYLLA (DL-307).** No papering over, no local shim, no Hylla-side guard compensating for a bug
upstream — the fix lands in the package, gets its own tests and its own green CI there, is released,
and Hylla then bumps to it. **These are packages we are OPEN SOURCING**, so a workaround here is a
defect we ship to every other consumer while hiding it from ourselves. **The 72h freshness rule does
NOT apply to `lagom` or `bage`** — we control those releases and can verify them directly; it binds
every THIRD-PARTY dependency as written above. A Hylla-side workaround for an owned-package defect
is a §2 violation of the same weight as a licence violation.

**WE DO NOT OWN `terax`, SO THE RULE INVERTS: READ UPSTREAM FIRST, AND CONTRIBUTE BACK WHERE THE
WORK OVERLAPS (dev-ruled 2026-09-17).** `app/` is a hard fork of terax v0.8.5 and upstream keeps
moving. **Before building a fix or a nicety in the forked tree, CHECK UPSTREAM FOR IT** — measured
the first hour of dogfooding: no thin font weight, no size 11, a copy shortcut that plays the system
error sound. Shell polish of exactly that kind is what an actively maintained terminal fixes, and
re-solving it here spends our time and diverges the fork further. **Read their tree FREQUENTLY, not
once**, and adopt SELECTIVELY per change — a blanket merge reverts our own overrides (branding,
data-dir resolution, the Hylla graph and kanban surfaces, capability wiring), which is why
`docs/DEFERRED.md` RM41 exists. **WHERE A FIX IS THEIRS AS MUCH AS OURS, WE SEND IT UPSTREAM.** They
open-sourced work good enough to build on; contributing back is the standing expectation, not a
favour, and it keeps the delta we carry small. Credit and thanks live where DL-344 puts them.
*Broken if: a forked-tree fix landed without checking upstream for it; a fix of general value kept
private; a blanket upstream merge that reverts a Hylla override.*

## Licences, new dependencies, verification

**PREFER RUST, AND TWO LICENCE LIMITS ARE HARD (DL-254):** no licence violation,
and **NO STRONG-COPYLEFT DEPENDENCY IN THE SHIPPED BINARY** — GPL-2.0/3.0 and AGPL crates are
rejected on that ground alone.
**MPL-2.0 IS PERMITTED, AND THE DISTINCTION IS THE WHOLE POINT (DL-308).** Strong copyleft would
dictate HYLLA'S OWN LICENCE; MPL-2.0 is FILE-level and obliges publishing changes to THAT library's
own files only, so it cannot reach our code and cannot stop Hylla being Apache-2.0. **A reader who
treats "no copyleft" as covering MPL and removes a working dependency has misread this line.**
**Hylla is Apache-2.0 END TO END and MINIMISING MPL IS A STANDING PREFERENCE, never a blocker:**
prefer a permissive equivalent when one exists and the swap is cheap, and say so in the pin's `WHY`.
No MPL dependency is a defect, nothing is removed on licence grounds alone, and no work is ever held
for one. The Rust preference breaks ties and
obliges a written justification for a non-Rust dep; it is NOT a ban, and it does not touch the
shipped non-Rust set (the embedded database engine, bundled `pdfium`, the tree-sitter C grammars). Where an off-the-shelf crate fails HARDCODES-NOTHING — a compiled constant a user cannot
override by declaration — that is a rejection reason of the same weight as licence. If latest is
buggy, incompatible w/ required functionality, or less safe: prefer root-cause repair or a
narrowly verified patch; evidence-backed temporary downgrade allowed ONLY by explicit
developer/orchestrator ruling. NEVER downgrade silently. Record exact pin, observed
failure/security evidence, rejected alternatives, advisory/yank status, and a dated or
event-based re-evaluation trigger as a dated entry in `docs/MVP_DECISIONS_LOG.md` (DL-305), beside a
`WHY` comment at the pin in the manifest so it cannot drift from the version it explains.
`[patch]`/git-rev = verified
vulnerability fixes/forks only. Audit before each batch of code work.
**A NEW DEPENDENCY NEEDS THE DEVELOPER'S APPROVAL, ON A WRITTEN JUSTIFICATION — and on a contributor's
pull request, the maintainer's (DL-382).** Few dependencies is a SAFETY goal, never a ban: when a
good crate does what we need, we use it rather than reinvent it, and hand-writing something a
maintained crate already does needs the same justification. The justification says why it is needed,
why this crate over the alternatives, and shows it is GOOD, SAFE and ACTIVELY MAINTAINED — licence,
advisories, yank history, release activity, maintainers. **A 1.x "stable" version number is not
required; soundness and active maintenance are.** Moving an EXISTING dependency within the rules
above needs no approval. Only the orchestrator runs `cargo add`/`update`; agents NEVER (surface to
orch). **THAT LAST CLAUSE IS ABOUT ACQUIRING AN EXTERNAL DEP AND DOES NOT REACH A
WORKSPACE-INTERNAL `path` DEPENDENCY between crates already in this workspace, which a lane agent MAY
add when its task names the manifest (DL-259)** — no version, no registry, no
licence question, so none of the policy above has anything to grip on. A manifest edit
is still a build-ORDERING event: work that needs it starts after it lands. **NEVER assume a "latest" version** — verify the concrete artifact
(release date, yanked flag, RUSTSEC advisory-db) + record verification + date; registry
resolution alone ≠ verification.
