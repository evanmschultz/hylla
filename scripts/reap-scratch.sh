#!/usr/bin/env bash
# reap-scratch.sh — reclaim AGENT BUILD SCRATCH, and nothing else.
#
# DRAFT — not wired into any hook yet. Review before enabling.
#
# WHY THIS EXISTS
#   Builders are permission-blocked from `rm`, so they structurally cannot clean
#   up the probe crates, tree copies, and orphan target dirs they create. One
#   session accumulated a 1.1 GB tree copy plus an orphan target dir; a separate
#   unbounded-scratch policy (a fresh CARGO_TARGET_DIR per gate run) reached
#   166 dirs / 91 GB before anyone noticed (DL-167).
#
# WHY IT IS NARROW, AND WHY THAT MATTERS MORE THAN THE CLEANUP
#   Scratch is NOT uniformly disposable. Sol falsification transcripts
#   (`sol_*.jsonl`) are HYLLA.md §4 acceptance evidence — the audit trail the
#   orchestrator is required to byte-verify against. Probe stdout captures are
#   the only proof a red-baseline claim was real until they are promoted into
#   `docs/evidence/`. A blanket scratch wipe would have destroyed the D2-alpha
#   security findings before they were extracted.
#
#   So: this deletes DIRECTORIES THAT LOOK LIKE BUILD OUTPUT and refuses
#   everything else. The invariant that makes it safe is one the workflow
#   already follows — promote evidence into git-tracked `docs/evidence/` as part
#   of ACCEPTING a result; only then is the scratch copy redundant.
#
#   DL-167's lesson is the reason for the paranoia: that cleanup rule was also
#   written with good intent, and it cost 91 GB. An over-broad reaper does not
#   cost disk — it costs evidence, silently, which is worse.
#
# USAGE
#   scripts/reap-scratch.sh                 # REPORT ONLY (default)
#   scripts/reap-scratch.sh --execute       # delete qualifying dirs
#   scripts/reap-scratch.sh --min-age-hours 6 --execute
#
# EXIT CODES: 0 always on a successful scan (nothing found is not an error).
#             Non-zero only on a refusal to run, which is always a guard firing.

set -euo pipefail

MIN_AGE_HOURS=2
EXECUTE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --execute) EXECUTE=1; shift ;;
    --min-age-hours) MIN_AGE_HOURS="${2:?--min-age-hours needs a value}"; shift 2 ;;
    -h|--help) sed -n '1,32p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

# ---------------------------------------------------------------------------
# GUARD 1: the root must be non-empty, absolute, and under the expected prefix.
# An `rm -rf "$VAR/..."` with VAR empty or relative is the classic way a cleanup
# script becomes a catastrophe. Refuse rather than guess.
# ---------------------------------------------------------------------------
SCRATCH_ROOT="${CLAUDE_SCRATCH_ROOT:-}"
if [ -z "$SCRATCH_ROOT" ]; then
  echo "refusing: CLAUDE_SCRATCH_ROOT is unset or empty" >&2; exit 3
fi
case "$SCRATCH_ROOT" in
  /private/tmp/claude-*|/tmp/claude-*) : ;;
  *) echo "refusing: '$SCRATCH_ROOT' is outside the allowed scratch prefix" >&2; exit 4 ;;
esac
if [ ! -d "$SCRATCH_ROOT" ]; then
  echo "nothing to do: $SCRATCH_ROOT does not exist"; exit 0
fi

echo "scratch root : $SCRATCH_ROOT"
echo "min age      : ${MIN_AGE_HOURS}h"
[ "$EXECUTE" -eq 1 ] && echo "mode         : EXECUTE" || echo "mode         : REPORT ONLY (pass --execute to delete)"
echo

# ---------------------------------------------------------------------------
# GUARD 2: a candidate must LOOK like build output. A directory qualifies only
# if it contains a Cargo.toml or a target/ subdir. Everything else — evidence
# files, notes, prompt payloads, anything unrecognized — is left alone.
# Deliberately conservative: a missed dir costs disk, a wrong delete costs proof.
# ---------------------------------------------------------------------------
reaped=0; skipped=0
while IFS= read -r dir; do
  [ -n "$dir" ] || continue
  if [ -f "$dir/Cargo.toml" ] || [ -d "$dir/target" ]; then
    size=$(du -sh "$dir" 2>/dev/null | cut -f1)
    if [ "$EXECUTE" -eq 1 ]; then
      rm -rf -- "$dir"
      echo "  REAPED  $size  $dir"
      reaped=$((reaped + 1))
    else
      echo "  WOULD REAP  $size  $dir"
      reaped=$((reaped + 1))
    fi
  else
    skipped=$((skipped + 1))
  fi
# -mindepth 1 -maxdepth 1: only direct children, never recursive descent into
# something that merely contains a nested Cargo.toml.
# -mmin: age gate, so a live agent's in-flight scratch is never raced.
done < <(find "$SCRATCH_ROOT" -mindepth 1 -maxdepth 1 -type d -mmin "+$((MIN_AGE_HOURS * 60))" 2>/dev/null)

echo
echo "candidates: $reaped   left alone (not build output): $skipped"
if [ "$EXECUTE" -eq 0 ] && [ "$reaped" -gt 0 ]; then
  echo "re-run with --execute to delete the candidates above"
fi
exit 0
