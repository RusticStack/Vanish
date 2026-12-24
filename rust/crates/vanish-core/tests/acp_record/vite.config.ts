// Runs AntigravityAdapter.test.ts and scenarios.ts with capture points spliced in while the
// adapter loads. Nothing under apps/ or packages/ is written. See hooks.ts.
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";

const here = import.meta.dirname.replaceAll("\\", "/");
// VANISH_TS_ROOT names a checkout with the TypeScript sources and their node_modules.
const repo = (process.env.VANISH_TS_ROOT ?? NodePath.resolve(here, "../../../../..")).replaceAll(
  "\\",
  "/",
);
const server = `${repo}/apps/server`;
const hooks = `${here}/hooks.ts`;
const tests = "apps/server/src/orchestration-v2/Adapters/AntigravityAdapter.test.ts";

type Splice = readonly [find: string, replace: string];

const files: Record<string, { splices: ReadonlyArray<Splice>; append: string }> = {
  "packages/provider-acp/src/server/adapter.ts": {
    splices: [
      [
        "Queue.offer(events, event).pipe(Effect.asVoid);",
        "__vr.offer(events, event).pipe(Effect.asVoid);",
      ],
      [
        'export const makeAcpAdapter = Effect.fn("makeAcpAdapter")(',
        'const makeAcpAdapterInner = Effect.fn("makeAcpAdapter")(',
      ],
    ],
    append:
      "export const makeAcpAdapter = (options: any): any => __vr.make(makeAcpAdapterInner, options);",
  },
  "apps/server/src/provider/acp/AntigravityProtocol.ts": {
    splices: [
      [
        "export function normalizeAntigravitySessionUpdate(",
        "function normalizeAntigravitySessionUpdateInner(",
      ],
    ],
    append:
      "export const normalizeAntigravitySessionUpdate = (given: any): any => __vr.normalized(given, normalizeAntigravitySessionUpdateInner(given));",
  },
  [tests]: {
    splices: [
      // The oldest release the bridge starts is newer than the one these tests imitate.
      ['"1.5.11"', '"1.6.3"'],
    ],
    append: NodeFS.readFileSync(`${here}/scenarios.ts`, "utf8"),
  },
};

export default {
  root: server,
  cacheDir: process.env.VANISH_CACHE_DIR,
  plugins: [
    {
      name: "vanish-acp-record",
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
        const path = id.replaceAll("\\", "/").split("?")[0]!.toLowerCase();
        const name = Object.keys(files).find(
          (file) => path === `${repo}/${file}`.toLowerCase(),
        );
        if (name === undefined) return undefined;
        const { splices, append } = files[name]!;
        let out = code.replaceAll("\r\n", "\n");
        for (const [find, replace] of splices) {
          if (!out.includes(find)) throw new Error(`record: ${name} no longer contains ${find}`);
          out = out.split(find).join(replace);
        }
        return {
          code: `import * as __vr from ${JSON.stringify(hooks)};\n${out}\n${append}\n`,
          map: null,
        };
      },
    },
  ],
  test: {
    include: [tests.replace("apps/server/", "")],
    setupFiles: [
      "./src/testUtils/gitConfig.setup.ts",
      "./src/testUtils/managedServiceEnv.setup.ts",
    ],
    fileParallelism: false,
    testTimeout: 60_000,
    // It would not see a change of scenarios.ts, and it lies in the other checkout.
    fsModuleCache: false,
    server: { fs: { allow: [repo, here] } },
  },
};
