// Turns the raw recording into the fixture: machine paths become /rec and /repo, and tests
// that never reached an app-server are dropped. Usage: node post.mjs <raw.jsonl> <out.jsonl.gz>
import * as fs from "node:fs";
import * as os from "node:os";
import * as zlib from "node:zlib";

const [raw, out] = process.argv.slice(2);
const repo = process.env.VANISH_TS_ROOT;
const spellings = (path) => {
  const forward = path.replaceAll("\\", "/");
  const back = forward.replaceAll("/", "\\");
  // As the strings appear inside JSON text.
  return [forward, JSON.stringify(back).slice(1, -1), JSON.stringify(JSON.stringify(back).slice(1, -1)).slice(1, -1)];
};
const replacements = [
  [process.env.TEMP, "/rec/tmp"],
  [process.env.HOME, "/rec/home"],
  [repo, "/repo"],
  [os.homedir(), "/rec/user"],
].filter(([path]) => path);
let text = fs.readFileSync(raw, "utf8");
for (const [path, name] of replacements) {
  for (const spelling of spellings(path)) {
    text = text.split(spelling).join(name);
  }
}
const reached = new Set();
const lines = text.split("\n").filter(Boolean);
for (const line of lines) {
  const record = JSON.parse(line);
  if (record.k === "open") reached.add(record.t);
}
const kept = lines.filter((line) => reached.has(JSON.parse(line).t));
fs.writeFileSync(out, zlib.gzipSync(`${kept.join("\n")}\n`, { level: 9 }));
console.log(`${kept.length} lines, ${reached.size} tests`);
