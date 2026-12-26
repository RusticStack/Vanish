// The app as it is measured: node scripts/measure/copy.mjs <folder>, then `nsh package --target
// windows` in that folder. The copy has an id and so data of its own, registers no links, takes
// no focus, opens the chat VANISH_MEASURE_CHAT names, and logs when the list is on screen.
import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const target = process.argv[2] && resolve(process.argv[2]);
if (!target) throw new Error("name the folder to write to");

const files = execFileSync("git", ["ls-files", "-z"], { cwd: app, encoding: "utf8" }).split("\0");
rmSync(join(target, "src"), { recursive: true, force: true });
for (const file of files) {
  if (file && !file.startsWith("ext/") && !file.startsWith("scripts/") && !/\.test\.tsx?$/.test(file)) cpSync(join(app, file), join(target, file));
}

// Outside the repository the pinned toolchain would not be found.
cpSync(join(app, "../rust-toolchain.toml"), join(target, "rust-toolchain.toml"));

const config = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
config.name = "Vanish Measure";
config.id += ".measure";
config.singleInstance = false;
delete config.schemes;
config.window.activate = false;
for (const found of Object.values(config.dependencies)) {
  if (found.path) found.path = relative(target, resolve(app, found.path)).replaceAll("\\", "/");
}
writeFileSync(join(target, "nsh.json"), JSON.stringify(config, null, 2));

const entry = readFileSync(join(app, "App.tsx"), "utf8");
const mounts = "mount(onPhone() ? Phone : Shell);";
if (!entry.includes(mounts)) throw new Error("App.tsx no longer mounts the shell by itself");
writeFileSync(
  join(target, "App.tsx"),
  entry.replace(
    mounts,
    `import { effect } from "nsh";
import { Diagnostics } from "vanish-native";
import { client } from "./src/shell/client";
import { navigate } from "./src/shell/navigation";

const chat = process.env.VANISH_MEASURE_CHAT;
if (chat) navigate({ name: "chat", chat: { server: "local", thread: chat } });

mount(() => {
  let seen = false;
  effect(() => {
    const count = client().threads.keys().length;
    if (seen || count === 0) return;
    seen = true;
    requestAnimationFrame(() => requestAnimationFrame(() => Diagnostics.note("list on screen")));
  });
  return <Shell />;
});`,
  ),
);
