#!/bin/bash
# Usage: bash stable-release-receipt.sh COMMIT NEW_CLI NEW_APP IOS_BUILD_NUMBER
# Writes the incoming release receipt to stdout. The producer calls this after signing.
# macOS supplies Perl and its core modules. No manifest is written inside the bundle.
release_receipt() {
  /usr/bin/perl - "$@" <<'PERL'
use strict; use warnings;
use Digest::SHA qw(sha256_hex); use File::Find; use JSON::PP;
sub hash_file {
    open my $fd, '<:raw', $_[0] or die "cannot open release file: $!\n";
    my $hash = Digest::SHA->new(256)->addfile($fd)->hexdigest;
    close $fd or die "cannot close release file: $!\n"; return $hash;
}
sub bundle_hash {
    my ($root) = @_; my %entries;
    -d $root && !-l $root or die "expected app directory\n";
    local $SIG{__WARN__} = sub { die @_ };
    find({no_chdir => 1, wanted => sub {
        my $p = $File::Find::name; return if $p eq $root;
        my $name = substr($p,length($root)+1);
        # Do not traverse links: hash their literal targets under a distinct record type.
        if (-l $p) { my $to = readlink($p); defined $to or die "cannot read bundle link\n";
            $entries{$name} = "L\0" . sha256_hex($to); }
        elsif (-f _) { $entries{$name} = "F\0" . hash_file($p); }
        elsif (!-d _) { die "unsupported bundle entry\n"; }
    }}, $root);
    my $h = Digest::SHA->new(256);
    for my $name (sort keys %entries) { $h->add($name,"\0",$entries{$name},"\0"); }
    return $h->hexdigest;
}
my ($commit,$cli,$app,$ios) = @ARGV;
@ARGV == 4 && $commit =~ /\A[0-9a-f]{40}\z/ && $ios =~ /\A[0-9]+\z/ or die "expected full commit, program, app and decimal iOS build number\n";
$app =~ s{/+\z}{}; my $mac = "$app/Contents/MacOS/Hylla";
-f $cli && -x $cli && -f $mac && -x $mac && !-l $mac or die "missing executable release part\n";
for my $dir ("$app/Contents", "$app/Contents/MacOS") { !-l $dir or die "linked executable directory\n"; }
print JSON::PP->new->canonical->encode({format=>1,source_commit=>$commit,hylla_sha256=>hash_file($cli),mac_program_sha256=>hash_file($mac),mac_bundle_sha256=>bundle_hash($app),ios_build_number=>"$ios"}), "\n";
PERL
}
if test "${BASH_SOURCE[0]}" = "$0"; then release_receipt "$@"; fi
