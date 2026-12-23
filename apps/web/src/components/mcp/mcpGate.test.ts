import { describe, expect, it } from "vite-plus/test";

import { resolveMcpGate } from "./mcpGate";

const open = {
  connected: true,
  approvalCodes: true,
  mcpUrl: "https://desk.tail1234.ts.net/mcp",
} satisfies Parameters<typeof resolveMcpGate>[0];

describe("resolveMcpGate", () => {
  it("opens at the environment's MCP URL", () => {
    expect(resolveMcpGate(open)).toEqual({ kind: "open", mcpUrl: open.mcpUrl });
  });

  it.each([
    ["a disconnected environment", { ...open, connected: false }, "disconnected"],
    ["a config still loading", { ...open, approvalCodes: undefined }, "checking"],
    ["a server without approval codes", { ...open, approvalCodes: false }, "update"],
    ["no address an agent can sign in at", { ...open, mcpUrl: null }, "no-address"],
  ] as const)("stays closed with %s", (_, input, kind) => {
    expect(resolveMcpGate(input).kind).toBe(kind);
  });
});
