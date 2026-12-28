// The app as it is measured: node scripts/measure/copy.mjs <folder>, then `nsh package --target
// windows` in that folder. The copy has an id and so data of its own, registers no links, takes
// no focus, opens the chat VANISH_MEASURE_CHAT names, and logs when the list is on screen.
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const driver = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
// Both revisions use this driver's events and the same server.
const baseline = process.argv[3] && resolve(process.argv[3]);
const app = baseline || driver;
const target = process.argv[2] && resolve(process.argv[2]);
if (!target) throw new Error("name the folder to write to");

const files = execFileSync("git", ["ls-files", "-z"], { cwd: app, encoding: "utf8" }).split("\0");
mkdirSync(target, { recursive: true });
if (readdirSync(target).length !== 0) throw new Error("choose an empty folder for the instrumented copy");
for (const file of files) {
  if (file && !file.startsWith("scripts/") && !/\.test\.tsx?$/.test(file)) cpSync(join(app, file), join(target, file));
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
  if (found.path && !found.path.startsWith("ext/")) found.path = relative(target, resolve(app, found.path)).replaceAll("\\", "/");
}
writeFileSync(join(target, "nsh.json"), JSON.stringify(config, null, 2));

function instrument(file, imports, replacements, output = file) {
  const sourceRoot = file === "scripts/measure/events.ts" ? driver : app;
  let source = readFileSync(join(sourceRoot, file), "utf8");
  for (const [before, after] of replacements) {
    if (source.split(before).length !== 2) throw new Error(`expected one ${before} in ${file}`);
    source = source.replace(before, () => after);
  }
  writeFileSync(join(target, output), imports + "\n" + source);
}

// A packaged NSH script cannot see these launch-time values in process.env.
// Read just the two fixture values, and only in this copy of the native module.
const native = "ext/vanish-native";
const rust = relative(join(target, native), resolve(app, "../rust")).replaceAll("\\", "/") || ".";
const manifest = join(target, native, "Cargo.toml");
writeFileSync(manifest, readFileSync(manifest, "utf8").replaceAll("../../../rust/", () => rust + "/"));
instrument(native + "/src/lib.rs", "", [
  // The older log did not time the session marker.
  ...(baseline ? [
    ["let started = log::Session::start", "let began = std::time::Instant::now(); let started = log::Session::start"],
    ["unclean_end = started.as_ref()", "let marker_us = began.elapsed().as_micros(); unclean_end = started.as_ref()"],
    ["start of version {}, process {}", "start of version {}, process {}, session marker {marker_us} us"],
  ] : []),
  ["impl Diagnostics {", `impl Diagnostics {
    pub fn measure_revision() -> String {
        std::env::var("VANISH_MEASURE_REVISION").unwrap_or_default()
    }

    pub fn measure_chat() -> String {
        std::env::var("VANISH_MEASURE_CHAT").unwrap_or_default()
    }
`],
]);
instrument("scripts/measure/events.ts", "", [
  ['const revision: string = "";', 'const revision: string = Diagnostics.measureRevision();'],
], "measure.ts");
instrument("App.tsx", "", [
  ["mount(onPhone() ? Phone : Shell);", `import { navigate } from "./src/shell/navigation";
import { Diagnostics } from "vanish-native";
const chat = Diagnostics.measureChat();
if (chat) navigate({ name: "chat", chat: { server: "local", thread: chat } });
mount(Shell);`],
]);
// Even the cold run represents an existing user's empty cache. Keep the actual storage read.
instrument("src/shell/settings.ts", "", [
  ["introSeen: false,", "introSeen: true,"],
]);
const intro = '  return (\n    <>\n      <If when={show() === "first"';
instrument("src/shell/Shell.tsx", 'import { uncovered } from "../../measure";', [
  [intro, '  effect(() => { uncovered.set(settingsLoaded() && show() === null && !setting("firstRunPending")); });\n' + intro],
]);
instrument("src/features/sidebar/index.tsx", 'import { viewport } from "../../../measure";', [
  ["props.onList(made);", "props.onList(made); viewport.set(made);"],
]);
instrument("src/features/sidebar/thread-row.tsx", 'import { measuredRow } from "../../../measure";', [
  ["{...placed(() => props.id)}", '{...measuredRow(() => props.row.thread === "thread-0" ? props.row.title : "", placed(() => props.id))}'],
]);
const text = baseline ? 'let text = untracked(() => draft(key));' : 'let text = "";';
const placed = 'measure.placed(bounds.size.height > 0 && bounds.size.width > 0);';
instrument("src/features/composer/field.tsx", 'import { measuredInput } from "../../../measure";', [
  [text, text + ' const measure = measuredInput(() => editor, () => text, () => !props.readOnly && props.accessibilityLabel === "Message");'],
  baseline
    ? ['<View class="px-4 pt-3.5">', '<View class="px-4 pt-3.5" onLayout={({ bounds }) => { ' + placed + ' }}>']
    : ["placed = bounds.size.height > 0;", "placed = bounds.size.height > 0; " + placed],
  ["props.onTyped(value);", "props.onTyped(value); measure.accepted();"],
]);
