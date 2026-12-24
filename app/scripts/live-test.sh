#!/usr/bin/env bash
# Runs Live.test.tsx against the invented server: scripts/live-test.sh [threads] [streaming chats]
# NSH names the nsh program; CARGO_TARGET_DIR is used by both builds. VANISH_APP_DIR is the app to
# test when it is not this one, such as the copy of scripts/mirror/live.mjs. VANISH_FAKE_SERVER is
# fake_server already built.
set -euo pipefail
cd "$(dirname "$0")/.."
fake_server=${VANISH_FAKE_SERVER:-}
if [ -z "$fake_server" ]; then
  fake_server="${CARGO_TARGET_DIR:?set CARGO_TARGET_DIR}/debug/examples/fake_server"
  cargo build --quiet --manifest-path ../rust/Cargo.toml -p vanish-client --example fake_server
fi
address=$(mktemp)
"$fake_server" "${1:-200}" "${2:-0}" > "$address" &
server=$!
trap 'kill $server; rm -f "$address"' EXIT
until [ -s "$address" ]; do sleep 0.1; done
cd "${VANISH_APP_DIR:-.}"
VANISH_SERVER=$(cat "$address") "${NSH:-nsh}" test Live.test.tsx
