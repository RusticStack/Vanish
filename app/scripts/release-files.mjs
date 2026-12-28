import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";

// Old setup scripts look for Vanish-*-linux-x86_64.tar.gz and Vanish-*-setup.exe.
// In particular, the ARM64 server in an old installation needs the *offline* x64 archive.
export function packages(name, version, machine = "x86_64") {
  const desktop = (prefix) => ({
    setup: `${prefix}-${version}-setup.exe`,
    windows: `${prefix}-${version}-windows-${machine}.zip`,
    linux: `${prefix}-${version}-linux-${machine}.tar.gz`,
  });
  return {
    offline: desktop(name),
    compact: desktop(`${name}Desktop`),
    servers: {
      "linux-x64": `${name}Server-${version}-linux-x86_64.tar.gz`,
      "linux-arm64": `${name}Server-${version}-linux-aarch64.tar.gz`,
    },
    android: `${name}-${version}-android-aarch64.apk`,
  };
}

export async function checksum(file) {
  const hash = createHash("sha256");
  for await (const piece of createReadStream(file)) hash.update(piece);
  return hash.digest("hex");
}
