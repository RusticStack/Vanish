#!/usr/bin/env bash
# Runs Quit.test.tsx against the real server and looks at the server after each time the app quit:
# scripts/quit-test.sh, with the variables of server-test.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
SCENE=bench-stream source scripts/real-server.sh
cd "${VANISH_APP_DIR:-.}"
"${NSH:-nsh}" test Quit.test.tsx --filter "keep running" "$@"
"$first_chat" running "$data" || { echo "The server ended although its agents were to go on."; exit 1; }
sleep 5
"${NSH:-nsh}" test Quit.test.tsx --filter "stop with the app" "$@"
if "$first_chat" running "$data"; then echo "The server still runs."; exit 1; fi
