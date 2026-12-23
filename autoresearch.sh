#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

BAZEL="${BAZEL:-/home/gilrodrigues/.local/bin/bazel}"
CACHE="${BAZEL_DISK_CACHE:-/tmp/eukhe-autoresearch-bazel-cache}"
TARGETS=(
  //crates/eukhe-chord:unit_tests
  //crates/eukhe-theme:unit_tests
  //crates/eukhe-types:unit_tests
)

rm -rf "$CACHE"
"$BAZEL" clean >/dev/null 2>&1 || true

start=$(date +%s%N)
"$BAZEL" test "${TARGETS[@]}" --disk_cache="$CACHE" --test_output=errors >&2
end=$(date +%s%N)
cold=$(( (end - start) / 1000000 ))

"$BAZEL" clean >/dev/null 2>&1 || true
start=$(date +%s%N)
"$BAZEL" test "${TARGETS[@]}" --disk_cache="$CACHE" --test_output=errors >&2
end=$(date +%s%N)
cached=$(( (end - start) / 1000000 ))

echo "METRIC bazel_test_cold_ms=$cold"
echo "METRIC bazel_test_cached_ms=$cached"
