#!/bin/sh
# Installs Vanish for this account, without root: ./install.sh
# Removes it again, and leaves your chats in ~/.vanish: ./install.sh --remove
set -eu
here=$(cd "$(dirname "$0")" && pwd)
id=$(basename "$here"/*.desktop .desktop)
# Not the name of the folder: unpacked twice, that is "Vanish (1)".
name=$(sed -n 's/^Exec=\([^ ]*\).*/\1/p' "$here/$id.desktop")
to="$HOME/.local/opt/$name"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$share/applications/$id.desktop"
icon="$share/icons/hicolor/256x256/apps/$id.png"
case $(uname -m) in aarch64) server=server/linux-arm64/vanish ;; *) server=server/linux-x64/vanish ;; esac

# An open app starts its server again, from the program that is about to go.
for exe in /proc/[0-9]*/exe; do
  case $(readlink "$exe") in
    "$to/$name" | "$to/$name (deleted)")
      echo "$name is open. Close it and try again." >&2
      exit 1
      ;;
  esac
done

if [ "${1:-}" = --remove ]; then
  [ ! -x "$to/$server" ] || "$to/$server" service remove --stop
  rm -rf "$to" "$entry" "$icon"
  echo "$name is removed. Your chats are still in ~/.vanish."
  exit
fi

service=
if [ "$here" != "$to" ]; then
  if "$to/$server" service status --json 2>/dev/null | grep -q '"installed": *true'; then service=yes; fi
  if [ -x "$to/$server" ] && ! "$to/$server" stop; then
    echo "The server of $name does not end. Close $name, choose \"Stop and quit\", and try again." >&2
    exit 1
  fi
  mkdir -p "$(dirname "$to")"
  rm -rf "$to.new"
  cp -R "$here" "$to.new"
  rm -rf "$to"
  mv "$to.new" "$to"
fi
mkdir -p "$(dirname "$entry")" "$(dirname "$icon")"
cp "$to/$id.png" "$icon"
# The start menu does not look into ~/.local/bin everywhere, so the entry names the whole path.
sed "s|^Exec=[^ ]*|Exec=\"$to/$name\"|" "$to/$id.desktop" > "$entry"
# Nobody may open the app for a long time on a computer that others connect to.
[ -z "$service" ] || "$to/$server" service restart || true
missing=$(ldd "$to/$name" | sed -n 's/^[[:space:]]*\(.*\) => not found.*/\1/p')
if [ -n "$missing" ]; then
  echo "$name is installed, but these libraries are missing:"
  echo "$missing"
  echo "Debian, Ubuntu: sudo apt install libgtk-4-1 libwebkitgtk-6.0-4"
  echo "Fedora: sudo dnf install gtk4 webkitgtk6.0"
  echo "Arch: sudo pacman -S gtk4 webkitgtk-6.0"
else
  echo "$name is installed in $to and stands in the start menu."
fi
