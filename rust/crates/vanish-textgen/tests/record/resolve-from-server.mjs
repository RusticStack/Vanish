// Lets the recording scripts in this folder import the server's own dependencies.
import { registerHooks } from "node:module";
import { pathToFileURL } from "node:url";
const server = pathToFileURL(`${process.env.VANISH_TYPESCRIPT}/apps/server/package.json`).href;
registerHooks({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (error) {
      return nextResolve(specifier, { ...context, parentURL: server });
    }
  },
});
