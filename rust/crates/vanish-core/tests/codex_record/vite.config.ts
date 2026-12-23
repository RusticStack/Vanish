// Runs CodexAdapter.test.ts with capture points spliced in while the adapter loads.
// Nothing under apps/ or packages/ is written. See hooks.ts.
import * as NodePath from "node:path";

const here = import.meta.dirname.replaceAll("\\", "/");
// VANISH_TS_ROOT names a checkout with the TypeScript sources and their node_modules.
const repo = (process.env.VANISH_TS_ROOT ?? NodePath.resolve(here, "../../../../..")).replaceAll(
  "\\",
  "/",
);
const server = `${repo}/apps/server`;
const hooks = `${here}/hooks.ts`;
const adapter = "apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts";

const splices: ReadonlyArray<readonly [find: string, replace: string, all?: boolean]> = [
  [
    "Queue.offer(events, event).pipe(Effect.asVoid);",
    "__vr.offer(events, event).pipe(Effect.asVoid);",
  ],
  ["Queue.offerAllUnsafe(events, [", "__vr.offerAll(events, ["],
  ["Queue.fail(events, ", "__vr.fail(events, ", true],
  [
    "const initialized = yield* Ref.make(false);",
    "__vr.queue(events, client);\n        const initialized = yield* Ref.make(false);",
  ],
  [
    'export const makeCodexAdapter = Effect.fn("makeCodexAdapter")(',
    'const makeCodexAdapterInner = Effect.fn("makeCodexAdapter")(',
  ],
];

export default {
  root: server,
  cacheDir: process.env.VANISH_CACHE_DIR,
  plugins: [
    {
      name: "vanish-codex-record",
      enforce: "pre" as const,
      async resolveId(this: any, source: string, importer: string | undefined) {
        // hooks.ts lives outside the server package but uses its dependencies.
        if (
          importer?.replaceAll("\\", "/") === hooks &&
          /^(effect|@t3tools|vite-plus)(\/|$)/.test(source)
        ) {
          return this.resolve(source, `${server}/src/bin.ts`, { skipSelf: true });
        }
        return undefined;
      },
      transform(code: string, id: string) {
        const path = id.replaceAll("\\", "/").split("?")[0]!;
        if (path.toLowerCase() !== `${repo}/${adapter}`.toLowerCase()) return undefined;
        let out = code.replaceAll("\r\n", "\n");
        for (const [find, replace, all] of splices) {
          if (!out.includes(find)) throw new Error(`record: the adapter no longer contains ${find}`);
          out = all ? out.split(find).join(replace) : out.replace(find, () => replace);
        }
        out += "\nexport const makeCodexAdapter = (options: any) => __vr.make(makeCodexAdapterInner, options);\n";
        return { code: `import * as __vr from ${JSON.stringify(hooks)};\n${out}`, map: null };
      },
    },
  ],
  test: {
    include: ["src/orchestration-v2/Adapters/CodexAdapter.test.ts"],
    setupFiles: [
      "./src/testUtils/gitConfig.setup.ts",
      "./src/testUtils/managedServiceEnv.setup.ts",
    ],
    fileParallelism: false,
    testTimeout: 60_000,
    server: { fs: { allow: [repo, here] } },
  },
};
