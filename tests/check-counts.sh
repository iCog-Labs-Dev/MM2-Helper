#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

for name in count-fast count-min count-factorized; do
  MM2_FACTORIZED_TRACE=1 "${MORK_BIN:-mork}" run "$name.metta" "$tmp/$name" \
    --steps 100 --instrumentation 0 >"$tmp/$name.log" 2>&1 || {
    cat "$tmp/$name.log" >&2
    exit 1
  }
done

grep -Fx '(count-fast-result 18)' "$tmp/count-fast"
while read -r expected; do
  grep -Fx "$expected" "$tmp/count-min"
done < <(sed -n 's/^;;   \(([^)]*)\).*/\1/p' count-min.metta)
grep -Fx '(factorized-count-result 18)' "$tmp/count-factorized"
grep -Fx '(factorized-zero-result 0)' "$tmp/count-factorized"
grep -Fx '(factorized-join-result 5)' "$tmp/count-factorized"
grep -F 'count-factorized finish: result=Some(5)' "$tmp/count-factorized.log"
grep -Fx '(factorized-fallback-result 2)' "$tmp/count-factorized"
