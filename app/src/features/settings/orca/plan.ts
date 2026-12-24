// What would be taken with the choices made so far: the same rules as vanish-orca's `apply`.
import type { OrcaChat, OrcaChoices, OrcaOutcome, OrcaProject, OrcaReport, OrcaScan } from "./data";

/** Items the owner switched, by key; the others follow the rules below. */
export type Switched = ReadonlyMap<string, boolean>;

export interface Plan {
  taken: ReadonlySet<string>;
  /** Chats taken and chats that could be, by project. */
  counts: ReadonlyMap<string, { taken: number; possible: number }>;
  totals: { accounts: number; servers: number; projects: number; chats: number; copies: number };
}

export const chatsByProject = (scan: OrcaScan) => {
  const groups = new Map<string, OrcaChat[]>();
  for (const chat of scan.chats) {
    const key = chat.project ?? "";
    const group = groups.get(key);
    if (group) group.push(chat);
    else groups.set(key, [chat]);
  }
  for (const group of groups.values()) group.sort((a, b) => (a.updatedAt < b.updatedAt ? 1 : -1));
  return groups;
};

/** Why a chat cannot be taken at all, or null. */
export function obstacle(chat: OrcaChat, project: OrcaProject | undefined): string | null {
  if (!project) return "Its folder is not known.";
  if (project.missing) return "Its folder no longer exists.";
  if (chat.open && chat.provider === "antigravity" && chat.historyOnly === undefined) return "Open in Orca now, and Antigravity cannot copy a chat. Close it there and look again.";
  return null;
}

export function planOf(scan: OrcaScan, switched: Switched): Plan {
  const projects = new Map(scan.projects.map((project) => [project.key, project]));
  const taken = new Set<string>();
  const counts = new Map<string, { taken: number; possible: number }>();
  let copies = 0;
  let chats = 0;
  for (const chat of scan.chats) {
    const project = chat.project === undefined ? undefined : projects.get(chat.project);
    if (obstacle(chat, project) || !project) continue;
    let count = counts.get(project.key);
    if (!count) counts.set(project.key, (count = { taken: 0, possible: 0 }));
    count.possible += 1;
    if (switched.get(project.key) === false || !(switched.get(chat.key) ?? (!chat.open && chat.historyOnly === undefined))) continue;
    taken.add(chat.key);
    count.taken += 1;
    chats += 1;
    if (chat.open) copies += 1;
  }
  let projectCount = 0;
  for (const project of scan.projects) {
    if (project.missing) continue;
    const needed = (counts.get(project.key)?.taken ?? 0) > 0;
    if (!(switched.get(project.key) ?? (needed || (!project.fromChats && !project.hidden)))) continue;
    taken.add(project.key);
    projectCount += 1;
  }
  const chosen = (items: readonly { key: string }[]) => {
    let count = 0;
    for (const item of items) {
      if (switched.get(item.key) === false) continue;
      taken.add(item.key);
      count += 1;
    }
    return count;
  };
  return { taken, counts, totals: { accounts: chosen(scan.accounts), servers: chosen(scan.servers), projects: projectCount, chats, copies } };
}

export function choicesOf(scan: OrcaScan, switched: Switched, plan: Plan): OrcaChoices {
  const items: Record<string, "take" | "copy" | "skip"> = {};
  const open = new Set(scan.chats.filter((chat) => chat.open && chat.historyOnly === undefined).map((chat) => chat.key));
  for (const [key, on] of switched) items[key] = on ? (open.has(key) ? "copy" : "take") : "skip";
  // A project that was switched off takes its chats with it.
  for (const chat of scan.chats) if (chat.project !== undefined && switched.get(chat.project) === false && !plan.taken.has(chat.key)) items[chat.key] = "skip";
  return { items, hiddenProjects: false, historyOnly: false, copyOpenChats: false };
}

const plural = (count: number, one: string, many = `${one}s`) => `${count.toLocaleString()} ${count === 1 ? one : many}`;

export const totalsText = (totals: { accounts: number; servers: number; projects: number; chats: number }) => {
  const parts = [
    totals.projects > 0 && plural(totals.projects, "project"),
    totals.chats > 0 && plural(totals.chats, "chat"),
    totals.accounts > 0 && plural(totals.accounts, "account"),
    totals.servers > 0 && plural(totals.servers, "server"),
  ].filter((part) => part !== false);
  return parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}` : (parts[0] ?? "Nothing");
};

export function reportTotals(report: OrcaReport) {
  const added = { accounts: 0, servers: 0, projects: 0, chats: 0 };
  const names = { account: "accounts", server: "servers", project: "projects", chat: "chats" } as const;
  const counts = { added: 0, refreshed: 0, alreadyThere: 0, skipped: 0, failed: 0 };
  for (const item of report.items) {
    counts[item.outcome.type] += 1;
    if (item.outcome.type === "added") added[names[item.kind]] += 1;
  }
  return { added, counts };
}

export function outcomeText(outcome: OrcaOutcome): string {
  switch (outcome.type) {
    case "added":
      return "Added";
    case "refreshed":
      return "Brought up to date";
    case "alreadyThere":
      return "Already in Vanish";
    case "skipped":
      return outcome.detail;
    case "failed":
      return outcome.detail;
  }
}
