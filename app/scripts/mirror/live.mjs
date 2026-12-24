// The app with the real vanish-native, and a stand-in only for what that does not have yet:
// node scripts/mirror/live.mjs <folder to write to>, then nsh test, run or build in that folder.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const target = process.argv[2] && resolve(process.argv[2]);
if (!target) throw new Error("name the folder to write to");
const slashes = (path) => path.replaceAll("\\", "/");

// nsh writes this file with every build of the crate, here or in the copy.
const types = [app, target]
  .map((folder) => join(folder, ".nsh/types/vanish-native.d.ts"))
  .filter((path) => existsSync(path))
  .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
if (!types) throw new Error("build the app once: nothing says yet what vanish-native exports");
const declared = readFileSync(types, "utf8");
const named = (kinds) => [...declared.matchAll(new RegExp(`^\\s*export (?:declare )?(?:${kinds}) (\\w+)`, "gm"))].map((found) => found[1]);
const real = named("const|class|function");
const realTypes = named("type|interface").filter((name) => !real.includes(name));

const written = new Set();
const put = (path, data) => {
  mkdirSync(dirname(path), { recursive: true });
  const bytes = Buffer.from(data);
  if (!existsSync(path) || !readFileSync(path).equals(bytes)) writeFileSync(path, bytes);
  written.add(slashes(path));
};

const copy = (folder, to) => {
  for (const name of readdirSync(folder)) {
    if ([".nsh", "ext", "node_modules", "mirror"].includes(name)) continue;
    const path = join(folder, name);
    const place = join(to, name);
    if (statSync(path).isDirectory()) copy(path, place);
    else if (/\.tsx?$/.test(name) && !slashes(path).includes("/mirror/stub/")) {
      const stub = slashes(relative(dirname(place), join(target, "stub/vanish-native")));
      const from = stub.startsWith(".") ? stub : `./${stub}`;
      put(place, readFileSync(path, "utf8").replaceAll('from "vanish-native"', `from "${from}"`));
    } else put(place, readFileSync(path));
  }
};
copy(app, target);
copy(join(app, "scripts/mirror/stub"), join(target, "stub"));

const config = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
for (const found of Object.values(config.dependencies)) if (found.path) found.path = slashes(relative(target, resolve(app, found.path)));
put(join(target, "nsh.json"), JSON.stringify(config, null, 2));
// A name exported here by itself wins over the same name from a stand-in.
const stub = join(target, "stub/vanish-native.ts");
const standIns = readFileSync(stub, "utf8").split("\n").filter((line) => line.startsWith("export * from"));
put(stub, `${standIns.join("\n")}\nexport { ${real.join(", ")} } from "vanish-native";\nexport type { ${realTypes.join(", ")} } from "vanish-native";\n`);

const clean = (folder) => {
  for (const name of readdirSync(folder)) {
    if (name === ".nsh" || name === "nsh.lock") continue;
    const path = join(folder, name);
    if (statSync(path).isDirectory()) clean(path);
    else if (!written.has(slashes(path))) rmSync(path);
  }
};
clean(target);
console.log(`real: ${real.join(", ")}`);
