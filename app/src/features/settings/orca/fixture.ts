// An invented Orca, for tests and pictures and until the server's import is wired in. No folder of
// anybody is read.
import { signal, untracked } from "nsh";
import type { Provider } from "../../../shell/api";
import type { OrcaChat, OrcaChoices, OrcaData, OrcaOutcome, OrcaProject, OrcaReport, OrcaScan } from "./data";

/** "again": most was moved before, and the project orchard was removed in Vanish since. */
export type OrcaScenario = "content" | "programs" | "absent" | "failed" | "looking" | "large" | "again";

const STEP = 60;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

const reasons = ["The folder it ran in is gone.", "It was held in the Antigravity app, which other programs cannot continue."];

const project = (name: string, rest: Partial<OrcaProject> = {}): OrcaProject => ({ key: `project:${name}`, name, path: `C:\\work\\${name}`, git: true, hidden: false, fromChats: false, missing: false, worktrees: [], ...rest });

function small(now: number): OrcaScan {
  const at = (hours: number) => new Date(now - hours * 3_600_000).toISOString();
  const chat = (id: number, provider: Provider, of: string | undefined, title: string, hours: number, rest: Partial<OrcaChat> = {}): OrcaChat => ({ key: `${provider}:chat-${id}`, provider, title, ...(of ? { project: `project:${of}` } : {}), updatedAt: at(hours), ...rest });
  return {
    from: "orca",
    accounts: [
      { key: "claude:default", provider: "claude", label: "Default", needsSignIn: false, inOrcaFolder: false, selected: true },
      { key: "claude:work", provider: "claude", label: "ada@harbor.example", organization: "Harbor", needsSignIn: false, inOrcaFolder: true, selected: false },
      { key: "claude:studio", provider: "claude", label: "studio@lantern.example", needsSignIn: false, inOrcaFolder: true, selected: false },
      { key: "codex:default", provider: "codex", label: "ada@lantern.example", needsSignIn: false, inOrcaFolder: false, selected: true },
      { key: "antigravity:second", provider: "antigravity", label: "ada.second@lantern.example", needsSignIn: true, inOrcaFolder: false, selected: false },
    ],
    servers: [
      { key: "server:build", label: "build", configHost: "build", host: "build.harbor.example", port: 2222, user: "ada" },
      { key: "server:gpu", label: "gpu-box", host: "gpu.lantern.example", port: 22, user: "ada" },
    ],
    projects: [
      project("lantern", { worktrees: ["lantern-search", "lantern-fix-login"] }),
      project("orchard"),
      project("harbor-api"),
      project("notes", { git: false }),
      project("old-site", { hidden: true }),
      project("scratch", { fromChats: true, git: false }),
      project("lighthouse", { missing: true }),
    ],
    chats: [
      chat(1, "claude", "lantern", "Refactor the event queue", 1, { open: true }),
      chat(2, "codex", "lantern", "Why is the search index rebuilt twice?", 5),
      chat(3, "claude", "lantern", "Login page keeps the old session", 26),
      chat(4, "antigravity", "lantern", "Sketch a new start screen", 3, { open: true }),
      chat(5, "antigravity", "lantern", "Compare three icon sets", 80, { historyOnly: 1 }),
      chat(6, "codex", "orchard", "Migrate the build to the new runner", 9),
      chat(7, "claude", "orchard", "Flaky test in the importer", 50),
      chat(8, "codex", "orchard", "Write release notes for 2.4", 170),
      chat(9, "claude", "harbor-api", "Rate limits for the public endpoints", 30),
      chat(10, "claude", "harbor-api", "Explain the retry logic", 400),
      chat(11, "claude", "notes", "Sort my reading list", 700),
      chat(12, "codex", "old-site", "Move the blog to static pages", 2200),
      chat(13, "claude", "scratch", "Convert a table to JSON", 12),
      chat(14, "claude", "lighthouse", "Dashboard for the tide tables", 5000, { historyOnly: 0 }),
      chat(15, "antigravity", undefined, "What is a monad?", 900, { historyOnly: 1 }),
    ],
    reasons,
    leftOut: [
      { what: "3 chats of OpenCode", reason: "Vanish works with Claude Code, Codex and Antigravity." },
      { what: "2 chats on “build”", reason: "They live on that server. Connect it, and they stay there." },
    ],
    warnings: [],
  };
}

/** Without Orca: chats Claude Code and Codex keep themselves, one of them long ago. */
function programs(now: number): OrcaScan {
  const base = small(now);
  const own = base.chats.filter((chat) => chat.provider !== "antigravity" && chat.historyOnly === undefined);
  const old = { key: "claude:old", provider: "claude" as const, title: "Try another build tool", updatedAt: new Date(now - 90 * 86_400_000).toISOString() };
  return {
    ...base,
    from: "programs",
    accounts: [],
    servers: [],
    leftOut: [],
    projects: base.projects.filter((item) => own.some((chat) => chat.project === item.key)).map((item) => ({ ...item, hidden: false, fromChats: true, worktrees: [] })),
    chats: [
      ...own,
      { ...old, project: "project:lantern" },
      { key: "codex:home", provider: "codex", title: "What does this error mean?", updatedAt: new Date(now - 86_400_000).toISOString(), historyOnly: 0 },
    ],
    reasons: ["It ran in your home folder, not in a project."],
  };
}

/** As many as somebody has after two years. */
function large(now: number): OrcaScan {
  const providers: Provider[] = ["claude", "codex", "antigravity"];
  const verbs = ["Fix", "Explain", "Refactor", "Test", "Speed up", "Document"];
  const things = ["the importer", "the login page", "search", "the release script", "the settings store", "the event queue", "image uploads"];
  const base = small(now);
  return {
    ...base,
    projects: Array.from({ length: 300 }, (_, index) => project(`project-${String(index + 1).padStart(3, "0")}`, { hidden: index % 23 === 22, fromChats: index % 17 === 16 })),
    chats: Array.from({ length: 2000 }, (_, index) => ({
      key: `large:${index}`,
      provider: providers[index % 3]!,
      title: `${verbs[index % verbs.length]} ${things[index % things.length]} (${index + 1})`,
      project: `project:project-${String(((index * 7) % 300) + 1).padStart(3, "0")}`,
      updatedAt: new Date(now - index * 5_400_000).toISOString(),
      ...(index % 97 === 0 ? { open: true } : {}),
      ...(index % 41 === 40 ? { historyOnly: 1 } : {}),
    })),
  };
}

export function fixtureOrca(scenario: OrcaScenario = "content"): OrcaData {
  const phase = signal<ReturnType<OrcaData["phase"]>>(scenario === "looking" ? "looking" : "unknown");
  const scan = signal<OrcaScan | null>(null);
  const progress = signal<{ done: number; total: number } | null>(null);
  const report = signal<OrcaReport | null>(null);
  const present = new Set<string>();
  const removed = new Set<string>();
  if (scenario === "again") {
    const before = small(0);
    const gone = "project:orchard";
    for (const { key } of [...before.accounts, ...before.servers, ...before.projects]) if (key !== gone && key !== "project:lighthouse") present.add(key);
    for (const chat of before.chats) {
      if (chat.project === gone) removed.add(chat.key);
      else if (!chat.open && chat.historyOnly === undefined && chat.title !== "Rate limits for the public endpoints") present.add(chat.key);
    }
    removed.add(gone);
  }
  let failing = scenario === "failed";
  let stopped = false;

  /** Projects a taken chat needs: they are taken even when Orca hides them. */
  const neededBy = (found: OrcaScan, choices: OrcaChoices) =>
    new Set(
      found.chats
        .filter((chat) => {
          const choice = choices.items[chat.key];
          if (choice === "skip" || (chat.historyOnly !== undefined && !choice)) return false;
          return !chat.open || choice === "copy";
        })
        .map((chat) => chat.project),
    );

  const outcomeOf = (kind: string, key: string, choices: OrcaChoices, found: OrcaScan, needed: ReadonlySet<string | undefined>): OrcaOutcome => {
    if (present.has(key)) return { type: "alreadyThere" };
    const choice = choices.items[key];
    if (choice === "skip") return { type: "skipped", detail: "Not chosen." };
    if (removed.has(key) && !choice) return { type: "skipped", detail: "You removed it in Vanish." };
    if (kind === "project") {
      const item = found.projects.find((candidate) => candidate.key === key)!;
      if (item.missing) return { type: "skipped", detail: "Its folder no longer exists." };
      if (!choice && !needed.has(key) && (item.hidden || item.fromChats)) return { type: "skipped", detail: item.hidden ? "Hidden in Orca." : "None of its chats is taken." };
    }
    if (kind === "chat") {
      const item = found.chats.find((candidate) => candidate.key === key)!;
      if (item.historyOnly !== undefined && !choice) return { type: "skipped", detail: found.reasons[item.historyOnly]! };
      if (item.open && choice !== "copy") return { type: "skipped", detail: "Another program has it open. Close it there and import again, or take a copy." };
      if (!item.project || !present.has(item.project)) return { type: "skipped", detail: "Its project was not taken." };
      if (item.title === "Explain the retry logic") return { type: "failed", detail: "Its transcript: the file ends in the middle of a line." };
    }
    present.add(key);
    removed.delete(key);
    return { type: "added" };
  };

  return {
    phase,
    message: () => (phase() === "failed" ? "Orca's list of projects could not be read. It may be updating itself." : null),
    scan,
    progress,
    report,
    look: async () => {
      if (scenario === "looking") return;
      phase.set("looking");
      report.set(null);
      await wait(4 * STEP);
      if (scenario === "absent") return phase.set("absent");
      if (failing) {
        failing = false;
        return phase.set("failed");
      }
      const found = (scenario === "large" ? large : scenario === "programs" ? programs : small)(Date.now());
      scan.set({ ...found, present: [...present], removed: [...removed] });
      phase.set("found");
    },
    move: async (choices) => {
      const found = untracked(scan);
      if (!found) return;
      stopped = false;
      const needed = neededBy(found, choices);
      const all = [
        ...found.accounts.map((item) => ({ kind: "account" as const, key: item.key })),
        ...found.servers.map((item) => ({ kind: "server" as const, key: item.key })),
        ...found.projects.map((item) => ({ kind: "project" as const, key: item.key })),
        ...found.chats.map((item) => ({ kind: "chat" as const, key: item.key })),
      ];
      const items: { kind: "account" | "server" | "project" | "chat"; key: string; outcome: OrcaOutcome }[] = [];
      const batch = Math.max(4, Math.ceil(all.length / 12));
      for (let at = 0; at < all.length; at += batch) {
        progress.set({ done: at, total: all.length });
        await wait(STEP);
        if (stopped) break;
        for (const item of all.slice(at, at + batch)) items.push({ ...item, outcome: outcomeOf(item.kind, item.key, choices, found, needed) });
      }
      report.set({ items });
      progress.set(null);
    },
    stop: () => {
      stopped = true;
    },
  };
}
