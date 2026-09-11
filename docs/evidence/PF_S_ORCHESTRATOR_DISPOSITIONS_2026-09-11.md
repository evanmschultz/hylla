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

STILL THE DEVELOPER'S: WHY-JSON-LOCK, RELEASE-HOSTED, Cosmos capture scope.
STILL THE PLANNER'S (routed to the repair pass): I1 image suite and architecture, I2 signed archive
URI, permitted action cache/artifact/draft instrumentation, cargo-dist install disposition, the
exact-bump coverage dispatch owner, and the seal-sweep MAJORs on chain width and scratch-probe scope.
