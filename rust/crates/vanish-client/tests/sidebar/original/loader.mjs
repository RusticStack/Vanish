// Lets Node run modules of the web app: its "~" paths, imports without an ending, TSX, and files that
// only a bundler understands. Our own scripts import what the web app can import.
import { existsSync, readFileSync, statSync } from "node:fs";
import { createRequire, registerHooks } from "node:module";
import * as NodePath from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const web = NodePath.resolve(process.env.VANISH_TS_WEB);
const here = NodePath.dirname(fileURLToPath(import.meta.url));
const ASSET = /\.(css|svg|png|jpg|mp3|wav|woff2?|wasm)(\?.*)?$|\?(raw|url|worker)/;
const ALIASES = { "~/": "src", "runtime/": "../../packages/client-runtime/src" };
const ENDINGS = ["", ".ts", ".tsx", ".js", "/index.ts", "/index.tsx"];

/** Parts of a file that it keeps to itself. */
const INNER = {
  "SidebarThreadGroup.tsx": ["sidebarOutlines", "resolveHeadingStatus"],
  "Sidebar.tsx": ["deriveSidebarReorderKeys"],
};

globalThis.__ENV__ = { DEV: false, PROD: true, MODE: "production" };
// The answers go to stdout; what a module has to say does not.
console.log = console.info = console.debug = console.error;

const manifest = NodePath.join(web, "package.json");
const require = createRequire(manifest);
const esbuild = createRequire(require.resolve("vite"))("esbuild");

const locate = (path) => {
  const found = ENDINGS.map((ending) => path + ending).find(
    (candidate) => existsSync(candidate) && statSync(candidate).isFile(),
  );
  return found === undefined ? null : pathToFileURL(found).href;
};

/** What a file takes from a package that is not installed here, to stand in for it. */
function importedNames(parent, specifier) {
  if (!parent?.startsWith("file:") || specifier.startsWith(".")) return null;
  const source = readFileSync(fileURLToPath(parent), "utf8");
  const from = specifier.replaceAll(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const imports = source.matchAll(new RegExp(`import\\s*(?:type\\s*)?\\{([^}]*)\\}\\s*from\\s*"${from}"`, "g"));
  return [...imports].flatMap(([, list]) =>
    list
      .split(",")
      .map((name) => name.trim().split(/\s+as\s+/)[0])
      .filter((name) => name !== "" && !name.startsWith("type ")),
  );
}

registerHooks({
  resolve(specifier, context, next) {
    if (ASSET.test(specifier)) return { url: "stub:asset", shortCircuit: true };
    if (specifier === "gt-react" && context.parentURL !== "stub:gt") {
      return { url: "stub:gt", shortCircuit: true };
    }
    const from = context.parentURL?.startsWith("file:")
      ? NodePath.dirname(fileURLToPath(context.parentURL))
      : web;
    const alias = Object.keys(ALIASES).find((prefix) => specifier.startsWith(prefix));
    if (alias !== undefined) {
      const url = locate(NodePath.join(web, ALIASES[alias], specifier.slice(alias.length)));
      if (url !== null) return { url, shortCircuit: true };
    }
    if (/^\.\.?\//.test(specifier) && !from.includes("node_modules")) {
      const url = locate(NodePath.join(from, specifier));
      if (url !== null) return { url, shortCircuit: true };
    }
    try {
      return next(
        specifier,
        from === here || context.parentURL === "stub:gt"
          ? { ...context, parentURL: pathToFileURL(manifest).href }
          : context,
      );
    } catch (error) {
      const names = importedNames(context.parentURL, specifier);
      if (names === null) throw error;
      return { url: `stub:names/${names.join(",")}`, shortCircuit: true };
    }
  },
  load(url, context, next) {
    if (url === "stub:asset") {
      return { format: "module", source: 'export default "";', shortCircuit: true };
    }
    // The installed package can lack what a newer one has.
    if (url === "stub:gt") {
      const source = 'export * from "gt-react"; export const getLocale = () => "en";';
      return { format: "module", source, shortCircuit: true };
    }
    if (url.startsWith("stub:names/")) {
      const names = url.slice("stub:names/".length).split(",").filter(Boolean);
      const source = ["export default undefined;"]
        .concat(names.map((name) => `export const ${name} = undefined;`))
        .join("\n");
      return { format: "module", source, shortCircuit: true };
    }
    if (!url.startsWith("file:") || url.includes("node_modules")) return next(url, context);
    const path = fileURLToPath(url);
    if (!/\.tsx?$/.test(path)) return next(url, context);
    const inner = INNER[NodePath.basename(path)];
    const more = inner === undefined ? "" : `\nexport { ${inner.join(", ")} };`;
    const { code } = esbuild.transformSync(readFileSync(path, "utf8") + more, {
      loader: path.endsWith("x") ? "tsx" : "ts",
      jsx: "automatic",
      format: "esm",
      target: "esnext",
      define: { "import.meta.env": "globalThis.__ENV__", "import.meta.hot": "undefined" },
    });
    return { format: "module", source: code, shortCircuit: true };
  },
});
