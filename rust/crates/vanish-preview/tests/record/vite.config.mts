// Runs the files of this folder inside the TypeScript server of VANISH_REPO. Nothing there is written.
import * as NodePath from "node:path";
import { pathToFileURL } from "node:url";

const repo = (process.env.VANISH_REPO ?? "C:/Projects/Vanish-port").replaceAll("\\", "/");
const server = `${repo}/apps/server`;
const here = NodePath.resolve(import.meta.dirname).replaceAll("\\", "/");

export default async () => {
  const serverConfig = (await import(pathToFileURL(`${server}/vite.config.ts`).href)).default;
  const { mergeConfig } = await import(pathToFileURL(`${server}/node_modules/vite-plus/dist/index.js`).href);
  return mergeConfig(serverConfig, {
    root: server,
    ...(process.env.VANISH_CACHE_DIR ? { cacheDir: process.env.VANISH_CACHE_DIR } : {}),
    plugins: [
      {
        name: "vanish-record",
        enforce: "pre",
        async resolveId(source: string, importer: string | undefined) {
          if (source.startsWith("@server/")) return `${server}/src/${source.slice(8)}`;
          if (importer?.replaceAll("\\", "/").startsWith(`${here}/`) && /^(effect|@effect|@t3tools)(\/|$)/.test(source))
            return (this as any).resolve(source, `${server}/src/bin.ts`, { skipSelf: true });
          return undefined;
        },
      },
    ],
    test: { dir: here, include: ["*.record.ts"], server: { fs: { allow: [repo, here] } } },
  });
};
