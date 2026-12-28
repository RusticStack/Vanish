// The tests of the screens, with a TypeScript stand-in for vanish-native (mirror/stub): no cargo, invented data.
//   node scripts/screens-test.mjs [test files...]      all of them without names; one file after the other, because
//                                                       together they run into the time limits of nsh
//   node scripts/screens-test.mjs --part 1/4            a quarter of them, for four computers at the same time
//   node scripts/screens-test.mjs --check               only the types against the stand-in
// Files that take pictures run in the program of this system without a window; the pictures stay in the copy.
// NSH is the program to use instead of the nsh on the PATH, SCREENS the folder of the copy.
import { spawnSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const copy = resolve(process.env.SCREENS ?? join(tmpdir(), "vanish-screens"));
const nsh = process.env.NSH ?? "nsh";
const slashes = (path) => path.replaceAll("\\", "/");

// These reach what only the real module has; run them with VANISH_FIXTURES=1 nsh test <file>.
const NEED_THE_MODULE = ["after an unclean end", "files and what was attached are chips"];

const SKIP_NAMES = new Set([".nsh", "ext", "node_modules", "mirror", "nsh.lock"]);
const written = new Set();
const ensured = new Set();
const put = (path, data) => {
  const bytes = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const dir = dirname(path);
  if (!ensured.has(dir)) {
    mkdirSync(dir, { recursive: true });
    ensured.add(dir);
  }
  let same = false;
  try {
    if (statSync(path).size === bytes.length) same = readFileSync(path).equals(bytes);
  } catch {
    // Missing destination will be written below.
  }
  if (!same) writeFileSync(path, bytes);
  written.add(slashes(path));
};
const tests = [];
const take = (folder, to, isStub = false) => {
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const name = entry.name;
    if (SKIP_NAMES.has(name)) continue;
    const path = join(folder, name);
    const place = join(to, name);
    if (entry.isDirectory()) take(path, place, isStub);
    else if (!isStub && /\.tsx?$/.test(name)) {
      const stub = slashes(relative(dirname(place), join(copy, "stub/vanish-native")));
      let text = readFileSync(path, "utf8").replaceAll('from "vanish-native"', `from "${stub.startsWith(".") ? stub : `./${stub}`}"`);
      for (const title of NEED_THE_MODULE) text = text.replace(`test("${title}`, () => `test.skip("${title}`);
      put(place, text);
      if (/\.test\.tsx?$/.test(name)) tests.push(slashes(relative(copy, place)));
    } else put(place, readFileSync(path));
  }
};
take(app, copy);
take(join(app, "scripts/mirror/stub"), join(copy, "stub"), true);
const { dependencies: _, ...config } = JSON.parse(readFileSync(join(app, "nsh.json"), "utf8"));
put(join(copy, "nsh.json"), JSON.stringify(config, null, 2));
const clean = (folder) => {
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const name = entry.name;
    if (name === ".nsh" || name === "nsh.lock") continue;
    const path = join(folder, name);
    if (entry.isDirectory()) clean(path);
    else if (!written.has(slashes(path))) rmSync(path);
  }
};
clean(copy);
mkdirSync(join(copy, ".nsh/test"), { recursive: true });

// What a test finds of whoever runs it must not decide how it ends.
const run = (...args) => spawnSync(nsh, args, { cwd: copy, encoding: "utf8", maxBuffer: 1 << 28, env: { ...process.env, VANISH_REPLAY: "1" } });
if (process.argv[2] === "--check") {
  const checked = run("check");
  if (checked.error) throw checked.error;
  process.stdout.write(checked.stdout + checked.stderr);
  process.exit(checked.status ?? 1);
}
const source = (file) => readFileSync(join(copy, file), "utf8");
const draws = (file) => /\.screenshot\(/.test(source(file));
/** What each of `count` computers takes, so that all take about as long. A test that draws takes as long as five others. */
function parts(count) {
  const cost = new Map(tests.map((file) => [file, (draws(file) ? 5 : 1) * (source(file).match(/^test\(/gm)?.length ?? 0)]));
  const all = Array.from({ length: count }, () => ({ files: [], cost: 0 }));
  for (const file of [...tests].sort().sort((a, b) => cost.get(b) - cost.get(a))) {
    const least = all.reduce((a, b) => (b.cost < a.cost ? b : a));
    least.files.push(file);
    least.cost += cost.get(file);
  }
  return all.map(({ files }) => files);
}
const [, part, count] = process.argv[2] === "--part" ? /^(\d+)\/(\d+)$/.exec(process.argv[3]) ?? [] : [];
const named = process.argv.slice(2).map(slashes);
const wanted = (part ? (parts(Number(count))[part - 1] ?? []) : tests.filter((file) => (named.length === 0 ? true : named.some((name) => file.endsWith(name))))).sort();
if (wanted.length === 0) throw new Error("there is no such test file");
const host = process.platform === "win32" ? "windows" : "linux";
let failed = 0;
for (const file of wanted) {
  const done = run("test", file, ...(draws(file) ? ["--target", host, "--headless"] : []));
  if (done.error) throw done.error;
  const said = done.stdout + done.stderr;
  if (done.status === 0) console.log(`ok      ${file}  ${said.match(/\d+ tests?: .*/)?.[0] ?? ""}`);
  else {
    failed++;
    console.log(`FAILED  ${file}\n${said}`);
  }
}
console.log(`${wanted.length - failed} files good, ${failed} with failures`);
process.exit(failed ? 1 : 0);
