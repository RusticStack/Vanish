// Lets the recording scripts in this folder import the server's own dependencies.
import { registerHooks } from "node:module";
const server = new URL("../../../../../apps/server/package.json", import.meta.url).href;
registerHooks({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (error) {
      return nextResolve(specifier, { ...context, parentURL: server });
    }
  },
});
