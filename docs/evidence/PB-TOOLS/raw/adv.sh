#!/bin/bash
q(){
  if [ -n "$3" ]; then body="{\"package\":{\"name\":\"$1\",\"ecosystem\":\"$2\"},\"version\":\"$3\"}"; else body="{\"package\":{\"name\":\"$1\",\"ecosystem\":\"$2\"}}"; fi
  ids=$(curl -sS -X POST https://api.osv.dev/v1/query -d "$body" | jq -r '(.vulns // []) | map(.id) | join(",")')
  echo "OSV $2 $1 ${3:-ALLVERSIONS}: ${ids:-NONE}"
}
q time crates.io 0.1.0
q cargo-nextest crates.io 0.9.144
q cargo-nextest crates.io
q cargo-llvm-cov crates.io 0.9.1
q cargo-llvm-cov crates.io
q cargo-dist crates.io 0.32.0
q cargo-dist crates.io
q cargo-binstall crates.io
q lodash npm 4.17.4
q pnpm npm 11.9.0
q pnpm npm
for r in nextest-rs/nextest taiki-e/cargo-llvm-cov axodotdev/cargo-dist taiki-e/install-action cargo-bins/cargo-binstall pnpm/pnpm nodejs/node actions/setup-node pnpm/action-setup dtolnay/rust-toolchain; do
  echo "GHSA $r: $(curl -sS "https://api.github.com/repos/$r/security-advisories?per_page=100" | jq -r 'if type=="array" then (map(.ghsa_id + "(" + .published_at[0:10] + ";patched=" + ([.vulnerabilities[]?.patched_versions]|join("|")) + ")") | join(" ") | if .=="" then "0" else . end) else (.message // "err") end')"
done
