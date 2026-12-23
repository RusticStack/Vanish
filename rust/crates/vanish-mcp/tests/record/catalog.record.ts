// Writes every tool the TypeScript server offers, as a client is told about it.
import { it } from "@effect/vitest";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import { McpSchema, McpServer } from "effect/ai";

import { layerAdvertisedTools } from "./layers.ts";

const fs = process.getBuiltinModule("node:fs");

it.layer(layerAdvertisedTools)("catalog", (it) => {
  it.effect("writes the tools", () =>
    Effect.gen(function* () {
      const mcp = yield* McpServer.McpServer;
      const tools = mcp.tools.map(({ tool, annotations }) => ({
        ...JSON.parse(JSON.stringify(tool)),
        enabledWhen: (Context.getOrUndefined(annotations, McpSchema.EnabledWhen) as any)?.name,
      }));
      fs.writeFileSync(process.env.VANISH_OUT!, JSON.stringify(tools, null, 1));
    }),
  );
});
