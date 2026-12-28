#!/bin/sh
# Adds this Linux computer to your Vanish: Git, Tailscale, Vanish, and its server, which starts with
# the computer. Run again, it updates Vanish and adds what is missing.
#   curl -fsSL https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/linux.sh | sh
# Options come at the end: ... | sh -s -- --without-tailscale --yes
# A desktop can use --compact to get other processors' servers on demand, or --offline for both.
set -u

releases=https://github.com/RusticStack/Vanish/releases
to=$HOME/.local/opt/Vanish

say() { printf '%s\n' "$@"; }
stop() {
  printf '\n%s\n' "$1" >&2
  exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }
as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }
# Some systems have only wget at first.
fetch() { if has curl; then curl -fsSL -o "$2" "$1"; else wget -qO "$2" "$1"; fi; }
signed_in() { tailscale status >/dev/null 2>&1; }
lingers() { [ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null)" = yes ]; }

install_packages() {
  if has apt-get; then
    as_root apt-get update
    as_root apt-get install -y "$@"
  elif has dnf; then
    as_root dnf install -y "$@"
  elif has pacman; then
    as_root pacman -S --noconfirm "$@"
  elif has zypper; then
    as_root zypper --non-interactive install "$@"
  else
    false
  fi
}

# Puts the newest version in place. If it fails, $why says why, and what was there stays.
install_vanish() {
  say "" "Downloading Vanish $newest"
  why="The download broke off."
  curl -fL -# -o "$work/$file" "$releases/download/vanish-$newest/$file" || return 1
  why="What arrived is not the file of the release: its checksum is another one."
  sum=$(sha256sum <"$work/$file")
  grep -Fqx "${sum%% *}  $file" "$work/SHA256SUMS" || return 1
  why="The archive does not contain Vanish $newest for Linux $arch."
  if [ -n "$app" ]; then
    tar -xzf "$work/$file" -C "$work" || return 1
    [ -x "$work/Vanish/Vanish" ] || return 1
  else
    # Older releases put both servers in the desktop archive.
    tar -xzf "$work/$file" -C "$work" --exclude=Vanish/Vanish --exclude=Vanish/nsh || return 1
  fi
  [ "$("$work/Vanish/server/linux-$arch/vanish" --version)" = "$newest" ] || return 1
  if [ -n "$installed" ]; then
    # A restart is refused while agents work. Putting the new version there would just end them.
    "$vanish" service install >/dev/null 2>&1
    why=$("$vanish" service restart 2>&1) || {
      why=$(say "$why" | sed 's/ Wait for them, or pass --force.*//')
      return 1
    }
  fi
  why="It could not be put into $to. The reason is above."
  if [ -n "$app" ]; then
    sh "$work/Vanish/install.sh"
    return
  fi
  # What install.sh does, without the app. Its --remove takes this away too.
  mkdir -p "${to%/*}" || return 1
  stage=$(mktemp -d "${to%/*}/.vanish-install.XXXXXX") || return 1
  mv "$work/Vanish" "$stage/new" || return 1
  [ -z "$installed" ] || "$vanish" stop || return 1
  [ ! -e "$to" ] || mv "$to" "$stage/old" || return 1
  if ! mv "$stage/new" "$to"; then
    [ ! -d "$stage/old" ] || mv "$stage/old" "$to" || stop "The old version is in $stage/old."
    return 1
  fi
  rm -rf "$stage"
  stage=
}

main() {
  tailscale=yes yes= variant= stage=
  for option; do
    case $option in
      --without-tailscale) tailscale= ;;
      --yes) yes=yes ;;
      --compact | --offline)
        [ -z "$variant" ] || [ "$variant" = "$option" ] || stop "Choose --compact or --offline."
        variant=$option ;;
      *) stop "Unknown option: $option. There are --without-tailscale, --yes, --compact and --offline." ;;
    esac
  done

  # What cannot work is said before anything changes.
  same="Nothing was changed."
  [ "$(uname -s)" = Linux ] || stop "This is the setup for Linux. Windows has its own, windows.ps1. $same"
  case $(uname -m) in
    x86_64) arch=x64 machine=x86_64 ;;
    aarch64) arch=arm64 machine=aarch64 ;;
    *) stop "Vanish has no program for this processor ($(uname -m)), only for x64 and arm64. $same" ;;
  esac
  case $(uname -r) in
    *[Mm]icrosoft*) stop "This Linux runs on a Windows PC, and Vanish there looks after it. Set Vanish up on Windows, then switch this Linux on in Settings > Environments. $same" ;;
  esac
  case $(systemctl is-system-running 2>/dev/null) in
    '' | offline | unknown) stop "Vanish's server can only start with a computer that has systemd. If you reach this one with ssh, use Settings > Environments > Add server in Vanish on your PC instead. $same" ;;
  esac
  # Its server restarts, and takes its terminals and this script with it.
  [ "${TERM_PROGRAM:-}" != vanish ] || stop "This is a terminal of Vanish, which an update would end halfway. Run this in another one. $same"
  [ "$(id -u)" != 0 ] || [ -z "${SUDO_USER:-}" ] || stop "Run this without sudo, as the account that shall run your agents. $same"
  [ ! -d "$HOME/.vanish/server/versions" ] || stop "Vanish on your PC put its server here with Add server, and keeps it up to date itself. $same"

  # Without a desktop a computer gets only the server, and for arm64 there is no app.
  vanish=$to/server/linux-$arch/vanish app=
  for desktop in "$to/Vanish" /usr/share/xsessions/*.desktop /usr/share/wayland-sessions/*.desktop; do
    [ "$arch" != x64 ] || [ ! -e "$desktop" ] || app=yes
  done

  # Not in /tmp, which is often small and in memory.
  work=$(mktemp -d "$HOME/.vanish-setup.XXXXXX") || exit 1
  trap 'rm -rf "$work"; [ -z "${stage:-}" ] || [ -d "$stage/old" ] || rm -rf "$stage"' EXIT
  trap 'exit 130' INT TERM HUP
  fetch "$releases/latest/download/SHA256SUMS" "$work/SHA256SUMS"
  case $? in
    0) ;;
    # curl and wget: the server answered, but not with the file.
    22 | 8) stop "GitHub has no release of Vanish yet, so there is nothing to install. $same" ;;
    *) stop "GitHub cannot be reached. Look at the network of this computer and try again. $same" ;;
  esac
  newest=$(sed -n 's/^[0-9a-f]\{64\}  Vanish-\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)-linux-x86_64\.tar\.gz$/\1/p' "$work/SHA256SUMS")
  case $newest in '' | *[!0-9.]*) stop "The newest release of Vanish has nothing for Linux. $same" ;; esac
  file=Vanish-$newest-linux-x86_64.tar.gz
  [ -n "$variant" ] || [ ! -f "$to/server/deployment" ] || variant=--compact
  if [ -n "$app" ]; then
    [ "$variant" != --compact ] || file=VanishDesktop-$newest-linux-x86_64.tar.gz
  elif grep -Eq '  Vanish(Desktop|Server)-' "$work/SHA256SUMS"; then
    file=VanishServer-$newest-linux-$machine.tar.gz
  fi
  grep -Fq "  $file" "$work/SHA256SUMS" || stop "This release lacks $file. $same"

  # curl too: with it Vanish installs Claude Code, Codex and Antigravity here later.
  packages=
  for program in git curl; do has $program || packages="$packages $program"; done
  installed=$("$vanish" --version 2>/dev/null)
  # An older version could not read the chats of a newer one.
  is_old=yes
  [ "$(printf '%s\n' "$installed" "$newest" | sort -V | tail -n 1)" != "$installed" ] || is_old=
  if [ "$installed" = "$newest" ] && [ -n "$app" ]; then
    [ -x "$to/Vanish" ] || is_old=yes
    if [ "$variant" = --compact ]; then
      [ -f "$to/server/deployment" ] || is_old=yes
    elif [ -f "$to/server/deployment" ]; then
      is_old=yes
    fi
  fi

  say "" "This adds $(uname -n) to your Vanish, for the account $(id -un):" ""
  [ -z "$packages" ] || say "  - install$packages with the packages of this Linux"
  if [ -n "$tailscale" ]; then
    has tailscale || say "  - install Tailscale with its own installer"
    signed_in || say "  - sign in to Tailscale, in a browser on any device"
  fi
  if [ -z "$is_old" ]; then
    say "  - Vanish $installed is there and up to date"
  elif [ -n "$installed" ]; then
    say "  - update Vanish $installed to $newest, unless an agent works here"
  elif [ -n "$app" ]; then
    say "  - install Vanish $newest"
  else
    say "  - install Vanish $newest, only its server: there is no desktop for the app"
  fi
  say "  - start its server with this computer, also while nobody is signed in" ""
  if [ "$(id -u)" = 0 ]; then
    say "You are root, so your agents may change everything here. An account of its own is safer."
  elif [ -n "$packages" ] || ! lingers || { [ -n "$tailscale" ] && ! signed_in; }; then
    has sudo || stop "Some of this needs an administrator, and there is no sudo here. $same"
    say "sudo may ask for your password: packages, Tailscale and running while nobody is" "signed in need an administrator. Everything else goes into your own account."
  fi
  if [ -z "$yes" ]; then
    printf 'Go on? [Y/n] '
    read -r answer || stop "Nobody can answer here. The option --yes does it. $same"
    case $answer in '' | [Yy]*) ;; *) stop "$same" ;; esac
  fi

  # shellcheck disable=SC2086 # one word for each package
  [ -z "$packages" ] || install_packages $packages || stop "This could not be installed:$packages. Install it yourself, then run this again."
  if [ -n "$tailscale" ] && ! has tailscale; then
    { fetch https://tailscale.com/install.sh "$work/tailscale.sh" && sh "$work/tailscale.sh"; } ||
      stop "Tailscale could not be installed. Try again, or leave it out with --without-tailscale."
  fi
  kept=
  if [ -n "$is_old" ] && ! install_vanish; then
    [ -n "$installed" ] || stop "Vanish was not installed. $why"
    kept=yes
  fi
  lingers || as_root loginctl enable-linger "$(id -un)"
  "$vanish" service install || stop "Vanish is installed, but its server does not start with this computer. Run this again once the reason above is gone."

  # Last, because it waits for a person. The server notices it by itself.
  if [ -n "$tailscale" ] && ! signed_in && [ -t 0 ]; then
    say "" "Tailscale shows an address. Open it on any device and sign in with the same user" "as on your other computers. Ctrl+C leaves that for later."
    trap : INT
    as_root tailscale up
    trap 'exit 130' INT
  fi

  name=$("$vanish" environment name)
  name=${name% (the*}
  say ""
  [ -z "$kept" ] || say "Vanish stays at $installed: $why" "Run this again later for $newest." ""
  if [ -z "$tailscale" ] && ! signed_in; then
    say "Without Tailscale your PC reaches this computer only over SSH: Settings > Environments > Add server."
  else
    signed_in || say "Still to do here: $([ "$(id -u)" = 0 ] || printf 'sudo ')tailscale up"
    say "In Vanish on your main PC, turn on \"$name\":" "  Settings > Environments > Your other computers"
  fi
  say "" "Everything else is done from there, with $name chosen:" \
    "  - Settings > Providers installs Claude Code, Codex and Antigravity and signs in." \
    "  - Add project adds or clones your projects." \
    "  - Update shows there when a new version of Vanish is out."
}

# The script itself may come through standard input, so the answers come from the terminal.
if (: </dev/tty) 2>/dev/null; then
  main "$@" </dev/tty
else
  main "$@" </dev/null
fi
