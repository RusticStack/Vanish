// The real worker with a fake Agent SDK.
import { registerHooks } from "node:module";

const sdk = new URL("./sdk.mjs", import.meta.url).href;

registerHooks({
  resolve(specifier, context, nextResolve) {
    return specifier === "@anthropic-ai/claude-agent-sdk"
      ? { url: sdk, shortCircuit: true }
      : nextResolve(specifier, context);
  },
});
await import("../../../../vanish-claude/worker/worker.mjs");
