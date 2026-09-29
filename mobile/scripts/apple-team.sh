#!/usr/bin/env bash
# Print the Apple development team id a signed iOS build signs with, on stdout
# and nowhere else.
#
#   team=$(bash scripts/apple-team.sh) || exit 2
#
# The one place a build learns the team. An explicit APPLE_DEVELOPMENT_TEAM
# wins. Otherwise the id is read from this Mac: the Organizational Unit of the
# valid "Apple Development" signing certificate in the keychain, which is where
# Apple stamps the team. It is derived on every run and never stored, so no file
# in the repo ever has to hold it.
#
# Only identities `security find-identity -v` calls valid count: an expired or
# revoked certificate, or one whose private key lives on another Mac, cannot
# sign. Two teams are refused rather than guessed between.
#
# The id goes to stdout only, never stderr, so it reaches the variable that
# asked for it and never a log.
#
# Plain bash 3.2: this runs under macOS's own /bin/bash as readily as any other.
set -euo pipefail

fail() {
  echo "apple-team: $*" >&2
  exit 2
}

if [[ -n "${APPLE_DEVELOPMENT_TEAM:-}" ]]; then
  printf '%s\n' "$APPLE_DEVELOPMENT_TEAM"
  exit 0
fi

fix="sign in to your Apple account in Xcode (Settings > Accounts), then Manage Certificates > + > Apple Development. Or set APPLE_DEVELOPMENT_TEAM to choose the team yourself"

command -v security >/dev/null ||
  fail "no 'security' command, so the keychain cannot be read. A signed iOS build needs macOS with Xcode installed"
command -v openssl >/dev/null ||
  fail "no 'openssl' command, so a certificate cannot be read. macOS ships one at /usr/bin/openssl"

identities=$(security find-identity -v -p codesigning) ||
  fail "'security find-identity -v -p codesigning' failed, so the signing identities cannot be read"

# SHA-1 of every valid Apple Development identity, space-separated and padded
# so a membership test is one `case`.
valid=" "
line_re='^[[:space:]]*[0-9]+\)[[:space:]]+([0-9A-F]{40})[[:space:]]+"Apple Development: '
while IFS= read -r line; do
  if [[ $line =~ $line_re ]]; then
    valid+="${BASH_REMATCH[1]} "
  fi
done <<<"$identities"

if [[ $valid == " " ]]; then
  fail "no valid 'Apple Development' signing certificate in the keychain. To make one: $fix"
fi

certs=$(security find-certificate -a -Z -c "Apple Development" -p) ||
  fail "'security find-certificate' failed, so the Apple Development certificates cannot be read"

teams=" "
read_certs=0
sha=""
pem=""
in_pem=0
ou_re='^[[:space:]]*organizationalUnitName[[:space:]]*=[[:space:]]*(.*)$'
while IFS= read -r line; do
  case $line in
    "SHA-1 hash: "*)
      sha=${line#SHA-1 hash: }
      ;;
    "-----BEGIN CERTIFICATE-----")
      in_pem=1
      pem="$line"$'\n'
      ;;
    "-----END CERTIFICATE-----")
      pem+="$line"$'\n'
      in_pem=0
      case $valid in
        *" $sha "*) ;;
        *) continue ;;
      esac
      subject=$(openssl x509 -noout -subject -nameopt multiline <<<"$pem") ||
        fail "openssl could not read the subject of a valid Apple Development certificate"
      ou=""
      ous=0
      while IFS= read -r field; do
        if [[ $field =~ $ou_re ]]; then
          ou=${BASH_REMATCH[1]}
          ous=$((ous + 1))
        fi
      done <<<"$subject"
      if ((ous != 1)); then
        fail "a valid Apple Development certificate carries $ous Organizational Unit fields, not one, so it names no single team"
      fi
      if [[ ! $ou =~ ^[A-Z0-9]{10}$ ]]; then
        fail "a valid Apple Development certificate's Organizational Unit is not a ten-character team id"
      fi
      read_certs=$((read_certs + 1))
      case $teams in
        *" $ou "*) ;;
        *) teams+="$ou " ;;
      esac
      ;;
    *)
      if ((in_pem)); then
        pem+="$line"$'\n'
      fi
      ;;
  esac
done <<<"$certs"

if ((read_certs == 0)); then
  fail "the keychain lists a valid Apple Development identity but returned no certificate for it"
fi

# Unquoted on purpose: a team id is [A-Z0-9] only, so splitting is exact.
# shellcheck disable=SC2086
set -- $teams
if (($# > 1)); then
  fail "$# teams have a valid Apple Development certificate on this Mac. Set APPLE_DEVELOPMENT_TEAM to the one to build with; 'security find-identity -v -p codesigning' lists the certificates"
fi
printf '%s\n' "$1"
