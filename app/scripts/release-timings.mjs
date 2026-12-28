// The compiler wrapper records each rustc separately so concurrent crates count once for wall
// time. A warm repeat in the same workspace starts with no timing records.
import { readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";

const folder = process.env.VANISH_BUILD_TIMINGS;
const intervals = [];
const seconds = (ms) => `${(ms / 1000).toFixed(3)} s`;
let processTime = 0;
let linking = 0;
const phases = new Set();
for (const name of readdirSync(folder).filter((name) => name.endsWith(".times"))) {
  const file = join(folder, name);
  const [header, ...lines] = readFileSync(file, "utf8").trim().split("\n");
  const [start, end, crate, kind] = header.split(" ");
  const elapsed = Number(end) - Number(start);
  intervals.push([Number(start), Number(end)]);
  processTime += elapsed;
  const starts = new Map();
  let link = 0;
  for (const line of lines) {
    const { name, event, timestamp } = JSON.parse(line);
    if (!Number.isFinite(timestamp)) continue;
    phases.add(name);
    if (event === "start") starts.set(name, timestamp);
    if (event === "end" && name === "link" && starts.has(name)) link += (timestamp - starts.get(name)) / 1000;
  }
  linking += link;
  if ((kind === "bin" || kind === "cdylib") && crate !== "___" && !crate.startsWith("build_script_")) {
    console.log(`${crate}  rustc ${seconds(elapsed)}  link ${starts.has("link") ? seconds(link) : "not reported"}`);
  }
  rmSync(file);
}
let active = 0;
let until = 0;
for (const [start, end] of intervals.sort(([a], [b]) => a - b)) {
  active += Math.max(0, end - Math.max(start, until));
  until = Math.max(until, end);
}
console.log(`Rust  ${intervals.length} invocations  ${seconds(active)} active wall time  ${seconds(processTime)} summed process time`);
if (phases.has("link")) console.log(`Summed rustc phases  ${seconds(processTime - linking)} outside link  ${seconds(linking)} link`);
else if (intervals.length) console.warn(`rustc did not report linking. Recorded phases: ${[...phases].join(", ")}`);
const packageFile = join(folder, "package.ms");
if (readdirSync(folder).includes("package.ms")) {
  const elapsed = Number(readFileSync(packageFile, "utf8"));
  console.log(`NSH package  ${seconds(elapsed)} overall  ${seconds(elapsed - active)} without an active rustc`);
  rmSync(packageFile);
}
