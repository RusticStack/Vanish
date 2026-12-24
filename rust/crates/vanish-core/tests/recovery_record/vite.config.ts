// Runs record.test.ts against the TypeScript recovery. Nothing under apps/ or packages/ is written.
import * as NodePath from "node:path";

const here = import.meta.dirname.replaceAll("\\", "/");
// VANISH_TS_ROOT names a checkout with the TypeScript sources and their node_modules.
const repo = (process.env.VANISH_TS_ROOT ?? NodePath.resolve(here, "../../../../..")).replaceAll("\\", "/");
const server = `${repo}/apps/server`;

export default {
  root: server,
  cacheDir: process.env.VANISH_CACHE_DIR,
  plugins: [
    {
      name: "vanish-recovery-record",
      enforce: "pre" as const,
      async resolveId(this: any, source: string, importer: string | undefined) {
        if (!importer?.replaceAll("\\", "/").startsWith(`${here}/`)) return undefined;
        if (source.startsWith("server/")) return `${server}/src/${source.slice(7)}`;
        if (/^(effect|@effect|@t3tools)(\/|$)/.test(source))
          return this.resolve(source, `${server}/src/bin.ts`, { skipSelf: true });
        return undefined;
      },
    },
  ],
  test: {
    dir: here,
    include: ["*.test.ts"],
    fileParallelism: false,
    testTimeout: 600_000,
    server: { fs: { allow: [repo, here] } },
  },
};
