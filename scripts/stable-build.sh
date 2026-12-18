#!/bin/bash
# Builds a stable Hylla on this Mac from one named commit of the stable checkout, into its build
# folders on a build volume. It builds what scripts/stable-install.sh installs: the `hylla` program
# and the Mac app bundle, which carries the session daemon's program `hylla-sessions` beside the
# app's own. It installs nothing, signs nothing and moves no version.
#
#   bash scripts/stable-build.sh --as <orch> --commit <full commit> [<stable checkout>]
#
# Orch starts it as one heavy run (route 2), so the script itself calls cargo plainly:
#
#   cargo xtask heavy-run --holder <orch> --wait -- bash scripts/stable-build.sh --as <orch> --commit <sha>
#
# The checkout defaults to wt-stabledda8 in the lanes folder of the repository's root, the folder
# above the main checkout (see default_checkout). The script moves no checkout to a commit: it
# refuses unless HEAD already is --commit, so orch first runs
# `git -C <stable checkout> checkout --detach <commit>`.
#
# Steps, each a stop when it fails, in this order:
#   1. The checkout is a folder and the top of a git work tree; HEAD is the named commit; the tree
#      has no uncommitted change and no untracked file (ignored files do not count).
#   2. `lane prepare --as <orch> <checkout>` writes the build settings (.hylla/cargo-build.toml and
#      .hylla/cargo-tauri.toml). A refusal stops here with the tool's own words.
#   3. Each build folder the build writes to, as cargo resolves it (`cargo metadata` in the
#      checkout, and in app/src-tauri, whose own config names the Tauri folder), must sit directly
#      in a build volume, by real path. The volumes are the lane tool's list (BUILD_VOLUMES in
#      tools/lane/src/machine.rs, in the local tools' own repository), or the one folder
#      LANE_BUILD_VOLUME names, as the lane tool reads them. The phone's -mobile folder is not checked: nothing here builds the phone.
#   4. The build, with the commands .github/workflows/app-update.yml runs: `pnpm install
#      --frozen-lockfile` in app/, `cargo build --release --locked -p hylla-cli` in the checkout,
#      then `node_modules/.bin/tauri build --bundles app -- --locked` in app/ (its
#      beforeBuildCommand builds the front end the app embeds).
#   5. HEAD is still the named commit and the tree still clean; each part is where the build put
#      it. It prints each part's path, the commit and the app's version.
#
# The parts are unsigned (the linker's ad hoc signature). stable-install.sh takes only signed
# parts and their receipt: next come scripts/sign-stable.sh (it signs in place) and
# scripts/stable-release-receipt.sh, then the install. The version moves before this, in orch's
# version bump commit (AGENTS.md "Versions"; xtask/src/version_bump.rs says what such a commit
# changes); the script builds the named commit as it is.
#
# Exit codes: 0 built; 2 refused before any build (bad checkout, other commit, uncommitted files,
# a build folder off the build volumes); 3 lane prepare refused or failed; 4 a build step failed;
# 5 the build ran, but the checkout changed meanwhile or a part is missing; 64 usage.
set -uo pipefail

# Read the real uid's home from the account database, never from HOME.
LANE_TOOL="$(/usr/bin/perl -T -e '
  my $home = (getpwuid($<))[7];
  defined $home && $home =~ m{^/} or exit 1;
  print "$home/.local/share/hylla-tools/lane";
')" || {
  printf '%s\n' 'ABORT: /usr/bin/perl could not read the account home; nothing built' >&2
  exit 3
}
BUILD_VOLUMES='/Volumes/HyllaBuild /Volumes/HyllaGate'
STABLE_LANE=wt-stabledda8

say() { printf '%s\n' "$*"; }

usage() {
  echo "usage: $0 --as <orch> --commit <full commit> [<stable checkout>]" >&2
  exit 64
}

# The stable checkout in the lanes folder of the repository's root. Starts in the folder given, by
# default this script's own. The root is the folder above the main checkout: the git common folder
# is <root>/main/.git in a plain clone (named .git, inside the main checkout), and is <root> itself
# in this repository's layout (a bare repository, the main checkout at <root>/main).
default_checkout() {
  local here common root
  here="${1:-$(dirname -- "${BASH_SOURCE[0]}")}"
  here="$(cd -P -- "$here" && pwd -P)" || return 1
  common="$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)" || return 1
  if test "$(basename -- "$common")" = .git; then
    root="$(dirname -- "$(dirname -- "$common")")"
  else
    root="$common"
  fi
  printf '%s/lanes/%s\n' "$root" "$STABLE_LANE"
}

# Prints the build volumes by real path, one a line.
volume_roots() {
  local v
  if test -n "${LANE_BUILD_VOLUME:-}"; then
    case "$LANE_BUILD_VOLUME" in /*) ;; *) return 1 ;; esac
    test -d "$LANE_BUILD_VOLUME" || return 1
    (cd -P -- "$LANE_BUILD_VOLUME" && pwd -P)
    return
  fi
  for v in $BUILD_VOLUMES; do
    if test -d "$v"; then (cd -P -- "$v" && pwd -P); fi
  done
}

# The real path of a folder that may not exist yet; its parent must.
real_path() {
  if test -d "$1"; then (cd -P -- "$1" && pwd -P); return; fi
  local parent
  parent="$(cd -P -- "$(dirname -- "$1")" 2>/dev/null && pwd -P)" || return 1
  printf '%s/%s\n' "$parent" "$(basename -- "$1")"
}

# True when the folder sits directly in one of the roots (one a line), by real path.
on_volume() {
  local real parent root
  real="$(real_path "$1")" || return 1
  parent="$(dirname -- "$real")"
  while IFS= read -r root; do
    if test -n "$root" && test "$parent" = "$root"; then return 0; fi
  done <<< "$2"
  return 1
}

# The target folder cargo uses in the given folder, with every config file and variable applied.
cargo_target_dir() {
  (cd -- "$1" && cargo metadata --format-version 1 --no-deps --locked) |
    /usr/bin/perl -MJSON::PP -0777 -ne 'my $d = decode_json($_)->{target_directory}; defined $d && length $d or exit 1; print "$d\n"'
}

# Fails unless HEAD is the commit and the tree holds no change and no untracked file.
checkout_at() {
  local co="$1" commit="$2" head dirty
  head="$(git -C "$co" rev-parse HEAD 2>/dev/null)" || { WHY="git cannot read HEAD in $co"; return 1; }
  if test "$head" != "$commit"; then WHY="$co is at $head, not at $commit"; return 1; fi
  dirty="$(git -C "$co" status --porcelain=v1 --untracked-files=all)" || { WHY="git status failed in $co"; return 1; }
  if test -n "$dirty"; then
    WHY="$co has uncommitted changes or untracked files: $(printf '%s\n' "$dirty" | head -n 5 | tr '\n' ';')"
    return 1
  fi
}

build_main() {
  local as='' commit='' co='' top roots rc out cli app version where dir name work_dir='' tauri_dir=''
  while test "$#" -gt 0; do
    case "$1" in
      --as) test "$#" -ge 2 || usage; as="$2"; shift 2 ;;
      --commit) test "$#" -ge 2 || usage; commit="$2"; shift 2 ;;
      -*) usage ;;
      *) test -z "$co" || usage; co="$1"; shift ;;
    esac
  done
  test -n "$as" || usage
  [[ $commit =~ ^[0-9a-f]{40}$ ]] || usage
  if test -z "$co"; then
    co="$(default_checkout)" || { say "ABORT: cannot find the main checkout to name the stable one; nothing built"; exit 2; }
  fi
  case "$co" in /*) ;; *) say "ABORT: the checkout must be an absolute path: $co; nothing built"; exit 2 ;; esac
  test -d "$co" || { say "ABORT: no checkout at $co; nothing built"; exit 2; }
  co="$(cd -P -- "$co" && pwd -P)" || exit 2
  top="$(git -C "$co" rev-parse --show-toplevel 2>/dev/null)" || top=''
  test "$top" = "$co" || { say "ABORT: $co is not the top of a git work tree; nothing built"; exit 2; }
  checkout_at "$co" "$commit" || { say "ABORT: $WHY; nothing built"; exit 2; }
  say "checkout: $co at $commit, clean"

  if [[ ! -f "$LANE_TOOL" || ! -x "$LANE_TOOL" || -L "$LANE_TOOL" ]]; then
    say "ABORT: expected an executable lane file in the account's .local/share/hylla-tools folder; nothing built"
    exit 3
  fi
  # The lane tool finds the repository from the folder it runs in: the checkout's own.
  out="$(cd -- "$co" && "$LANE_TOOL" prepare --as "$as" "$co" 2>&1)"
  rc=$?
  test -z "$out" || printf '%s\n' "$out"
  if test "$rc" != 0; then
    say "ABORT: lane prepare refused or failed (exit $rc); its words are above; nothing built"
    exit 3
  fi
  # A prepare writes ignored files only; anything else it changed is caught here.
  checkout_at "$co" "$commit" || { say "ABORT: after lane prepare: $WHY; nothing built"; exit 2; }

  roots="$(volume_roots)" || roots=''
  if test -z "$roots"; then
    if test -n "${LANE_BUILD_VOLUME:-}"; then
      say "ABORT: LANE_BUILD_VOLUME names no absolute path to an existing folder; nothing built"
    else
      say "ABORT: no build volume ($BUILD_VOLUMES) is mounted; nothing built"
    fi
    exit 2
  fi
  if test -n "${LANE_BUILD_VOLUME:-}"; then
    say "build volume, from LANE_BUILD_VOLUME: $(printf '%s' "$roots" | tr '\n' ' ')"
  else
    say "build volumes, from the lane tool's list: $(printf '%s' "$roots" | tr '\n' ' ')"
  fi
  for where in . app/src-tauri; do
    if test "$where" = .; then name=workspace; else name=Tauri; fi
    dir="$(cargo_target_dir "$co/$where")" || { say "ABORT: cargo cannot name the $name build folder in $co/$where; nothing built"; exit 2; }
    if ! on_volume "$dir" "$roots"; then
      say "ABORT: the $name build folder $dir is not directly in a build volume: the build would write to the boot disk or elsewhere; nothing built"
      exit 2
    fi
    say "build folder ($name): $dir"
    if test "$where" = .; then work_dir="$dir"; else tauri_dir="$dir"; fi
  done

  say "BUILD: pnpm install --frozen-lockfile (in app)"
  (cd -- "$co/app" && pnpm install --frozen-lockfile) || { say "ABORT: pnpm install failed"; exit 4; }
  say "BUILD: cargo build --release --locked -p hylla-cli"
  (cd -- "$co" && cargo build --release --locked -p hylla-cli) || { say "ABORT: the hylla program did not build"; exit 4; }
  say "BUILD: tauri build --bundles app -- --locked (in app)"
  (cd -- "$co/app" && node_modules/.bin/tauri build --bundles app -- --locked) || { say "ABORT: the Mac app did not build"; exit 4; }

  checkout_at "$co" "$commit" || { say "ABORT: the checkout changed during the build: $WHY; the parts are not of $commit"; exit 5; }
  cli="$work_dir/release/hylla"
  app="$tauri_dir/release/bundle/macos/Hylla.app"
  { test -f "$cli" && test -x "$cli"; } || { say "ABORT: no hylla program at $cli"; exit 5; }
  test -d "$app" || { say "ABORT: no app at $app"; exit 5; }
  { test -f "$app/Contents/MacOS/Hylla" && test -x "$app/Contents/MacOS/Hylla"; } || { say "ABORT: no app program in $app"; exit 5; }
  test -f "$app/Contents/MacOS/hylla-sessions" || { say "ABORT: the bundle carries no hylla-sessions: $app"; exit 5; }
  version="$(/usr/bin/plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist" 2>/dev/null)" || version=unknown
  say "BUILT from commit $commit, version $version, unsigned"
  say "program: $cli"
  say "app: $app"
  say "session daemon: $app/Contents/MacOS/hylla-sessions"
}

# Sourcing (the tests do) defines the functions and runs nothing.
if test "${BASH_SOURCE[0]}" = "$0"; then
  build_main "$@"
fi
