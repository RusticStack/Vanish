#!/usr/bin/env bash
# Runs Accounts.test.tsx against the real server with invented vendor programs and an invented Orca:
#   VANISH_SERVER_BIN=<vanish> scripts/accounts-test.sh
# NSH names the nsh program; CARGO_TARGET_DIR is used by its build. The server and the app get a home
# folder of their own, so nothing of the person running this is read, and nobody is signed in anywhere.
# KEEP=1 leaves that folder, ONLY_SERVER=<seconds> starts the server alone, WITHOUT_ORCA=1 leaves only
# the chats of Claude Code and Codex and runs the tests about them.
set -euo pipefail
cd "$(dirname "$0")/.."
program=${VANISH_SERVER_BIN:?set VANISH_SERVER_BIN}
fakes=$(cd ../rust/crates/vanish-providers/tests && pwd)
folder=$(mktemp -d)
mkdir -p "$folder/home/AppData/Roaming" "$folder/home/AppData/Local" "$folder/data/userdata" "$folder/tmp"
port=${PORT:-47611}

windows() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
# Without this variable a server would look for the programs and accounts of whoever runs it.
grep -q VANISH_FAKE_PROGRAMS "$program" || { echo "$program is too old for this test" >&2; exit 1; }
echo '{ "providerInstances": { "antigravity": { "driver": "antigravity", "enabled": true } } }' > "$folder/data/userdata/settings.json"
node scripts/invented-programs.mjs "$(windows "$fakes")" "$(windows "$folder")"

opener=$$
[ -r "/proc/$$/winpid" ] && opener=$(cat "/proc/$$/winpid")
OPEN_IN=$opener node scripts/invented-orca.mjs "$(windows "$folder")" "${CHATS:-6}" > /dev/null
[ -n "${WITHOUT_ORCA:-}" ] && rm -rf "$folder/home/AppData/Roaming/orca" "$folder/home/.config/orca"

home=$(windows "$folder/home")
path="$(dirname "$(command -v node)"):${SYSTEMROOT:+$(cygpath "$SYSTEMROOT")/System32:}/usr/bin:/bin"
# Real ones would answer with this person's accounts and computers.
real() { (PATH=$1; command -v orca orca.exe orca.cmd orca-ide tailscale tailscale.exe > /dev/null); }
if real "$path"; then
  echo "an orca or tailscale program is in the PATH of the test: $path" >&2
  exit 1
fi
mkdir -p "$folder/programs"
# Behind `env`, which would put the real ProgramFiles back.
apart=("$(command -v node)" scripts/without-programs.mjs "$(windows "$folder/programs")")
clean() {
  env -i PATH="$path" \
    HOME="$home" USERPROFILE="$home" APPDATA="$home/AppData/Roaming" LOCALAPPDATA="$home/AppData/Local" \
    TMP="$(windows "$folder/tmp")" TEMP="$(windows "$folder/tmp")" \
    ${SYSTEMROOT:+SystemRoot="$SYSTEMROOT" ComSpec="$COMSPEC" PATHEXT="$PATHEXT"} \
    VANISH_FAKE_PROGRAMS="$(windows "$folder")" "${apart[@]}" "$@"
}
clean "$program" serve --base-dir "$(windows "$folder/data")" --port "$port" > "$folder/server.log" 2>&1 &
trap 'curl -s -X POST -H "x-vanish-app: 1" "http://127.0.0.1:$port/api/shutdown" > /dev/null || true; wait; [ -n "${KEEP:-}" ] && echo "kept: $folder" || rm -rf "$folder"' EXIT
for _ in $(seq 600); do curl -s -o /dev/null "http://127.0.0.1:$port/" && break; sleep 0.2; done
[ -n "${ONLY_SERVER:-}" ] && { sleep "$ONLY_SERVER"; cat "$folder/server.log"; exit; }

# The app reads ~/.ssh/config, asks Tailscale and saves its list of computers: all in the invented
# home. It finds the running server in the data folder and has no program to start another one.
mkdir -p "$folder/home/.ssh"
printf 'Host lab\n  HostName lab.harbor.example\n  User ada\n' > "$folder/home/.ssh/config"
without=
IFS=: read -ra parts <<< "$PATH"
for part in "${parts[@]}"; do
  real "$part" || without+="${without:+:}$part"
done
if real "$without"; then
  echo "an orca or tailscale program is in the PATH of the test: $without" >&2
  exit 1
fi
env -u VANISH_SERVER -u VANISH_REAL_ACCOUNTS -u CLAUDE_CONFIG_DIR -u CODEX_HOME -u ORCA_HOME PATH="$without" HOME="$home" USERPROFILE="$home" APPDATA="$home/AppData/Roaming" \
  LOCALAPPDATA="$home/AppData/Local" XDG_CONFIG_HOME="$home/.config" \
  NSH_HOME="${NSH_HOME:-$(windows "${USERPROFILE:-$HOME}")/.nsh}" \
  VANISH_HOME="$(windows "$folder/data")" VANISH_SERVER_BIN="$(windows "$folder/none")" \
  VANISH_FIXTURES=0 VANISH_REPLAY=1 TERM="vanish-${WITHOUT_ORCA:+programs-}invented" \
  "${apart[@]}" "${NSH:-nsh}" test Accounts.test.tsx "$@" || { tail -40 "$folder/server.log"; exit 1; }
