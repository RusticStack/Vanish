#!/usr/bin/env bash
# Builds the server for Linux, x64 and arm64, as static programs that run on any distribution:
#   rust/scripts/build-linux.sh <folder>
# It writes linux-x64/ and linux-arm64/ there, each with vanish and vanish-ssh-askpass, the folder
# claude/ (Node.js and Anthropic's SDK, for a package of that platform) and the same as
# claude.tar.zst (for a computer reached over SSH). app/scripts/package.mjs wants all of it.
# Runs on Linux and in Git Bash.
# Needs cargo-zigbuild and zig (they link for both processors), node with npm, and once
#   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
set -euo pipefail

[ $# -eq 1 ] || { echo "rust/scripts/build-linux.sh <folder>" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "${BASH_SOURCE[0]}")/.."
for tool in cargo-zigbuild zig node npm; do
  command -v "$tool" >/dev/null || { echo "$tool is missing." >&2; exit 1; }
done

rust=$(rustc --print sysroot)
host=$(rustc -vV | sed -n 's/^host: //p')
target=${CARGO_TARGET_DIR:-target}
x64=x86_64-unknown-linux-musl
arm64=aarch64-unknown-linux-musl
cargo-zigbuild zigbuild --release --locked --target "$x64" --target "$arm64" \
  -p vanish-server --bin vanish -p vanish-ssh --bin vanish-ssh-askpass

for pair in "linux-x64 $x64" "linux-arm64 $arm64"; do
  read -r name triple <<<"$pair"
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
