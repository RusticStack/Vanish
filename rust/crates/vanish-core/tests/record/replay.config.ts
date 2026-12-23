// Runs core.replay.test.ts with the server's test settings.
import * as NodePath from "node:path";
import { defineConfig } from "vite-plus";

const repo = NodePath.resolve(import.meta.dirname, "../../../../..").replaceAll("\\", "/");
const here = import.meta.dirname.replaceAll("\\", "/");
const anchor = `${repo}/apps/server/src/bin.ts`;

export default defineConfig({
  root: repo,
  ...(process.env.VANISH_CACHE_DIR ? { cacheDir: process.env.VANISH_CACHE_DIR } : {}),
  plugins: [
    {
      name: "vanish-record-resolve",
      enforce: "pre",
      async resolveId(source, importer) {
        // Files here live outside the server package but use its dependencies.
        if (importer?.replaceAll("\\", "/").startsWith(`${here}/`) && /^(effect|@effect|@t3tools)(\/|$)/.test(source)) {
          return this.resolve(source, anchor, { skipSelf: true });
        }
        return undefined;
      },
    },
  ],
  test: {
    dir: here,
    include: ["core.replay.test.ts"],
    server: { fs: { allow: [repo] } },
  },
});
