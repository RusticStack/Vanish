#!/usr/bin/env bash
# Runs Accounts.test.tsx against the real server with invented vendor programs and an invented Orca:
#   VANISH_SERVER_BIN=<vanish> scripts/accounts-test.sh
# NSH names the nsh program; CARGO_TARGET_DIR is used by its build. The server gets a home folder of
# its own, so nothing of the person running this is read, and nobody is signed in anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."
program=${VANISH_SERVER_BIN:?set VANISH_SERVER_BIN}
fakes=$(cd ../rust/crates/vanish-providers/tests && pwd)
folder=$(mktemp -d)
mkdir -p "$folder/home" "$folder/data/userdata" "$folder/tmp"
port=${PORT:-47611}

windows() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
command -v cygpath > /dev/null && ending=.cmd || ending=
bin=$(windows "$fakes")/fake/bin
cat > "$folder/data/userdata/settings.json" << END
{ "providerInstances": {
  "claudeAgent": { "driver": "claudeAgent", "config": { "binaryPath": "$bin/claude$ending" } },
  "codex": { "driver": "codex", "config": { "binaryPath": "$bin/codex$ending" } },
  "antigravity": { "driver": "antigravity", "enabled": true, "config": { "binaryPath": "$bin/agy$ending" } }
} }
END
node -e '
  const [fixtures, folder] = process.argv.slice(1);
  const { readFileSync, writeFileSync } = require("node:fs");
  const first = (name) => JSON.parse(readFileSync(`${fixtures}/${name}-scenarios.json`, "utf8"))[0];
  writeFileSync(`${folder}/claude.json`, JSON.stringify(first("claude")));
  writeFileSync(`${folder}/codex.json`, JSON.stringify({ ...first("codex").scenario, signInAfter: 500 }));
' "$(windows "$fakes/fixtures")" "$(windows "$folder")"

opener=$$
[ -r "/proc/$$/winpid" ] && opener=$(cat "/proc/$$/winpid")
OPEN_IN=$opener node scripts/invented-orca.mjs "$(windows "$folder")" "${CHATS:-6}" > /dev/null

home=$(windows "$folder/home")
clean() {
  env -i PATH="$(dirname "$(command -v node)"):${SYSTEMROOT:+$(cygpath "$SYSTEMROOT")/System32:}/usr/bin:/bin" \
    HOME="$home" USERPROFILE="$home" APPDATA="$home/AppData/Roaming" LOCALAPPDATA="$home/AppData/Local" \
    TMP="$(windows "$folder/tmp")" TEMP="$(windows "$folder/tmp")" \
    ${SYSTEMROOT:+SystemRoot="$SYSTEMROOT" ComSpec="$COMSPEC" PATHEXT="$PATHEXT"} \
    FAKE_CLAUDE="$(windows "$folder/claude.json")" FAKE_CODEX="$(windows "$folder/codex.json")" \
    FAKE_SIGN_IN="$(windows "$folder/signed-in")" VANISH_REPLAY=1 "$@"
}
clean "$program" serve --base-dir "$(windows "$folder/data")" --port "$port" > "$folder/server.log" 2>&1 &
trap 'curl -s -X POST -H "x-vanish-app: 1" "http://127.0.0.1:$port/api/shutdown" > /dev/null || true; wait; [ -n "${KEEP:-}" ] && echo "kept: $folder" || rm -rf "$folder"' EXIT
for _ in $(seq 100); do curl -s -o /dev/null "http://127.0.0.1:$port/" && break; sleep 0.1; done
[ -n "${ONLY_SERVER:-}" ] && { sleep "$ONLY_SERVER"; cat "$folder/server.log"; exit; }
VANISH_SERVER="ws://127.0.0.1:$port" VANISH_FIXTURES=0 "${NSH:-nsh}" test Accounts.test.tsx "$@" || { tail -40 "$folder/server.log"; exit 1; }
