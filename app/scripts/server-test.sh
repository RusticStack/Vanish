#!/usr/bin/env bash
# Runs Server.test.tsx against the real server with its replay agent: scripts/server-test.sh
# VANISH_SERVER_BIN names the server program, NSH the nsh program; CARGO_TARGET_DIR is used by
# all builds; VANISH_APP_DIR is the app to test when it is not this one. The server gets a home
# folder of its own and finds no vendor's program. SCENE is what the replay agent plays in the
# first chat; the test itself expects the default. TEST is another test file of the app. The project is a Git repository with a commit.
set -euo pipefail
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:?set CARGO_TARGET_DIR}
program=${VANISH_SERVER_BIN:?set VANISH_SERVER_BIN}
folder=$(mktemp -d)
mkdir -p "$folder/home" "$folder/project/src" "$folder/data"
printf '{\n  "name": "harbor",\n  "scripts": { "test": "vp test run" }\n}\n' > "$folder/project/package.json"
printf 'export const sum = (a: number, b: number) => a + b;\n' > "$folder/project/src/math.ts"
git -C "$folder/project" init --quiet --initial-branch main
git -C "$folder/project" add .
git -C "$folder/project" -c user.name=Test -c user.email=test@example.invalid -c commit.gpgsign=false \
  -c core.hooksPath=/dev/null commit --quiet --message "First"
cargo build --quiet --manifest-path ../rust/Cargo.toml -p vanish-launch --example first_chat

windows() { if command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
if command -v cygpath > /dev/null; then
  home=$(windows "$folder/home")
  serve="$folder/serve.cmd"
  {
    echo "@echo off"
    echo 'set "PATH=%SystemRoot%\System32;%ProgramFiles%\Git\cmd"'
    for name in HOME USERPROFILE APPDATA LOCALAPPDATA XDG_CONFIG_HOME; do echo "set \"$name=$home\""; done
    for name in CLAUDE_CONFIG_DIR CODEX_HOME ANTHROPIC_API_KEY OPENAI_API_KEY; do echo "set $name="; done
    echo "set VANISH_REPLAY=1"
    echo "\"$(windows "$program")\" %*"
  } > "$serve"
else
  serve="$folder/serve"
  cat > "$serve" << END
#!/bin/sh
exec env -i PATH=/usr/bin:/bin HOME="$folder/home" VANISH_REPLAY=1 "$program" "\$@"
END
  chmod +x "$serve"
fi
VANISH_SERVER_BIN=$(windows "$serve")
export VANISH_SERVER_BIN VANISH_REPLAY=1
data=$(windows "$folder/data")
first_chat="$target/debug/examples/first_chat"
trap '"$first_chat" stop "$data"; rm -rf "$folder"' EXIT
"$first_chat" "$data" "$(windows "$folder/project")" "${SCENE:-reply}"
cd "${VANISH_APP_DIR:-.}"
VANISH_HOME=$data VANISH_FIXTURES=0 "${NSH:-nsh}" test "${TEST:-Server.test.tsx}" "$@"
