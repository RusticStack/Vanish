#!/usr/bin/env bash
# Runs the binaries from "Compile tests" in test.yml.
set -euo pipefail

# Nextest prints the run ID after discovery. Time that boundary without listing tests twice.
timings() {
  local start=$EPOCHREALTIME line run
  while IFS= read -r line; do
    printf '%s\n' "$line"
    [[ $line == *'Nextest run'* ]] || continue
    run=$EPOCHREALTIME
    cat
    awk -v start="$start" -v run="$run" -v end="$EPOCHREALTIME" \
      'BEGIN { printf "Test discovery %.2fs, execution %.2fs\n", run-start, end-run }' >>"$GITHUB_STEP_SUMMARY"
    break
  done
}

status=0
cargo nextest run --profile ci --no-tests pass --cargo-metadata "$RUNNER_TEMP/cargo.json" \
  --binaries-metadata "$RUNNER_TEMP/binaries.json" 2>&1 | timings || status=$?

# Only 100 means a test failed. The pinned rust-cache reads this in post-if. The separate
# actions/cache entry for our crates still requires the whole job to succeed.
if [ "$status" = 100 ]; then
  echo CACHE_ON_FAILURE=true >>"$GITHUB_ENV"
fi
exit "$status"
