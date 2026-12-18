#!/usr/bin/env bash
# Build a SIGNED iOS app: a debug simulator app by default, or with --device
# the device build `tauri ios build` makes.
#
#   ios-build-sim-signed.sh <product name> [--release] [tauri args...]
#   ios-build-sim-signed.sh --device [--register-devices] [tauri args...]
#   e.g. ios-build-sim-signed.sh 'Hylla' --verbose
#
# --register-devices lets xcodebuild register the connected device with the
# Apple team, through register-devices/xcodebuild, which says why tauri cannot
# pass the flag itself. It changes the team's account, so it is never on by
# default, and a simulator build refuses it: there is no device to register.
#
# Exists because a `--no-sign` build carries no keychain entitlement: every
# Keychain call fails with OSStatus -34018, so the phone's device key cannot
# be stored and the link cannot pair.
#
# The team id comes from scripts/apple-team.sh on every run: an explicit
# APPLE_DEVELOPMENT_TEAM, else the signing certificate in this Mac's keychain.
# It is handed to tauri through the environment and never printed. Both builds
# share every guard below, because both stamp the id into the same files.
#
# tauri writes the id into the tracked project.pbxproj and ExportOptions.plist
# while it builds, so the gen/apple files are restored from git HEAD on exit and the script fails if the
# id is left anywhere a commit could pick it up. That scope is the working tree
# AND the index, tracked and untracked alike: an ignored file cannot reach
# history, an untracked one is a `git add` away from it, and a staged one is
# already inside what the next commit writes.
#
# HEAD, never a snapshot of the working tree: an interrupted build leaves the id
# on disk, so a snapshot taken at the start of the run carries it, restoring
# that snapshot hands the guard the very bytes it exists to reject, and the
# guard can then never pass. gen/apple is generated, so its committed bytes are
# the only definition of clean — edit project.yml or Info.ios.plist instead, and
# regenerate.
#
# Restoring from HEAD can only be discarding THIS build's writes if nothing
# under gen/apple differed from HEAD before it started, so a dirty gen/apple is
# refused up front rather than overwritten: a leaked team id is recoverable from
# the keychain, an overwritten uncommitted edit is not. The restore names
# every file it rewrites, because a guard that acts in silence is one nobody can
# audit after the fact.
#
# The refusal offers a remedy per FILE, never one over the subtree, which would
# destroy the uncommitted work it just protected. Each remedy is chosen by
# asking git where that path's content actually lives, because the command that
# discards a file safely is the one command that does not also lose a file whose
# only copy is right there.
#
# Every guard below refuses when it cannot decide. git reports an unreadable
# object to stderr while still exiting 1, so `if git grep -q ...` reads a broken
# repository as a clean one and lets the build start.
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "usage: $0 <product-name> [--release] | --device [tauri ios build args...]" >&2
  exit 2
fi
device=0
release=0
register=0
product=""
if [[ $1 == --device ]]; then
  device=1
  shift
  if [[ ${1:-} == --register-devices ]]; then
    register=1
    shift
  fi
else
  product=$1
  shift
  if [[ ${1:-} == --release ]]; then
    release=1
    shift
  fi
fi
# Anywhere else it would reach tauri, which rejects it, or a simulator build,
# which has nothing to register.
for arg in "$product" "$@"; do
  if [[ $arg == --register-devices ]]; then
    echo "ios-build-sim-signed: not starting: --register-devices is only for a device build, right after --device" >&2
    exit 2
  fi
done

cd "$(dirname "$0")/.."

shim_dir="$PWD/scripts/register-devices"
if ((register)) && [[ ! -x $shim_dir/xcodebuild ]]; then
  echo "ios-build-sim-signed: not starting: $shim_dir/xcodebuild is missing or not executable, so --register-devices cannot reach xcodebuild" >&2
  exit 2
fi

# tauri hands an App Store Connect API key found in the environment to
# xcodebuild, and with one set a simulator build fails its signature check:
# "code has no resources but signature indicates they must be present". Every
# build here signs through this Mac's Xcode account instead, so the key is
# dropped for this run only; the caller keeps it, and ios-testflight.sh uses it
# for the upload alone.
unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH

APPLE_DEVELOPMENT_TEAM=$(bash scripts/apple-team.sh) || {
  echo "ios-build-sim-signed: not starting: a signed build needs the Apple team id, and apple-team.sh said why above" >&2
  exit 2
}
export APPLE_DEVELOPMENT_TEAM

repo=$(git rev-parse --show-toplevel)
gen=src-tauri/gen/apple
build="$gen/build"
app="$build/arm64-sim/$product.app"

# Porcelain records for everything under gen a commit could pick up, filled into
# GEN_LINES (one display line per path, repo-root-relative) and GEN_PATHS (the
# paths themselves). Empty means clean.
#
# NUL-separated, because the default format is not a grammar a remedy can be
# built from: it quotes a path per core.quotePath and writes a rename as
# `old -> new`, so a remedy assembled from those bytes is a command other than
# the one it prints. Under -z a path is its own bytes, a rename's origin is its
# own record, and git's exit status rides back as the final record so a failed
# read cannot read as a clean tree.
GEN_LINES=()
GEN_PATHS=()
read_gen_state() {
  local records=() rec last rc
  while IFS= read -r -d '' rec; do
    records+=("$rec")
  done < <(rc=0; git status --porcelain -z --untracked-files=all -- "$gen" || rc=$?; printf '%s\0' "$rc")

  last=${records[$((${#records[@]} - 1))]}
  unset "records[$((${#records[@]} - 1))]"
  rc=$last
  if [[ ! $rc =~ ^[0-9]+$ ]] || ((rc != 0)); then
    echo "ios-build-sim-signed: cannot read the state of $gen (git status exit $rc)" >&2
    exit 2
  fi

  GEN_LINES=()
  GEN_PATHS=()
  local i=0 xy path origin
  while ((i < ${#records[@]})); do
    rec=${records[i]}
    xy=${rec:0:2}
    path=${rec:3}
    i=$((i + 1))
    if [[ $xy == *[RC]* ]]; then
      origin=${records[i]}
      i=$((i + 1))
      GEN_LINES+=("$xy $path (from $origin)")
      GEN_PATHS+=("$path" "$origin")
    else
      GEN_LINES+=("$xy $path")
      GEN_PATHS+=("$path")
    fi
  done
}

# 0 = the id is there, 1 = it is not, and no third answer reaches a caller.
team_id_found() { # team_id_found [git grep scope args...]
  local errs rc=0
  errs=$(git -C "$repo" grep -q -F -e "$APPLE_DEVELOPMENT_TEAM" "$@" -- . 2>&1 >/dev/null) || rc=$?
  if ((rc > 1)) || [[ -n $errs ]]; then
    echo "ios-build-sim-signed: the team-id guard could not read the repo (git grep exit $rc)" >&2
    [[ -n $errs ]] && echo "$errs" >&2
    exit 2
  fi
  return "$rc"
}

# Where this path's content lives, asked of git rather than read off a status
# code: 0 = HEAD carries it, 1 = only the index does, 2 = only the working tree,
# 3 = git could not say. A wrong answer here is a printed command that deletes
# the only copy of someone's work, so the undecidable case gets no command at
# all.
path_home() { # path_home <path>
  local out
  out=$(git -C "$repo" ls-tree --name-only HEAD -- "$1") || return 3
  if [[ -n $out ]]; then
    return 0
  fi
  out=$(git -C "$repo" ls-files -- "$1") || return 3
  if [[ -n $out ]]; then
    return 1
  fi
  return 2
}

# One line per path: what discards exactly that file and nothing else.
print_remedies() {
  local path rc
  for path in "$@"; do
    rc=0
    path_home "$path" || rc=$?
    case $rc in
      0) printf '  git restore --source=HEAD --staged --worktree -- %q\n' "$path" >&2 ;;
      1) printf '  git rm -f -- %q  # HEAD has no copy of this, so discarding it loses it\n' "$path" >&2 ;;
      2) printf '  rm -- %q  # untracked, so this is its only copy\n' "$path" >&2 ;;
      *) printf '  %q: no remedy offered, because git could not say where this path lives\n' "$path" >&2 ;;
    esac
  done
}

read_gen_state
if ((${#GEN_LINES[@]} > 0)); then
  echo "ios-build-sim-signed: not starting. The build would overwrite these, and $gen is generated, so nothing here can tell your work from an interrupted build's leftovers:" >&2
  printf '%s\n' "${GEN_LINES[@]}" >&2
  echo "ios-build-sim-signed: commit what you want to keep. To discard one file from $repo:" >&2
  print_remedies "${GEN_PATHS[@]}"
  exit 2
fi

# Fail before the build rather than after it: a committed id is one restoring
# from HEAD can never clear, so the guard below would be unsatisfiable.
if team_id_found HEAD; then
  echo "ios-build-sim-signed: APPLE_DEVELOPMENT_TEAM is committed at HEAD:" >&2
  git -C "$repo" grep -l -F -e "$APPLE_DEVELOPMENT_TEAM" HEAD -- . >&2
  exit 2
fi

restore() {
  local status=$? leaked=0
  read_gen_state
  if ((${#GEN_LINES[@]} > 0)); then
    echo "ios-build-sim-signed: restoring what the build wrote under $gen:" >&2
    printf '%s\n' "${GEN_LINES[@]}" >&2
    if ! git restore --source=HEAD --staged --worktree -- "$gen"; then
      echo "ios-build-sim-signed: that restore failed; the team-id guard below still runs" >&2
    fi
    read_gen_state
    if ((${#GEN_LINES[@]} > 0)); then
      echo "ios-build-sim-signed: $gen still differs from HEAD after the restore:" >&2
      printf '%s\n' "${GEN_LINES[@]}" >&2
    fi
  else
    echo "ios-build-sim-signed: $gen matches HEAD; nothing to restore" >&2
  fi

  if team_id_found --untracked; then
    echo "ios-build-sim-signed: APPLE_DEVELOPMENT_TEAM is still in the working tree, where a commit could pick it up:" >&2
    git -C "$repo" grep --untracked -l -F -e "$APPLE_DEVELOPMENT_TEAM" -- . >&2
    leaked=1
  fi
  if team_id_found --cached; then
    echo "ios-build-sim-signed: APPLE_DEVELOPMENT_TEAM is staged in the index, which is what the next commit writes:" >&2
    git -C "$repo" grep --cached -l -F -e "$APPLE_DEVELOPMENT_TEAM" -- . >&2
    leaked=1
  fi
  if ((leaked != 0)); then
    exit 1
  fi
  exit "$status"
}
trap restore EXIT

if ((device || release)); then
  # On Xcode 27 a release-configuration Swift package keeps the swift-rs
  # runtime's C exports (retain_object, release_object, string_from_bytes) local
  # to its archive, and swift-rs 1.0.8 re-exports only the package's own, so the
  # release build fails at link (Brendonovich/swift-rs#81, tauri-apps/tauri#16130).
  # swift-rs picks the Swift configuration from cargo's DEBUG, and debug info in
  # the release profile is the one switch that reaches it: Rust stays optimized
  # and the Swift packages build in debug, where those exports are global.
  #
  # The cost is in what ships: Tauri's Swift logger is always on in debug, so the
  # app's stdout and stderr reach the device's system log. Remove this once a
  # swift-rs release exports its runtime in release builds.
  export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
fi

if ((device)); then
  if ((register)); then
    export PATH="$shim_dir:$PATH"
    echo "ios-build-sim-signed: xcodebuild may register the connected device with the Apple team"
  fi
  echo "ios-build-sim-signed: building for a device, signed"
  node_modules/.bin/tauri ios build "$@"
  exit 0
fi

echo "ios-build-sim-signed: clearing previous '$product' simulator output"
bash scripts/ios-clear-sim-output.sh "$build" "$product"

set -- --target aarch64-sim "$@"
if ((!release)); then
  set -- --debug "$@"
fi
node_modules/.bin/tauri ios build "$@"

if [[ ! -d "$app" ]]; then
  echo "ios-build-sim-signed: tauri exited 0 but left no app at $app" >&2
  exit 1
fi
codesign --verify --strict "$app"
echo "ios-build-sim-signed: signed $app"
