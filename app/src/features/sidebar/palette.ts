// What the command palette shows of threads and projects, and how it finds its other lines.
import { effect, untracked, type Accessor } from "nsh";
import { chatKey, navigate } from "../../shell/api";
import type { PaletteItem } from "../../ui";
import { openHit, openThread } from "./actions";
import { ago } from "./clock";
import { serversOf, sidebarData, type SearchHit } from "./data";
import { findEntry, threadIn } from "./menus";
import { markOf } from "./project-badge";
import { query as listQuery } from "./search";

const RECENT = 12;
const THREADS = 20;
const IN_MESSAGES = 10;
/** Next to threads that match, other groups show only their best few. */
const BESIDE_THREADS = 3;

// The threads on show, by their lines.
let hits: readonly SearchHit[] = [];
const idOf = (hit: SearchHit) => `thread:${chatKey(hit)}`;

const threadItem = (group: string) => (hit: SearchHit): PaletteItem => ({
  id: idOf(hit),
  label: hit.title,
  detail: [hit.projectTitle, hit.pullRequest == null ? null : `#${hit.pullRequest}`, hit.time == null ? null : ago(hit.time, Date.now())].filter(Boolean).join(" · "),
  icon: "message-square",
  group,
  excerpt: hit.excerpt.length > 0 ? hit.excerpt : undefined,
});

export const recentThreads = () => (hits = sidebarData().recent(RECENT)).map(threadItem("Recent threads"));

/** The projects a query finds. Choosing one opens its latest thread, or with `draft` a new one in it. */
export const foundProjects = (query: string, group: string, kind: "project" | "draft" = "project"): PaletteItem[] =>
  sidebarData().searchProjects(query).flatMap((key) => {
    const entry = findEntry(key);
    if (!entry) return [];
    const servers = serversOf(entry);
    const folders = servers.length > 1 ? [] : entry.members.map((member) => member.path);
    return [{ id: `${kind}:${key}`, label: entry.title, detail: [...servers, ...folders].join(" · "), mark: markOf(entry), group }];
  });

/** The lines a query finds, best first. */
export const foundItems = (query: string, items: readonly PaletteItem[]): PaletteItem[] =>
  sidebarData()
    .rank(query, items.map((item) => ({ name: item.label, words: [...(item.keywords ?? []), ...(item.detail ? [item.detail] : [])] })))
    .map((at) => items[at]!);

/** Everything a query finds: what one can do, threads, projects, settings, then threads by their messages. */
export function foundAnywhere(query: string, actions: readonly PaletteItem[], settings: readonly PaletteItem[]): PaletteItem[] {
  hits = sidebarData().search(query);
  const threads = hits.filter((hit) => hit.excerpt.length === 0).slice(0, THREADS);
  const messages = hits.filter((hit) => hit.excerpt.length > 0).slice(0, IN_MESSAGES);
  const some = (items: PaletteItem[]) => (threads.length > 0 ? items.slice(0, BESIDE_THREADS) : items);
  return [
    ...some(foundItems(query, actions)),
    ...threads.map(threadItem("Threads")),
    ...some(foundProjects(query, "Projects")),
    ...some([...settings]),
    ...messages.map(threadItem("In messages")),
  ];
}

/** Has the messages searched for what is typed in the palette, null while it is closed. Tells
 *  whether that still runs. */
export function searchMessages(query: Accessor<string | null>): Accessor<boolean> {
  effect(() => {
    const words = query();
    // The list beside it may show a search of its own: that comes back.
    untracked(() => sidebarData().lookUp(words ?? listQuery()));
  });
  return () => sidebarData().messages() === "searching";
}

/** Opens a line made here. */
export function openFound(id: string) {
  const colon = id.indexOf(":");
  const key = id.slice(colon + 1);
  const kind = id.slice(0, colon);
  if (kind === "thread") {
    const hit = hits.find((hit) => idOf(hit) === id);
    return hit && openHit(hit);
  }
  const latest = kind === "project" ? sidebarData().latest(key) : null;
  if (latest) return openThread(latest);
  const entry = findEntry(key);
  if (entry) threadIn(entry);
}
