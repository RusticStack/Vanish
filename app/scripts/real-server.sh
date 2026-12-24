# Sourced by the scripts that test the app with the real server: a folder with a server program, a
# Git project and a chat, and `stop_server` for the end. The server gets a home folder of its own
# and finds no vendor's program. VANISH_SERVER_BIN names the server program. VANISH_FIRST_CHAT is
# first_chat already built; without it CARGO_TARGET_DIR is where to build it. SCENE is what the
# replay agent plays in the first chat.
program=${VANISH_SERVER_BIN:?set VANISH_SERVER_BIN}
folder=$(mktemp -d)
mkdir -p "$folder/home" "$folder/project/src" "$folder/data"
printf '{\n  "name": "harbor",\n  "scripts": { "test": "vp test run" }\n}\n' > "$folder/project/package.json"
printf 'export const sum = (a: number, b: number) => a + b;\n' > "$folder/project/src/math.ts"
git -C "$folder/project" init --quiet --initial-branch main
git -C "$folder/project" add .
git -C "$folder/project" -c user.name=Test -c user.email=test@example.invalid -c commit.gpgsign=false \
  -c core.hooksPath=/dev/null commit --quiet --message "First"
first_chat=${VANISH_FIRST_CHAT:-}
if [ -z "$first_chat" ]; then
  first_chat="${CARGO_TARGET_DIR:?set CARGO_TARGET_DIR}/debug/examples/first_chat"
  cargo build --quiet --manifest-path ../rust/Cargo.toml -p vanish-launch --example first_chat
fi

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
    # Git Bash puts the real values back for what it starts, and the server would find this
    # computer's own Tailscale and programs.
    for name in ProgramFiles 'ProgramFiles(x86)' ProgramW6432; do echo "set \"$name=$home\""; done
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
trap '"$first_chat" stop "$data"; rm -rf "$folder"' EXIT
"$first_chat" "$data" "$(windows "$folder/project")" "${SCENE:-reply}"
export VANISH_HOME=$data VANISH_FIXTURES=0
