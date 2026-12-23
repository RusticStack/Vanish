// Turns the raw JSON lines written by hooks.ts into the committed fixtures: picks cases by
// shape, removes dropped features and machine paths, shares repeated rows, compresses.
// Usage: node post.mjs <raw dir> <fixtures dir> <scenario file>
import * as fs from "node:fs";
import * as path from "node:path";
import * as readline from "node:readline";
import * as zlib from "node:zlib";

const [rawDir, outDir, scenarioFile] = process.argv.slice(2);
const DROPPED_DRIVER = /"(driver|provider|instanceId|providerInstanceId)":"(opencode|cursor|pi|kiro|muse|grok|fx|acpRegistry)"/;
const DROPPED_FEATURE = /"guestShare"|"(linear|jira|gitlab|bitbucket|forgejo|azure-devops|gitcafe|cursor-origin|tangled)"/i;

// Paths also appear percent-encoded inside ids, once or twice.
const COLON = "(?::|%(?:25)*3A)";
const SLASH = "(?:\\\\|\\/|%(?:25)*5C|%(?:25)*2F)+";
const TEMP = new RegExp(`[A-Za-z]${COLON}${SLASH}dev-overflow[^"]*?tmp-core`, "gi");
const REPO = new RegExp(`[A-Za-z]${COLON}${SLASH}Projects${SLASH}Vanish-port`, "gi");
const scrub = (line) =>
  line.replace(TEMP, "/rec").replace(REPO, "/repo").replace(/[A-Za-z]--dev-overflow[A-Za-z0-9-]*?tmp-core/gi, "-rec");

const categories = {
  decisions: { cap: 40, group: 900, cases: [] },
  writes: { cap: 20, group: 400, cases: [] },
  ingest: { cap: 16, group: 400, cases: [] },
  execute: { cap: 12, group: 300, cases: [] },
};
const sequences = []; // outbox operations of one database
const scenarios = []; // committed event batches of one database

const shape = (events) => (events ?? []).map((s) => s.event ?? s).map((e) => `${e.type}:${e.payload?.type ?? ""}:${e.payload?.status ?? ""}`).join(",");
const normal = (message) => String(message ?? "").replace(/[0-9a-f]{8}-[0-9a-f-]{20,}|\S*:\S+|\d+/g, "#");

const signatureOf = {
  decisions: (c) => [c.command.type, c.command.dispatchMode?.type, c.out.receipt, c.out.error?.tag, normal(c.out.error?.message), shape(c.out.events), (c.out.effects ?? []).map((e) => e.request.type)].join("|"),
  writes: (c) => [c.from?.file, c.from?.fn, c.method, shape(c.events), (c.effects ?? []).map((e) => e.request.type)].join("|"),
  ingest: (c) => [c.input.event.type, shape(c.out.stored), c.out.error?.tag].join("|"),
  execute: (c) => [c.effect.request.type, c.willRetry, c.outcome.error?.tag ?? "ok", c.commands.map((x) => x.type)].join("|"),
};
const groupOf = {
  decisions: (c) => c.command.type,
  writes: (c) => c.from?.file,
  ingest: (c) => c.input.event.type,
  execute: (c) => c.effect.request.type,
};

for (const name of fs.readdirSync(rawDir).filter((f) => f.endsWith(".jsonl")).sort()) {
  const rows = new Map();
  const byDb = new Map();
  const db = (id) => {
    let entry = byDb.get(id);
    if (!entry) byDb.set(id, (entry = { ops: [], batches: [] }));
    return entry;
  };
  let test = name;
  const lines = readline.createInterface({ input: fs.createReadStream(path.join(rawDir, name)), crlfDelay: Infinity });
  for await (const source of lines) {
    let record;
    try {
      record = JSON.parse(scrub(source));
    } catch {
      continue; // a test process killed while appending
    }
    const row = (id) => rows.get(id);
    switch (record.k) {
      case "file":
        test = record.testFile;
        break;
      case "row":
        rows.set(record.id, JSON.stringify([record.table, record.row]));
        break;
      case "decision":
      case "write":
      case "ingest": {
        if (record.state?.tooLarge || record.state?.failed || record.state?.missing) break;
        const category = record.k === "decision" ? "decisions" : record.k === "write" ? "writes" : "ingest";
        const { k, state, ...rest } = record;
        const whole = JSON.stringify(rest);
        const stateRows = (state?.rows ?? []).map(row);
        if (DROPPED_FEATURE.test(whole)) break;
        const dropped = DROPPED_DRIVER.test(whole);
        if (category === "ingest" && dropped) break;
        categories[category].cases.push({ test, rest, stateRows, dropped });
        break;
      }
      case "execute": {
        const { k, ...rest } = record;
        categories.execute.cases.push({ test, rest, stateRows: [], dropped: false });
        break;
      }
      case "outbox": {
        const { k, db: id, rows: table, ...rest } = record;
        db(id).ops.push({ ...rest, table: table.map(row) });
        break;
      }
      case "batch": {
        const { k, db: id, ...rest } = record;
        db(id).batches.push(rest);
        break;
      }
    }
  }
  for (const [id, entry] of byDb) {
    if (entry.ops.some((o) => o.table.length > 0)) sequences.push({ test, db: id, ops: entry.ops });
    if (entry.batches.length > 0) scenarios.push({ test, db: id, batches: entry.batches });
  }
}

const writer = (file) => {
  const ids = new Map();
  const lines = [];
  const share = (table, json) => {
    const key = table + "\u0000" + json;
    let id = ids.get(key);
    if (id === undefined) {
      ids.set(key, (id = ids.size));
      lines.push(`{"k":"row","id":${id},"table":${JSON.stringify(table)},"row":${json}}`);
    }
    return id;
  };
  const shared = (encoded) => {
    const [table, row] = JSON.parse(encoded);
    return share(table, JSON.stringify(row));
  };
  return {
    share,
    shared,
    add: (value) => lines.push(JSON.stringify(value)),
    close: () => {
      const data = zlib.gzipSync(lines.join("\n") + "\n", { level: 9 });
      fs.writeFileSync(path.join(outDir, file), data);
      return data.length;
    },
  };
};

const summary = {};
fs.mkdirSync(outDir, { recursive: true });
for (const [category, set] of Object.entries(categories)) {
  const bySignature = new Map();
  const byGroup = new Map();
  const out = writer(`${category}.jsonl.gz`);
  let kept = 0;
  set.cases.sort((a, b) => Number(a.dropped) - Number(b.dropped));
  // First one case of every shape, then more of each, so a group's limit never hides a shape.
  const chosen = new Set();
  for (let round = 0; round < set.cap; round++) {
    for (const [index, c] of set.cases.entries()) {
      if (chosen.has(index)) continue;
      const signature = signatureOf[category](c.rest);
      const group = groupOf[category](c.rest);
      if ((bySignature.get(signature) ?? 0) !== round) continue;
      if (round > 0 && (byGroup.get(group) ?? 0) >= set.group) continue;
      bySignature.set(signature, round + 1);
      byGroup.set(group, (byGroup.get(group) ?? 0) + 1);
      chosen.add(index);
    }
  }
  for (const [index, c] of set.cases.entries()) {
    if (!chosen.has(index)) continue;
    const value = { k: "case", test: c.test, ...c.rest };
    delete value.db;
    if (category !== "execute") value.state = c.stateRows.map(out.shared);
    if (value.settings) value.settings = out.share("settings", JSON.stringify(value.settings));
    if (value.asked) value.asked = value.asked.map((a) => out.share("asked", JSON.stringify(a)));
    // Commit may rewrite events (positions, kept usage, recorded answers): keep only those.
    if (value.out?.stored && value.out.events) {
      value.out.rewritten = value.out.stored.flatMap((s, i) =>
        JSON.stringify(s.event ?? s) === JSON.stringify(value.out.events[i]) ? [] : [{ index: i, event: s.event ?? s }],
      );
      value.out.firstStoredSequence = value.out.stored[0]?.sequence;
      delete value.out.stored;
    }
    if (category === "writes" && value.committed) {
      value.rewritten = value.committed.flatMap((s, i) =>
        JSON.stringify(s.event ?? s) === JSON.stringify(value.events[i]) ? [] : [{ index: i, event: s.event ?? s }],
      );
      value.committedCount = value.committed.length;
      delete value.committed;
    }
    out.add(value);
    kept++;
  }
  summary[category] = { seen: set.cases.length, cases: kept, shapes: bySignature.size, bytes: out.close() };
}

// ---- outbox sequences: keep those that add a new (operation, effect, status, outcome) step
{
  const stepsOf = (s) =>
    s.ops.map((o, i) => {
      const before = i === 0 ? [] : s.ops[i - 1].table.map((r) => JSON.parse(r)[1]);
      const after = o.table.map((r) => JSON.parse(r)[1]);
      const old = new Map(before.map((r) => [r.effect_id, r]));
      const changed = after
        .filter((r) => JSON.stringify(old.get(r.effect_id)) !== JSON.stringify(r))
        .map((r) => `${r.effect_type}:${old.get(r.effect_id)?.status ?? "new"}>${r.status}`);
      const busy = after.filter((r) => r.status === "running").map((r) => r.effect_type);
      return `${o.op}|${o.args?.[0]?.lane ?? o.args?.lane ?? ""}|${[...new Set(changed)].sort()}|${o.op === "claimNext" && o.result == null ? "none:" + [...new Set(busy)].sort() : ""}`;
    });
  const all = sequences
    .filter((s) => s.ops.length <= 400)
    .map((s) => ({ s, steps: new Set(stepsOf(s)) }))
    .sort((a, b) => a.s.ops.length - b.s.ops.length);
  const covered = new Map();
  const out = writer("outbox.jsonl.gz");
  let count = 0;
  let ops = 0;
  for (const { s, steps } of all) {
    if (![...steps].some((step) => (covered.get(step) ?? 0) < 6)) continue;
    for (const step of steps) covered.set(step, (covered.get(step) ?? 0) + 1);
    out.add({ k: "case", test: s.test, ops: s.ops.map((o) => ({ ...o, table: o.table.map(out.shared) })) });
    count++;
    ops += s.ops.length;
  }
  summary.outbox = { seen: sequences.length, cases: count, operations: ops, shapes: covered.size, bytes: out.close() };
}

// ---- scenarios for the projection and stream replay
{
  const tagsOf = (s) =>
    new Set(
      s.batches.flatMap((b) =>
        (b.events ?? b.apply ?? b.project ?? []).map((raw) => {
          const e = raw.event ?? raw;
          return `${e.type}:${e.payload?.type ?? e.payload?.kind ?? ""}:${e.payload?.status ?? ""}`;
        }),
      ),
    );
  const size = (s) => s.batches.reduce((n, b) => n + (b.events ?? b.apply ?? b.project ?? []).length, 0);
  const all = scenarios
    .filter((s) => size(s) <= 600 && JSON.stringify(s.batches).length <= 400_000 && !DROPPED_FEATURE.test(JSON.stringify(s.batches)))
    .map((s) => ({ ...s, tags: tagsOf(s), size: size(s), dropped: DROPPED_DRIVER.test(JSON.stringify(s.batches)) }))
    .sort((a, b) => Number(a.dropped) - Number(b.dropped) || b.tags.size / (b.size + 20) - a.tags.size / (a.size + 20));
  const covered = new Map();
  const picked = [];
  for (const need of [1, 2, 4, 8]) {
    for (const s of all) {
      if (picked.includes(s) || picked.length >= 400) continue;
      if (![...s.tags].some((t) => (covered.get(t) ?? 0) < need)) continue;
      for (const t of s.tags) covered.set(t, (covered.get(t) ?? 0) + 1);
      picked.push(s);
    }
  }
  fs.writeFileSync(scenarioFile, picked.map((s) => JSON.stringify({ test: s.test, batches: s.batches })).join("\n") + "\n");
  summary.scenarios = { seen: scenarios.length, picked: picked.length, shapes: covered.size, events: picked.reduce((n, s) => n + s.size, 0) };
}
console.log(JSON.stringify(summary, null, 1));
