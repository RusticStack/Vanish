#!/usr/bin/env bash
# Runs Server.test.tsx against the real server with its replay agent: scripts/server-test.sh
# See real-server.sh for what it needs. NSH names the nsh program; VANISH_APP_DIR is the app to test
# when it is not this one, TEST another test file of it. The arguments go to `nsh test`.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/real-server.sh
cd "${VANISH_APP_DIR:-.}"
"${NSH:-nsh}" test "${TEST:-Server.test.tsx}" "$@"
