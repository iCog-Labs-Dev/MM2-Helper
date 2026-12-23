#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
"${MORK_BIN:-mork}" run indices-to-vars.metta "$tmp/state" --steps 50 --instrumentation 0
# Repeated labels must stay equal and independent of the outer variable.
grep -Fx '(roundtrip (pair $a $a))' "$tmp/state"
grep -Fx '(outer $a (pair $b $b))' "$tmp/state"
