#!/usr/bin/env bash
# The HYLLA.md §2.1 pre-push gate, as ONE committed script.
#
# WHY THIS IS A FILE AND NOT A COMMAND LIST: a hand-written gate is short by exactly the tier
# whoever typed it forgot. Measured 2026-09-08 — the coverage step was omitted while its own
# llvm-tools workaround was being set up two lines above, and the run still printed
# GATE_RESULT: PASS. A tier that is absent must be as loud as a tier that failed.
#
# EVERY TIER RUNS UNLESS EXPLICITLY NAMED IN GATE_SKIP. A skip is a REPORTED SKIP: it appears in
# the verdict line, so a reader can never mistake a short gate for a complete one.
#   GATE_SKIP="e2e coverage" bash .claude/skills/cascade/gate.sh
#
# Read the GATE_RESULT token out of the log. NEVER read the exit status through a pipeline or a
# trailing echo — measured: a wrapper ending `; echo "exit=$?"` reported 0 over a FAILING gate,
# because the shell's status was the echo's.

set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
# The standing gate dirs live under the declared scratch root (CASCADE_SCRATCH_ROOT plus its
# init-root marker; `reap.py where`). An explicit GATE_TARGET / GATE_TAURI_TARGET still wins.
if [ -z "${GATE_TARGET:-}" ] || [ -z "${GATE_TAURI_TARGET:-}" ]; then
  _SCRATCH_ROOT="$(python3 -B "$(dirname "$0")/reap.py" root)" || {
    echo "GATE_RESULT: VOID — no valid scratch root: declare CASCADE_SCRATCH_ROOT (initialised by reap.py init-root), or GATE_TARGET and GATE_TAURI_TARGET"
    exit 1
  }
fi
export GATE_TARGET="${GATE_TARGET:-$_SCRATCH_ROOT/hylla-gate}"
export GATE_TAURI_TARGET="${GATE_TAURI_TARGET:-$_SCRATCH_ROOT/hylla-gate-tauri}"
# A gate dir runs full-workspace suites where almost nothing is reused, so incremental is pure
# cache cost here — worth ~22 GB. TEST_DEBUG only: CARGO_PROFILE_DEV_DEBUG is a no-op because the
# manifest's [profile.dev.package."*"] override outranks the env var.
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_TEST_DEBUG=0

# Homebrew's rustc shadows rustup's and kills the coverage step with a message naming the WRONG
# cause ("failed to find llvm-tools-preview" — it is installed). Point the tools at the rustup
# toolchain for this invocation. Instrumenting with one toolchain and profdata'ing with another
# can yield wrong coverage, so this is a workaround; the real fix is PATH order in the shell.
_RUSTUP_BIN="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin"
[ -x "$_RUSTUP_BIN/llvm-cov" ] && export LLVM_COV="$_RUSTUP_BIN/llvm-cov"
[ -x "$_RUSTUP_BIN/llvm-profdata" ] && export LLVM_PROFDATA="$_RUSTUP_BIN/llvm-profdata"

mkdir -p "$GATE_TARGET"
GATE_SKIP="${GATE_SKIP:-}"
FAILURES=""
SKIPPED=""
RAN=0

# A tier is either RUN or explicitly SKIPPED — there is no third state in which it silently
# does not appear.
step() {
  local name="$1"; shift
  case " $GATE_SKIP " in
    *" $name "*) SKIPPED="$SKIPPED $name"; echo "=== SKIP $name (named in GATE_SKIP) ==="; return;;
  esac
  echo "=== $name ==="
  RAN=$((RAN + 1))
  "$@" || FAILURES="$FAILURES\n  FAILED: $name"
}

echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG"
echo "GATE_SKIP='$GATE_SKIP'"

step env-guard         env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step test-doubles-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask test-doubles-guard
step fmt               cargo fmt --all -- --check
step clippy            env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings
step discovery         env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

for N in 1 2 3 4 5 6; do
  step "partition-$N" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# nextest DOES NOT RUN DOCTESTS, so a compile_fail seal proving an API cannot be misused from
# outside the crate never executes in the partitions above.
step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc --workspace
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size

# THE BLIND SURFACES. app/src-tauri is EXCLUDED from the workspace, and Playwright is not a cargo
# target at all, so --workspace --all-features reports on neither. `check` COMPILES test targets
# and never RUNS them: a green check over a red suite is measured, so the run is what counts.
step tauri-check env CARGO_TARGET_DIR="$GATE_TAURI_TARGET" cargo check \
  --manifest-path app/src-tauri/Cargo.toml --all-targets
step tauri-test  env CARGO_TARGET_DIR="$GATE_TAURI_TARGET" cargo nextest run \
  --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
step e2e env -C app pnpm test:e2e

echo
echo "TIERS RUN: $RAN"
# THE TOKEN CARRIES THE TRUTH. A short gate gets its OWN verdict word, because `PASS` beside a
# skip list is read as PASS and the list is not read at all — the first draft of this script
# printed PASS over TIERS RUN: 0, which is the defect the whole file exists to prevent.
if [ -n "$FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$FAILURES"
  exit 1
fi
if [ "$RAN" -eq 0 ]; then
  echo "GATE_RESULT: VOID — zero tiers ran, this run is evidence of nothing"
  exit 1
fi
if [ -n "$SKIPPED" ]; then
  echo "GATE_RESULT: PARTIAL — skipped:$SKIPPED"
  echo "PARTIAL IS NOT A PASS. Push authorization requires GATE_RESULT: PASS."
  exit 1
fi
echo "GATE_RESULT: PASS"
