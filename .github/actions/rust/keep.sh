#!/usr/bin/env bash
# Leaves in the target folder of a workspace what is worth keeping for the next run:
#   .github/actions/rust/keep.sh <workspace>
set -euo pipefail
cd "$GITHUB_WORKSPACE/$1/target"

# Nothing uses the programs again, and they are most of it.
find . -path '*/build/vanish-*' -type f \( -name '*.exe' -o -name '*.pdb' -o -executable ! -name '*.*' \) -delete

# Cargo built a crate of others again although it was there. It is not saved again, so ours, which
# were built with it, would not fit what the next run finds.
if [ -f "$RUNNER_TEMP/restored" ]; then
  again=$(find . -name '*.rmeta' -newer "$RUNNER_TEMP/restored" ! -path '*/build/vanish-*')
  if [ -n "$again" ]; then
    echo "::warning::These were built again, so nothing of this run is kept: $(head -n 3 <<<"$again" | tr '\n' ' ')"
    find . -path '*/build/vanish-*' -prune -exec rm -rf {} +
  fi
fi
