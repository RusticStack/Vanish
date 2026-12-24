export interface InventedFile { path: string; previousPath: string | null; changeType: string; additions: number; deletions: number; patch: string }
export interface Invented { title: string; cwd: string; branch: string; files: Record<string, { text?: string; base64?: string }>; ignored: string[]; scopes: { branch: InventedFile[]; workingTree: InventedFile[] }; commits: { sha: string; subject: string; committedAt: string; files: InventedFile[] }[]; turns: { number: number; at: string; diff: string }[]; refs: { name: string; remote: boolean }[] }
export const invented: Invented = {
 "title": "harbor-api",
 "cwd": "C:/work/worktrees/harbor-api/refactor-queue",
 "branch": "refactor/queue",
 "files": {
  ".env": {
   "text": "PORT=8080\n"
  },
  ".gitignore": {
   "text": "node_modules/\ndist/\n.env\n"
  },
  "assets/board.html": {
   "text": "<!doctype html>\n<title>Board</title>\n<h1>Harbor board</h1>\n"
  },
  "assets/logo.png": {
   "base64": "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAABB0lEQVR42u3axw1CMRAA0SmBEiiDEiiMgjlyI4gKsDfYw5dcwDyJ4LCcztetFwdADbjcnu+1K+Bbn22goD7VQE19noGy+iQDlfUZBorrww3U18caaKkPNNBVH2WgsT7EQG/9vIH2+kkDK9TPGFikftjAOvVjBpaqHzCwWv2vBlLr74/PSjWQXZ9toKA+1UBNfZ6BsvokA5X1GQaK68MN1NfHGmipDzTQVR9loLE+xCACbP8RMnyJDT+jhj8yw1bCsJkzbKcNBxrDkdJwqDdcqxgutgxXi4bLXcP1uuGBw/DEZHjkMzyzGh66DaMGhmEPw7iNYeDJMHJmGPozjF0aBl+P2en/ALwAik9JxNgqC28AAAAASUVORK5CYII="
  },
  "data/berths.csv": {
   "text": "berth,length,depth,free\nA1,120,9.5,yes\nA2,120,9.5,no\nB1,210,12,yes\nB2,210,12,yes\n\"C1, outer\",340,16,no\n"
  },
  "dist/index.js": {
   "text": "// built\n"
  },
  "docs/guides/setup/first-run.md": {
   "text": "# First run\n\n1. Copy .env.example\n2. Run the migrations\n"
  },
  "docs/notes.md": {
   "text": "# Notes\n\nThe tide table comes from the port office every night,\nand again at noon when it changed.\n"
  },
  "node_modules/hono/package.json": {
   "text": "{ \"name\": \"hono\", \"version\": \"4.6.3\" }\n"
  },
  "package.json": {
   "text": "{\n  \"name\": \"harbor-api\",\n  \"version\": \"1.4.0\",\n  \"private\": true,\n  \"type\": \"module\",\n  \"scripts\": {\n    \"dev\": \"tsx watch src/index.ts\",\n    \"test\": \"vitest run\",\n    \"build\": \"tsc -p .\"\n  },\n  \"dependencies\": {\n    \"hono\": \"^4.6.0\",\n    \"drizzle-orm\": \"^0.36.0\"\n  },\n  \"devDependencies\": {\n    \"tsx\": \"^4.19.0\",\n    \"typescript\": \"^5.7.0\",\n    \"vitest\": \"^2.1.0\"\n  }\n}\n"
  },
  "pnpm-lock.yaml": {
   "text": "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      hono:\n        specifier: ^4.6.0\n        version: 4.6.3\n"
  },
  "README.md": {
   "text": "# harbor-api\n\nThe API behind the harbor board: berths, vessels and what they carry.\n\n## Start\n\n```sh\npnpm install\npnpm dev\n```\n\n## Queue\n\nJobs wait in Postgres and are taken with `skip locked`.\n\n- [x] Take jobs in order\n- [x] Retry with a growing delay\n- [ ] Show failed jobs on the board\n\n| Setting | Default | What it does |\n| --- | --- | --- |\n| `concurrency` | 4 | jobs at the same time |\n| `pollMs` | 250 | wait when nothing is there |\n| `timeoutMs` | 30000 | stops a slow job |\n\n> The board reads the same tables. See [the notes](docs/notes.md).\n"
  },
  "src/app.ts": {
   "text": "import { Hono } from \"hono\";\nimport { berths } from \"./routes/berths\";\nimport { limits } from \"./routes/rate-limits\";\n\nexport const app = new Hono();\n\napp.use(limits());\napp.route(\"/berths\", berths);\napp.get(\"/health\", (c) => c.json({ ok: true }));\n"
  },
  "src/db/schema.ts": {
   "text": "import { integer, pgTable, text, timestamp } from \"drizzle-orm/pg-core\";\n\n/** One row per account. */\nexport const accounts = pgTable(\"accounts\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Accounts = typeof accounts.$inferSelect;\n\n/** One row per session. */\nexport const sessions = pgTable(\"sessions\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Sessions = typeof sessions.$inferSelect;\n\n/** One row per berth. */\nexport const berths = pgTable(\"berths\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Berths = typeof berths.$inferSelect;\n\n/** One row per vessel. */\nexport const vessels = pgTable(\"vessels\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Vessels = typeof vessels.$inferSelect;\n\n/** One row per cargo. */\nexport const cargo = pgTable(\"cargo\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Cargo = typeof cargo.$inferSelect;\n\n/** One row per crew. */\nexport const crew = pgTable(\"crew\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Crew = typeof crew.$inferSelect;\n\n/** One row per tide. */\nexport const tides = pgTable(\"tides\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Tides = typeof tides.$inferSelect;\n\n/** One row per invoice. */\nexport const invoices = pgTable(\"invoices\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Invoices = typeof invoices.$inferSelect;\n\n/** One row per payment. */\nexport const payments = pgTable(\"payments\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Payments = typeof payments.$inferSelect;\n\n/** One row per event. */\nexport const events = pgTable(\"events\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Events = typeof events.$inferSelect;\n\n/** One row per job. */\nexport const jobs = pgTable(\"jobs\", {\n  id: text(\"id\").primaryKey(),\n  retryAt: timestamp(\"retry_at\"),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Jobs = typeof jobs.$inferSelect;\n\n/** One row per limit. */\nexport const limits = pgTable(\"limits\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Limits = typeof limits.$inferSelect;\n\n/** One row per audit. */\nexport const audit = pgTable(\"audit\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Audit = typeof audit.$inferSelect;\n\n/** One row per webhook. */\nexport const webhooks = pgTable(\"webhooks\", {\n  id: text(\"id\").primaryKey(),\n  name: text(\"name\").notNull(),\n  state: text(\"state\").notNull().default(\"open\"),\n  attempts: integer(\"attempts\").notNull().default(0),\n  weight: integer(\"weight\"),\n  note: text(\"note\"),\n  createdAt: timestamp(\"created_at\").notNull().defaultNow(),\n  updatedAt: timestamp(\"updated_at\").notNull().defaultNow(),\n});\n\nexport type Webhooks = typeof webhooks.$inferSelect;\n"
  },
  "src/index.ts": {
   "text": "import { serve } from \"@hono/node-server\";\nimport { app } from \"./app\";\nimport { log } from \"./log\";\n\nconst port = Number(process.env.PORT ?? 8080);\nserve({ fetch: app.fetch, port }, () => log.info(\"listening\", { port }));\n"
  },
  "src/log.ts": {
   "text": "type Fields = Record<string, unknown>;\n\nconst write = (level: string, text: string, fields: Fields = {}) =>\n  process.stdout.write(JSON.stringify({ at: new Date().toISOString(), level, text, ...fields }) + \"\\n\");\n\nexport const log = {\n  info: (text: string, fields?: Fields) => write(\"info\", text, fields),\n  error: (text: string, fields?: Fields) => write(\"error\", text, fields),\n};\n"
  },
  "src/queue/retry.ts": {
   "text": "/** How long to wait before a job is tried again: 1 s, 2 s, 4 s, at most a minute. */\nexport const delayFor = (attempts: number) => Math.min(60_000, 1000 * 2 ** attempts);\n\nexport const MAX_ATTEMPTS = 6;\n"
  },
  "src/queue/store.ts": {
   "text": "export interface Job {\n  id: string;\n  kind: string;\n  payload: unknown;\n  attempts: number;\n}\n\nexport interface JobStore {\n  take(): Promise<Job | null>;\n  done(id: string): Promise<void>;\n  /** Puts it back for later, or gives up when `retryAt` is null. */\n  failed(id: string, retryAt: Date | null): Promise<void>;\n}\n"
  },
  "src/queue/worker.ts": {
   "text": "import { setTimeout as sleep } from \"node:timers/promises\";\nimport type { Job, JobStore } from \"./store\";\nimport { log } from \"../log\";\nimport { delayFor, MAX_ATTEMPTS } from \"./retry\";\n\nexport interface WorkerOptions {\n  /** How many jobs run at the same time. */\n  concurrency: number;\n  /** How long an idle worker waits before it looks again. */\n  pollMs: number;\n  /** Stops a job that takes longer. */\n  timeoutMs: number;\n}\n\nconst defaults: WorkerOptions = { concurrency: 4, pollMs: 250, timeoutMs: 30_000 };\n\n/** Takes jobs from the store and runs them until it is stopped. */\nexport class Worker {\n  #running = new Set<Promise<void>>();\n  #stopped = false;\n\n  constructor(\n    private readonly store: JobStore,\n    private readonly run: (job: Job, limit: AbortSignal) => Promise<void>,\n    private readonly options: WorkerOptions = defaults,\n  ) {}\n\n  async start() {\n    while (!this.#stopped) {\n      if (this.#running.size >= this.options.concurrency) {\n        await Promise.race(this.#running);\n        continue;\n      }\n      const job = await this.store.take();\n      if (!job) {\n        await sleep(this.options.pollMs);\n        continue;\n      }\n      const task = this.#work(job).finally(() => this.#running.delete(task));\n      this.#running.add(task);\n    }\n  }\n\n  /** Waits for the jobs that run and takes no new ones. */\n  async stop() {\n    this.#stopped = true;\n    await Promise.all(this.#running);\n  }\n\n  async #work(job: Job) {\n    try {\n      const limit = AbortSignal.timeout(this.options.timeoutMs);\n      await this.run(job, limit);\n      await this.store.done(job.id);\n    } catch (error) {\n      const again = job.attempts + 1 < MAX_ATTEMPTS;\n      log.error(\"job failed\", { id: job.id, again, error });\n      await this.store.failed(job.id, again ? new Date(Date.now() + delayFor(job.attempts)) : null);\n    }\n  }\n}\n"
  },
  "src/routes/berths.ts": {
   "text": "import { Hono } from \"hono\";\n\nexport const berths = new Hono();\n\nberths.get(\"/\", (c) => c.json([]));\n\nberths.get(\"/:id\", (c) => {\n  const id = c.req.param(\"id\");\n  return c.json({ id, free: true });\n});\n"
  },
  "src/routes/rate-limits.ts": {
   "text": "import type { MiddlewareHandler } from \"hono\";\n\nconst seen = new Map<string, number>();\nsetInterval(() => seen.clear(), 60_000).unref();\n\n/** Refuses a caller that asks too often. */\nexport function limits(perMinute = 120): MiddlewareHandler {\n  return async (c, next) => {\n    const key = c.req.header(\"x-forwarded-for\") ?? \"local\";\n    const count = (seen.get(key) ?? 0) + 1;\n    seen.set(key, count);\n    if (count > perMinute) return c.text(\"Too many requests\", 429);\n    await next();\n  };\n}\n"
  },
  "src/routes/vessels.ts": {
   "text": "import { Hono } from \"hono\";\n\nexport const vessels = new Hono();\n"
  },
  "tests/fixtures/tides.json": {
   "text": "{ \"low\": \"04:12\", \"high\": \"10:31\" }\n"
  },
  "tests/queue.test.ts": {
   "text": "import { expect, test } from \"vitest\";\nimport { Worker } from \"../src/queue/worker\";\n\ntest(\"a job runs once\", async () => {\n  const jobs = [{ id: \"a\", kind: \"mail\", payload: null, attempts: 0 }];\n  const ran: string[] = [];\n  const store = { take: async () => jobs.pop() ?? null, done: async () => {}, failed: async () => {} };\n  const worker = new Worker(store, async (job) => void ran.push(job.id));\n  void worker.start();\n  await worker.stop();\n  expect(ran).toEqual([\"a\"]);\n});\n\ntest(\"a job that fails is put back for later\", async () => {\n  const jobs = [{ id: \"a\", kind: \"mail\", payload: null, attempts: 0 }];\n  let retryAt: Date | null = null;\n  const store = { take: async () => jobs.pop() ?? null, done: async () => {}, failed: async (_: string, at: Date | null) => void (retryAt = at) };\n  const worker = new Worker(store, async () => Promise.reject(new Error(\"no\")));\n  void worker.start();\n  await worker.stop();\n  expect(retryAt).toBeInstanceOf(Date);\n});\n"
  },
  "tsconfig.json": {
   "text": "{\n  \"compilerOptions\": { \"strict\": true, \"module\": \"nodenext\", \"target\": \"es2023\", \"outDir\": \"dist\" },\n  \"include\": [\"src\"]\n}\n"
  }
 },
 "ignored": [
  ".env",
  "dist/index.js",
  "node_modules/hono/package.json"
 ],
 "scopes": {
  "branch": [
   {
    "path": "README.md",
    "previousPath": null,
    "changeType": "change",
    "additions": 2,
    "deletions": 1,
    "patch": "diff --git a/README.md b/README.md\nindex 4bb4e66..c3cdd66 100644\n--- a/README.md\n+++ b/README.md\n@@ -14,12 +14,13 @@ pnpm dev\n Jobs wait in Postgres and are taken with `skip locked`.\n \n - [x] Take jobs in order\n-- [ ] Retry with a growing delay\n+- [x] Retry with a growing delay\n - [ ] Show failed jobs on the board\n \n | Setting | Default | What it does |\n | --- | --- | --- |\n | `concurrency` | 4 | jobs at the same time |\n | `pollMs` | 250 | wait when nothing is there |\n+| `timeoutMs` | 30000 | stops a slow job |\n \n > The board reads the same tables. See [the notes](docs/notes.md).\n"
   },
   {
    "path": "assets/logo.png",
    "previousPath": null,
    "changeType": "change",
    "additions": 0,
    "deletions": 0,
    "patch": "diff --git a/assets/logo.png b/assets/logo.png\nindex 3c1d2ff..854dab3 100644\nBinary files a/assets/logo.png and b/assets/logo.png differ\n"
   },
   {
    "path": "docs/notes.md",
    "previousPath": null,
    "changeType": "change",
    "additions": 2,
    "deletions": 1,
    "patch": "diff --git a/docs/notes.md b/docs/notes.md\nindex a029ea4..f8db696 100644\n--- a/docs/notes.md\n+++ b/docs/notes.md\n@@ -1,3 +1,4 @@\n # Notes\n \n-The tide table comes from the port office every night.\n+The tide table comes from the port office every night,\n+and again at noon when it changed.\n"
   },
   {
    "path": "pnpm-lock.yaml",
    "previousPath": null,
    "changeType": "change",
    "additions": 1,
    "deletions": 1,
    "patch": "diff --git a/pnpm-lock.yaml b/pnpm-lock.yaml\nindex 6379d3e..73e28b8 100644\n--- a/pnpm-lock.yaml\n+++ b/pnpm-lock.yaml\n@@ -6,4 +6,4 @@ importers:\n     dependencies:\n       hono:\n         specifier: ^4.6.0\n-        version: 4.6.0\n+        version: 4.6.3\n"
   },
   {
    "path": "src/app.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 1,
    "deletions": 1,
    "patch": "diff --git a/src/app.ts b/src/app.ts\nindex 10aeaa5..4e04abc 100644\n--- a/src/app.ts\n+++ b/src/app.ts\n@@ -1,6 +1,6 @@\n import { Hono } from \"hono\";\n import { berths } from \"./routes/berths\";\n-import { limits } from \"./routes/limits\";\n+import { limits } from \"./routes/rate-limits\";\n \n export const app = new Hono();\n \n"
   },
   {
    "path": "src/db/schema.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 1,
    "deletions": 0,
    "patch": "diff --git a/src/db/schema.ts b/src/db/schema.ts\nindex c0db95f..2562f2e 100644\n--- a/src/db/schema.ts\n+++ b/src/db/schema.ts\n@@ -143,6 +143,7 @@ export type Events = typeof events.$inferSelect;\n /** One row per job. */\n export const jobs = pgTable(\"jobs\", {\n   id: text(\"id\").primaryKey(),\n+  retryAt: timestamp(\"retry_at\"),\n   name: text(\"name\").notNull(),\n   state: text(\"state\").notNull().default(\"open\"),\n   attempts: integer(\"attempts\").notNull().default(0),\n"
   },
   {
    "path": "src/queue/legacy.ts",
    "previousPath": null,
    "changeType": "deleted",
    "additions": 0,
    "deletions": 4,
    "patch": "diff --git a/src/queue/legacy.ts b/src/queue/legacy.ts\ndeleted file mode 100644\nindex ad95a51..0000000\n--- a/src/queue/legacy.ts\n+++ /dev/null\n@@ -1,4 +0,0 @@\n-/** @deprecated The worker reads the store by itself. */\n-export function poll(run: () => void) {\n-  return setInterval(run, 1000);\n-}\n"
   },
   {
    "path": "src/queue/retry.ts",
    "previousPath": null,
    "changeType": "new",
    "additions": 4,
    "deletions": 0,
    "patch": "diff --git a/src/queue/retry.ts b/src/queue/retry.ts\nnew file mode 100644\nindex 0000000..ff8afb5\n--- /dev/null\n+++ b/src/queue/retry.ts\n@@ -0,0 +1,4 @@\n+/** How long to wait before a job is tried again: 1 s, 2 s, 4 s, at most a minute. */\n+export const delayFor = (attempts: number) => Math.min(60_000, 1000 * 2 ** attempts);\n+\n+export const MAX_ATTEMPTS = 6;\n"
   },
   {
    "path": "src/queue/store.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 2,
    "deletions": 1,
    "patch": "diff --git a/src/queue/store.ts b/src/queue/store.ts\nindex c83798d..bccf68e 100644\n--- a/src/queue/store.ts\n+++ b/src/queue/store.ts\n@@ -8,5 +8,6 @@ export interface Job {\n export interface JobStore {\n   take(): Promise<Job | null>;\n   done(id: string): Promise<void>;\n-  failed(id: string): Promise<void>;\n+  /** Puts it back for later, or gives up when `retryAt` is null. */\n+  failed(id: string, retryAt: Date | null): Promise<void>;\n }\n"
   },
   {
    "path": "src/queue/worker.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 10,
    "deletions": 5,
    "patch": "diff --git a/src/queue/worker.ts b/src/queue/worker.ts\nindex acdc0cf..648809b 100644\n--- a/src/queue/worker.ts\n+++ b/src/queue/worker.ts\n@@ -1,15 +1,18 @@\n import { setTimeout as sleep } from \"node:timers/promises\";\n import type { Job, JobStore } from \"./store\";\n import { log } from \"../log\";\n+import { delayFor, MAX_ATTEMPTS } from \"./retry\";\n \n export interface WorkerOptions {\n   /** How many jobs run at the same time. */\n   concurrency: number;\n   /** How long an idle worker waits before it looks again. */\n   pollMs: number;\n+  /** Stops a job that takes longer. */\n+  timeoutMs: number;\n }\n \n-const defaults: WorkerOptions = { concurrency: 4, pollMs: 250 };\n+const defaults: WorkerOptions = { concurrency: 4, pollMs: 250, timeoutMs: 30_000 };\n \n /** Takes jobs from the store and runs them until it is stopped. */\n export class Worker {\n@@ -18,7 +21,7 @@ export class Worker {\n \n   constructor(\n     private readonly store: JobStore,\n-    private readonly run: (job: Job) => Promise<void>,\n+    private readonly run: (job: Job, limit: AbortSignal) => Promise<void>,\n     private readonly options: WorkerOptions = defaults,\n   ) {}\n \n@@ -46,11 +49,13 @@ export class Worker {\n \n   async #work(job: Job) {\n     try {\n-      await this.run(job);\n+      const limit = AbortSignal.timeout(this.options.timeoutMs);\n+      await this.run(job, limit);\n       await this.store.done(job.id);\n     } catch (error) {\n-      log.error(\"job failed\", { id: job.id, error });\n-      await this.store.failed(job.id);\n+      const again = job.attempts + 1 < MAX_ATTEMPTS;\n+      log.error(\"job failed\", { id: job.id, again, error });\n+      await this.store.failed(job.id, again ? new Date(Date.now() + delayFor(job.attempts)) : null);\n     }\n   }\n }\n"
   },
   {
    "path": "src/routes/berths.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 5,
    "deletions": 0,
    "patch": "diff --git a/src/routes/berths.ts b/src/routes/berths.ts\nindex fc11cf1..00a0dda 100644\n--- a/src/routes/berths.ts\n+++ b/src/routes/berths.ts\n@@ -3,3 +3,8 @@ import { Hono } from \"hono\";\n export const berths = new Hono();\n \n berths.get(\"/\", (c) => c.json([]));\n+\n+berths.get(\"/:id\", (c) => {\n+  const id = c.req.param(\"id\");\n+  return c.json({ id, free: true });\n+});\n"
   },
   {
    "path": "src/routes/rate-limits.ts",
    "previousPath": "src/routes/limits.ts",
    "changeType": "rename-changed",
    "additions": 1,
    "deletions": 0,
    "patch": "diff --git a/src/routes/limits.ts b/src/routes/rate-limits.ts\nsimilarity index 90%\nrename from src/routes/limits.ts\nrename to src/routes/rate-limits.ts\nindex c15c5ca..2f16088 100644\n--- a/src/routes/limits.ts\n+++ b/src/routes/rate-limits.ts\n@@ -1,6 +1,7 @@\n import type { MiddlewareHandler } from \"hono\";\n \n const seen = new Map<string, number>();\n+setInterval(() => seen.clear(), 60_000).unref();\n \n /** Refuses a caller that asks too often. */\n export function limits(perMinute = 120): MiddlewareHandler {\n"
   },
   {
    "path": "tests/queue.test.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 10,
    "deletions": 0,
    "patch": "diff --git a/tests/queue.test.ts b/tests/queue.test.ts\nindex 7a4fdf7..569ba8b 100644\n--- a/tests/queue.test.ts\n+++ b/tests/queue.test.ts\n@@ -10,3 +10,13 @@ test(\"a job runs once\", async () => {\n   await worker.stop();\n   expect(ran).toEqual([\"a\"]);\n });\n+\n+test(\"a job that fails is put back for later\", async () => {\n+  const jobs = [{ id: \"a\", kind: \"mail\", payload: null, attempts: 0 }];\n+  let retryAt: Date | null = null;\n+  const store = { take: async () => jobs.pop() ?? null, done: async () => {}, failed: async (_: string, at: Date | null) => void (retryAt = at) };\n+  const worker = new Worker(store, async () => Promise.reject(new Error(\"no\")));\n+  void worker.start();\n+  await worker.stop();\n+  expect(retryAt).toBeInstanceOf(Date);\n+});\n"
   },
   {
    "path": "src/routes/vessels.ts",
    "previousPath": null,
    "changeType": "new",
    "additions": 3,
    "deletions": 0,
    "patch": "diff --git a/src/routes/vessels.ts b/src/routes/vessels.ts\nnew file mode 100644\n--- /dev/null\n+++ b/src/routes/vessels.ts\n@@ -0,0 +1,3 @@\n+import { Hono } from \"hono\";\n+\n+export const vessels = new Hono();\n"
   }
  ],
  "workingTree": [
   {
    "path": "docs/notes.md",
    "previousPath": null,
    "changeType": "change",
    "additions": 2,
    "deletions": 1,
    "patch": "diff --git a/docs/notes.md b/docs/notes.md\nindex a029ea4..f8db696 100644\n--- a/docs/notes.md\n+++ b/docs/notes.md\n@@ -1,3 +1,4 @@\n # Notes\n \n-The tide table comes from the port office every night.\n+The tide table comes from the port office every night,\n+and again at noon when it changed.\n"
   },
   {
    "path": "src/routes/berths.ts",
    "previousPath": null,
    "changeType": "change",
    "additions": 5,
    "deletions": 0,
    "patch": "diff --git a/src/routes/berths.ts b/src/routes/berths.ts\nindex fc11cf1..00a0dda 100644\n--- a/src/routes/berths.ts\n+++ b/src/routes/berths.ts\n@@ -3,3 +3,8 @@ import { Hono } from \"hono\";\n export const berths = new Hono();\n \n berths.get(\"/\", (c) => c.json([]));\n+\n+berths.get(\"/:id\", (c) => {\n+  const id = c.req.param(\"id\");\n+  return c.json({ id, free: true });\n+});\n"
   },
   {
    "path": "src/routes/vessels.ts",
    "previousPath": null,
    "changeType": "new",
    "additions": 3,
    "deletions": 0,
    "patch": "diff --git a/src/routes/vessels.ts b/src/routes/vessels.ts\nnew file mode 100644\n--- /dev/null\n+++ b/src/routes/vessels.ts\n@@ -0,0 +1,3 @@\n+import { Hono } from \"hono\";\n+\n+export const vessels = new Hono();\n"
   }
  ]
 },
 "commits": [
  {
   "sha": "7134a517442af07c36e8a0719a60a3ec64864230",
   "subject": "fix(routes): limits start over every minute",
   "committedAt": "2026-12-23T11:05:00Z",
   "files": [
    {
     "path": "README.md",
     "previousPath": null,
     "changeType": "change",
     "additions": 2,
     "deletions": 1,
     "patch": "diff --git a/README.md b/README.md\nindex 4bb4e66..c3cdd66 100644\n--- a/README.md\n+++ b/README.md\n@@ -14,12 +14,13 @@ pnpm dev\n Jobs wait in Postgres and are taken with `skip locked`.\n \n - [x] Take jobs in order\n-- [ ] Retry with a growing delay\n+- [x] Retry with a growing delay\n - [ ] Show failed jobs on the board\n \n | Setting | Default | What it does |\n | --- | --- | --- |\n | `concurrency` | 4 | jobs at the same time |\n | `pollMs` | 250 | wait when nothing is there |\n+| `timeoutMs` | 30000 | stops a slow job |\n \n > The board reads the same tables. See [the notes](docs/notes.md).\n"
    },
    {
     "path": "assets/logo.png",
     "previousPath": null,
     "changeType": "change",
     "additions": 0,
     "deletions": 0,
     "patch": "diff --git a/assets/logo.png b/assets/logo.png\nindex 3c1d2ff..854dab3 100644\nBinary files a/assets/logo.png and b/assets/logo.png differ\n"
    },
    {
     "path": "pnpm-lock.yaml",
     "previousPath": null,
     "changeType": "change",
     "additions": 1,
     "deletions": 1,
     "patch": "diff --git a/pnpm-lock.yaml b/pnpm-lock.yaml\nindex 6379d3e..73e28b8 100644\n--- a/pnpm-lock.yaml\n+++ b/pnpm-lock.yaml\n@@ -6,4 +6,4 @@ importers:\n     dependencies:\n       hono:\n         specifier: ^4.6.0\n-        version: 4.6.0\n+        version: 4.6.3\n"
    },
    {
     "path": "src/app.ts",
     "previousPath": null,
     "changeType": "change",
     "additions": 1,
     "deletions": 1,
     "patch": "diff --git a/src/app.ts b/src/app.ts\nindex 10aeaa5..4e04abc 100644\n--- a/src/app.ts\n+++ b/src/app.ts\n@@ -1,6 +1,6 @@\n import { Hono } from \"hono\";\n import { berths } from \"./routes/berths\";\n-import { limits } from \"./routes/limits\";\n+import { limits } from \"./routes/rate-limits\";\n \n export const app = new Hono();\n \n"
    },
    {
     "path": "src/db/schema.ts",
     "previousPath": null,
     "changeType": "change",
     "additions": 1,
     "deletions": 0,
     "patch": "diff --git a/src/db/schema.ts b/src/db/schema.ts\nindex c0db95f..2562f2e 100644\n--- a/src/db/schema.ts\n+++ b/src/db/schema.ts\n@@ -143,6 +143,7 @@ export type Events = typeof events.$inferSelect;\n /** One row per job. */\n export const jobs = pgTable(\"jobs\", {\n   id: text(\"id\").primaryKey(),\n+  retryAt: timestamp(\"retry_at\"),\n   name: text(\"name\").notNull(),\n   state: text(\"state\").notNull().default(\"open\"),\n   attempts: integer(\"attempts\").notNull().default(0),\n"
    },
    {
     "path": "src/routes/rate-limits.ts",
     "previousPath": "src/routes/limits.ts",
     "changeType": "rename-changed",
     "additions": 1,
     "deletions": 0,
     "patch": "diff --git a/src/routes/limits.ts b/src/routes/rate-limits.ts\nsimilarity index 90%\nrename from src/routes/limits.ts\nrename to src/routes/rate-limits.ts\nindex c15c5ca..2f16088 100644\n--- a/src/routes/limits.ts\n+++ b/src/routes/rate-limits.ts\n@@ -1,6 +1,7 @@\n import type { MiddlewareHandler } from \"hono\";\n \n const seen = new Map<string, number>();\n+setInterval(() => seen.clear(), 60_000).unref();\n \n /** Refuses a caller that asks too often. */\n export function limits(perMinute = 120): MiddlewareHandler {\n"
    }
   ]
  },
  {
   "sha": "51d8795798d649e818de0544d515e3cb4d6bcc17",
   "subject": "refactor(queue): the worker stops slow jobs",
   "committedAt": "2026-12-23T10:40:00Z",
   "files": [
    {
     "path": "src/queue/legacy.ts",
     "previousPath": null,
     "changeType": "deleted",
     "additions": 0,
     "deletions": 4,
     "patch": "diff --git a/src/queue/legacy.ts b/src/queue/legacy.ts\ndeleted file mode 100644\nindex ad95a51..0000000\n--- a/src/queue/legacy.ts\n+++ /dev/null\n@@ -1,4 +0,0 @@\n-/** @deprecated The worker reads the store by itself. */\n-export function poll(run: () => void) {\n-  return setInterval(run, 1000);\n-}\n"
    },
    {
     "path": "src/queue/worker.ts",
     "previousPath": null,
     "changeType": "change",
     "additions": 10,
     "deletions": 5,
     "patch": "diff --git a/src/queue/worker.ts b/src/queue/worker.ts\nindex acdc0cf..648809b 100644\n--- a/src/queue/worker.ts\n+++ b/src/queue/worker.ts\n@@ -1,15 +1,18 @@\n import { setTimeout as sleep } from \"node:timers/promises\";\n import type { Job, JobStore } from \"./store\";\n import { log } from \"../log\";\n+import { delayFor, MAX_ATTEMPTS } from \"./retry\";\n \n export interface WorkerOptions {\n   /** How many jobs run at the same time. */\n   concurrency: number;\n   /** How long an idle worker waits before it looks again. */\n   pollMs: number;\n+  /** Stops a job that takes longer. */\n+  timeoutMs: number;\n }\n \n-const defaults: WorkerOptions = { concurrency: 4, pollMs: 250 };\n+const defaults: WorkerOptions = { concurrency: 4, pollMs: 250, timeoutMs: 30_000 };\n \n /** Takes jobs from the store and runs them until it is stopped. */\n export class Worker {\n@@ -18,7 +21,7 @@ export class Worker {\n \n   constructor(\n     private readonly store: JobStore,\n-    private readonly run: (job: Job) => Promise<void>,\n+    private readonly run: (job: Job, limit: AbortSignal) => Promise<void>,\n     private readonly options: WorkerOptions = defaults,\n   ) {}\n \n@@ -46,11 +49,13 @@ export class Worker {\n \n   async #work(job: Job) {\n     try {\n-      await this.run(job);\n+      const limit = AbortSignal.timeout(this.options.timeoutMs);\n+      await this.run(job, limit);\n       await this.store.done(job.id);\n     } catch (error) {\n-      log.error(\"job failed\", { id: job.id, error });\n-      await this.store.failed(job.id);\n+      const again = job.attempts + 1 < MAX_ATTEMPTS;\n+      log.error(\"job failed\", { id: job.id, again, error });\n+      await this.store.failed(job.id, again ? new Date(Date.now() + delayFor(job.attempts)) : null);\n     }\n   }\n }\n"
    },
    {
     "path": "tests/queue.test.ts",
     "previousPath": null,
     "changeType": "change",
     "additions": 10,
     "deletions": 0,
     "patch": "diff --git a/tests/queue.test.ts b/tests/queue.test.ts\nindex 7a4fdf7..569ba8b 100644\n--- a/tests/queue.test.ts\n+++ b/tests/queue.test.ts\n@@ -10,3 +10,13 @@ test(\"a job runs once\", async () => {\n   await worker.stop();\n   expect(ran).toEqual([\"a\"]);\n });\n+\n+test(\"a job that fails is put back for later\", async () => {\n+  const jobs = [{ id: \"a\", kind: \"mail\", payload: null, attempts: 0 }];\n+  let retryAt: Date | null = null;\n+  const store = { take: async () => jobs.pop() ?? null, done: async () => {}, failed: async (_: string, at: Date | null) => void (retryAt = at) };\n+  const worker = new Worker(store, async () => Promise.reject(new Error(\"no\")));\n+  void worker.start();\n+  await worker.stop();\n+  expect(retryAt).toBeInstanceOf(Date);\n+});\n"
    }
   ]
  },
  {
   "sha": "9a6ad25116c5c2635ffed53ab62b1236f811cf88",
   "subject": "feat(queue): retry failed jobs with a growing delay",
   "committedAt": "2026-12-23T10:12:00Z",
   "files": [
    {
     "path": "src/queue/retry.ts",
     "previousPath": null,
     "changeType": "new",
     "additions": 4,
     "deletions": 0,
     "patch": "diff --git a/src/queue/retry.ts b/src/queue/retry.ts\nnew file mode 100644\nindex 0000000..ff8afb5\n--- /dev/null\n+++ b/src/queue/retry.ts\n@@ -0,0 +1,4 @@\n+/** How long to wait before a job is tried again: 1 s, 2 s, 4 s, at most a minute. */\n+export const delayFor = (attempts: number) => Math.min(60_000, 1000 * 2 ** attempts);\n+\n+export const MAX_ATTEMPTS = 6;\n"
    },
    {
     "path": "src/queue/store.ts",
     "previousPath": null,
     "changeType": "change",
     "additions": 2,
     "deletions": 1,
     "patch": "diff --git a/src/queue/store.ts b/src/queue/store.ts\nindex c83798d..bccf68e 100644\n--- a/src/queue/store.ts\n+++ b/src/queue/store.ts\n@@ -8,5 +8,6 @@ export interface Job {\n export interface JobStore {\n   take(): Promise<Job | null>;\n   done(id: string): Promise<void>;\n-  failed(id: string): Promise<void>;\n+  /** Puts it back for later, or gives up when `retryAt` is null. */\n+  failed(id: string, retryAt: Date | null): Promise<void>;\n }\n"
    }
   ]
  }
 ],
 "turns": [
  {
   "number": 1,
   "at": "2026-12-23T10:12:00Z",
   "diff": "diff --git a/src/queue/retry.ts b/src/queue/retry.ts\nnew file mode 100644\nindex 0000000..ff8afb5\n--- /dev/null\n+++ b/src/queue/retry.ts\n@@ -0,0 +1,4 @@\n+/** How long to wait before a job is tried again: 1 s, 2 s, 4 s, at most a minute. */\n+export const delayFor = (attempts: number) => Math.min(60_000, 1000 * 2 ** attempts);\n+\n+export const MAX_ATTEMPTS = 6;\ndiff --git a/src/queue/store.ts b/src/queue/store.ts\nindex c83798d..bccf68e 100644\n--- a/src/queue/store.ts\n+++ b/src/queue/store.ts\n@@ -8,5 +8,6 @@ export interface Job {\n export interface JobStore {\n   take(): Promise<Job | null>;\n   done(id: string): Promise<void>;\n-  failed(id: string): Promise<void>;\n+  /** Puts it back for later, or gives up when `retryAt` is null. */\n+  failed(id: string, retryAt: Date | null): Promise<void>;\n }\n"
  },
  {
   "number": 2,
   "at": "2026-12-23T10:40:00Z",
   "diff": "diff --git a/src/queue/legacy.ts b/src/queue/legacy.ts\ndeleted file mode 100644\nindex ad95a51..0000000\n--- a/src/queue/legacy.ts\n+++ /dev/null\n@@ -1,4 +0,0 @@\n-/** @deprecated The worker reads the store by itself. */\n-export function poll(run: () => void) {\n-  return setInterval(run, 1000);\n-}\ndiff --git a/src/queue/worker.ts b/src/queue/worker.ts\nindex acdc0cf..648809b 100644\n--- a/src/queue/worker.ts\n+++ b/src/queue/worker.ts\n@@ -1,15 +1,18 @@\n import { setTimeout as sleep } from \"node:timers/promises\";\n import type { Job, JobStore } from \"./store\";\n import { log } from \"../log\";\n+import { delayFor, MAX_ATTEMPTS } from \"./retry\";\n \n export interface WorkerOptions {\n   /** How many jobs run at the same time. */\n   concurrency: number;\n   /** How long an idle worker waits before it looks again. */\n   pollMs: number;\n+  /** Stops a job that takes longer. */\n+  timeoutMs: number;\n }\n \n-const defaults: WorkerOptions = { concurrency: 4, pollMs: 250 };\n+const defaults: WorkerOptions = { concurrency: 4, pollMs: 250, timeoutMs: 30_000 };\n \n /** Takes jobs from the store and runs them until it is stopped. */\n export class Worker {\n@@ -18,7 +21,7 @@ export class Worker {\n \n   constructor(\n     private readonly store: JobStore,\n-    private readonly run: (job: Job) => Promise<void>,\n+    private readonly run: (job: Job, limit: AbortSignal) => Promise<void>,\n     private readonly options: WorkerOptions = defaults,\n   ) {}\n \n@@ -46,11 +49,13 @@ export class Worker {\n \n   async #work(job: Job) {\n     try {\n-      await this.run(job);\n+      const limit = AbortSignal.timeout(this.options.timeoutMs);\n+      await this.run(job, limit);\n       await this.store.done(job.id);\n     } catch (error) {\n-      log.error(\"job failed\", { id: job.id, error });\n-      await this.store.failed(job.id);\n+      const again = job.attempts + 1 < MAX_ATTEMPTS;\n+      log.error(\"job failed\", { id: job.id, again, error });\n+      await this.store.failed(job.id, again ? new Date(Date.now() + delayFor(job.attempts)) : null);\n     }\n   }\n }\ndiff --git a/tests/queue.test.ts b/tests/queue.test.ts\nindex 7a4fdf7..569ba8b 100644\n--- a/tests/queue.test.ts\n+++ b/tests/queue.test.ts\n@@ -10,3 +10,13 @@ test(\"a job runs once\", async () => {\n   await worker.stop();\n   expect(ran).toEqual([\"a\"]);\n });\n+\n+test(\"a job that fails is put back for later\", async () => {\n+  const jobs = [{ id: \"a\", kind: \"mail\", payload: null, attempts: 0 }];\n+  let retryAt: Date | null = null;\n+  const store = { take: async () => jobs.pop() ?? null, done: async () => {}, failed: async (_: string, at: Date | null) => void (retryAt = at) };\n+  const worker = new Worker(store, async () => Promise.reject(new Error(\"no\")));\n+  void worker.start();\n+  await worker.stop();\n+  expect(retryAt).toBeInstanceOf(Date);\n+});\n"
  },
  {
   "number": 3,
   "at": "2026-12-23T11:05:00Z",
   "diff": "diff --git a/README.md b/README.md\nindex 4bb4e66..c3cdd66 100644\n--- a/README.md\n+++ b/README.md\n@@ -14,12 +14,13 @@ pnpm dev\n Jobs wait in Postgres and are taken with `skip locked`.\n \n - [x] Take jobs in order\n-- [ ] Retry with a growing delay\n+- [x] Retry with a growing delay\n - [ ] Show failed jobs on the board\n \n | Setting | Default | What it does |\n | --- | --- | --- |\n | `concurrency` | 4 | jobs at the same time |\n | `pollMs` | 250 | wait when nothing is there |\n+| `timeoutMs` | 30000 | stops a slow job |\n \n > The board reads the same tables. See [the notes](docs/notes.md).\ndiff --git a/assets/logo.png b/assets/logo.png\nindex 3c1d2ff..854dab3 100644\nBinary files a/assets/logo.png and b/assets/logo.png differ\ndiff --git a/pnpm-lock.yaml b/pnpm-lock.yaml\nindex 6379d3e..73e28b8 100644\n--- a/pnpm-lock.yaml\n+++ b/pnpm-lock.yaml\n@@ -6,4 +6,4 @@ importers:\n     dependencies:\n       hono:\n         specifier: ^4.6.0\n-        version: 4.6.0\n+        version: 4.6.3\ndiff --git a/src/app.ts b/src/app.ts\nindex 10aeaa5..4e04abc 100644\n--- a/src/app.ts\n+++ b/src/app.ts\n@@ -1,6 +1,6 @@\n import { Hono } from \"hono\";\n import { berths } from \"./routes/berths\";\n-import { limits } from \"./routes/limits\";\n+import { limits } from \"./routes/rate-limits\";\n \n export const app = new Hono();\n \ndiff --git a/src/db/schema.ts b/src/db/schema.ts\nindex c0db95f..2562f2e 100644\n--- a/src/db/schema.ts\n+++ b/src/db/schema.ts\n@@ -143,6 +143,7 @@ export type Events = typeof events.$inferSelect;\n /** One row per job. */\n export const jobs = pgTable(\"jobs\", {\n   id: text(\"id\").primaryKey(),\n+  retryAt: timestamp(\"retry_at\"),\n   name: text(\"name\").notNull(),\n   state: text(\"state\").notNull().default(\"open\"),\n   attempts: integer(\"attempts\").notNull().default(0),\ndiff --git a/src/routes/limits.ts b/src/routes/rate-limits.ts\nsimilarity index 90%\nrename from src/routes/limits.ts\nrename to src/routes/rate-limits.ts\nindex c15c5ca..2f16088 100644\n--- a/src/routes/limits.ts\n+++ b/src/routes/rate-limits.ts\n@@ -1,6 +1,7 @@\n import type { MiddlewareHandler } from \"hono\";\n \n const seen = new Map<string, number>();\n+setInterval(() => seen.clear(), 60_000).unref();\n \n /** Refuses a caller that asks too often. */\n export function limits(perMinute = 120): MiddlewareHandler {\n"
  }
 ],
 "refs": [
  {
   "name": "main",
   "remote": false
  },
  {
   "name": "refactor/queue",
   "remote": false
  },
  {
   "name": "release/2.4",
   "remote": false
  },
  {
   "name": "fix/upload-timeout",
   "remote": false
  },
  {
   "name": "feature/health-check",
   "remote": false
  },
  {
   "name": "origin/main",
   "remote": true
  },
  {
   "name": "origin/feature/new-billing",
   "remote": true
  },
  {
   "name": "origin/release/2.3",
   "remote": true
  }
 ]
};
