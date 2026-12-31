// Invented runs, questions and files, for tests and pictures.
import { computed, host, signal, Storage, untracked } from "nsh";
import type {
  WorkflowCard, WorkflowEvidence, WorkflowFacts, WorkflowFile, WorkflowFilter, WorkflowLine, WorkflowQuestion, WorkflowRow, WorkflowRunHead,
} from "vanish-native";
import type { WorkflowsData } from "./data";

export function invented(): WorkflowsData {
  const connection = signal("initial");
  host.on("workflow-connection", (state) => connection.set(String(state)));
  const SECOND = 1000;
  const MINUTE = 60 * SECOND;
  const HOUR = 60 * MINUTE;
  const start = Date.now();
  const ago = (ms: number) => start - ms;

  /** What a test asks for in the storage: another state, thousands of runs, a server that refuses answers. */
  const sample = signal<{ state?: "off" | "loading" | "empty"; many?: number; refuses?: string }>({});
  void Storage.getItem("vanish.sample.workflows").then((text) => text && sample.set(JSON.parse(text)));

  interface Work {
    row: WorkflowRow;
    workflow: string;
    question?: WorkflowQuestion;
  }

  const row = (runId: string, title: string, more: Partial<WorkflowRow>): WorkflowRow => ({
    runId, title, item: "work", phase: "Done", tone: "done", since: ago(HOUR), aliveAt: null, done: 4, ended: true, question: null, answered: null, ...more,
  });

  const question = (runId: string, name: string, title: string, more: Partial<WorkflowQuestion>): WorkflowQuestion => ({
    key: `${runId}/${name}`, runId, name, title, body: null, choices: [], links: [], kind: "Other", askedAt: ago(20 * MINUTE), agent: null, open: true, ...more,
  });

  const merge = question("fix-412", "merge", "Merge the fix for the sidebar?", {
    kind: "Merge",
    askedAt: ago(26 * MINUTE),
    body: "The fix keeps the scroll place when a thread moves. **All 214 tests pass.**\n\n- `Sidebar.tsx`: keys stay the same while rows move\n- `list.test.tsx`: a row that moves keeps its place\n\nThe change is small, but it touches every list of the app.",
    choices: [
      { value: "Merge", description: "Squashes and merges, then deletes the branch.", needsReason: false },
      { value: "Ask for changes", description: "The agent gets your reason and tries again.", needsReason: true },
      { value: "Close", description: null, needsReason: false },
    ],
    links: [{ label: "Preview build", url: "https://example.com/builds/412" }],
    agent: { thread: "t-sidebar", environment: null },
  });
  const release = question("release-26", "publish", "Publish 0.26.0 now?", {
    kind: "Release",
    askedAt: ago(9 * MINUTE),
    body: "The installers are built and signed. Release notes name 14 changes.",
    choices: [{ value: "Publish", description: null, needsReason: false }, { value: "Wait", description: null, needsReason: false }],
  });
  const flaky = question("nightly-7", "quarantine", "Leave the flaky upload test out for now?", {
    askedAt: ago(3 * MINUTE),
    choices: [{ value: "Leave it out", description: null, needsReason: false }, { value: "Keep it", description: null, needsReason: false }],
  });

  function works(): Work[] {
    const asks = (runId: string, title: string, of: WorkflowQuestion, workflow: string, item: WorkflowRow["item"], done: number): Work => ({
      row: row(runId, title, { item, phase: of.kind, tone: "input", since: of.askedAt, done, ended: false, question: of.key }),
      workflow,
      question: of,
    });
    return [
      asks("fix-412", "Sidebar jumps when a thread finishes", merge, "fix-issue", "issue", 5),
      asks("release-26", "Release 0.26.0", release, "release", "work", 7),
      asks("nightly-7", "Nightly checks", flaky, "nightly", "work", 3),
      { workflow: "fix-issue", row: row("fix-398", "Copying a table loses its header", { item: "issue", phase: "Paused", tone: "failed", since: ago(41 * MINUTE), done: 2, ended: false }) },
      { workflow: "review", row: row("review-431", "Folders open faster in the file tree", { item: "pullRequest", phase: "read the change", tone: "working", since: ago(80 * SECOND), aliveAt: ago(4 * SECOND), done: 2, ended: false }) },
      { workflow: "fix-issue", row: row("fix-420", "Search finds nothing after a rename", { item: "issue", phase: "write the fix", tone: "working", since: ago(22 * MINUTE), aliveAt: ago(19 * MINUTE), done: 3, ended: false }) },
      { workflow: "watch", row: row("watch-12", "Watch the checks of the release branch", { phase: "Sleeping", tone: "quiet", since: ago(12 * MINUTE), done: 6, ended: false }) },
      { workflow: "review", row: row("review-430", "Keep the panel width for each chat", { item: "pullRequest", phase: "Queued", tone: "quiet", since: ago(2 * MINUTE), done: 0, ended: false }) },
      { workflow: "fix-issue", row: row("fix-401", "Notices cover the composer", { item: "issue", since: ago(3 * HOUR), done: 9 }) },
      { workflow: "review", row: row("review-428", "Shorter labels in the menu", { item: "pullRequest", since: ago(5 * HOUR), done: 4 }) },
      { workflow: "release", row: row("release-25", "Release 0.25.4", { phase: "Stopped", tone: "quiet", since: ago(26 * HOUR), done: 3 }) },
      { workflow: "nightly", row: row("nightly-6", "Nightly checks", { phase: "Cancelled", tone: "quiet", since: ago(27 * HOUR), done: 1 }) },
      { workflow: "review", row: row("review-427", "Bump the version of a tool", { item: "pullRequest", phase: "Skipped", tone: "quiet", since: ago(30 * HOUR), done: 1 }) },
      { workflow: "review", row: row("review-426", "Fix a typo in the guide", { item: "pullRequest", phase: "Skipped", tone: "quiet", since: ago(31 * HOUR), done: 1 }) },
    ];
  }

  const line = (name: string, more: Partial<WorkflowLine>): WorkflowLine => ({
    kind: "step", tone: "done", inside: false, name, note: null, verb: null, wakesAt: null, startedAt: ago(HOUR), endedAt: ago(HOUR - 40 * SECOND), workflow: null, agent: null, ...more,
  });
  const card = (key: string, more: Partial<WorkflowCard>): WorkflowCard => ({
    key, kind: "step", tone: "done", name: key.replace(/^step:/, ""), words: null, startedAt: ago(HOUR), endedAt: ago(HOUR - 40 * SECOND), wakesAt: null, attempts: 1,
    problem: null, said: null, start: null, facts: [], answer: null, agent: null, run: null, workflow: null, steps: [], references: [], ...more,
  });

  const said = "The list made every row anew when one moved, because the key held the index.\n\nNow the key is the thread, so a row that moves keeps its cell and its place.\n\n```tsx\n<List each={threads.keys()}>\n```\n\nI ran the whole suite twice: 214 tests pass, and the new one fails without the fix.";
  const agent = { thread: "t-sidebar", environment: null };

  interface Told {
    head: WorkflowRunHead;
    lines: [string, WorkflowLine][];
    cards: Record<string, WorkflowCard>;
  }

  const steps: Told["lines"] = [
    ["quick:checkout", line("checkout · read the issue and 1 more", { kind: "quick", startedAt: ago(52 * MINUTE), endedAt: ago(52 * MINUTE - 800) })],
    ["step:find the cause", line("find the cause", { startedAt: ago(52 * MINUTE), endedAt: ago(47 * MINUTE), note: "The key of a row held its index.", agent })],
    ["fork:step:write the fix", line("2 in parallel", { kind: "fork", startedAt: ago(47 * MINUTE), endedAt: ago(30 * MINUTE) })],
    ["step:write the fix", line("write the fix", { inside: true, startedAt: ago(47 * MINUTE), endedAt: ago(33 * MINUTE), note: "The list made every row anew when one moved.", agent })],
    ["step:review it", line("Review the fix", { inside: true, startedAt: ago(46 * MINUTE), endedAt: ago(30 * MINUTE), workflow: "review", note: "approved" })],
    ["step:run the tests", line("run the tests", { startedAt: ago(30 * MINUTE), endedAt: ago(26 * MINUTE), note: "214 passed" })],
  ];
  const cards: Told["cards"] = {
    "quick:checkout": card("quick:checkout", { kind: "quick", name: "Quick steps", steps: [
      { name: "checkout", facts: [{ label: "branch", value: "fix/412-sidebar" }] },
      { name: "read the issue", facts: [{ label: "title", value: "Sidebar jumps when a thread finishes" }, { label: "labels", value: "bug, sidebar" }] },
      { name: "plan", facts: [] },
    ] }),
    "step:find the cause": card("step:find the cause", { kind: "agent", startedAt: ago(52 * MINUTE), endedAt: ago(47 * MINUTE), said: "The key of a row held its index, so moving a row made all rows below it anew.", facts: [{ label: "file", value: "Sidebar.tsx" }], agent }),
    "step:write the fix": card("step:write the fix", { kind: "agent", attempts: 2, startedAt: ago(47 * MINUTE), endedAt: ago(33 * MINUTE), said, start: said.split("\n\n").slice(0, 2).join("\n\n"), facts: [{ label: "tests", value: "214 passed" }, { label: "files", value: "Sidebar.tsx, list.test.tsx" }], agent }),
    "step:review it": card("step:review it", { kind: "run", name: "Review the fix", words: "Done · approved", run: "review-428", workflow: "review", startedAt: ago(46 * MINUTE), endedAt: ago(30 * MINUTE) }),
    "step:run the tests": card("step:run the tests", { startedAt: ago(30 * MINUTE), endedAt: ago(26 * MINUTE), facts: [{ label: "passed", value: "214" }, { label: "failed", value: "0" }] }),
  };

  function told(work: Work): Told {
    const { row } = work;
    const head: WorkflowRunHead = {
      title: row.title, workflow: work.workflow, retired: false, word: "Done", tone: "done", startedAt: ago(52 * MINUTE), endedAt: null, parent: null, parentTitle: null,
      references: row.item === "work" ? [] : [
        { key: "issue:412", mark: "issue", label: "#412", title: "Sidebar jumps when a thread finishes", url: "https://example.com/issues/412", thread: null },
        { key: "pullRequest:431", mark: "pullRequest", label: "#431", title: "Rows keep their place", url: "https://example.com/pull/431", thread: null },
      ],
      questions: work.question ? [work.question] : [], pause: null, shown: "step:write the fix",
    };
    if (work.question) {
      const asked = work.question;
      return {
        head: { ...head, word: "Needs you", tone: "input" },
        lines: [...steps, [`step:${asked.name}`, line(asked.name, { tone: "input", verb: "Asks you", startedAt: asked.askedAt, endedAt: null })]],
        cards,
      };
    }
    if (row.tone === "failed") {
      const reason = "The agent's program ended before it answered.\nexit code 1: could not reach the server";
      return {
        head: { ...head, word: "Paused", tone: "failed", shown: "step:write the fix", pause: { step: "write the fix", attempts: 2, reason, at: row.since, resumesAt: Date.now() + 12 * MINUTE, kept: true } },
        lines: [...steps.slice(0, 2), ["step:write the fix", line("write the fix", { tone: "failed", startedAt: ago(47 * MINUTE), endedAt: row.since, note: "The agent's program ended before it answered.", agent })]],
        cards: { ...cards, "step:write the fix": card("step:write the fix", { kind: "agent", tone: "failed", attempts: 2, words: "failed", problem: reason, startedAt: ago(47 * MINUTE), endedAt: row.since, agent }) },
      };
    }
    if (!row.ended) {
      const name = row.tone === "working" ? row.phase : "wait for the checks";
      const under = line(name, row.tone === "working"
        ? { tone: "working", verb: "working", startedAt: row.since, endedAt: null, agent }
        : { tone: "quiet", wakesAt: Date.now() + 7 * MINUTE, startedAt: row.since, endedAt: null });
      return {
        head: { ...head, word: row.tone === "working" ? "Working" : row.phase, tone: row.tone, shown: `step:${name}` },
        lines: [...steps.slice(0, 2), [`step:${name}`, under]],
        cards: { ...cards, [`step:${name}`]: card(`step:${name}`, row.tone === "working"
          ? { kind: "agent", tone: "working", words: "working", startedAt: row.since, endedAt: null, agent }
          : { kind: "sleep", tone: "quiet", wakesAt: Date.now() + 7 * MINUTE, startedAt: row.since, endedAt: null }) },
      };
    }
    const done = row.tone === "done";
    const parent = row.runId === "review-428" ? { parent: "fix-412", parentTitle: "Sidebar jumps when a thread finishes" } : {};
    return {
      head: { ...head, ...parent, word: row.phase, tone: row.tone, endedAt: row.since, startedAt: row.since - 26 * MINUTE, shown: "end" },
      lines: done ? steps : [...steps.slice(0, 2), ["end", line(row.phase, { kind: "end", tone: "ended", note: "The version was taken back.", startedAt: row.since, endedAt: row.since })]],
      cards: { ...cards, end: card("end", { kind: "end", tone: done ? "done" : "ended", name: done ? "Finished" : row.phase, problem: done ? null : "The version was taken back.", facts: done ? [{ label: "merged", value: "yes" }, { label: "commit", value: "4d1c9e7" }] : [], startedAt: row.since, endedAt: row.since }) },
    };
  }

  const evidence: WorkflowEvidence[] = [
    { name: "checkout", text: "branch: fix/412-sidebar", failed: false },
    { name: "find the cause", text: "The key of a row held its index.", failed: false },
    { name: "write the fix", text: "The list made every row anew when one moved.", failed: false },
    { name: "review it", text: "approved", failed: false },
    { name: "run the tests", text: "passed: 214, failed: 0", failed: false },
  ];

  const yaml = (name: string) => `name: ${name}
version: 2
title: ${name === "release" ? "Release ${{ input.version }}" : "Run " + name}

input:
  type: object
  required: [version]
  properties: { version: { type: string } }

asks: { publish: Release }

steps:
  - id: build
    run: cargo build --release
    timeout: 30m

  - id: notes
    agent: Write the release notes for \${{ input.version }}.
    project: C:/code/app

  - id: publish
    ask: Publish \${{ input.version }} now?
    choices: [Publish, Wait]
    kind: publish
`;

  const folder = signal<readonly WorkflowFile[]>([
    { name: "fix-issue.yaml", source: yaml("fix-issue"), workflows: ["fix-issue"], problems: [] },
    { name: "nightly.yaml", source: yaml("nightly").replace("steps:", "step:"), workflows: [], problems: [{ message: "unknown field `step`, expected `steps`", line: 12 }] },
    { name: "release.yaml", source: yaml("release"), workflows: ["release"], problems: [] },
    { name: "review.yaml", source: yaml("review"), workflows: ["review", "watch"], problems: [] },
  ]);
  /** Changes the files as if somebody wrote them on the server. */
  const writeFiles = (change: (files: readonly WorkflowFile[]) => readonly WorkflowFile[]) => {
    folder.set(change(untracked(folder)));
    revision.update((n) => n + 1);
  };
  const revision = signal(1);
  host.on("workflow-disk", (source) =>
    writeFiles((files) => source === null
      ? files.filter((file) => file.name !== "release.yaml")
      : files.map((file) => file.name === "release.yaml" ? { ...file, source: String(source) } : file)),
  );

  const all = signal<readonly Work[]>(works());
  const answers = signal<ReadonlyMap<string, string>>(new Map());
  const kinds = ["Merge", "Release", "Other"];

  function listed(filter: WorkflowFilter): readonly WorkflowRow[] {
    const has = (text: string) => filter.text.toLowerCase().split(/\s+/).every((word) => text.toLowerCase().includes(word));
    const matches = (work: Work) => has(`${work.row.title}\n${work.workflow}\n${work.question?.title ?? ""}`);
    if (sample().state) return [];
    if (filter.allRuns) {
      const extra = Array.from({ length: sample().many ?? 0 }, (_, i) => row(`many-${i}`, `Invented run ${i + 1}`, { since: ago((i + 1) * MINUTE), done: i % 9 }));
      return [
        ...all().filter((work) => (filter.skipped || work.row.phase !== "Skipped") && (!filter.workflow || work.workflow === filter.workflow) && matches(work)).map((work) => {
          const answered = work.question && answers().has(work.question.key);
          return answered ? { ...work.row, phase: "Working", tone: "working" as const, question: null } : work.row;
        }),
        ...extra.filter((entry) => !filter.workflow && has(entry.title)),
      ];
    }
    const waits = all().filter((work) => (work.question || work.row.tone === "failed") && matches(work)).filter((work) => !filter.kind || (work.question?.kind ?? "Paused") === filter.kind);
    const rows = waits.map((work) => {
      const answered = work.question ? (answers().get(work.question.key) ?? null) : null;
      return answered === null ? work.row : { ...work.row, answered, phase: answered, tone: "quiet" as const, question: null };
    });
    return rows.sort((a, b) => (filter.newestFirst ? b.since - a.since : a.since - b.since));
  }

  const wait = () => new Promise<void>((done) => setTimeout(done, 20));

  return {
    connected: () => connection() !== "offline",
    list() {
      const filter = signal<WorkflowFilter>({ allRuns: false, text: "", kind: null, newestFirst: false, workflow: null, skipped: false });
      const rows = computed(() => new Map(listed(filter()).map((row) => [filter().allRuns || !all().find((work) => work.row.runId === row.runId)?.question ? `run:${row.runId}` : all().find((work) => work.row.runId === row.runId)!.question!.key, row])));
      const last = new Map<string, WorkflowRow>();
      const read = (key: string) => {
        const row = rows().get(key);
        if (row) last.set(key, row);
        return row;
      };
      const facts = (): WorkflowFacts => {
        const open = all().filter((work) => work.question && !answers().has(work.question.key));
        const paused = all().filter((work) => work.row.tone === "failed").length;
        const nothing = sample().state !== undefined;
        return {
          state: sample().state === "off" ? "off" : sample().state === "loading" ? "loading" : "shown", away: connection() === "offline", error: null, empty: nothing, problem: !nothing, revision: revision(),
          waiting: nothing ? 0 : open.length + paused, skipped: nothing ? 0 : 2, answered: answers().size,
          kinds: nothing ? [] : [
            ...kinds.map((kind) => ({ kind, label: kind, count: open.filter((work) => work.question!.kind === kind).length })),
            { kind: "Paused", label: "Paused", count: paused },
          ].filter((kind) => kind.count > 0),
          workflows: nothing ? [] : ["fix-issue", "nightly", "release", "review", "watch"],
        };
      };
      return {
        rows: { keys: () => [...rows().keys()], row: (key) => read(key) ?? last.get(key)!, find: read },
        facts,
        show: filter.set,
        question: (key) => {
          const found = all().find((work) => work.question?.key === key)?.question;
          return found ? { ...found, open: !answers().has(key) } : null;
        },
        answered: (key, choice) => answers.set(new Map(untracked(answers)).set(key, choice)),
        forgetAnswers: () => {},
      };
    },
    story(_server, run) {
      const story = computed(() => {
        const work = all().find((entry) => entry.row.runId === run) ?? { workflow: "nightly", row: row(run, `Invented run ${run}`, {}) };
        return { ...told(work), at: Date.now() };
      });
      const lines = computed(() => new Map(story().lines));
      const last = new Map<string, WorkflowLine>();
      const read = (key: string) => {
        const line = lines().get(key);
        if (line) last.set(key, line);
        return line;
      };
      return {
        state: () => ({
          head: { ...story().head, questions: story().head.questions.filter((asked) => !answers().has(asked.key)) },
          error: null,
          reads: story().at,
        }),
        lines: { keys: () => [...lines().keys()], row: (key) => read(key) ?? last.get(key)!, find: read },
        card: (key) => story().cards[key] ?? null,
        evidence: () => evidence,
      };
    },
    async answer() {
      await wait();
      if (sample().refuses) throw new Error(sample().refuses);
    },
    async resume() {
      await wait();
      all.update((works) => works.map((work) => (work.row.tone === "failed" ? { ...work, row: { ...work.row, phase: "write the fix", tone: "working", since: Date.now(), aliveAt: Date.now() } } : work)));
    },
    async cancel(_server, run) {
      await wait();
      all.update((works) => works.map((work) => (work.row.runId === run ? { workflow: work.workflow, row: { ...work.row, phase: "Cancelled", tone: "quiet", ended: true, question: null, since: Date.now() } } : work)));
    },
    async files() {
      const reconnected = untracked(connection) === "online";
      await wait();
      if (reconnected) await Storage.setItem("fixture.workflow.refreshed", "yes");
      return { directory: "C:/Users/you/.vanish/workflows", files: sample().state === "empty" ? [] : [...untracked(folder)], problems: [] };
    },
    async saveFile(_server, name, source, ifSource) {
      await wait();
      const current = untracked(folder).find((file) => file.name === name)?.source ?? null;
      if (current !== source && current !== ifSource) return { changed: false, problems: [{ message: "The file changed on disk. Review the current version before saving again." }] };
      const at = source.split("\n").findIndex((line) => line.startsWith("step:"));
      if (at >= 0) return { changed: false, problems: [{ message: "unknown field `step`, expected `steps`", line: at + 1 }] };
      await Storage.setItem("fixture.workflow.saved", source);
      writeFiles((files) => [...files.filter((file) => file.name !== name), { name, source, workflows: [name.replace(/\.ya?ml$/, "")], problems: [] }].sort((a, b) => a.name.localeCompare(b.name)));
      return { changed: true, problems: [] };
    },
    async deleteFile(_server, name) {
      await wait();
      writeFiles((files) => files.filter((file) => file.name !== name));
      return { changed: true, problems: [] };
    },
  };
}
