ORCHESTRATOR DISPOSITIONS for PF-S (2026-09-11), revised after both whole-tree seal sweeps
(`docs/evidence/PF_S_SEAL_SWEEP_SOL_2026-09-11.txt`, `docs/evidence/PF_S_SEAL_SWEEP_OPUS_2026-09-11.txt`).

1. LIVE CASCADE SET: 38-2026-09-08-dogfood-assembly, 44-2026-09-08-hardcode-conformance,
   45-2026-09-08-workflow-autonomy, 46-2026-09-09-harness-generation, 47-2026-09-10-summary-fidelity,
   48-2026-09-10-composite-key, 49-2026-09-11-pin-freshness, 50-2026-09-11-chunk-embed.

2. CROSS-CASCADE SCAN, recorded with argv, UTC, exit status and full output:
   `docs/evidence/PF_S_CROSS_CASCADE_SCAN_2026-09-11.txt` — 899 pairs across the live set, ZERO involving
   cascade 49. Under `docs/CASCADE_METHODOLOGY.md` §2.1b a seal owes dispositions only for pairs that
   include its own nodes; the 899 are the other cascades' seal obligations. Held nodes were inspected
   separately by the Opus sweep with `rg` over every `paths` array: no held node overlaps cascade 49.

3. CASCADES 31-43 (minus 38): their pending build records DO name cascade-49 files (HYLLA.md,
   `.github/workflows/ci.yml`, `docs/MVP_DECISIONS_LOG.md`, `app/package.json`,
   `app/src-tauri/Cargo.lock`, `app/src-tauri/Cargo.toml`). They are NOT dispatchable: the developer is
   deciding their closure, and no builder is sent into them. CONDITIONAL DISPOSITION — MERGE ORDER: if the
   developer keeps any of them, its work is re-planned as a fresh cascade that branches from `main` AFTER
   cascade 49 merges and re-derives every shared anchor against the merged tree.

4. `app/src-tauri/Cargo.toml` / `Cargo.lock`: cascade 49 makes NO edit to `app/src-tauri/Cargo.toml` —
   `PF-FR-LOG-RUST` keeps the tauri-plugin-log alignment inside the existing `"2"` range. The range
   itself stays with 44/HC-R2-12. Cascade 49 DOES regenerate `app/src-tauri/Cargo.lock`, which
   HC-R2-12's dev-dependency addition also moves: MERGE ORDER — 49 merges first; cascade 44 is refuted at
   its root plan-QA cap with a blocker cycle and will be re-planned, and that re-plan re-derives
   `Cargo.toml` and `Cargo.lock` against merged `main`.

5. LLVM MATCHED PROBE INPUTS for PF-RUST-P-LLVM-COV, pre-seal, no backward build edge:
   `LLVM_COV=/Users/evanschultz/.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin/llvm-cov`,
   `LLVM_PROFDATA=/Users/evanschultz/.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin/llvm-profdata`,
   both present; that toolchain reports rustc 1.98.1 (48a229cea 2026-09-01). They match only a 1.98.1
   candidate: the probe must assert the candidate rustc version equals the toolchain that supplied these
   tools, or resolve the tools from the candidate toolchain itself.

6. EXECUTION LANE for the `PF-TOOL-*` driver self-tests, raised as BLOCKING by the tool-producer lens
   round (`docs/evidence/PF_S_TOOL_LENS_G2_OPUS_2026-09-11.md` and the G1/G3 Sol reports): the drivers run
   through `node` or `python3`, which `.claude/hooks/subagent_gate.py` refuses for a write-confined
   persona. Re-derived at bytes: `KNOWN_UNCONFINED_AGENTS` (`subagent_gate.py:705-708`) exempts
   `cas_rs_build`, `cas_fe_build` and `cas_probe`, and Sol runs through `codex exec`, outside the hook
   entirely. So THREE of the four lanes execute these checks: the builder authoring the driver, the probe
   consuming it, and the Sol build-QA falsification lens. Only the Opus proof twin cannot, and it grades
   from the recorded transcript and a static re-derivation, labelled SUSPECTED per methodology §6.3.
   THE GATE IS NOT WIDENED: its exemption is an exact-string match on a few pinned scripts, and a
   directory-prefix exemption would trade that property for a lane that already exists. Every
   `PF-TOOL-*` dispatch names its executing lane.

7. THE WORKFLOW INSTRUMENT IS `gh act` (DL-324, dev-ruled 2026-09-12), and the five instrument keys are
   disposed below on the research at `docs/evidence/PF_S_INSTRUMENT_OPTIONS_2026-09-12.md`, verified at
   our pinned commits. Each disposition STATES ITS BOUNDARY; a local act run is never evidence that
   hosted CI passes, nor the reverse.
   - CHECKOUT-NO-BIND — CLOSED. act SKIPS `actions/checkout` by default and copies the worktree, so the
     action's own code never runs; `--no-skip-checkout` makes it fetch for real. The no-bind route is
     `git url.insteadOf` pointing at a LOCAL BARE REPO — verified by execution, no socket and no
     network. `GITHUB_SERVER_URL=file://` is REFUTED by execution (WHATWG origin is `null`). Boundary:
     checkout strips that config key in a temp COPY of global config on its submodule leg only.
   - ACTION-CACHE-INSTRUMENT — CLOSED WITH A BOUND. Miss, hit and invalidation ARE observable: act
     starts its own cache server and injects `ACTIONS_CACHE_URL`, and both `setup-node@v4` and
     `rust-cache@v2` take their v1 branch on that variable alone. TWO BOUNDS, both stated in the
     records: that server BINDS A LISTENING SOCKET, so the run belongs to the developer or an
     explicitly authorized lane and NEVER to an agent (DL-324); and act emulates a service GitHub
     retired 2025-04-15, so hosted `cache-mode` scoping is NOT covered by any local run.
   - ACTION-ARTIFACT-INSTRUMENT — PARTLY CLOSED, AND ONE CLAUSE IS REFUTED. The byte round trip is
     observable with `--artifact-server-path` (socket bind, same lane rule). **HASH MISMATCH IS NOT
     OBSERVABLE UNDER act** — proven by absence with a positive control: act's proto carries no
     `Digest` field, so the expected hash is undefined. **And even hosted, a mismatch is a
     `core.warning`: the job STAYS GREEN.** Any acceptance asserting that a hash mismatch FAILS is
     wrong at both levels and is repaired, not waived.
   - ACTION-DRAFT-INSTRUMENT — CLOSED, and it also settles the boundary DL-323 left unruled: the
     boundary is tauri-action's own. OMIT `tagName` and `releaseId` and it BUILDS and uploads nothing
     ("skipping all uploads"). Containment for `action-gh-release` is `--env
     GITHUB_API_URL=https://api.invalid`, honoured in the shipped dist. TWO TRAPS the records must
     name: `-j publish-cli` drags in its whole `needs` closure, and **act AUTO-LOADS `./.secrets`**.
   - T4-FALLBACK-OBSERVER — CLOSED. Fully observable locally: three independently forceable branches in
     `install-action`'s `main.sh`, each with verbatim messages.
8. CARGO-DIST-INSTALL AND PF-RUST-P-BINSTALL REST ON A FALSE PREMISE. Re-derived by the orchestrator:
   **`binstall` appears NOWHERE in this repository** — `rg -i binstall .github/workflows/` returns
   nothing, and the workflows use `taiki-e/install-action@v2`, whose fallback is INTERNAL to the action.
   Every record asserting a "pinned cargo-binstall fallback" in OUR workflow describes configuration we
   do not have, and is re-scoped to install-action's own branches or retired.
9. THREE SIDE FINDINGS ROUTED AS REAL WORK, not noted and forgotten: five of nine action pins are at
   least one MAJOR behind with no `WHY` (a §2 72h violation, and cascade 49 is the cascade that owns
   pins); `ci.yml:22` and `release.yml:15` still point readers at `docs/DEPENDENCIES.md`, which DL-305
   DELETED; and **six of eight `release.yml` matrix legs SILENTLY SKIP under act while the run still
   reports green** — a false-green hazard that any act-based acceptance must exclude by naming the legs
   it actually exercised.
10. STILL OPEN after this pass: whether hosted sets `ACTIONS_CACHE_SERVICE_V2` today (answerable only
   by an env-print on a hosted run), the `remote.<name>.url` insteadOf indirection, which exact tool
   version triggers install-action's second fallback branch, and `-P macos-latest=-self-hosted`
   behaviour. Recorded as named unknowns, not as closed.
11. THE RESEARCH PASS EXECUTED NO ACTION. Four shell writes were denied by the permission hook and it
   did not route around them, so every claim above is source-verified or probe-verified, and the
   EXECUTED act runs for these instruments are still owed by the developer or an authorized lane.

12. COVERAGE-DISPATCH — DISPOSED, and the workflow already supports it. Re-derived at bytes:
   `.github/workflows/coverage.yml:19-23` triggers on `schedule` (cron 03:00) AND `workflow_dispatch`,
   and its header records it as BLOCKING where it runs. So the exact-bump coverage run needs no new
   trigger. THE OWNER IS THE ORCHESTRATOR, not a droplet and not the nightly schedule: after the pin
   wave lands and §2.1 reports `GATE_RESULT: PASS` on a quiet tree, the orchestrator pushes, then
   dispatches `coverage` against THAT EXACT SHA and watches the per-job conclusion. WHY not the
   nightly: a scheduled run uses the default branch at 03:00, which is not necessarily the bump SHA,
   so a green nightly is not evidence for the bump. WHY not a droplet: a builder cannot push, and
   dispatching a hosted run is an outward action reserved to the orchestrator (HYLLA §6). Contributors
   preview the same workflow locally with `gh act -W .github/workflows/coverage.yml` per DL-324, which
   is a preview and NOT a substitute for the pinned hosted run.

STILL THE DEVELOPER'S: nothing from this pass. DL-323 ruled WHY-JSON-LOCK, RELEASE-HOSTED and the
Cosmos capture scope; DL-324 ruled the instrument; disposition 7 settles the tauri draft boundary from
tauri-action's own behaviour rather than by ruling.
STILL THE PLANNER'S (routed to the repair pass): I1 image suite and architecture, I2 signed archive
URI, permitted action cache/artifact/draft instrumentation, cargo-dist install disposition, the
exact-bump coverage dispatch owner, and the seal-sweep MAJORs on chain width and scratch-probe scope.
