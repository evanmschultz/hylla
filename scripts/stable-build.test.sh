#!/bin/bash
# Test stand-ins are called by the script, and each test is a subshell on purpose.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for scripts/stable-build.sh: its refusals and the order of its build commands. Plain bash;
# it needs git, perl and plutil, which macOS has.
#
#   bash scripts/stable-build.test.sh [part of a test name]
#
# With a word, only the tests whose names hold it run.
#
# It sources the script, which then defines its functions and runs nothing. Each test makes its
# own folder under one mktemp -d root and removes it when it ends; the root goes on exit. HOME
# points into the root. A test's checkout is a real git repository made in its folder, so the
# commit and clean checks run real git. Stand-ins replace the rest: `cargo` and `pnpm` on a PATH
# that holds only the test's own bin folder and /usr/bin and /bin, the lane tool by LANE_TOOL,
# and the Tauri command in the checkout's app/node_modules. Each writes its folder and its words to
# a calls file. LANE_BUILD_VOLUME names a folder in the test's own folder as the build volume. So
# no test reaches a real cargo, a real lane tool or a real build volume, and none builds.
#
# Not covered: a real build, and whether the Tauri command puts the bundle in the folder
# `cargo metadata` names in app/src-tauri.
set -uo pipefail

case "$(uname -s)" in
  Darwin) ;;
  *) echo "macOS only: the script uses BSD tools and plutil"; exit 2 ;;
esac

HERE="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
SCRIPT="$HERE/stable-build.sh"

ROOT_MADE="$(mktemp -d "${TMPDIR:-/tmp}/stable-build-test.XXXXXX")" || exit 2
ROOT="$(cd -P -- "$ROOT_MADE" && pwd -P)" || exit 2
case "$ROOT" in
  /?*/stable-build-test.*) ;;
  *) echo "unexpected temp root: $ROOT"; exit 2 ;;
esac
trap 'rm -rf -- "$ROOT"' EXIT

export HOME="$ROOT/no-home"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid

ONLY="${1:-}"
# No positional arguments reach the sourced file.
set --
# shellcheck source=stable-build.sh
. "$SCRIPT"

fail() { echo "  $*"; exit 1; }
want_rc() { test "$1" = "$2" || fail "exit code $1, wanted $2"; }
want_out() { grep -qF -- "$1" "$OUT" || fail "output lacks: $1"; }
want_no_call() { ! grep -qF -- "$1" "$CALLS" || fail "called: $1"; }

# Each test runs in its own subshell and calls this first: a clean checkout at one commit, the
# stand-ins, and build folders in the test's build volume.
setup() {
  CASE="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  trap 'rm -rf -- "$CASE"' EXIT
  OUT="$CASE/out"
  export CALLS="$CASE/calls"
  : > "$CALLS"
  CO="$CASE/co"
  mkdir -p "$CO/app/src-tauri" "$CO/app/node_modules/.bin" "$CASE/bin" "$CASE/vol" || exit 99
  printf 'node_modules/\n.hylla/\n' > "$CO/.gitignore"
  printf 'stable\n' > "$CO/README"
  printf '[package]\n' > "$CO/app/src-tauri/Cargo.toml"
  git -C "$CO" init -q && git -C "$CO" add -A && git -C "$CO" commit -q -m first || exit 99
  SHA="$(git -C "$CO" rev-parse HEAD)" || exit 99
  export LANE_BUILD_VOLUME="$CASE/vol"
  export FAKE_WORK_DIR="$CASE/vol/hylla-build-wt-stable"
  export FAKE_TAURI_DIR="$CASE/vol/hylla-build-wt-stable-tauri"
  stand_ins
  LANE_TOOL="$CASE/bin/lane"
  PATH="$CASE/bin:/usr/bin:/bin"
  test "$(command -v cargo)" = "$CASE/bin/cargo" || { echo "REFUSING: cargo is not the stand-in"; exit 99; }
  test "$(command -v pnpm)" = "$CASE/bin/pnpm" || { echo "REFUSING: pnpm is not the stand-in"; exit 99; }
}

stand_ins() {
  cat > "$CASE/bin/cargo" <<'EOF'
#!/bin/bash
printf '%s | cargo %s\n' "$(pwd -P)" "$*" >> "$CALLS"
case "$1" in
  metadata)
    case "$(pwd -P)" in */app/src-tauri) d="$FAKE_TAURI_DIR" ;; *) d="$FAKE_WORK_DIR" ;; esac
    printf '{"packages":[],"target_directory":"%s"}\n' "$d" ;;
  build)
    test -z "${FAKE_BUILD_FAIL:-}" || exit 101
    mkdir -p "$FAKE_WORK_DIR/release" && printf 'program' > "$FAKE_WORK_DIR/release/hylla" &&
      chmod +x "$FAKE_WORK_DIR/release/hylla" || exit 1
    if test -n "${FAKE_BUILD_TOUCHES:-}"; then printf 'changed\n' >> "$FAKE_BUILD_TOUCHES"; fi ;;
  *) exit 99 ;;
esac
EOF
  cat > "$CASE/bin/pnpm" <<'EOF'
#!/bin/bash
printf '%s | pnpm %s\n' "$(pwd -P)" "$*" >> "$CALLS"
EOF
  cat > "$CASE/bin/lane" <<'EOF'
#!/bin/bash
printf '%s | lane %s\n' "$(pwd -P)" "$*" >> "$CALLS"
if test -n "${FAKE_LANE_REFUSE:-}"; then
  echo "lane: refused: the worktrunk hooks are not approved (stand-in)"
  exit 77
fi
echo ".hylla/cargo-build.toml names $FAKE_WORK_DIR (stand-in)"
EOF
  cat > "$CO/app/node_modules/.bin/tauri" <<'EOF'
#!/bin/bash
printf '%s | tauri %s\n' "$(pwd -P)" "$*" >> "$CALLS"
c="$FAKE_TAURI_DIR/release/bundle/macos/Hylla.app/Contents"
mkdir -p "$c/MacOS" || exit 1
printf 'app' > "$c/MacOS/Hylla" && chmod +x "$c/MacOS/Hylla" || exit 1
if test -z "${FAKE_NO_SESSIONS:-}"; then printf 'daemon' > "$c/MacOS/hylla-sessions"; fi
cat > "$c/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>0.0.17</string></dict></plist>
PLIST
EOF
  chmod +x "$CASE/bin/cargo" "$CASE/bin/pnpm" "$CASE/bin/lane" "$CO/app/node_modules/.bin/tauri" || exit 99
}

# Runs the script's main in a subshell; its output goes to OUT and its exit code to RC.
run() {
  (build_main "$@") > "$OUT" 2>&1
  RC=$?
}

t_b_no_default_volume_mounted_stops_before_building() (
  setup
  unset LANE_BUILD_VOLUME
  BUILD_VOLUMES="$CASE/HyllaBuild $CASE/Theseus"
  run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 2
  want_out "ABORT: no build volume ($BUILD_VOLUMES) is mounted; nothing built"
  want_no_call "cargo build"
  want_no_call "tauri build"
)

t_a_either_default_volume_can_be_the_only_mount() (
  setup
  test "$BUILD_VOLUMES" = '/Volumes/HyllaBuild /Volumes/Theseus' || fail "default volumes: $BUILD_VOLUMES"
  unset LANE_BUILD_VOLUME
  BUILD_VOLUMES="$CASE/HyllaBuild $CASE/Theseus"
  local mounted
  for mounted in $BUILD_VOLUMES; do
    ln -s "$CASE/vol" "$mounted" || fail "cannot stand in for $mounted"
    run --as orch1 --commit "$SHA" "$CO"
    want_rc "$RC" 0
    want_out "build volumes, from the lane tool's list: $CASE/vol"
    unlink "$mounted" || fail "cannot detach $mounted"
  done
)

t_a_the_prepared_build_runs_its_commands_in_order() (
  setup
  run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 0
  local want got
  want="$CO | lane prepare --as orch1 $CO
$CO | cargo metadata --format-version 1 --no-deps --locked
$CO/app/src-tauri | cargo metadata --format-version 1 --no-deps --locked
$CO/app | pnpm install --frozen-lockfile
$CO | cargo build --release --locked -p hylla-cli
$CO/app | tauri build --bundles app -- --locked"
  got="$(cat "$CALLS")"
  test "$got" = "$want" || fail "calls:
$got
wanted:
$want"
  want_out "build volume, from LANE_BUILD_VOLUME: $CASE/vol"
  want_out "build folder (workspace): $FAKE_WORK_DIR"
  want_out "build folder (Tauri): $FAKE_TAURI_DIR"
  want_out "BUILT from commit $SHA, version 0.0.17, unsigned"
  want_out "program: $FAKE_WORK_DIR/release/hylla"
  want_out "app: $FAKE_TAURI_DIR/release/bundle/macos/Hylla.app"
  want_out "session daemon: $FAKE_TAURI_DIR/release/bundle/macos/Hylla.app/Contents/MacOS/hylla-sessions"
)

# Each build folder that is not directly in the build volume stops the run before any build.
t_b_a_build_folder_off_the_build_volume_is_refused() (
  setup
  local name work tauri
  mkdir -p "$CASE/boot" "$CASE/vol/deeper" || exit 99
  while IFS='|' read -r name work tauri; do
    : > "$CALLS"
    FAKE_WORK_DIR="$work" FAKE_TAURI_DIR="$tauri" run --as orch1 --commit "$SHA" "$CO"
    test "$RC" = 2 || fail "$name: exit code $RC, wanted 2"
    grep -qF "is not directly in a build volume" "$OUT" || fail "$name: no refusal line"
    ! grep -qE 'cargo build|tauri build|pnpm install' "$CALLS" || fail "$name: a build ran"
  done <<EOF
the workspace folder on the boot disk|$CASE/boot/target|$CASE/vol/hylla-build-wt-stable-tauri
the Tauri folder on the boot disk|$CASE/vol/hylla-build-wt-stable|$CASE/boot/target-tauri
a folder deeper in the volume|$CASE/vol/deeper/target|$CASE/vol/hylla-build-wt-stable-tauri
a folder whose parent does not exist|$CASE/vol/no/such/target|$CASE/vol/hylla-build-wt-stable-tauri
the volume itself|$CASE/vol|$CASE/vol/hylla-build-wt-stable-tauri
EOF
)

# A link in the volume that points to the boot disk is judged by its real path.
t_b_a_build_folder_linked_to_the_boot_disk_is_refused() (
  setup
  mkdir -p "$CASE/boot/target" || exit 99
  ln -s "$CASE/boot/target" "$CASE/vol/hylla-build-wt-stable" || exit 99
  run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 2
  want_out "the workspace build folder $FAKE_WORK_DIR is not directly in a build volume"
  want_no_call "cargo build"
)

t_b_a_build_volume_that_is_no_folder_is_refused() (
  setup
  LANE_BUILD_VOLUME="$CASE/no-such-volume" run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 2
  want_out "LANE_BUILD_VOLUME names no absolute path to an existing folder"
  want_no_call "cargo build"
)

t_c_a_dirty_checkout_is_refused() (
  setup
  local name
  for name in untracked changed staged; do
    case "$name" in
      untracked) printf 'new\n' > "$CO/new-file" ;;
      changed) printf 'more\n' >> "$CO/README" ;;
      staged) printf 'more\n' >> "$CO/README" && git -C "$CO" add README ;;
    esac
    : > "$CALLS"
    run --as orch1 --commit "$SHA" "$CO"
    test "$RC" = 2 || fail "$name: exit code $RC, wanted 2"
    grep -qF "has uncommitted changes or untracked files" "$OUT" || fail "$name: no refusal line"
    test ! -s "$CALLS" || fail "$name: something was called: $(cat "$CALLS")"
    git -C "$CO" reset -q --hard && git -C "$CO" clean -qfd || exit 99
  done
)

# An ignored file is not an uncommitted change: the build settings lane prepare writes are ignored.
t_c_an_ignored_file_is_not_a_change() (
  setup
  mkdir -p "$CO/.hylla" && printf '[build]\n' > "$CO/.hylla/cargo-build.toml" || exit 99
  run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 0
)

t_d_another_commit_than_named_is_refused() (
  setup
  local other
  other="$(printf '%s' "$SHA" | tr '0-9a-f' '1-9a-f0')"
  run --as orch1 --commit "$other" "$CO"
  want_rc "$RC" 2
  want_out "$CO is at $SHA, not at $other"
  test ! -s "$CALLS" || fail "something was called: $(cat "$CALLS")"
)

t_e_a_refusal_of_lane_prepare_is_passed_on() (
  setup
  FAKE_LANE_REFUSE=1 run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 3
  want_out "lane: refused: the worktrunk hooks are not approved (stand-in)"
  want_out "lane prepare refused or failed (exit 77)"
  want_no_call "cargo"
)

t_f_a_missing_checkout_is_refused() (
  setup
  run --as orch1 --commit "$SHA" "$CASE/no-such-checkout"
  want_rc "$RC" 2
  want_out "no checkout at $CASE/no-such-checkout"
  test ! -s "$CALLS" || fail "something was called: $(cat "$CALLS")"
)

t_f_a_folder_below_the_top_of_the_work_tree_is_refused() (
  setup
  run --as orch1 --commit "$SHA" "$CO/app"
  want_rc "$RC" 2
  want_out "is not the top of a git work tree"
)

t_g_usage() (
  setup
  local name a b c d e
  while IFS='|' read -r name a b c d e; do
    # shellcheck disable=SC2086
    run $a $b $c $d $e
    test "$RC" = 64 || fail "$name: exit code $RC, wanted 64"
  done <<EOF
no --commit|--as|orch1|$CO||
no --as|--commit|$SHA|$CO||
a short commit|--as|orch1|--commit|abc123|$CO
an unknown flag|--as|orch1|--commit|$SHA|--fast
EOF
  test ! -s "$CALLS" || fail "something was called: $(cat "$CALLS")"
)

t_h_a_failed_build_step_stops_the_run() (
  setup
  FAKE_BUILD_FAIL=1 run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 4
  want_out "the hylla program did not build"
  want_no_call "tauri build"
)

t_h_a_checkout_changed_during_the_build_is_refused() (
  setup
  FAKE_BUILD_TOUCHES="$CO/README" run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 5
  want_out "the checkout changed during the build"
)

t_h_a_bundle_without_the_session_daemon_is_refused() (
  setup
  FAKE_NO_SESSIONS=1 run --as orch1 --commit "$SHA" "$CO"
  want_rc "$RC" 5
  want_out "the bundle carries no hylla-sessions"
)

# A repository whose git common folder is <root>/main/.git: the layout of a plain clone in main.
t_i_the_default_checkout_with_the_common_folder_inside_the_main_checkout() (
  local got
  setup
  mkdir -p "$CASE/root"
  mv "$CO" "$CASE/root/main" || fail "cannot lay out root/main"
  got="$(default_checkout "$CASE/root/main")" || fail "no default checkout"
  test "$got" = "$CASE/root/lanes/wt-stabledda8" || fail "default checkout: $got"
)

# This repository's layout: the common folder is <root> itself (a bare repository), the main
# checkout is <root>/main and the lanes are <root>/lanes/<name>.
t_i_the_default_checkout_with_the_common_folder_at_the_root() (
  local got
  setup
  mkdir -p "$CASE/root"
  git clone -q --bare "$CO" "$CASE/root/bare.git" || fail "cannot make the bare repository"
  mv "$CASE/root/bare.git"/* "$CASE/root"/ || fail "cannot lay out root"
  rmdir "$CASE/root/bare.git" || fail "cannot lay out root"
  git -C "$CASE/root" worktree add -q --detach "$CASE/root/main" "$SHA" || fail "cannot add root/main"
  test "$(git -C "$CASE/root/main" rev-parse --path-format=absolute --git-common-dir)" = "$CASE/root" \
    || fail "the layout's common folder is not the root"
  got="$(default_checkout "$CASE/root/main")" || fail "no default checkout"
  test "$got" = "$CASE/root/lanes/wt-stabledda8" || fail "default checkout: $got"
)

FAILS=0
COUNT=0
for t in $(declare -F | awk '{ print $3 }' | grep '^t_'); do
  case "$t" in *"$ONLY"*) ;; *) continue ;; esac
  COUNT=$((COUNT + 1))
  if "$t" > "$ROOT/$t.log" 2>&1; then
    echo "PASS $t"
  else
    echo "FAIL $t"
    sed 's/^/    /' "$ROOT/$t.log"
    FAILS=$((FAILS + 1))
  fi
done
echo "$((COUNT - FAILS)) passed, $FAILS failed"
test "$FAILS" = 0
