// Runs rows.record.test.ts against the TypeScript in this repository.
//   cd <repo> && TZ=Europe/Berlin node_modules/.bin/vp test run -c rust/crates/vanish-timeline/tests/fixtures/record/rows.config.ts
import * as NodePath from "node:path";
import { defineConfig } from "vite-plus";

const repo = NodePath.resolve(import.meta.dirname, "../../../../../..").replaceAll("\\", "/");
const here = import.meta.dirname.replaceAll("\\", "/");
const anchor = `${repo}/apps/web/src/main.tsx`;

export default defineConfig({
  root: repo,
  ...(process.env.VANISH_CACHE_DIR ? { cacheDir: process.env.VANISH_CACHE_DIR } : {}),
  resolve: {
    alias: [
      { find: /^~\//, replacement: `${repo}/apps/web/src/` },
      { find: /^gt-react$/, replacement: "gt-react/testing" },
      { find: /^@pierre\/words\/core$/, replacement: `${repo}/apps/web/node_modules/@pierre/words/dist/core` },
      { find: /^@pierre\/words\/wasm$/, replacement: `${repo}/apps/web/node_modules/@pierre/words/dist/words.wasm.mjs` },
    ],
  },
  plugins: [
    {
      name: "vanish-record-resolve",
      enforce: "pre",
      async resolveId(source, importer) {
        // Files here live outside the web app but use its dependencies.
        if (importer?.replaceAll("\\", "/").startsWith(`${here}/`) && /^(effect|@effect|@t3tools|gt-react)(\/|$)/.test(source)) {
          return this.resolve(source, anchor, { skipSelf: true });
        }
        return undefined;
      },
    },
  ],
  test: {
    dir: here,
    include: ["rows.record.test.ts"],
    setupFiles: [`${repo}/apps/web/test/i18n.ts`],
    server: { fs: { allow: [repo] } },
  },
});
