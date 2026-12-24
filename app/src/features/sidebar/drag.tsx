// Dragging a thread or a group: to another place, another section, or into a group; and a
// project to another place. Rust says what a drop there means; a row draws the line where it
// would land.
import { computed, signal, Text, untracked, View } from "nsh";
import { attempt, findThread, setting, type ChatRef } from "../../shell/api";
import { provideDraggedChats } from "../../shell/composer";
import { cx } from "../../ui";
import { act, carryOut } from "./actions";
import { rowKey, sidebarData, type DropTarget } from "./data";
import { rowsWillMove } from "./motion";
import { askMove } from "./move-dialog";
import { isSelected, selectedChats, setView } from "./state";

interface Hover {
  dragged: string;
  over: string;
  lower: boolean;
  /** The key the line is drawn before; null at the end of the section. */
  before: string | null;
  verb: DropTarget["verb"];
}

const hover = signal<Hover | null>(null);
/** The folder a dragged thread would move to. */
const into = signal<string | null>(null);
export const takes = (key: string) => into() === key;

// The dragged thread or group, a moment longer than it is over a row: between two rows it is over none.
const carried = signal<string | null>(null);
const GAP = 250;
let leaving: number | null = null;

function carry(key: string | null, wait = 0) {
  if (leaving !== null) clearTimeout(leaving);
  leaving = wait > 0 ? setTimeout(() => carried.set(key), wait) : null;
  if (wait === 0) carried.set(key);
}

// The button of a row held down and drawn over others does it to all of them.
type SweepVerb = "settle" | "unsettle" | "wake";
interface Sweep {
  verb: SweepVerb;
  from: string;
}
const sweep = signal<(Sweep & { to: string }) | null>(null);
const isSweep = (value: unknown): value is Sweep => typeof value === "object" && value !== null && "verb" in value;

/** The threads between the two rows that are in the same part of the list. */
const swept = computed(() => {
  const at = sweep();
  if (!at) return new Set<string>();
  return untracked(() => {
    const { keys, row } = sidebarData();
    const all = keys();
    const ends = [all.indexOf(at.from), all.indexOf(at.to)].sort((a, b) => a - b);
    const section = row(at.from).thread?.section;
    return new Set(ends[0]! < 0 ? [] : all.slice(ends[0], ends[1]! + 1).filter((key) => row(key).thread?.section === section));
  });
});
/** What letting go now does to a row. */
export const sweptBy = (key: string) => (swept().has(key) ? sweep()!.verb : null);

let ending: number | null = null;
function sweepTo(value: Sweep, to: string) {
  if (ending !== null) clearTimeout(ending);
  ending = null;
  const now = untracked(sweep);
  if (now?.to !== to || now.from !== value.from) sweep.set({ ...value, to });
}

function endSweep() {
  const at = untracked(sweep);
  const chats = untracked(() => [...swept()].flatMap((key) => sidebarData().row(key).thread ?? [])).map(({ server, thread }) => ({ server, thread }));
  sweep.set(null);
  if (at) void act(chats, { verb: at.verb });
}

/** The drag props of a button that can be drawn over other rows. */
export const sweepDrag = (key: () => string, verb: SweepVerb) => ({
  get dragValue() {
    return { verb, from: key() };
  },
  dragPreview: <View class="size-0" />,
});

/** Something is held over the list. */
export const dragging = () => hover() !== null || into() !== null || sweep() !== null;

/** Where the line is drawn on a row, if on this one. */
function edge(key: string): "before" | "after" | null {
  const at = hover();
  if (!at) return null;
  if (at.before !== null) return at.before === key ? "before" : null;
  return at.over === key ? "after" : null;
}

export function DropLine(props: { id: string }) {
  return (
    <If when={edge(props.id)}>
      {(side) => <View class={side() === "before" ? "absolute -top-0.5 left-1 right-1 h-0.5 rounded-full bg-primary" : "absolute -bottom-0.5 left-1 right-1 h-0.5 rounded-full bg-primary"} />}
    </If>
  );
}

interface Way {
  /** Where a drop would land; null where it means nothing. */
  land(dragged: string, over: string, lower: boolean): { before: string | null; verb: DropTarget["verb"] } | null;
  drop(at: Hover): void;
}

const isKey = (value: unknown): value is string => typeof value === "string";
const isFolder = (key: string) => untracked(() => sidebarData().row(key)).kind === "folder";

// Threads can be dropped on a message too: one, a group, or all selected ones when the drag begins at one of them.
provideDraggedChats((dragged) =>
  untracked(() => {
    if (!isKey(dragged)) return [];
    const { thread, group } = sidebarData().row(dragged);
    if (thread && !isSelected(dragged)) return [{ chat: { server: thread.server, thread: thread.thread }, title: thread.title }];
    const chats = group?.members ?? (thread ? selectedChats() : []);
    return chats.map((chat) => ({ chat, title: sidebarData().row(rowKey(chat)).thread?.title ?? findThread(chat)?.title ?? "Thread" }));
  }),
);

function drag(key: () => string, folder: boolean, way: Way) {
  return {
    get dragValue() {
      return key();
    },
    canDrop: (value: unknown) => (isSweep(value) ? !folder : isKey(value) && value !== key() && isFolder(value) === folder),
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (isSweep(event.value)) return sweepTo(event.value, key());
      if (!isKey(event.value)) return;
      const lower = event.y > event.height / 2;
      const now = untracked(hover);
      // The pointer moves far more often than the place it means.
      if (now?.over === key() && now.lower === lower && now.dragged === event.value) return;
      const place = way.land(event.value, key(), lower);
      hover.set(place && { dragged: event.value, over: key(), lower, ...place });
    },
    onDragLeave: () => {
      if (untracked(hover)?.over === key()) hover.set(null);
      if (!folder) carry(null, GAP);
      // Outside the list letting go does nothing.
      if (untracked(sweep)?.to === key()) ending = setTimeout(() => sweep.set(null), GAP);
    },
    onDrop: () => {
      if (untracked(sweep)) return endSweep();
      const at = untracked(hover);
      hover.set(null);
      if (at) way.drop(at);
    },
  };
}

const threads: Way = {
  land(dragged, over, lower) {
    carry(dragged);
    const target = sidebarData().dropTarget(dragged, over, lower);
    return target && { before: target.before ?? null, verb: target.verb };
  },
  drop: (at) => {
    carry(null);
    const row = untracked(() => sidebarData().row(at.dragged));
    const chats = row.group?.members ?? (row.thread ? [{ server: row.thread.server, thread: row.thread.thread }] : []);
    void carryOut(chats, at.verb === "none" ? null : at.verb, (step) => sidebarData().drop(at.dragged, at.over, at.lower, step), at.verb === "none" ? "Failed to reorder threads" : undefined);
  },
};

const projects: Way = {
  land: (dragged, over, lower) => (sidebarData().dropProject(dragged, over, lower) ? { before: lower ? null : over, verb: "none" } : null),
  drop: (at) => {
    const order = sidebarData().dropProject(at.dragged, at.over, at.lower);
    if (order) setView({ manualOrder: order });
  },
};

/** The drag props of a thread or a group. */
export const rowDrag = (key: () => string) => drag(key, false, threads);

const places = [
  { key: "label:pinned", section: "pinned", label: "Pinned" },
  { key: "label:active", section: "active", label: "Active" },
] as const;

function Place(props: { id: string; label: string }) {
  const { dragValue: _, ...takes } = drag(() => props.id, false, threads);
  return (
    <View
      class={cx("min-h-9 flex-row items-center rounded-md border border-dashed px-2.5", hover()?.over === props.id ? "border-primary bg-sidebar-active" : "border-sidebar-border bg-sidebar")}
      accessible
      accessibilityLabel={`Move to ${props.label}`}
      {...takes}
    >
      <Text class="text-xs font-medium text-sidebar-foreground">{props.label}</Text>
    </View>
  );
}

/** Where a dragged thread goes into a part of the list that has no rows yet. */
export function EmptyPlaces() {
  const shown = computed(() => {
    const dragged = carried();
    if (dragged === null) return [];
    return untracked(() => {
      const data = sidebarData();
      const taken = new Set(data.keys().map((key) => {
        const row = data.row(key);
        return row.thread?.section ?? row.group?.section;
      }));
      return places.filter((place) => !taken.has(place.section) && data.dropTarget(dragged, place.key, true));
    });
  });
  return (
    <If when={shown().length > 0}>
      <View class="absolute left-2 right-2 top-0 z-10 gap-1">
        <Each of={shown()} key={(place) => place.key}>{(place) => <Place id={place().key} label={place().label} />}</Each>
      </View>
    </If>
  );
}

/** The thread of a dragged row, if the project of `folder` can take it. */
function movable(dragged: unknown, folder: string): ChatRef | null {
  if (!isKey(dragged)) return null;
  return untracked(() => {
    const thread = sidebarData().row(dragged).thread;
    const project = sidebarData().row(folder).folder?.project;
    if (!thread || !project || thread.project === project) return null;
    const chat = { server: thread.server, thread: thread.thread };
    const known = sidebarData().project(project)?.members.some((member) => member.server === chat.server);
    const menu = known ? sidebarData().menu([chat]) : null;
    return menu?.canMove && menu.running === 0 ? chat : null;
  });
}

/** The drag props of a project. Its place changes only in the manual order; a thread dropped on it
 *  moves there, after a question. */
export function folderDrag(key: () => string) {
  const sorted = drag(key, true, projects);
  const isManual = () => untracked(() => setting("sidebarProjectSortOrder")) === "manual";
  return {
    get dragValue() {
      return isManual() ? key() : undefined;
    },
    canDrop: (value: unknown) => (isManual() && sorted.canDrop(value)) || movable(value, key()) !== null,
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (isKey(event.value) && !isFolder(event.value)) into.set(key());
      else sorted.onDragOver(event);
    },
    onDragLeave: () => {
      if (untracked(into) === key()) into.set(null);
      sorted.onDragLeave();
    },
    onDrop: (event: { value: unknown }) => {
      if (untracked(into) !== key()) return sorted.onDrop();
      into.set(null);
      const chat = movable(event.value, key());
      if (chat) askMove(chat, untracked(() => sidebarData().row(key()).folder?.project ?? null));
    },
  };
}
