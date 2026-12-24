// What the user hid or folded in the thread panel, and the script they ran last in each project.
import { signal, Storage, untracked } from "nsh";

export const parts = [
  { id: "server", label: "Server" },
  { id: "editor", label: "Open in editor" },
  { id: "scripts", label: "Project scripts" },
  { id: "git", label: "Branch and changes" },
  { id: "servers", label: "Servers" },
  { id: "automations", label: "Automations" },
  { id: "lineage", label: "Lineage" },
  { id: "sideChats", label: "Side chats" },
  { id: "usage", label: "Usage limits" },
  { id: "context", label: "Context window" },
] as const;
export type Part = (typeof parts)[number]["id"];

interface View {
  hidden: string[];
  /** Usage groups the user opened or closed against their default. */
  toggled: string[];
  /** Script ids by project. */
  ran: Record<string, string>;
}

const KEY = "vanish.thread-panel";
const initial: View = { hidden: [], toggled: [], ran: {} };
const view = signal<View>(initial);
const strings = (value: unknown) => (Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : []);

void Storage.getItem(KEY)
  .then((text) => {
    const stored: unknown = text ? JSON.parse(text) : null;
    if (typeof stored !== "object" || stored === null || untracked(view) !== initial) return;
    const { hidden, toggled, ran } = stored as Record<string, unknown>;
    const scripts = typeof ran === "object" && ran !== null ? Object.entries(ran).filter((entry): entry is [string, string] => typeof entry[1] === "string") : [];
    view.set({ hidden: strings(hidden), toggled: strings(toggled), ran: Object.fromEntries(scripts) });
  })
  .catch((error) => console.warn("the thread panel's view could not be read", error));

function save(patch: Partial<View>) {
  view.update((all) => ({ ...all, ...patch }));
  void Storage.setItem(KEY, JSON.stringify(untracked(view))).catch((error) => console.warn("the thread panel's view could not be saved", error));
}

const toggle = (list: readonly string[], item: string) => (list.includes(item) ? list.filter((other) => other !== item) : [...list, item]);

export const shows = (part: Part) => !view().hidden.includes(part);
export const togglePart = (part: Part) => save({ hidden: toggle(untracked(view).hidden, part) });
export const isToggled = (group: string) => view().toggled.includes(group);
export const toggleLimits = (group: string) => save({ toggled: toggle(untracked(view).toggled, group) });
const projectKey = (server: string, project: string | null) => `${server}/${project}`;
export const lastRun = (server: string, project: string | null) => view().ran[projectKey(server, project)];
export const setLastRun = (server: string, project: string | null, script: string) => save({ ran: { ...untracked(view).ran, [projectKey(server, project)]: script } });
