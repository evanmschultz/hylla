#!/usr/bin/env bash
# Report the existing build, not a second (already warm) build.
phase=$1
shift
export CARGO_LOG=cargo::compiler::fingerprint=debug,cargo::core::compiler::fingerprint=debug
"$@" 2>&1 | PHASE="$phase" perl -ne '
    BEGIN { $active = $ENV{PHASE} eq "archive"; $units = $dirty = $new = 0; $| = 1 }
    # Ignore fingerprints from building xtask itself before its cargo doc step.
    if (/▶ (?:RUSTDOCFLAGS="[^"]*" )?cargo doc\b/) { $active = 1 }
    unless (/cargo::(?:core::)?compiler::fingerprint/) { print; next }
    next unless $active;
    if (/fingerprint at: /) { ++$units }
    elsif (/fingerprint (dirty|error) for ([A-Za-z0-9_.-]+) v/) {
        if ($1 eq "dirty") { ++$dirty; $first_dirty //= $2 }
        else { ++$new; $first_new //= $2 }
    }
    elsif (/:\s+dirty: ([A-Za-z]+)/) { ++$why{$1} }
    END {
        open(my $s, ">>", $ENV{GITHUB_STEP_SUMMARY}) or die $!;
        my $fresh = $units && $units >= $dirty + $new ? $units - $dirty - $new : "unknown";
        print $s "### Why cargo rebuilds ($ENV{PHASE})\n\n";
        print $s "Unit observations: $units; fresh: $fresh; dirty events: $dirty; new events: $new.\n\n";
        print $s "First dirty: ", ($first_dirty // "none observed"), "; first new: ", ($first_new // "none observed"), ".\n\n";
        my $i = 0;
        for (sort { $why{$b} <=> $why{$a} || $a cmp $b } keys %why) {
            last if ++$i > 8; print $s "- $_: $why{$_}\n";
        }
        close($s) or die $!;
    }'
status=("${PIPESTATUS[@]}")
if (( status[1] != 0 )); then printf '::warning::Cargo fingerprint report unavailable\n' >&2; fi
printf '\nBuild exit: %s; elapsed: %ss.\n' "${status[0]}" "$SECONDS" >> "$GITHUB_STEP_SUMMARY"
exit "${status[0]}"
