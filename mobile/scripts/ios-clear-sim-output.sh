#!/usr/bin/env bash
# Remove one product's previous simulator build output before `tauri ios build`.
#
#   ios-clear-sim-output.sh <gen/apple/build dir> <product name>
#
# tauri-cli 2.11.2 moves `<scheme>.xcarchive/Products/Applications/<product>.app`
# onto `arm64-sim/<product>.app` with a bare rename(2), which fails with
# ENOTEMPTY (os error 66) when the destination survives from an earlier build.
# Only that app and the scheme archive are this build's output; sibling
# products, .ipa exports and plists belong to other builds and stay.
set -euo pipefail

ARCHIVE=hylla-mobile_iOS.xcarchive

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <build-dir> <product-name>" >&2
  exit 2
fi
build=$1
product=$2

# The name becomes a path segment under rm -rf; anything that could climb out
# of arm64-sim/ is refused rather than sanitised.
if [[ -z "$product" || "$product" == "." || "$product" == ".." || "$product" == */* ]]; then
  echo "ios-clear-sim-output: refusing product name '$product'" >&2
  exit 2
fi

rm -rf -- "$build/arm64-sim/$product.app" "$build/$ARCHIVE"
