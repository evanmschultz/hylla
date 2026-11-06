#!/usr/bin/env bash
# The local pre-push gate. Run it from the checkout root: `bash .claude/tools/gate.sh`.
# `GATE_RESULT: PASS` with exit 0 is the ONLY pass. Never end it `|| echo`, and never pipe it to
# `tail`: both swallow the failure and report a false green.
# A lane sets GATE_NAME=hylla-gate-lane-<job> and GATE_BASE=main first (`lanes.py env` prints them).
# xtask's gate_map tests and the .claude/tools suites read this file as data.
set -o pipefail
GATE_DONE=0
trap '[ "$GATE_DONE" = 1 ] || { echo "GATE_RESULT: FAIL (the recipe ended before its verdict)"; exit 1; }' EXIT
export PATH="$HOME/.cargo/bin:$PATH"
# The declared, initialised scratch root (DL-350 item 1); refuses loudly when undeclared.
GATE_ROOT="$(python3 -B .claude/tools/reap.py root)" || exit 1
# The build dirs. A push uses the three standing `hylla-gate` dirs. A lane sets
# GATE_NAME=hylla-gate-lane-<job>, the dirs `lanes.py new` minted, so it builds on its own.
GATE_NAME="${GATE_NAME:-hylla-gate}"
export GATE_TARGET="$GATE_ROOT/$GATE_NAME"   # STANDING + REUSED. Never mktemp -d — DL-167.
GATE_TAURI="$GATE_ROOT/$GATE_NAME-tauri"
GATE_MOBILE="$GATE_ROOT/$GATE_NAME-mobile"
# The two CARGO_* exports below are a lane's profile env too: `PROFILE_ENV` in
# .claude/tools/lanes.py, which seeds build under and `lanes.py env` prints. lanes_test fails when
# they differ, since a unit built under one shares nothing with a unit built under the other.
# CARGO_INCREMENTAL=0: a gate dir runs full-workspace suites where almost nothing is reused, so
# incremental is pure cache cost here. Worth ~22 GB; see §11.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only. CARGO_PROFILE_DEV_DEBUG is a NO-OP here — the manifest's
# [profile.dev.package."*"] override outranks the env var (§11). COST: a failing gate gives a
# symbol-only backtrace; re-run without this var, or in the workspace target/, to debug.
export CARGO_PROFILE_TEST_DEBUG=0
# pdfium for every real-loader test (`hylla_test_support::pdfium`): the integration checkout's
# gitignored vendor/pdfium/lib, which a lane borrows. REQUIRED here, so a missing library FAILS
# those tests; nextest would count their skip as a pass.
PDFIUM_TEST_LIB_DIR="${PDFIUM_TEST_LIB_DIR:-$(python3 -B .claude/tools/lanes.py pdfium-dir)}" || exit 1
export PDFIUM_TEST_LIB_DIR PDFIUM_TEST_REQUIRED=1
# This recipe runs as an ordinary user on a file system that obeys permission bits, so a test that
# proves "nothing was read" by a mode-000 folder (`hylla_test_support::file_modes`) FAILS here
# rather than skipping. Never set it where tests run as root, as in an act container.
export FILE_MODES_TEST_REQUIRED=1
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG PDFIUM_TEST_LIB_DIR=$PDFIUM_TEST_LIB_DIR"
GATE_FAILURES=""
GATE_SKIPS=""
# This run's load-flake ledger (DL-600 items 2-3). The vitest, real-app, e2e and tool-suites steps re-run a test that only
# timed out alone, twice (`cargo xtask gate-flakes`; `cargo xtask tool-suites --run` for the tool
# suites); each one that passed both is written
# here, and the verdict and the stamp name it.
GATE_FLAKES="$GATE_TARGET/gate-flakes/$(date +%s)-$$"
# The xtask the plan below builds. Each step logs the machine's load at its start and its end, read
# by it, so a timeout can be judged against the load it ran under.
GATE_XTASK="$GATE_TARGET/debug/xtask"
step() { echo "=== $1 ==="; local s=$1; shift; "$GATE_XTASK" gate-flakes load "$s: start" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load at $s's start"; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; "$GATE_XTASK" gate-flakes load "$s: end" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load at $s's end"; }

# THE DL-440 MAP decides every tier below (`cargo xtask gate-plan`, §2.1 above). It prints each
# changed path, what it selects, and every tier as RUN or SKIP with the reason. A plan that fails
# or stops short fails the gate before anything runs.
# The heavy tiers a hosted job runs are left to the pull request's CI and named as skipped;
# GATE_HEAVY=<tier,...|all> runs them here as well (DL-676 items 2-3). A tier a passing gate already
# ran on this exact clean tree is skipped and names its stamp (DL-676 item 4); GATE_NO_STAMPS=1 runs
# it anyway.
GATE_PLAN="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --shell ${GATE_BASE:+--base "$GATE_BASE"} ${GATE_HEAVY:+--heavy "$GATE_HEAVY"} ${GATE_NO_STAMPS:+--no-stamps})" || { echo "GATE_RESULT: FAIL (no plan)"; exit 1; }
eval "$GATE_PLAN"
[ "${GATE_PLAN_DONE:-}" = 1 ] || { echo "GATE_RESULT: FAIL (plan incomplete)"; exit 1; }
# A tier the plan does not decide RUNS: only the map skips a tier, and each skip is named. Every tier
# that runs is listed in GATE_RAN, which a passing gate records against GATE_TREE at the end.
GATE_RAN=""
GATE_REALAPP_SKIP_NOTE=""
runs() {
  local run="GATE_RUN_${1//-/_}" why="GATE_WHY_${1//-/_}"
  if [ "${!run:-1}" != 0 ]; then GATE_RAN="${GATE_RAN:+$GATE_RAN,}$1"; return 0; fi
  echo "=== SKIPPED TIER: $1 — ${!why} ==="
  GATE_SKIPS="$GATE_SKIPS\n  SKIPPED: $1 — ${!why}"
  return 1
}

# FIRST, because it is seconds and it decides whether the rest is worth spending. NETWORK-BOUND
# (`git ls-remote`), which is why it is a PRE-PUSH step and NOT in `cargo xtask ci` — offline there
# would turn an infrastructure condition into a merge block. It FAILS CLOSED: an unreachable remote,
# an unparseable tag, a `rev`/branch pin, or an empty owned set are all UNKNOWN, and unknown is not
# a pass.
runs owned-pins && step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
# Hosted CI's lint job through its own entry point, minus its whole-workspace clippy: fmt,
# env-guard, test-doubles-guard, exact pins, the hook suites, and the only tier that runs
# cargo-deny's duplicate-version bans, so a lockfile that quietly gains a second generation of a
# crate fails here and not first on GitHub. Hosted CI's lint keeps the workspace clippy.
runs lint && step lint env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job lint-no-clippy
# The machine-path scan reads every tracked file; `tool-suites` runs it with the rest when selected.
runs local-only && step local-only python3 -B .claude/tools/local_only_test.py
# clippy, discovery and the partitions build the whole workspace with every feature, as the seed
# does (`STEPS` in .claude/tools/lanes.py), so only what the change touched compiles. The partitions
# then run only the packages the plan reached (GATE_TEST_SCOPE, a nextest filterset).
runs clippy && step clippy env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --workspace --all-targets --all-features -- -D warnings
runs discovery && step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

if runs tests; then
  for N in $(seq 1 "$GATE_PARTITIONS"); do
    step "partition $N/$GATE_PARTITIONS" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
      "${GATE_TEST_SCOPE[@]}" --all-features --partition "count:$N/$GATE_PARTITIONS" \
      --test-threads=8 --no-fail-fast
  done
fi
# xtask's suite holds the gate's own configuration to every package's source; `tests` runs it with
# the workspace when every tier runs.
runs gate-tests && step gate-tests env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run -p xtask --no-fail-fast

# NEXTEST DOES NOT RUN DOCTESTS, so a `compile_fail` seal proving an API cannot be
# misused from outside the crate never executes in the partitions above. Doctests
# compile as EXTERNAL crates, which is exactly why they are the right instrument
# for a seam lock and exactly why they are invisible here without this step.
# The rustdoc check rides the same scope, under the flags hosted CI's lint job uses
# (`RUSTDOC_FLAGS` in xtask/src/ci_job.rs): every intra-doc link resolves, private ones included.
# It reuses the check builds the clippy tier left in GATE_TARGET and writes only its `doc` dir.
if runs doctests; then
  step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc "${GATE_DOC_SCOPE[@]}"
  step rustdoc env CARGO_TARGET_DIR="$GATE_TARGET" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --all-features --no-deps "${GATE_DOC_SCOPE[@]}"
fi
# The plan always skips coverage (DL-591): `cargo xtask ci` and the weekly workflow run it.
runs coverage && step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
runs size && step size env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size
runs feature-checks && step feature-checks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask feature-checks
# The partitions above skip crates/hylla-foundation (nextest default-filter): it is red BY DESIGN
# until the founding behaviours exist (DL-348 item 10). This step is its gate — a listed test that
# passes, or an unlisted one that fails, is red. Needs the declared language servers on PATH.
runs foundation && step foundation env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask foundation

# The .claude/tools suites: hosted CI does not run them (DL-533 item 5), so this is their only gate.
# Each runs with XTASK_TOOL_SUITES_REQUIRE_REAL=1, so a real tier behind a stand-in RUNS or fails: the
# declare and pair suites build this checkout's wdio desktop per identity in "$GATE_TAURI/desktops"
# and launch it in the background. Every SKIP line a suite still prints is named again at the end.
# First, on macOS, it runs `lanes.py shared-app --base main`: main's shared wdio desktop
# (`hylla-shared-app`), built only when main moved, for the pair suite's shared tier, which fails
# under REQUIRE where that build is not current. One shared build per main commit, in this run's
# queue budget; a failed build fails the step.
runs tool-suites && step tool-suites env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tool-suites --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
# `frontend-static` through the SAME entry point hosted CI calls: tsc over src and e2e, biome lint
# and format, and `licence lists current`. The vitest steps run each project's binary as
# `ci-job frontend-unit` does, narrowed by the plan to `vitest related` where it can be, through
# `gate-flakes`, which reads vitest's JSON report and re-runs only a timeout. All need
# `pnpm install --frozen-lockfile` in app/ AND mobile/.
runs frontend-static && step frontend-static env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job frontend-static
runs vitest-app && step vitest-app env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes vitest-app --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" -- "${GATE_VITEST_APP[@]}"
runs vitest-mobile && step vitest-mobile env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes vitest-mobile --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" -- "${GATE_VITEST_MOBILE[@]}"

# THE TWO TAURI CRATES, outside the workspace and so blind to every `--workspace` step. Each runs
# when the change reaches it through a path dependency. Clippy COMPILES test targets and never
# RUNS them: a green check over a red suite is measured, so the run is what counts here.
if runs tauri-clippy; then
  step tauri-fmt env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask fmt-manifest app/src-tauri/Cargo.toml
  step tauri-clippy env CARGO_TARGET_DIR="$GATE_TAURI" cargo clippy --locked \
    --manifest-path app/src-tauri/Cargo.toml --all-targets -- -D warnings
  step tauri-rustdoc env CARGO_TARGET_DIR="$GATE_TAURI" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --manifest-path app/src-tauri/Cargo.toml --no-deps
fi
runs tauri-test && step tauri-test env CARGO_TARGET_DIR="$GATE_TAURI" cargo nextest run \
  --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
if runs mobile-clippy; then
  step mobile-fmt env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask fmt-manifest mobile/src-tauri/Cargo.toml
  step mobile-clippy env CARGO_TARGET_DIR="$GATE_MOBILE" cargo clippy --locked \
    --manifest-path mobile/src-tauri/Cargo.toml --all-targets -- -D warnings
  step mobile-rustdoc env CARGO_TARGET_DIR="$GATE_MOBILE" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --manifest-path mobile/src-tauri/Cargo.toml --no-deps
fi
runs mobile-test && step mobile-test env CARGO_TARGET_DIR="$GATE_MOBILE" cargo nextest run --locked \
  --manifest-path mobile/src-tauri/Cargo.toml --no-fail-fast
# THE REAL-APP FILES TIER (DL-435 item 4): the front end's boundary fakes (`FakeDisk`,
# `FakeAttachments`) checked call for call against the real desktop, and a real AppKit mouse
# drag. `real_app_files` starts the app IN THE BACKGROUND on a throwaway home and data dir and
# runs `app/tests/real-app/{explorer,attachments,markup}.test.ts` on it; a skipped spec fails it.
# `real_app_terminals` runs `terminals.test.ts` on an app of its own: it takes the app's focus and
# windows, which broke the file specs when vitest ran them beside it in one app.
# `real_app_type_look` runs `type-look.test.ts` on an app of its own, its board seeded first: it
# measures each text role's glyphs off screenshots and changes the window's base size as it goes.
# `real_app_terminal_drop` drops files on a real terminal through AppKit, a staged screenshot
# the drag removes among them, and reads what the shell was typed and the kept copy's bytes.
# `real_app_terminal_paste` pastes into a real terminal by Cmd+V and by the terminal's right-click
# Paste, then a copied file and a copied picture, and reads what the program in the shell got. It
# pastes from the app's private pasteboard and fails if the system clipboard's change count moved.
# `real_app_card_drop` drops files on an open board card, one of them while a comment is
# still sending, and reads the files waiting in the box and the saved copies.
# `real_app_card_drop_entropy` drops on a card the careless ways (forty at once, a folder, 100 MB,
# one file five times, a drag whose card closes under it), then relaunches on the same data and
# home and checks the project, the thread and a new drop are all still there.
# `real_app_board_specs` runs `app/tests/real-app/{board,board-send,compose,links,atpicker,board-control}.test.ts`, each on an
# app of its own, one after another, then `links-relaunch-{before,after}.test.ts` on one app that
# quits and relaunches under the same identity and data, then `quit-flush-{before,after}.test.ts`
# the same way, four times: a localStorage key and a comment draft's board copy written just before
# an answered quit, each with a control quitting 3 s later; the board specs' orchestrator writes through `hylla serve` on
# that app's data dir, with the app binary as the CLI. The gate excludes the standalone full-links,
# Show N more and newest-first entries: the six-spec loop already runs their cases. Their standalone
# entry points remain available for diagnosis and stay in nextest's painting-window group.
# This removes the gate's repeated fresh-process and order contexts for those cases; it does not
# prove order independence. Isolated and alternate-order real-app runs supply that separate evidence.
# `board-meaning.test.ts` is in no tier: it
# needs an embedding key in the app's environment, and this launcher passes environment through
# `open`'s argv, where a secret never goes.
# `real_app_board_control` holds two tests, each calling commands over the real IPC as the
# client's Tauri arm sends them and reading the stores after:
# `real_app_board_control_reaches_the_stores_over_ipc` calls every board-control command, and
# `real_app_client_commands_reach_the_stores_over_ipc` calls the client's other commands: the
# card and board reads and writes, files and their trust, harness and model settings, the
# workflow events, and an ingest the app refuses.
# `real_app_update_keeps_shells` opens a terminal, asks the app to update now, makes its
# executables new files, relaunches it, and needs the same shell running in the new daemon; its
# twin kills the daemon in between and needs that check to fail.
# `real_app_every_quit_asks` sends Cmd-Q, the menu's Quit, the Dock's quit event and the window's
# close through AppKit, needs "Quit Hylla?" for each with the app still running, and needs its
# Quit to end the app with the terminal service and its shell still running; Cmd-Q with the main
# window minimised behind Settings must bring it back in front to ask, the app never made active.
# `real_app_exit_failure_visual` holds layout writes at a page-local IPC fault, then rejects them:
# quit and update must show an inline alert and keep keyboard Cancel or Not now usable. It writes
# screenshots and axe results under HYLLA_REALAPP_SHOT_DIR for review.
# `real_app_settings_request` asks for a settings change through `hylla serve`, quits the app
# through its own exit, relaunches it and approves in the UI: the change applies exactly once.
# `real_app_private_webkit_call` reads the WebDriver build's binary for the private WebKit setter
# that keeps a parked test window's page visible; the Tauri tier reads the plain build for it, and
# a shipped build must lack it.
# `real_app_parked_frames` paints the parked main and Settings windows a new colour each round and
# checks the screenshot shows it, with AppKit's occlusion read beside each round.
# The binary embeds the front end, so the front end is built first. The WebDriver build shares
# the Tauri dir: features are part of cargo's unit hash, so neither build evicts the other's
# artifacts, and this step runs after `tauri-test` so its binary is the one at the path.
# A checkout that differs from the base's TIP only in what the map calls prose or front end runs
# real-app and e2e on the base's shared prebuilt binaries and compiles no Rust (DL-591 item 3):
# `shared` here, else `lane`. The map's xtask builds in the gate's own dir.
GATE_BACKEND="$(env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-backend --checkout . --base "$GATE_BACKEND_COMMIT")" \
  || { echo "GATE_RESULT: FAIL (no backend decision)"; exit 1; }
GATE_REALAPP_FILTER='test(real_app_files) | binary(real_app_terminals) | binary(real_app_type_look) | binary(real_app_terminal_drop) | binary(real_app_terminal_paste) | binary(real_app_card_drop) | binary(real_app_card_drop_entropy) | binary(real_app_board_control) | binary(real_app_board_specs) & not test(=real_app_board_column_readiness_passes_against_the_real_desktop) & not test(=real_app_links_pass_against_the_real_desktop) & not test(=real_app_links_show_more_passes_against_the_real_desktop) | binary(real_app_settings_request) | binary(real_app_update_keeps_shells) | binary(real_app_every_quit_asks) | binary(real_app_exit_failure_visual) | binary(real_app_private_webkit_call) | binary(real_app_parked_frames)'
if runs real-app; then
  export HYLLA_REALAPP_SHOT_DIR="${HYLLA_REALAPP_SHOT_DIR:-$GATE_ROOT/hylla-evidence-exit-failure/$GATE_NAME}"
  step real-app-evidence mkdir -p "$HYLLA_REALAPP_SHOT_DIR"
  step real-app-frontend env -C app pnpm build
  # `gate-flakes real-app` runs the filter once under nextest's `gate-flakes` profile, reads its
  # JUnit report, then re-runs only a timeout alone, twice, by its binary id and name. It is the
  # xtask the plan built in "$GATE_TARGET", so no xtask build lands in the Tauri dir.
  if [ "$GATE_BACKEND" = shared ]; then
    GATE_REALAPP_SKIP_REPORT="$GATE_FLAKES/real-app-skipped.txt"
    step real-app-skip-report mkdir -p "$GATE_FLAKES"
    step real-app-files env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-tier real-app --checkout . \
      --base "$GATE_BACKEND_COMMIT" --filter "$GATE_REALAPP_FILTER" --embedded-tests "$GATE_REALAPP_EMBEDDED" --skip-report "$GATE_REALAPP_SKIP_REPORT" \
      -- "$GATE_XTASK" gate-flakes real-app --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
    if [ ! -f "$GATE_REALAPP_SKIP_REPORT" ]; then
      GATE_FAILURES="$GATE_FAILURES\n  FAILED: missing shared real-app skip report"
    elif [ -s "$GATE_REALAPP_SKIP_REPORT" ]; then
      GATE_RAN=",$GATE_RAN,"
      GATE_RAN="${GATE_RAN/,real-app,/,real-app-shared-partial,}"
      GATE_RAN="${GATE_RAN#,}"
      GATE_RAN="${GATE_RAN%,}"
      while IFS= read -r skipped; do
        GATE_SKIPS="$GATE_SKIPS\n  $skipped"
        GATE_REALAPP_SKIP_NOTE="$GATE_REALAPP_SKIP_NOTE [$skipped]"
      done < "$GATE_REALAPP_SKIP_REPORT"
    fi
  else
    step real-app-files env CARGO_TARGET_DIR="$GATE_TAURI" \
      HYLLA_REALAPP_BIN="$GATE_TAURI/debug/hylla-app" "$GATE_XTASK" gate-flakes real-app \
      --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" --filter "$GATE_REALAPP_FILTER" \
      --junit app/src-tauri/target/nextest/gate-flakes/junit.xml -- cargo nextest run \
      --manifest-path app/src-tauri/Cargo.toml --features wdio,tauri/custom-protocol \
      --run-ignored only --no-fail-fast
    step real-app-policy env CARGO_TARGET_DIR="$GATE_TARGET" \
      HYLLA_POLICY_APP_BIN="$GATE_TAURI/debug/hylla-app" cargo nextest run --locked \
      -p hylla-cli --test policy_mint_board --run-ignored only \
      -E 'test(=the_app_host_serves_the_board_gate_and_channel)' --no-fail-fast
  fi
fi
# `test:e2e` type-checks only the e2e project; the src project is `frontend-static`'s, above. Its
# devserver sits on hylla-fe-api, so a change reaching that crate runs it (DL-440 item 4).
if runs e2e; then
  # Caller-supplied binaries cannot prove the backend of this head.
  if [ -n "${HYLLA_E2E_PREBUILT_DIR:-}" ]; then
    printf 'GATE_RESULT: FAIL (unmanaged HYLLA_E2E_PREBUILT_DIR)\n'
    exit 1
  fi
  if [ "${HYLLA_E2E_REUSE_SERVER:-}" = 1 ]; then
    printf 'GATE_RESULT: FAIL (unmanaged HYLLA_E2E_REUSE_SERVER)\n'
    exit 1
  fi
  E2E_FAILURES_BEFORE="$GATE_FAILURES"
  # `gate-flakes e2e` runs what `pnpm test:e2e` runs, each config with Playwright's JSON report,
  # then re-runs only a timeout. On a shared backend it runs inside `gate-tier`, which holds the
  # prebuilt binaries, as the xtask the plan built in "$GATE_TARGET".
  if [ "$GATE_BACKEND" = shared ]; then
    step e2e env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-tier e2e --checkout . --base "$GATE_BACKEND_COMMIT" \
      -- "$GATE_TARGET/debug/xtask" gate-flakes e2e --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
  else
    step e2e env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes e2e --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
  fi
  # Only this completed, unfiltered full command can prove the local matrix ran. A test in it that
  # timed out counts only after it passed alone twice; the stamp names it.
  case ",${GATE_HEAVY:-}," in
    *,e2e,*|*,all,*)
      if [ "$GATE_FAILURES" = "$E2E_FAILURES_BEFORE" ]; then
        GATE_RAN="${GATE_RAN:+$GATE_RAN,}e2e-full"
      fi
      ;;
  esac
fi

# LAST, after every suite: a .profraw or a nested .hylla/ dir in the tree is a run that wrote
# where it should not. Both are gitignored, so git status never shows them.
runs tree-leaks && step tree-leaks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tree-leaks

[ -n "$GATE_SKIPS" ] && printf 'GATE_SKIPPED:%b\n' "$GATE_SKIPS"
# A PASS records the tiers it ran against the clean tree it started on (DL-676 item 4), and that
# record is what `land.py pr` asks for before it opens a pull request. A tree that moved during the
# run fails the gate: its tests read bytes no tree id names. A run that started with changes records
# nothing and says so. The record and the verdict both name every load flake re-run (DL-600).
GATE_FLAKE_NOTE="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes note --run "$GATE_FLAKES")" \
  || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load-flake ledger in $GATE_FLAKES"
[ -z "$GATE_FAILURES" ] && step stamp env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --record --tree "$GATE_TREE" --gate "$GATE_NAME" --tiers "$GATE_RAN" --scope "$GATE_STAMP_SCOPE" --head "$GATE_HEAD" --flakes "$GATE_FLAKES"
GATE_DONE=1
if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS$GATE_FLAKE_NOTE$GATE_REALAPP_SKIP_NOTE"
fi
