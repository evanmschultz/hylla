# Contributing to Hylla

Thanks for your interest. Hylla is maintained by a small team with limited review bandwidth:
**alignment matters more than volume.** A 10-minute conversation saves a 500-line PR that
doesn't fit the roadmap.

## Before you write code

- **Discuss first** for anything beyond a small fix: open an issue describing the problem and
  your intended approach. Pull requests with significant unsolicited changes will be closed
  without detailed review.
- Read `docs/constitution/` — it is the living constitution (quality bar, conventions,
  architecture map) and wins over anything that conflicts with it.
- Check `docs/DEFERRED.md` before proposing something we may have deliberately postponed.

## Ground rules

- **One PR = one logical change.** Only change what's needed; no drive-by refactors.
- **Writing style: ASD-STE100, about 80% (DL-623 item 3, DL-672).** Short sentences, one idea
  each, common words, active voice. Formal compliance is not claimed.
- **Core-subsystem changes must add an invariant-locking test.** The most common way a PR breaks
  Hylla is a local fix with global blast radius — storage `apply()`/versioning, GDD region
  anchors, MCP tool contract, enrichment gates, slug registry. Review alone does not catch
  these. A test does.
- **No behavioral mocks.** Storage paths test against real embedded SQLite; parsing against real
  bage; fixtures are real data. Fakes only as real-data providers or observation-only spies.
- **Docstrings are mandatory and dense.** Every public item gets rustdoc (TSDoc in `app/`):
  short sentences in our about-80% ASD-STE100 style (DL-672), why > what, zero filler. Missing or
  padded docstrings both fail review.
- **DEPENDENCIES ARE THE MAINTAINER'S. A contributor never adds, updates, downgrades or removes
  one.**
  - Want a change? Open a **Dependency request** issue and wait for a yes there.
  - Do not edit `Cargo.toml`, `Cargo.lock`, `package.json`, `pnpm-lock.yaml`,
    `pnpm-workspace.yaml`, `rust-toolchain.toml`, `deny.toml` or `osv-scanner.toml` in a pull
    request. One that does fails the `dependency-guard` check until the maintainer adds the
    `dependency-approved` label.
  - Every one of those files has the maintainer as its code owner, and `main` takes no merge
    without that owner's review. A new push drops the review, so the lines are read again.
  - If your change needs a lockfile to move, say so in the issue; the maintainer makes that commit.
- **Dependencies:** latest stable only; no new heavy dependency (>5 MB compiled Rust-side,
  >50 KB gzip in the client bundle) without written justification. Pins live in `Cargo.toml`
  and `Cargo.lock`; why a pin departs from latest stable — observed failure, rejected
  alternatives, advisory/yank status, re-evaluation trigger — goes in
  `docs/MVP_DECISIONS_LOG.md` beside a `WHY` comment at the pin itself.
  **Latest stable means latest stable that is MORE than 72 hours old** — anything younger sits in a
  supply-chain and fresh-regression window, so take the previous stable and note the pending bump.
- **⚠ Never run a broad `pnpm update` in `app/` — update the named packages.** `package.json` pins
  `streamdown` at `2.5.0`, and `streamdown 2.6.0` clears its advisories by DELETING `mermaid` outright.
  Its dependency list is byte-identical to 2.5.0's minus that one entry, so a bump to it takes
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
  absent it degrades to a reported SKIP (`coverage()` in `xtask/src/main.rs`). The weekly
  `.github/workflows/coverage.yml` IS blocking where it runs. Size is a measured DL-111
  regression tripwire: its command may be red until the result is diagnosed and either fixed
  or explicitly rebaselined. Never silently skip it, and never treat an old numeric goal as a
  permanent veto on required capability.
- FE changes: Playwright against a real backend is required evidence; screenshots for anything
  visual.

## Install the commit hook (once per clone)

`.githooks/pre-commit` refuses a commit with unformatted Rust or front-end files, or an image
outside its allowed places. git runs it only through a shim in the clone's hooks dir, and a fresh
clone has none.

Save this as `$(git rev-parse --git-common-dir)/hooks/pre-commit`, then `chmod +x` it:

```sh
#!/bin/sh
# Runs the tracked .githooks/pre-commit, so the check changes with the commit being made.
top=$(git rev-parse --show-toplevel) || exit 1
tracked="$top/.githooks/pre-commit"
if [ ! -x "$tracked" ]; then
  echo "pre-commit: $tracked is missing or not executable; refusing the commit" >&2
  exit 1
fi
exec "$tracked" "$@"
```

- Do not set `core.hooksPath` instead: git reads one hooks dir, so pointing it at `.githooks/`
  turns off every other hook in the clone.
- The shim fails loud when the tracked hook is missing, so a commit is never silently unchecked.
- There is no pre-push hook to install. Push after the local gate passes (`docs/constitution/gate.md` §2.1).
- A clone set up before the pre-push hook was retired may still hold its shim at
  `<git common dir>/hooks/pre-push`, which starts `# hylla-xtask-pre-push-shim`. It runs the
  deleted `.githooks/pre-push`, so every plain `git push` fails. Its own advice,
  `cargo xtask install-hooks --uninstall`, names a verb that no longer exists, so delete that file
  by hand. A `pre-push.local` beside it is the hook the shim displaced: rename it back to
  `pre-push`.

## Run CI locally

Every hosted CI job is a `cargo xtask ci-job <job>` entry point, and the workflow calls that same
command, so a local green is the CI result without spending runner minutes. Run it before you push.

- `cargo xtask doctor` — prints `OK` or `MISSING` for each tool the local CI needs, each miss with
  its install command, and a closing `DOCTOR_RESULT:` line. It exits non-zero only when a
  REQUIRED item is missing: rustc from rustup (a Homebrew `rustc` first on PATH breaks the coverage
  step), the `rust-toolchain.toml` components, cargo-nextest, Node and pnpm as `app/package.json`
  declares them, TypeScript 7, the pinned `python3` (3.14.10), rust-analyzer, gopls and
  basedpyright.
  OPTIONAL items are cargo-llvm-cov (weekly coverage), and Docker plus act (only Linux-only
  changes need them, and `ci-job pre-push` stops and says so when they are missing).
- `cargo xtask ci-job list` — the jobs: `lint`, `frontend-static`, `test`, `tauri-suites`, and
  `coverage` (weekly, by name only).
- `cargo xtask ci-job all` — every per-push job. Prints PASS/FAIL per job, ends with a
  `CI_JOB_RESULT:` line, and exits non-zero on any failure.
- `cargo xtask ci-job changed [--base <rev>]` — only the jobs whose path filters match your
  changes against `<rev>` (default: the upstream merge-base, or `origin/main`), on your working
  tree. `tauri-suites` is skipped only when every changed path is on the short list of paths known
  not to affect it (`TAURI_UNAFFECTED` in `xtask/src/ci_job.rs`); anything else runs it.
- `cargo xtask ci-job pre-push` reads git's pre-push ref list on stdin; no git hook runs it. It
  checks out exactly the commit being pushed, installs the frontend dependencies there, and runs
  `ci-job changed` from that checkout.
  Untracked, ignored and uncommitted files never reach it, so they cannot make a push look green.
  - The checkout is ONE reused git worktree, `hylla-prepush/checkout` under the declared scratch
    root (otherwise the system temp dir). Each push moves it with `git checkout --force` and
    `git clean -ffdx`, so only the files that changed are rewritten and only the crates they
    touch rebuild. It builds into its own `hylla-prepush/target*`, never your target dir.
  - A second push while one is running takes a temporary worktree instead, removed afterwards,
    and rebuilds everything.
  - A push leases `hylla-prepush/` while it runs. `python3 -B .claude/tools/reap.py sweep`
    deletes it once it is idle, and the next push rebuilds it.
- Linux-only changes also run the Linux jobs (`lint`, `test`, `frontend-static`) in
  [act](https://nektos.github.io/act/) from `ci-job pre-push`: any change under `.github/`, any path with a
  `linux` directory component, and any file containing `target_os = "linux"`. The exact act
  arguments are `act_args` in `xtask/src/act.rs`: the host's own container architecture
  (`XTASK_ACT_ARCH` overrides it), and a container that mirrors a hosted runner — non-root user
  `runner` with sudo (`catthehacker/ubuntu:runner-latest`) under a real init (`--init`). If act or
  a running Docker daemon is missing, it
  STOPS and says so — it never skips. It uses a standalone `act` on PATH, else the GitHub CLI
  extension `gh act` with the same arguments. Install either: `brew install act` (other hosts: the
  act installation page) or `gh extension install nektos/gh-act`.
- act runs share one Linux build cache (the `hylla-lin-target` Docker volume), so they run one
  at a time on a host, under a lock file in the declared scratch root (`CASCADE_SCRATCH_ROOT`,
  checked by `.claude/tools/reap.py root`). With no declared root, the act jobs fail and say so.
  - Only `ci-job pre-push`'s reused checkout keeps its build of our crates there, and only while
    a push holds it: cargo then rebuilds only what the push changed.
  - A job from any other checkout, your working tree included, removes our crates' builds first,
    every job. Cargo cannot see an edit made while a job runs, so an old build could pass it.
  - `XTASK_ACT_LOCK_WAIT_SECS` sets how long a run waits for another run to finish. Not set, a
    run that finds the lock taken fails at once.
  - Tooling variables are named `XTASK_…`, never `HYLLA_…`: Hylla reads every `HYLLA_…` variable
    as configuration, and tests that pin their configuration refuse to run while one is set.
  - A killed push leaves its job container running; act does not remove it. The next run finds
    it, fails before touching the volume, and prints the exact `docker rm -f …` command. Run it
    if no other push is running, then push again.
- `cargo xtask ci-job release-check` — every per-push job locally, plus every Linux job in act.
  It fails before running anything if act or Docker is missing. Run it before a release.
- Missing tools (cargo-nextest, pnpm dependencies, the language servers — including TypeScript 7,
  whose `tsc` must be first on PATH) are reported before anything runs, each with its install
  command.
- The lint job fails if two tracked paths differ only by letter case: a case-insensitive checkout
  (the macOS and Windows default) keeps only one of them.
- `tauri-suites` needs macOS. On another OS it prints a SKIP that names why, and hosted CI still
  runs it.
- Hosted CI runs every job on every push, so a check skipped locally still fails the pull request,
  just later.
- If you changed an MCP tool signature or a `#[tauri::command]`, call it out in the PR body so
  callers update in lockstep.

## Pairing

The phone-desktop link (`crates/hylla-remote-link`, the desktop's `app/src-tauri/src/modules/remote/`,
the phone's `mobile/src-tauri/src/link_commands.rs`) is a network boundary. SECURITY.md,
"Pairing", states its threat model, what it hides and what it does not, and the test that locks
each property. When you change it:

- **Every bound is a desktop setting.** Record buckets, the keystroke tick, the chaff tail and the
  paced record size are declared in settings.db's `phone_link` row and carried to the phone sealed
  in ADMIT. The phone compiles none. A new bound gets a field in `PhoneLinkTuning`
  (`crates/hylla-settings/src/phone_link.rs`), a value in `crates/hylla-settings/seed/phone_link.json`,
  its leaf in `app/src-tauri/src/phone_link.rs`, and a refusal in the server when it is unusable.
  The seed is what a fresh install serves, so a bound missing from it cannot be served at all.
- **A wire format change updates the hostile corpus.** `tests/corpus/record_plaintext.txt` carries
  hand-built record and ADMIT plaintexts, and `responder_hello_corpus_replays_without_panic` fails
  if any expected refusal stops being reached.
- **A timing change is tested on a virtual clock.** The pacers in `pacing.rs` take `now` as an
  argument, so a test steps time instead of sleeping. Show the property firing, and include a
  control that fails when pacing is off.
- **`snow` is pinned exactly.** Bump it only in a reviewed change, and only with
  `our_pair_and_resume_handshakes_interoperate_with_noise_protocol_and_derive_the_same_handshake_hash`
  green.
- **Where the tests run.** The `test` job runs the crate's suite (`--all-features --workspace`).
  `app/src-tauri` and `mobile/src-tauri` are outside the workspace; the macOS `tauri-suites` job
  runs both. Run it locally with `cargo xtask ci-job tauri-suites`.
- **Tailscale is guidance, not a dependency.** Documentation recommends binding to the Tailscale
  address; the link never relies on Tailscale for its security.

## Open question: formats Hylla can't parse yet

Help wanted.

**What happens today.**
- If Hylla meets a file it has no parser for, it stops the whole ingest and asks you to open an issue.
- It never guesses and never falls back silently.
- For text files, you can re-run with the opt-in flag the error names. Hylla then splits them with a
  simple plain-text splitter and warns loudly that the result is weaker.
- Nodes made that way are labelled `plain-text`, so search and summaries can tell.

**How the plain-text splitter works, and why.**
- It breaks at blank lines, then single lines, then spaces, then characters, only as far as needed
  to stay under the size you declared.
- Chunks never share text (zero overlap). Content is stored once.
- Much standard tooling overlaps chunks to hedge against bad breaks. We chose not to: measured
  studies found no gain from it (Chroma's chunking evaluation; arXiv 2601.14123).
- The graph carries some neighbour context anyway: a concept agent sees the summaries of a node's
  immediate neighbours.
- This is a first draft. We expect to refine it (roadmap RM48).
- The idea comes from LangChain's recursive splitter, benbrandt/text-splitter and semchunk (all MIT)
  and Unstructured (Apache-2.0). We reimplemented the idea; no code was copied.

**How to propose a change.** We change parsing only on evidence we can reproduce.
- Share the real data you tested on, or a public corpus, so we can run it too.
- Show results: a benchmark, a paper, or a proven project that does it better.
- An issue or a pull request without that is welcome as a discussion, not as a change.

See roadmap items RM46, RM48 and RM49 in `docs/DEFERRED.md`.

## Open to a better way: how an agent says it read a board item

Help wanted.

**What happens today.**
- What the person sends on the board reaches an agent's session over the Claude Code channel.
- Hylla records `delivered` when it hands the item over.
- The only proof the agent saw it is a call the agent makes: `hylla_card_ack`. It takes the
  card and the item's id and nothing more, so acknowledging costs almost nothing.
- Hylla records `received`, and stops offering the item to later sessions.
- Details: [`docs/BOARD_CHANNEL.md`](docs/BOARD_CHANNEL.md).

**Why a call.** Neither MCP nor Claude Code channels tell the server that a session read an
event, or that a channel is approved. If either comes to do it for us, this mechanism changes.

**How to propose a change.** Show a mechanism that proves the agent saw the item, with a test
that fails when it did not.

## Help wanted: cheaper re-summarising

- Today, when a node's dependency changes, the node gets a new summary even if its own bytes did
  not change, and so does everything above it, up to the artifact. This costs model calls.
- This is interim until the summary checker design (DL-666 item 5, DL-667, DL-668) is ruled and
  built. A declared checker will judge whether a summary is still valid. It returns a verdict, a
  confidence and evidence. A summary is reused only on a confident "still valid".
- We want help with the checker's design: how to test it for false "still valid" verdicts.

## Security issues

Never as public issues — see [SECURITY.md](SECURITY.md).
