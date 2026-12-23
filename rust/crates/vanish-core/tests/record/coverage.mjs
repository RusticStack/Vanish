// Prints, for every fixture file, its case count and the command, event and effect kinds no
// case in it covers. Usage: node coverage.mjs <fixtures dir> <contracts orchestrationV2.ts> <EffectOutbox.ts>
import * as fs from "node:fs";
import * as zlib from "node:zlib";

const [dir, contracts, outboxSource] = process.argv.slice(2);
const lines = fs.readFileSync(contracts, "utf8").split(/\r?\n/);
const union = (name) => {
  const start = lines.findIndex((l) => new RegExp(`^(export )?const ${name} = Schema.Union`).test(l));
  const end = lines.findIndex((l, i) => i > start && /^\]\)/.test(l));
  const text = lines.slice(start, end).join("\n");
  return [...text.matchAll(/^    type: Schema\.Literals?\(\s*(\[[^\]]*\]|"[^"]+")/gm)].flatMap((m) =>
    [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]),
  );
};
const outbox = fs.readFileSync(outboxSource, "utf8");
const laneTable = outbox.slice(outbox.indexOf("const EFFECT_LANE_BY_TYPE"));
const all = {
  command: [...union("OrchestrationV2Command"), ...union("OrchestrationV2InternalCommand")],
  event: union("OrchestrationV2DomainEvent"),
  effect: [...laneTable.slice(0, laneTable.indexOf("};")).matchAll(/"([a-z-]+\.[a-z-]+)":/g)].map((m) => m[1]),
};
const load = (name) =>
  zlib.gunzipSync(fs.readFileSync(`${dir}/${name}`)).toString().split("\n").filter(Boolean).map((l) => JSON.parse(l));

const union_ = { command: new Set(), event: new Set(), effect: new Set() };
for (const file of fs.readdirSync(dir).filter((f) => f.endsWith(".jsonl.gz")).sort()) {
  const records = load(file);
  const cases = records.filter((r) => r.k === "case");
  const rows = new Map(records.filter((r) => r.k === "row").map((r) => [r.id, r.row]));
  const seen = { command: new Set(), event: new Set(), effect: new Set() };
  const walk = (value) => {
    if (Array.isArray(value)) return value.forEach(walk);
    if (!value || typeof value !== "object") return;
    for (const [key, entry] of Object.entries(value)) {
      if (typeof entry === "string") {
        if ((key === "type" || key === "event_type") && all.event.includes(entry)) seen.event.add(entry);
        if (key === "type" && value.commandId !== undefined && all.command.includes(entry)) seen.command.add(entry);
        if ((key === "type" || key === "effect_type") && all.effect.includes(entry)) seen.effect.add(entry);
      } else walk(entry);
    }
  };
  for (const c of cases) walk(c);
  // Outbox rows are shared lines, so read their effect kinds from the rows.
  if (file === "outbox.jsonl.gz") for (const row of rows.values()) walk(row);
  for (const kind of Object.keys(seen)) for (const v of seen[kind]) union_[kind].add(v);
  const counted = file === "outbox.jsonl.gz" ? `${cases.length} sequences, ${cases.reduce((n, c) => n + c.ops.length, 0)} operations` : `${cases.length} cases`;
  console.log(`\n${file}: ${counted}, ${fs.statSync(`${dir}/${file}`).size} bytes`);
  for (const kind of Object.keys(all)) {
    const missing = all[kind].filter((v) => !seen[kind].has(v));
    console.log(`  ${kind}s ${seen[kind].size}/${all[kind].length}${missing.length && missing.length < all[kind].length ? `, not covered: ${missing.join(" ")}` : ""}`);
  }
}
console.log("\nNo file covers:");
for (const kind of Object.keys(all)) console.log(`  ${kind}s: ${all[kind].filter((v) => !union_[kind].has(v)).join(" ") || "-"}`);
const per = {};
for (const c of load("decisions.jsonl.gz").filter((r) => r.k === "case")) per[c.command.type] = (per[c.command.type] ?? 0) + 1;
console.log("\ndecision cases per command:", Object.entries(per).sort((a, b) => b[1] - a[1]).map(([k, v]) => `${k}=${v}`).join(" "));
