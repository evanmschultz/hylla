#!/bin/bash
# HYLLA.md §2.1 pre-push gate. Redirect to a log and read the GATE_RESULT token out of it —
# never read this through a pipeline or a trailing echo, because the shell's status becomes
# the echo's and a FAILING gate then reports exit 0.
set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
export GATE_TARGET=/private/tmp/hylla-gate   # STANDING + REUSED. Never mktemp -d — DL-167.
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_TEST_DEBUG=0
mkdir -p "$GATE_TARGET"
echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG"
echo "HEAD=$(git rev-parse --short HEAD)"

GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step test-doubles-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask test-doubles-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# Nextest does NOT run doctests, so a compile_fail seam lock never executes in the partitions above.
step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc --workspace
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size

# THE TWO BLIND SURFACES. app/src-tauri is workspace-EXCLUDED and Playwright is not a cargo target,
# so --workspace --all-features reports neither. Both have shipped breaks behind a green run.
step tauri-check env CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check \
  --manifest-path app/src-tauri/Cargo.toml --all-targets
step tauri-test  env CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo nextest run \
  --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
step e2e   env -C app pnpm test:e2e

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
fi
