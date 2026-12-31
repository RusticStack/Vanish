// What would be taken with the choices made so far: the same rules as vanish-orca's `apply`.
import type { OrcaChat, OrcaChoices, OrcaOutcome, OrcaProject, OrcaReport, OrcaScan } from "./data";

/** Items the owner switched, by key; the others follow the rules below. */
export type Switched = ReadonlyMap<string, boolean>;

interface Plan {
  /** What would be added. */
  taken: ReadonlySet<string>;
  present: ReadonlySet<string>;
  removed: ReadonlySet<string>;
  /** Chats of a project: those that would be added, those that could be, and those in Vanish already. */
  counts: ReadonlyMap<string, { taken: number; possible: number; present: number }>;
  totals: { accounts: number; servers: number; projects: number; chats: number };
}

/** Of the programs' own chats, these are ticked at first: nobody wants every old one. */
const RECENT = 30 * 86_400_000;

/** Chats another program has open, which can only be taken as copies. */
export const openChatsOf = (scan: OrcaScan) => {
  const present = new Set(scan.present);
  return scan.chats.filter((chat) => chat.open && chat.historyOnly === undefined && !present.has(chat.key));
};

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

/** Why a chat of this project cannot be taken at all, or null. The scan may know better why it has none. */
export function obstacle(project: OrcaProject | undefined, reason: string | null = null): string | null {
  if (!project) return reason ?? "Its folder is not known.";
  return project.missing ? "Its folder no longer exists." : null;
}

export function recoverable(scan: OrcaScan, chat: OrcaChat, project: OrcaProject | undefined): boolean {
  return scan.from === "orca" && !!scan.recoverHistory && chat.historyOnly !== undefined && (!project || project.missing);
}

export function planOf(scan: OrcaScan, switched: Switched): Plan {
  const present = new Set(scan.present);
  const removed = new Set(scan.removed);
  const projects = new Map(scan.projects.map((project) => [project.key, project]));
  const taken = new Set<string>();
  const since = scan.from === "programs" ? new Date(Date.now() - RECENT).toISOString() : "";
  const counts: Map<string, { taken: number; possible: number; present: number }> = new Map();
  let chats = 0;
  for (const chat of scan.chats) {
    const project = chat.project === undefined ? undefined : projects.get(chat.project);
    const history = recoverable(scan, chat, project);
    if (!history && (!project || obstacle(project))) continue;
    const group = project?.key ?? "";
    let count = counts.get(group);
    if (!count) counts.set(group, (count = { taken: 0, possible: 0, present: 0 }));
    if (present.has(chat.key)) {
      count.present += 1;
      continue;
    }
    count.possible += 1;
    const asked = switched.get(group);
    if (!history && (asked === false || (removed.has(group) && !asked))) continue;
    // Asking for a project asks for all its chats, also those that are removed or old.
    const usual = !chat.open && chat.historyOnly === undefined && (asked === true || (!removed.has(chat.key) && chat.updatedAt >= since));
    if (!(switched.get(chat.key) ?? usual)) continue;
    taken.add(chat.key);
    count.taken += 1;
    chats += 1;
  }
  const choose = <T extends { key: string }>(items: readonly T[], usual: (item: T) => boolean) => {
    let count = 0;
    for (const item of items) {
      if (present.has(item.key) || !(switched.get(item.key) ?? (!removed.has(item.key) && usual(item)))) continue;
      taken.add(item.key);
      count += 1;
    }
    return count;
  };
  const needed = (project: OrcaProject) => (counts.get(project.key)?.taken ?? 0) > 0 || (!project.fromChats && !project.hidden);
  const totals = {
    accounts: choose(scan.accounts, () => true),
    servers: choose(scan.servers, () => true),
    projects: choose(scan.projects.filter((project) => !project.missing), needed),
    chats,
  };
  return { taken, present, removed, counts, totals };
}

export function choicesOf(scan: OrcaScan, switched: Switched, plan: Plan): OrcaChoices {
  const items: Record<string, "take" | "copy" | "skip" | "history"> = {};
  const open = new Set(openChatsOf(scan).map((chat) => chat.key));
  const take = (key: string) => (open.has(key) ? "copy" : "take");
  for (const [key, on] of switched) items[key] = on ? take(key) : "skip";
  for (const project of scan.projects) {
    if (!plan.taken.has(project.key) && !plan.present.has(project.key) && !plan.removed.has(project.key)) items[project.key] = "skip";
  }
  for (const chat of scan.chats) {
    // A project that was switched off takes its chats with it.
    const off = chat.project !== undefined && switched.get(chat.project) === false;
    // The session may have closed, or its folder returned, between the review and the second scan.
    if (!plan.taken.has(chat.key) && (off || (!plan.present.has(chat.key) && !plan.removed.has(chat.key)))) items[chat.key] = "skip";
  }
  // What was removed comes back only when it is named.
  for (const key of plan.removed) if (plan.taken.has(key)) items[key] = take(key);
  for (const chat of scan.chats) {
    if (plan.taken.has(chat.key) && chat.historyOnly !== undefined && scan.recoverHistory) items[chat.key] = "history";
  }
  return { items };
}

const plural = (count: number, one: string) => `${count.toLocaleString()} ${count === 1 ? one : `${one}s`}`;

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
