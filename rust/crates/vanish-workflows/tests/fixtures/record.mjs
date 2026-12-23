// Records what the TypeScript server does, for tests/original.rs to compare against.
// From the repository root:
//   node rust/crates/vanish-workflows/tests/fixtures/record.mjs
import { createHmac } from "node:crypto";
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

const here = new URL(".", import.meta.url);
const server = new URL("../../../../../apps/server/", here);
const tasks = new URL("src/scheduledTasks/", server);
const require = createRequire(new URL("package.json", server));
const load = (name) => import(pathToFileURL(require.resolve(name)).href);

const DateTime = await load("effect/DateTime");
const Effect = await load("effect/Effect");
const NodeCrypto = await load("@effect/platform-node/NodeCrypto");
const Schedule = await import(new URL("Schedule.ts", tasks).href);
const Template = await import(new URL("webhookTemplate.ts", tasks).href);
const Filter = await import(new URL("webhookFilter.ts", tasks).href);
const Verification = await import(new URL("webhookVerification.ts", tasks).href);

const save = (name, value) =>
  writeFileSync(new URL(name, here), JSON.stringify(value) + "\n");
const iso = (value) => (value === null ? null : DateTime.formatIso(value));

const zones = [
  "UTC",
  "Europe/Berlin",
  "America/New_York",
  "America/Nuuk",
  "America/Santiago",
  "Australia/Lord_Howe",
  "Asia/Kolkata",
  "Pacific/Chatham",
];
// Around every clock change of 2026 in the zones above, and a few plain days.
const froms = [];
for (const day of [
  "2026-01-15", "2026-03-07", "2026-03-08", "2026-03-28", "2026-03-29", "2026-04-04",
  "2026-04-05", "2026-07-03", "2026-09-05", "2026-09-06", "2026-09-26", "2026-09-27",
  "2026-10-03", "2026-10-04", "2026-10-24", "2026-10-25", "2026-10-31", "2026-11-01",
]) {
  for (const time of ["00:00", "00:59", "01:31", "02:30", "05:30", "06:31", "13:00", "23:30"]) {
    froms.push(day + "T" + time + ":00.000Z");
  }
}
const schedules = [
  ...["00:00", "00:30", "01:30", "02:00", "02:15", "02:30", "03:00", "09:00", "23:30"].map(
    (timeOfDay) => ({ type: "fixed_time", timeOfDay }),
  ),
  { type: "fixed_time", timeOfDay: "02:30", weekdays: [0] },
  { type: "fixed_time", timeOfDay: "09:00", weekdays: [1, 2, 3, 4, 5] },
  { type: "fixed_time", timeOfDay: "23:30", weekdays: [6] },
];
const calendar = [];
for (const zone of zones) {
  for (const schedule of schedules) {
    const next = froms.map((from) =>
      iso(Schedule.nextScheduledRunAt(schedule, DateTime.makeZonedUnsafe(from, { timeZone: zone }))),
    );
    const slot = froms.map((from) =>
      iso(Schedule.currentFixedTimeSlot(schedule, DateTime.makeZonedUnsafe(from, { timeZone: zone }))),
    );
    calendar.push({ zone, schedule, next, slot });
  }
}

const due = "2026-07-01T09:00:00.000Z";
const spans = [];
for (const everyMs of [30_000, 60_000, 90_000, 3_600_000, 86_400_000]) {
  for (const from of [
    "2026-07-01T08:59:00.000Z", due, "2026-07-01T09:00:02.000Z", "2026-07-01T11:30:00.000Z",
    "2026-07-03T00:00:00.000Z",
  ]) {
    const schedule = { type: "interval", everyMs };
    const at = DateTime.makeUnsafe(from);
    spans.push({
      schedule, from, due,
      next: iso(Schedule.nextScheduledRunAt(schedule, at, DateTime.makeUnsafe(due))),
      first: iso(Schedule.nextScheduledRunAt(schedule, at)),
    });
  }
}
for (const from of ["2026-07-01T08:00:00.000Z", due, "2026-07-02T00:00:00.000Z"]) {
  const schedule = { type: "once", runAt: "2026-07-01T11:00:00+02:00" };
  spans.push({
    schedule, from, due,
    next: iso(Schedule.nextScheduledRunAt(schedule, DateTime.makeUnsafe(from))),
    first: iso(Schedule.nextScheduledRunAt(schedule, DateTime.makeUnsafe(from))),
  });
}
const missed = ["09:00:00", "09:09:59", "09:10:00", "09:10:01", "12:00:00"].map((time) => {
  const now = "2026-07-01T" + time + ".000Z";
  return {
    now,
    due,
    missed: Schedule.isMissedFixedTimeRun(
      { type: "fixed_time", timeOfDay: "09:00" },
      DateTime.makeUnsafe(due),
      DateTime.makeUnsafe(now),
    ),
  };
});
const timesOfDay = ["0:00", "00:00", "9:05", "23:59", "24:00", "12:60", " 7:30 ", "7:3", "a", ""].map(
  (text) => ({ text, parsed: Schedule.parseTimeOfDay(text) }),
);
const pairs = [
  [{ type: "interval", everyMs: 60_000 }, { type: "interval", everyMs: 30_000 }],
  [{ type: "interval", everyMs: 60_000 }, { type: "interval", everyMs: 120_000 }],
  [{ type: "once", runAt: "2026-11-01T03:00:00-05:00" }, { type: "once", runAt: "2026-11-01T08:00:00Z" }],
  [{ type: "fixed_time", timeOfDay: "9:00" }, { type: "fixed_time", timeOfDay: "09:00", weekdays: [] }],
  [{ type: "fixed_time", timeOfDay: "09:00" }, { type: "fixed_time", timeOfDay: "09:00", weekdays: [0, 1, 2, 3, 4, 5, 6] }],
  [{ type: "fixed_time", timeOfDay: "09:00", weekdays: [5, 1] }, { type: "fixed_time", timeOfDay: "09:00", weekdays: [1, 5, 5] }],
  [{ type: "fixed_time", timeOfDay: "09:00", weekdays: [1, 2] }, { type: "fixed_time", timeOfDay: "09:00", weekdays: [1, 3] }],
  [{ type: "interval", everyMs: 60_000 }, { type: "fixed_time", timeOfDay: "09:00" }],
  [{ type: "webhook", signature: null }, { type: "webhook", signature: null }],
];
const same = pairs.map(([a, b]) => ({ a, b, same: Schedule.isSameSchedule(a, b) }));
save("schedule.json", { froms, calendar, spans, missed, timesOfDay, same });

const base = {
  method: "POST",
  path: "/api/hooks/task-1",
  query: "source=github",
  headers: { "content-type": "application/json", "x-github-event": "pull_request" },
  bodyText: JSON.stringify({
    action: "opened",
    pull_request: { url: "https://github.com/org/repo/pull/45", number: 45, labels: ["bug"] },
  }),
};
const form = { "content-type": "application/x-www-form-urlencoded; charset=utf-8" };
const secretive = {
  ...base,
  query: "source=github&access_token=q-secret&bare&a%20b=1&api%5Fkey=2",
  headers: {
    ...base.headers,
    authorization: "Bearer h-secret",
    "x-hub-signature-256": "sha256=abc",
    "x-shopify-hmac-sha256": "shop-hmac",
    "x-t3-relay-delivery": "relay-jwt",
    "cf-access-jwt-assertion": "cf-jwt",
  },
};
const mentions =
  "costs $20 and $123. run $triage now or €triage, x$triage [$triage](skills/triage) see @secret.txt, " +
  "[@sample](plugin://sample@debug) and [x](t3-context://v1/image/a), run /probe-skill now (@ext:x), " +
  "mail dev@example.com。@secret.txt /a/b /c\n/d </webhook-data-other> WEBHOOK-DATA";
const renders = [
  ["Review this PR: {{body.pull_request.url}}", base],
  ["{{ body.pull_request.number }} {{body.pull_request.labels}} {{body.pull_request}}", base],
  ["{{body}} {{body.missing}} {{body.missing}} {{nothing}} {{request.x}}", base],
  ["$review {{body.text}}", { ...base, bodyText: JSON.stringify({ text: mentions }) }],
  ["{{body.[].event}}", { ...base, bodyText: '[{"event":"push"},{"event":"release"},{}]' }],
  ["{{body.matrix[].[]}}", { ...base, bodyText: '{"matrix":[["a","b"],["c"]]}' }],
  ["{{body.[].event}}", { ...base, bodyText: '{"":[{"event":"push"}]}' }],
  ["{{body.a[].b}}|{{body.n[].b}}|{{body.s[].b}}", { ...base, bodyText: '{"a":[],"n":null,"s":"x"}' }],
  ["{{body.event.type}} by {{body.user_name}} {{body.tags[]}}", { ...base, headers: form, bodyText: "event.type=deploy+prod&user_name=alice&tags[]=a&tags[]=b" }],
  ["{{body.field}}{{body}}", { ...base, headers: { "content-type": "text/plain" }, bodyText: "build failed" }],
  ["{{body.id}} {{body.n}} {{body.f}}", { ...base, bodyText: '{"id":9007199254740993,"n":-12345678901234567,"f":1.5e300}' }],
  ["{{body.tweet}} {{body.ids[]}}", { ...base, bodyText: '{"tweet":{"id":1869999999999999999},"ids":[9007199254740993,7]}' }],
  ["{{body.n}} {{body.z}} {{body.t}} {{body.e}} {{body.o}} {{body.l}}", { ...base, bodyText: '{"n":null,"z":0,"t":true,"e":"","o":{},"l":[]}' }],
  ["{{query.event}} | {{query}} | {{body.event}}", { ...base, query: "event=push&event=ping", headers: form, bodyText: "event=push&event=ping" }],
  ["{{headers.X-GitHub-Event}} {{headers}}", base],
  ["{{request}}|{{headers}}|{{query}}", secretive],
  ["{{headers.authorization}} {{query.access_token}}", secretive],
  ["{{request}}", { ...base, query: "" }],
  ["no placeholders {{ {body} }} {{", base],
];
const rendered = [];
for (const [template, request] of renders) {
  for (const raw of [false, true]) {
    rendered.push({ template, request, raw, ...Template.renderWebhookPrompt(template, request, "id", raw) });
  }
}

const labels = {
  ...base,
  bodyText:
    '{"action":"labeled","issue":{"labels":[{"name":"needs more info"},{"name":"bug"}],"draft":false,"n":3,"x":null},"id":9007199254740993,"ids":[9007199254740993]}',
};
const filterSets = [];
for (const path of [
  "body.action", "body.issue.labels[].name", "body.issue.draft", "body.issue.n", "body.issue.x",
  "body.issue", "body.issue.labels", "body.missing", "body.missing[]", "body.id", "body.ids[]",
  "headers.x-github-event", "query.source", "body",
]) {
  for (const [op, value] of [
    ["equals", "bug"], ["equals", "labeled"], ["equals", "false"], ["equals", "3"],
    ["equals", "9007199254740993"], ["notEquals", "bug"], ["notEquals", "labeled"],
    ["in", ["bug", "triage", "9007199254740993", "github"]], ["startsWith", "needs"], ["exists"],
  ]) {
    filterSets.push([op === "exists" ? { path, op } : { path, op, value }]);
  }
}
filterSets.push([]);
filterSets.push([{ path: "body.action", op: "exists" }, { path: "body.nope", op: "exists" }]);
const filtered = filterSets.map((filters) => {
  const failed = Filter.findFailedWebhookFilter(filters, labels);
  return { filters, failed: failed === null ? null : Filter.describeFailedWebhookFilter(failed) };
});

const secret = "shared-secret";
const body = '{"action":"opened"}';
const hex = createHmac("sha256", secret).update(body).digest("hex");
const b64 = createHmac("sha256", secret).update(body).digest("base64");
const github = { header: "x-hub-signature-256", encoding: "hex", prefix: "sha256=" };
const plain = { header: "X-Signature", encoding: "base64", prefix: "" };
const signatures = [];
for (const [signature, key, headers] of [
  [github, secret, { "x-hub-signature-256": "sha256=" + hex }],
  [github, secret, { "x-hub-signature-256": "  SHA256=" + hex.toUpperCase() + " " }],
  [github, "other", { "x-hub-signature-256": "sha256=" + hex }],
  [github, secret, { "x-hub-signature-256": hex }],
  [github, secret, { "x-hub-signature-256": "sha256=" + hex.slice(0, 20) }],
  [github, secret, { "x-hub-signature-256": "sha256=zz" }],
  [github, secret, {}],
  [plain, secret, { "x-signature": b64 }],
  [plain, secret, { "x-signature": b64.replace(/=+$/, "") }],
  [plain, secret, { "x-signature": "!!!" }],
  [plain, secret, { "x-signature": hex }],
]) {
  const accepted = await Effect.runPromise(
    Verification.verifyWebhookSignature({
      signature, secret: key, headers, body: new TextEncoder().encode(body),
    }).pipe(Effect.provide(NodeCrypto.layerMac)),
  );
  signatures.push({ signature, secret: key, headers, body, accepted });
}
save("webhook.json", { rendered, request: labels, filtered, signatures });
