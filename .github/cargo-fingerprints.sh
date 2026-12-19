#!/usr/bin/env bash
# Report the existing build, not a second (already warm) build.
phase=$1
shift
export CARGO_LOG=cargo::compiler::fingerprint=debug,cargo::core::compiler::fingerprint=debug
"$@" 2>&1 | PHASE="$phase" perl -ne '
    BEGIN { $active = $ENV{PHASE} eq "archive"; $units = $dirty = $new = 0; $| = 1 }
    # Ignore fingerprints from building xtask itself before its cargo doc step.
    if (/▶ (?:RUSTDOCFLAGS="[^"]*" )?cargo doc\b/) { $active = 1 }
    if (/report saved to/) {
        my $line = $_ =~ s/\e\[[0-9;]*m//gr;
        if ($line =~ m{^\s*Timing report saved to ([^\r\n]*/cargo-timings/cargo-timing-[0-9TZ]+-[0-9a-f]+\.html)\s*$}) {
            $timing_file = $1;
        }
    }
    unless (/cargo::(?:core::)?compiler::fingerprint/) { print; next }
    next unless $active;
    if (/fingerprint at: (.*)/) {
        my $path = $1;
        ++$units;
        if ($ENV{ARCHIVE_UNITS}) {
            if ($path =~ m{/build/([^/]+)/([0-9a-f]{16})/fingerprint/}) { push @names, "$1-$2" }
            elsif ($path =~ m{/\.fingerprint/([^/]+-[0-9a-f]{16})/}) { push @names, $1 }
            elsif (@misses < 3) { push @misses, $path }
        }
    }
    elsif (/fingerprint (dirty|error) for ([A-Za-z0-9_.-]+) v/) {
        if ($1 eq "dirty") { ++$dirty; $first_dirty //= $2 }
        else { ++$new; $first_new //= $2 }
    }
    elsif (/:\s+dirty: ([A-Za-z]+)/) { ++$why{$1}; next }
    else { next }
    sub counts {
        my $fresh = $units && $units >= $dirty + $new ? $units - $dirty - $new : "unknown";
        return "Unit observations: $units; fresh: $fresh; dirty events: $dirty; new events: $new.";
    }
    sub checkpoint {
        my ($name, $line) = @_;
        return unless $ENV{PHASE} eq "docs" && $ENV{DOC_REPORT_DIR};
        my $path = "$ENV{DOC_REPORT_DIR}/$name";
        my $out;
        open($out, ">", "$path.tmp") && print($out "$line\n") && close($out) && rename("$path.tmp", $path)
            or warn "Cannot checkpoint $name: $!\n";
    }
    checkpoint("counts", counts());
    END {
        if ($ENV{PHASE} eq "archive" && $ENV{ARCHIVE_UNITS}) {
            if (@names < 0.8 * $units) {
                print "Unmatched fingerprint at: $_\n" for @misses;
            }
            my $out;
            open($out, ">", "$ENV{ARCHIVE_UNITS}.tmp") && print($out map { "$_\n" } @names, "count=$units") && close($out)
                or warn "Cannot record archive units: $!\n";
        }
        my $report = "### Why cargo rebuilds ($ENV{PHASE})\n\n";
        $report .= counts() . "\n\n";
        $report .= "First dirty: " . ($first_dirty // "none observed") . "; first new: " . ($first_new // "none observed") . ".\n\n";
        my $i = 0;
        for (sort { $why{$b} <=> $why{$a} || $a cmp $b } keys %why) {
            last if ++$i > 8; $report .= "- $_: $why{$_}\n";
        }
        print $report;
        open(my $s, ">>", $ENV{GITHUB_STEP_SUMMARY}) or die $!;
        print $s $report;
        close($s) or die $!;
        if (defined $timing_file) {
            # The pinned Cargo ranks the units by duration in its HTML table.
            open(my $html, "<", $timing_file) or die "Cannot read Cargo timings: $!";
            local $/ = "</tr>";
            my $shown = 0;
            print "\n### Slowest Cargo units\n";
            while (my $row = <$html>) {
                if ($ENV{PHASE} eq "docs" && $row =~ m{<td>Max concurrency:</td><td>([0-9]+) }) {
                    print "Peak concurrent units: $1\n";
                }
                next unless $row =~ m{<td>[0-9]+\.</td>\s*<td>([^<>\n]+)</td>\s*<td>([0-9.]+s)</td>};
                print "- $2: $1\n";
                last if ++$shown == 20;
            }
            print "No timed units reported.\n" unless $shown;
        }
        if (defined $timing_file && $ENV{PHASE} eq "docs") {
            open(my $html, "<", $timing_file) or die "Cannot read Cargo timeline: $!";
            local $/;
            my $page = <$html>;
            if ($page =~ /^const UNIT_DATA = (\[.*?^\]);/ms) {
                require JSON::PP;
                my $units = JSON::PP::decode_json($1);
                my @timeline = map {
                    ["$_->{name} v$_->{version}", $_->{target}, $_->{mode}, $_->{start},
                     0 + sprintf("%.2f", $_->{start} + $_->{duration})]
                } @$units;
                my $line = "DOC_TIMELINE=" . JSON::PP::encode_json(\@timeline);
                checkpoint("timeline", $line);
                print "$line\n";
            } else {
                warn "::warning::Cargo unit timeline unavailable\n";
            }
        }
    }'
status=("${PIPESTATUS[@]}")
if [[ $phase == archive && -n ${ARCHIVE_UNITS:-} ]]; then
    if (( status[0] == 0 && status[1] == 0 )); then
        mv -- "$ARCHIVE_UNITS.tmp" "$ARCHIVE_UNITS" || rm -f -- "$ARCHIVE_UNITS"
    else
        rm -f -- "$ARCHIVE_UNITS.tmp" "$ARCHIVE_UNITS"
    fi
fi
if (( status[1] != 0 )); then printf '::warning::Cargo build diagnostics incomplete; see the error above\n' >&2; fi
printf '\nBuild exit: %s; elapsed: %ss.\n' "${status[0]}" "$SECONDS" | tee -a "$GITHUB_STEP_SUMMARY"
exit "${status[0]}"
