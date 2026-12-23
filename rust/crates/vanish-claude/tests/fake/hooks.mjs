// Makes the worker load the fake SDK instead of the installed one: node --import <this file>.
import { registerHooks } from "node:module";

const fake = new URL("./sdk.mjs", import.meta.url).href;

registerHooks({
  resolve(specifier, context, nextResolve) {
    return specifier === "@anthropic-ai/claude-agent-sdk"
      ? { url: fake, shortCircuit: true }
      : nextResolve(specifier, context);
  },
});
