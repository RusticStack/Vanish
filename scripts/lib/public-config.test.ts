// oxlint-disable effecttsgo/node-builtin-import -- Tests exercise root env file precedence directly.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { afterEach, describe, expect, it } from "vite-plus/test";

import { loadRepoEnv } from "./public-config.ts";

const temporaryDirectories: string[] = [];

afterEach(() => {
  for (const directory of temporaryDirectories.splice(0)) {
    NodeFS.rmSync(directory, { recursive: true, force: true });
  }
});

describe("loadRepoEnv", () => {
  it("applies process, root local, and root precedence in that order", () => {
    const repoRoot = makeTemporaryDirectory();
    NodeFS.writeFileSync(
      NodePath.join(repoRoot, ".env"),
      "T3CODE_APPLE_TEAM_ID=ROOT000000\nT3CODE_MACOS_PROVISIONING_PROFILE=/root.provisionprofile\n",
    );
    NodeFS.writeFileSync(
      NodePath.join(repoRoot, ".env.local"),
      "T3CODE_APPLE_TEAM_ID=LOCAL00000\n",
    );

    expect(loadRepoEnv({ baseEnv: {}, repoRoot })).toEqual({
      T3CODE_APPLE_TEAM_ID: "LOCAL00000",
      T3CODE_MACOS_PROVISIONING_PROFILE: "/root.provisionprofile",
    });
    expect(
      loadRepoEnv({ baseEnv: { T3CODE_APPLE_TEAM_ID: "PROCESS000" }, repoRoot })
        .T3CODE_APPLE_TEAM_ID,
    ).toBe("PROCESS000");
  });
});

function makeTemporaryDirectory() {
  const directory = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "t3code-public-config-"));
  temporaryDirectories.push(directory);
  return directory;
}
