#!/usr/bin/env bash
# Builds the server for Linux, x64 and arm64, as static programs that run on any distribution:
#   rust/scripts/build-linux.sh <folder> [x64|arm64]
# It writes linux-x64/ and linux-arm64/ there, or only the one that is named, each with vanish and
# vanish-ssh-askpass, the folder claude/ (Node.js and Anthropic's SDK, for a package of that
# platform) and the same as claude.tar.zst (for a computer reached over SSH). app/scripts/package.mjs
# wants all of it.
# Runs on Linux and in Git Bash.
# Needs cargo-zigbuild and zig (they link for both processors) and node with npm. rustup installs both
# targets with the toolchain of rust-toolchain.toml.
set -euo pipefail

case $#${2:-} in 1 | 2x64 | 2arm64) ;; *) echo "rust/scripts/build-linux.sh <folder> [x64|arm64]" >&2; exit 2 ;; esac
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "${BASH_SOURCE[0]}")/.."
for tool in cargo-zigbuild zig node npm; do
  command -v "$tool" >/dev/null || { echo "$tool is missing." >&2; exit 1; }
done

rust=$(rustc --print sysroot)
host=$(rustc -vV | sed -n 's/^host: //p')
target=${CARGO_TARGET_DIR:-target}
triples=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
case ${2:-} in x64) triples=("${triples[0]}") ;; arm64) triples=("${triples[1]}") ;; esac
cargo-zigbuild zigbuild --release --locked "${triples[@]/#/--target=}" \
  -p vanish-server --bin vanish -p vanish-ssh --bin vanish-ssh-askpass

for triple in "${triples[@]}"; do
  case $triple in x86_64-*) name=linux-x64 ;; *) name=linux-arm64 ;; esac
  mkdir -p "$out/$name"
  for program in vanish vanish-ssh-askpass; do
    # Another name first: a running program cannot be written over.
    cp "$target/$triple/release/$program" "$out/$name/$program.new"
    chmod 755 "$out/$name/$program.new"
    mv -f "$out/$name/$program.new" "$out/$name/$program"
  done
  rm -rf "$out/$name/claude"
  # The toolchain's objcopy looks for its library in another place than where rustup puts it.
  LD_LIBRARY_PATH="$rust/lib" STRIP="$rust/lib/rustlib/$host/bin/rust-objcopy" \
    node crates/vanish-claude/worker/ship.mjs "$name" "$out/$name/claude" "$out/$name/claude.tar.zst"
done
ls -l "$out"/linux-*/*
