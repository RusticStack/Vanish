import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { checkDeployments, checksum, deploymentIndex, packages } from "./release-files.mjs";

test("compact and offline desktops must agree with the server and worker in each published archive", async (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "vanish release "));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const version = "1.2.3";
  const { compact, offline, servers } = packages("Vanish", version);
  const windows = process.platform === "win32";
  const tar = windows ? join(process.env.SystemRoot, "System32/tar.exe") : "tar";
  const pack = (archive, ...files) => {
    const zip = archive.endsWith(".zip");
    const [tool, flag] = zip && !windows ? ["zip", "-q"] : [tar, zip ? "-acf" : "-czf"];
    execFileSync(tool, [flag, archive, ...files], { cwd, windowsHide: true });
  };
  const server = "Vanish/server";
  const path = (arch, file) => join(cwd, server, arch, file);
  const packServer = (arch) => pack(servers[arch], `${server}/${arch}/vanish`, `${server}/${arch}/claude.tar.zst`);
  for (const arch of Object.keys(servers)) {
    mkdirSync(join(cwd, server, arch), { recursive: true });
    writeFileSync(path(arch, "vanish"), `server ${arch}`);
    writeFileSync(path(arch, "claude.tar.zst"), `worker ${arch}`);
    packServer(arch);
  }
  const index = `${server}/deployment`;
  const pins = await deploymentIndex(version, servers, (arch, file) => checksum(path(arch, file)));
  writeFileSync(join(cwd, index), pins);
  for (const desktop of [compact.windows, compact.linux]) pack(desktop, index);
  const bundled = `${server}/checksums`;
  writeFileSync(join(cwd, bundled), pins);
  for (const desktop of [offline.windows, offline.linux]) pack(desktop, bundled);
  await checkDeployments(cwd, version);

  writeFileSync(path("linux-arm64", "claude.tar.zst"), "different worker");
  packServer("linux-arm64");
  await assert.rejects(checkDeployments(cwd, version), /windows-x86_64\.zip expects different Linux files/);
  writeFileSync(join(cwd, index), await deploymentIndex(version, servers, (arch, file) => checksum(path(arch, file))));
  pack(compact.windows, index);
  await assert.rejects(checkDeployments(cwd, version), /linux-x86_64\.tar\.gz expects different Linux files/);
  pack(compact.linux, index);
  await assert.rejects(checkDeployments(cwd, version), /Vanish-1\.2\.3-windows-x86_64\.zip expects different Linux files/);
  writeFileSync(join(cwd, bundled), await deploymentIndex(version, servers, (arch, file) => checksum(path(arch, file))));
  pack(offline.windows, bundled);
  await assert.rejects(checkDeployments(cwd, version), /Vanish-1\.2\.3-linux-x86_64\.tar\.gz expects different Linux files/);
  pack(offline.linux, bundled);
  await checkDeployments(cwd, version);
});
