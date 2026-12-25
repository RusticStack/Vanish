#!/usr/bin/env bash
# Runs Server.test.tsx against the real server with its replay agent: scripts/server-test.sh
# See real-server.sh for what it needs. NSH names the nsh program, TEST another test file. The
# arguments go to `nsh test`.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/real-server.sh
"${NSH:-nsh}" test "${TEST:-Server.test.tsx}" "$@"
