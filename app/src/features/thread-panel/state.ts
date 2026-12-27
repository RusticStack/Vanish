// What the user hid, moved or folded in the thread panel, and the script they ran last in each project.
import { computed, signal, Storage, untracked } from "nsh";

export const parts = [
  { id: "server", label: "Server" },
  { id: "editor", label: "Open in editor" },
  { id: "scripts", label: "Project scripts" },
  { id: "git", label: "Branch and changes" },
  { id: "servers", label: "Servers" },
  { id: "automations", label: "Automations" },
  { id: "lineage", label: "Lineage" },
  { id: "sideChats", label: "Side chats" },
  { id: "tasks", label: "Agent tasks", off: true },
  { id: "usage", label: "Usage limits", off: true },
  { id: "spent", label: "Tokens and cost", off: true },
  { id: "context", label: "Context window", off: true },
  { id: "machineLoad", label: "Machine load", off: true },
] as const;
type Part = (typeof parts)[number]["id"];

/** What can be moved in the card. Neighbors of one `group` have no line between them. */
export const blocks = [
  { id: "server", label: "Server", group: "place" },
  { id: "workspace", label: "Checkout or worktree", group: "place" },
  { id: "editor", label: "Open in editor", group: "place" },
  { id: "scripts", label: "Project scripts", group: "place" },
  { id: "git", label: "Branch and changes", group: "git" },
  { id: "servers", label: "Servers", group: "servers" },
  { id: "automations", label: "Automations", group: "automations" },
  { id: "family", label: "Lineage and side chats", group: "family" },
  { id: "tasks", label: "Agent tasks", group: "tasks" },
  { id: "usage", label: "Usage limits", group: "use" },
  { id: "spent", label: "Tokens and cost", group: "use" },
  { id: "context", label: "Context window", group: "use" },
  { id: "machineLoad", label: "Machine load", group: "use" },
] as const;
export type BlockId = (typeof blocks)[number]["id"];
const ids = blocks.map((block) => block.id);
const isBlock = (id: string): id is BlockId => (ids as readonly string[]).includes(id);

interface View {
  /** Parts shown or hidden against their default. */
  switched: string[];
  /** Groups of usage the user opened or closed against their default. */
  toggled: string[];
  /** Script ids by project. */
  ran: Record<string, string>;
  /** The blocks as the user moved them; empty while they stand as they came. */
  order: string[];
}

const KEY = "vanish.thread-panel";
const initial: View = { switched: [], toggled: [], ran: {}, order: [] };
const view = signal<View>(initial);
const strings = (value: unknown) => (Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : []);

void Storage.getItem(KEY)
  .then((text) => {
    const stored: unknown = text ? JSON.parse(text) : null;
    if (typeof stored !== "object" || stored === null || untracked(view) !== initial) return;
    const { switched, toggled, ran, order } = stored as Record<string, unknown>;
    const scripts = typeof ran === "object" && ran !== null ? Object.entries(ran).filter((entry): entry is [string, string] => typeof entry[1] === "string") : [];
    view.set({ switched: strings(switched), toggled: strings(toggled), ran: Object.fromEntries(scripts), order: strings(order) });
  })
  .catch((error) => console.warn("the thread panel's view could not be read", error));

function save(patch: Partial<View>) {
  view.update((all) => ({ ...all, ...patch }));
  void Storage.setItem(KEY, JSON.stringify(untracked(view))).catch((error) => console.warn("the thread panel's view could not be saved", error));
}

const toggle = (list: readonly string[], item: string) => (list.includes(item) ? list.filter((other) => other !== item) : [...list, item]);

const off = new Set<Part>(parts.filter((part) => "off" in part).map((part) => part.id));
export const shows = (part: Part) => view().switched.includes(part) === off.has(part);
export const togglePart = (part: Part) => save({ switched: toggle(untracked(view).switched, part) });

export const blockOrder = computed(() => {
  const order = [...new Set(view().order.filter(isBlock))];
  // One the saved order does not know, because it is newer, stands behind the one it came after.
  ids.forEach((id, at) => {
    if (!order.includes(id)) order.splice(at === 0 ? 0 : order.indexOf(ids[at - 1]!) + 1, 0, id);
  });
  return order;
});

/** Puts a block where `target` is: behind it on the way down, before it on the way up. */
export function moveBlock(id: BlockId, target: BlockId) {
  const order = untracked(blockOrder);
  const to = order.indexOf(target);
  const next = order.filter((other) => other !== id);
  next.splice(to, 0, id);
  save({ order: next.join() === ids.join() ? [] : next });
}

export const isDefault = () => view().switched.length === 0 && view().order.length === 0;
export const resetPanel = () => save({ switched: [], order: [] });

export const isToggled = (group: string) => view().toggled.includes(group);
export const toggleLimits = (group: string) => save({ toggled: toggle(untracked(view).toggled, group) });
const projectKey = (server: string, project: string | null) => `${server}/${project}`;
export const lastRun = (server: string, project: string | null) => view().ran[projectKey(server, project)];
export const setLastRun = (server: string, project: string | null, script: string) => save({ ran: { ...untracked(view).ran, [projectKey(server, project)]: script } });
