#!/usr/bin/env bash
# Everything that has to be green. Each run adds a line to check-times.tsv: start, end, seconds, green or red.
set -euo pipefail
cd "$(dirname "$0")/.."
start=$(date +%s) result=red
trap 'end=$(date +%s); printf "%s\t%s\t%s\t%s\n" "$(date -u -d @$start +%FT%TZ)" "$(date -u -d @$end +%FT%TZ)" $((end - start)) "$result" >>check-times.tsv' EXIT
cargo clippy --workspace --all-targets -q -- -D warnings
cargo test --workspace -q
result=green
