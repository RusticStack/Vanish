#!/usr/bin/env bash
# Runs Accounts.test.tsx against the real server with invented vendor programs and an invented Orca:
#   VANISH_SERVER_BIN=<vanish> scripts/accounts-test.sh
# NSH names the nsh program; CARGO_TARGET_DIR is used by its build. The server and the app get a home
# folder of their own, so nothing of the person running this is read, and nobody is signed in anywhere.
# KEEP=1 leaves that folder, ONLY_SERVER=<seconds> starts the server alone.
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
path="$(dirname "$(command -v node)"):${SYSTEMROOT:+$(cygpath "$SYSTEMROOT")/System32:}/usr/bin:/bin"
# The server asks the `orca` program it finds, and a real one would answer with this person's accounts.
if (PATH=$path; command -v orca orca.exe orca.cmd orca-ide > /dev/null); then
  echo "an orca program is in the PATH of the test: $path" >&2
  exit 1
fi
clean() {
  env -i PATH="$path" \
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

# The app reads ~/.ssh/config, asks Tailscale and saves its list of computers: all in the invented
# home. It finds the running server in the data folder and has no program to start another one.
mkdir -p "$folder/home/.ssh" "$folder/programs"
printf 'Host lab\n  HostName lab.harbor.example\n  User ada\n' > "$folder/home/.ssh/config"
without=
IFS=: read -ra parts <<< "$PATH"
real() { (PATH=$1; command -v orca orca.exe orca.cmd orca-ide tailscale tailscale.exe > /dev/null); }
for part in "${parts[@]}"; do
  real "$part" || without+="${without:+:}$part"
done
if real "$without"; then
  echo "an orca or tailscale program is in the PATH of the test: $without" >&2
  exit 1
fi
env -u VANISH_SERVER PATH="$without" HOME="$home" USERPROFILE="$home" APPDATA="$home/AppData/Roaming" \
  XDG_CONFIG_HOME="$home/.config" PROGRAMFILES="$(windows "$folder/programs")" \
  VANISH_HOME="$(windows "$folder/data")" VANISH_SERVER_BIN="$(windows "$folder/none")" \
  VANISH_FIXTURES=0 VANISH_REPLAY=1 VANISH_INVENTED_HOME=1 \
  "${NSH:-nsh}" test Accounts.test.tsx "$@" || { tail -40 "$folder/server.log"; exit 1; }
