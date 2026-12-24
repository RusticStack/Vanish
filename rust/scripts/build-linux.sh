#!/usr/bin/env bash
# Builds the server for Linux, x64 and arm64, as static programs that run on any distribution:
#   rust/scripts/build-linux.sh <folder>
# It writes linux-x64/ and linux-arm64/ there, each with vanish and vanish-ssh-askpass, which is
# what app/scripts/package.mjs wants. Runs on Linux and in Git Bash.
# Needs cargo-zigbuild and zig (they link for both processors), and once
#   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
set -euo pipefail

[ $# -eq 1 ] || { echo "rust/scripts/build-linux.sh <folder>" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "${BASH_SOURCE[0]}")/.."
for tool in cargo-zigbuild zig; do
  command -v "$tool" >/dev/null || { echo "$tool is missing." >&2; exit 1; }
done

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
done
ls -l "$out"/linux-*/*
