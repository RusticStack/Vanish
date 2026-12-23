// Runs the files of this folder inside the TypeScript server of VANISH_REPO. Nothing there is written.
import * as NodePath from "node:path";
import { pathToFileURL } from "node:url";

const repo = (process.env.VANISH_REPO ?? "C:/Projects/Vanish-port").replaceAll("\\", "/");
const server = `${repo}/apps/server`;
const core = "apps/server/src/orchestration-v2";
type Splice = readonly [find: string, replace: string];
const splices: Record<string, ReadonlyArray<Splice>> = {
  [`${core}/Orchestrator.ts`]: [
    ["    dispatch: dispatchWithReceipt,", "    dispatch: __vr.dispatch(__vrLimit, dispatchWithReceipt),"],
  ],
  [`${core}/EventSink.ts`]: [
    [
      "Effect.andThen(eventStore.publishCommitted(events)),",
      "Effect.andThen(__vr.batch(events)),\n          Effect.andThen(eventStore.publishCommitted(events)),",
    ],
    [
      ": eventStore.publishCommitted([result.event]),",
      ": __vr.batch([result.event]).pipe(Effect.andThen(eventStore.publishCommitted([result.event]))),",
    ],
  ],
  [`${core}/ThreadLaunchService.ts`]: [
    ["return ThreadLaunchService.of({", "return __vr.launch({"],
  ],
};
const here = NodePath.resolve(import.meta.dirname).replaceAll("\\", "/");
export default async () => {
const serverConfig = (await import(pathToFileURL(`${server}/vite.config.ts`).href)).default;
const { mergeConfig } = await import(
  pathToFileURL(`${server}/node_modules/vite-plus/dist/index.js`).href
);

return mergeConfig(serverConfig, {
  root: server,
  ...(process.env.VANISH_CACHE_DIR ? { cacheDir: process.env.VANISH_CACHE_DIR } : {}),
  plugins: [
    {
      name: "vanish-record",
      enforce: "pre",
      async resolveId(source: string, importer: string | undefined) {
        if (source.startsWith("@server/")) return `${server}/src/${source.slice(8)}`;
        if (
          importer?.replaceAll("\\", "/").startsWith(`${here}/`) &&
          /^(effect|@effect|@t3tools)(\/|$)/.test(source)
        )
          return (this as any).resolve(source, `${server}/src/bin.ts`, { skipSelf: true });
        return undefined;
      },
      transform(code: string, id: string) {
        const path = id.replaceAll("\\", "/").split("?")[0]!;
        const name = path.startsWith(`${repo}/`) ? path.slice(repo.length + 1) : "";
        const list = process.env.VANISH_SPLICE ? splices[name] : undefined;
        if (!list) return undefined;
        let out = code.replaceAll("\r\n", "\n");
        for (const [find, replace] of list) {
          if (!out.includes(find)) throw new Error(`record: ${name} no longer contains ${find}`);
          out = out.replace(find, () => replace);
        }
        const limit = name.endsWith("Orchestrator.ts")
          ? 'import { DispatchModeLimit as __vrLimit } from "./DispatchModeLimit.ts";\n'
          : "";
        return { code: `import * as __vr from ${JSON.stringify(`${here}/hooks.ts`)};\n${limit}${out}`, map: null };
      },
    },
  ],
  test: { dir: here, include: ["*.record.ts"], server: { fs: { allow: [repo, here] } } },
});
};
