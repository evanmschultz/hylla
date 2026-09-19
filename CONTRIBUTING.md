# Contributing to Hylla

Thanks for your interest. Hylla is maintained by a small team with limited review bandwidth:
**alignment matters more than volume.** A 10-minute conversation saves a 500-line PR that
doesn't fit the roadmap.

## Before you write code

- **Discuss first** for anything beyond a small fix: open an issue describing the problem and
  your intended approach. Pull requests with significant unsolicited changes will be closed
  without detailed review.
- Read `HYLLA.md` — it is the living constitution (quality bar, conventions, architecture map)
  and wins over anything that conflicts with it.
- Check `docs/DEFERRED.md` before proposing something we may have deliberately postponed.

## Ground rules

- **One PR = one logical change.** Only change what's needed; no drive-by refactors.
- **Core-subsystem changes must add an invariant-locking test.** The most common way a PR breaks
  Hylla is a local fix with global blast radius — storage `apply()`/versioning, GDD region
  anchors, MCP tool contract, enrichment gates, slug registry. Review alone does not catch
  these. A test does.
- **No behavioral mocks.** Storage paths test against real embedded libsql; parsing against real
  bage; fixtures are real data. Fakes only as real-data providers or observation-only spies.
- **Docstrings are mandatory and dense.** Every public item gets rustdoc (TSDoc in `app/`):
  telegraphic, why > what, zero filler. Missing or padded docstrings both fail review.
- **Dependencies:** latest stable only; no new heavy dependency (>5 MB compiled Rust-side,
  >50 KB gzip in the client bundle) without written justification. Pins live in `Cargo.toml`
  and `Cargo.lock`; why a pin departs from latest stable — observed failure, rejected
  alternatives, advisory/yank status, re-evaluation trigger — goes in
  `docs/MVP_DECISIONS_LOG.md` beside a `WHY` comment at the pin itself.
  **Latest stable means latest stable that is MORE than 72 hours old** — anything younger sits in a
  supply-chain and fresh-regression window, so take the previous stable and note the pending bump.
- **⚠ Never run a broad `pnpm update` in `app/` — update the named packages.** `package.json` declares
  `streamdown: ^2.5.0`, and `streamdown 2.6.0` clears its advisories by DELETING `mermaid` outright.
  Its dependency list is byte-identical to 2.5.0's minus that one entry, so a range-wide update takes
  a silent loss of Mermaid diagram rendering and presents it as a security fix. Verified 2026-09-09
  against the npm registry. The same shape can hide in any caret range: an advisory that clears
  because the vulnerable package was REMOVED is a functional regression, not a patch — check what a
  bump drops, not only what it fixes.
- **`lagom` and `bage` are ours, and a defect in either is fixed THERE, never worked around here.**
  Both are open-source packages Hylla consumes as git dependencies. A fix lands in the package with
  its own tests and its own green CI, is released, and Hylla then bumps to it. A Hylla-side shim
  compensating for an upstream bug ships that bug to every other consumer while hiding it from us, so
  it is rejected on the same footing as a licence violation. The 72h rule does not bind these two —
  we control their releases and can read the diff.
- **AI-generated code is welcome if you have demonstrably read and understood it.** Low-effort
  generated PRs that weren't read by their author will be closed.
- **No grand claims — paper posture.** Docs, benchmarks, and outward comms state only what has
  actually been done, with reproducible methodology: every published metric records its method
  and data (corpus hashes, seeds, iteration counts) so anyone can re-run it. Acknowledge gaps
  openly; comparisons name their conditions. Claims about GDD carry the harness-drift caveat
  (harness behavior changes may invalidate the methodology; harnesses may adopt it).

## Workflow

- Branch prefixes: `feat/` `fix/` `refactor/` `test/` `chore/` `docs/` `perf/` `security/`.
- Commits and PR titles: conventional `type(scope): message`, subject line only, ≤72 chars,
  lowercase except proper nouns/acronyms. The PR title becomes the squash commit.
- Merge gate: `cargo xtask ci` — fmt, clippy `-D warnings`, nextest and the storage contract
  suite are blocking. **The 70% coverage floor is NOT one of them locally**: with `cargo-llvm-cov`
  absent it degrades to a reported SKIP (`xtask/src/main.rs:138-145`). The nightly
  `.github/workflows/coverage.yml` IS blocking where it runs. Size is a measured DL-111
  regression tripwire: its command may be red until the result is diagnosed and either fixed
  or explicitly rebaselined. Never silently skip it, and never treat an old numeric goal as a
  permanent veto on required capability.
- FE changes: Playwright against a real backend is required evidence; screenshots for anything
  visual.
- If you changed an MCP tool signature or a `#[tauri::command]`, call it out in the PR body so
  callers update in lockstep.

## Scratch and disk

Cargo never garbage-collects a target dir, and every lane and reviewer builds its own, so the scratch
volume fills unless finished scratch is removed. `python3 -B .claude/skills/cascade/reap.py sweep`
removes it; run `sweep --dry-run` first to see the plan.

- **Deleted, and only when idle** (nothing touched in the top two levels for the declared window, and
  no process holding a cwd or open file inside, per one `lsof` snapshot): lane target dirs no
  registered `cas-wt-*` worktree owns, reviewer scratch of units not marked live, other
  `hylla-*` / `cas-*` / `bage-gate-*` dirs under `/private/tmp`, and old session scratch.
- **Always kept**: the standing gate dirs (`--trim-standing` removes only their rebuildable cache
  subtrees), symlinks, the current session, and anything undecidable — no `lsof` snapshot, a failed
  worktree listing, or a path `lsof` can only print escaped. A kept path is printed with its reason.
- **Declared, never compiled in**: `CASCADE_REAP_IDLE_HOURS` (how long scratch must sit untouched)
  and `CASCADE_MIN_FREE_GIB` (free space a new lane requires). An undeclared value refuses.
- **Mark a unit live for the length of its review**: `reap.py live add <unit>` before, `reap.py live
  rm <unit>` after. Reviewer scratch has no worktree to prove it in use and can sit untouched for
  hours; the live registry is what keeps it.
- **Lane creation sweeps before it refuses**: below `CASCADE_MIN_FREE_GIB`, `worktrees.create`
  sweeps (never trimming the standing dirs) and refuses only if still short, naming what it kept.
  The sweep holds the lock lanes register under, so a lane cannot appear mid-sweep and lose its dir.
- A delete that fails is reported and the sweep carries on; the command then exits non-zero.

## Phone link

The phone-desktop link (`crates/hylla-remote-link`, the desktop's `app/src-tauri/src/modules/remote/`,
the phone's `mobile/src-tauri/src/link_commands.rs`) is a network boundary. SECURITY.md,
"Phone link", states its threat model, what it hides and what it does not, and the test that locks
each property. When you change it:

- **Every bound is a desktop setting.** Record buckets, the keystroke tick, the chaff tail and the
  paced record size are declared in `remote_terminal.*` and carried to the phone sealed in ADMIT.
  The phone compiles none. A new bound gets a key, a refusal when it is missing or unusable, a line
  in `docs/examples/desktop-settings.toml`, and an entry in
  `the_documented_example_declares_every_remote_terminal_key`.
- **A wire format change updates the hostile corpus.** `tests/corpus/record_plaintext.txt` carries
  hand-built record and ADMIT plaintexts, and `responder_hello_corpus_replays_without_panic` fails
  if any expected refusal stops being reached.
- **A timing change is tested on a virtual clock.** The pacers in `pacing.rs` take `now` as an
  argument, so a test steps time instead of sleeping. Show the property firing, and include a
  control that fails when pacing is off.
- **`snow` is pinned exactly.** Bump it only in a reviewed change, and only with
  `our_pair_and_resume_handshakes_interoperate_with_noise_protocol_and_derive_the_same_handshake_hash`
  green.
- **Where the tests run.** Hosted CI runs the crate's suite (`--all-features --workspace`).
  `app/src-tauri` and `mobile/src-tauri` are outside the workspace, so hosted CI does not run them:
  run `cargo nextest run --manifest-path app/src-tauri/Cargo.toml` and
  `cargo nextest run --manifest-path mobile/src-tauri/Cargo.toml` yourself.
- **Tailscale is guidance, not a dependency.** Documentation recommends binding to the Tailscale
  address; the link never relies on Tailscale for its security.

## Security issues

Never as public issues — see [SECURITY.md](SECURITY.md).
