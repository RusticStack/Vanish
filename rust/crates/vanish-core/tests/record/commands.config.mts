// Runs commands.record.ts inside the TypeScript checkout of VANISH_REPO with the capture points of
// its vite.config.ts. Nothing there is written.
import * as NodePath from "node:path";
import { pathToFileURL } from "node:url";

const repo = (process.env.VANISH_REPO ?? "C:/Projects/Vanish-port").replaceAll("\\", "/");
const server = `${repo}/apps/server`;
const here = NodePath.resolve(import.meta.dirname).replaceAll("\\", "/");

export default async () => {
  const recording = (
    await import(pathToFileURL(`${repo}/rust/crates/vanish-core/tests/record/vite.config.ts`).href)
  ).default;
  const { mergeConfig } = await import(
    pathToFileURL(`${server}/node_modules/vite-plus/dist/index.js`).href
  );
  const config = mergeConfig(recording, {
    plugins: [
      {
        name: "vanish-record-commands",
        enforce: "pre",
        async resolveId(source: string, importer: string | undefined) {
          if (source.startsWith("@server/")) return `${server}/${source.slice(8)}`;
          if (
            importer?.replaceAll("\\", "/").startsWith(`${here}/`) &&
            /^(effect|@effect|@t3tools)(\/|$)/.test(source)
          )
            return (this as any).resolve(source, `${server}/src/bin.ts`, { skipSelf: true });
          return undefined;
        },
      },
    ],
  });
  config.test = {
    ...config.test,
    dir: here,
    include: ["commands.record.ts"],
    server: { fs: { allow: [repo, here] } },
  };
  return config;
};
