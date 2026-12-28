import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { join } from "node:path";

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

async function digest(bytes) {
  const hash = createHash("sha256");
  for await (const piece of bytes) hash.update(piece);
  return hash.digest("hex");
}

export const checksum = (file) => digest(createReadStream(file));

export async function deploymentIndex(version, servers, hash) {
  const lines = [];
  for (const arch of Object.keys(servers)) {
    lines.push(`${version} ${arch} ${await hash(arch, "vanish")} ${await hash(arch, "claude.tar.zst")}`);
  }
  return `${lines.join("\n")}\n`;
}

// Read only the named member, with no extraction into the release folder. Windows tar reads zip too.
async function memberHash(archive, member) {
  const windows = process.platform === "win32";
  const tar = windows ? join(process.env.SystemRoot, "System32/tar.exe") : "tar";
  const [tool, flag] = !windows && archive.endsWith(".zip") ? ["unzip", "-p"] : [tar, "-xOf"];
  const child = spawn(tool, [flag, archive, member], { stdio: ["ignore", "pipe", "inherit"], windowsHide: true });
  const finished = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code) => code === 0 ? resolve() : reject(new Error(`Cannot read ${member} from ${archive}.`)));
  });
  const [hash] = await Promise.all([digest(child.stdout), finished]);
  return hash;
}

// Manual releases may reuse independently built packages. Check what will actually be downloaded.
export async function checkDeployments(folder, version) {
  const { compact, offline, servers } = packages("Vanish", version);
  const index = await deploymentIndex(version, servers, (arch, file) =>
    memberHash(join(folder, servers[arch]), `Vanish/server/${arch}/${file}`));
  const expected = createHash("sha256").update(index).digest("hex");
  for (const [desktop, file] of [[compact, "deployment"], [offline, "checksums"]]) {
    for (const archive of [desktop.windows, desktop.linux]) {
      if (await memberHash(join(folder, archive), `Vanish/server/${file}`) !== expected) {
        throw new Error(`${archive} expects different Linux files. Rebuild the desktop packages with the servers of this release.`);
      }
    }
  }
}
