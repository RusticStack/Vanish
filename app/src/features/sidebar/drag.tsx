// Dragging a thread or a group: to another place, another section, or into a group; and a
// project or a workspace to another place. Rust says what a drop there means; a row draws the line where it
// would land.
import { computed, signal, Text, untracked, View } from "nsh";
import { findThread, type ChatRef } from "../../shell/api";
import { provideDraggedChats } from "../../shell/composer";
import { cx } from "../../ui";
import { act, carryOut } from "./actions";
import { rowKey, sidebarData, type DropTarget, type Row } from "./data";
import { askMove } from "./move-dialog";
import { arrange, arrangeWorkspaces } from "./project-order";
import { isSelected, selectedChats } from "./state";

interface Hover {
  dragged: string;
  over: string;
  lower: boolean;
  /** The key the line is drawn before; null at the end of the section. */
  before: string | null;
  verb: DropTarget["verb"];
}

const hover = signal<Hover | null>(null);
/** The project or workspace a dragged thread would move to. */
const into = signal<string | null>(null);
/** The folder a thread goes back to when it leaves Pinned, Snoozed or Settled: the folder has its own order. */
const back = computed(() => {
  const before = hover()?.before;
  return before != null && hover()!.verb !== "none" && kindOf(before) === "folder" ? before : null;
});
export const takes = (key: string) => into() === key || back() === key;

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
  if (!at || back() !== null) return null;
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
/** What a row can change places with. */
type Kind = "folder" | "workspace" | "thread";
function kindOf(key: string): Kind {
  const { kind } = untracked(() => sidebarData().row(key));
  return kind === "folder" || kind === "workspace" ? kind : "thread";
}

// Threads can be dropped on a message too: one, a group, or all selected ones when the drag begins at one of them.
provideDraggedChats((dragged) =>
  untracked(() => {
    if (!isKey(dragged)) return [];
    const { thread, group, workspace } = sidebarData().row(dragged);
    if (thread && !isSelected(dragged)) return [{ chat: { server: thread.server, thread: thread.thread }, title: thread.title }];
    const chats = group?.members ?? workspace?.threads ?? (thread ? selectedChats() : []);
    return chats.map((chat) => ({ chat, title: sidebarData().row(rowKey(chat)).thread?.title ?? findThread(chat)?.title ?? "Thread" }));
  }),
);

function drag(key: () => string, kind: Kind, way: Way) {
  return {
    get dragValue() {
      return key();
    },
    canDrop: (value: unknown) => (isSweep(value) ? kind === "thread" : isKey(value) && value !== key() && kindOf(value) === kind),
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
      if (kind === "thread") carry(null, GAP);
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

/** The first row below all that a project or a workspace holds. */
function below(heading: string): string | null {
  const { keys, row } = sidebarData();
  const all = keys();
  const ends = ({ folder, shelf, workspace, depth }: Row) => folder != null || shelf != null || (workspace != null && depth <= row(heading).depth);
  return all.slice(all.indexOf(heading) + 1).find((key) => ends(row(key))) ?? null;
}

const projects: Way = {
  land: (dragged, over, lower) => (sidebarData().dropProject(dragged, over, lower) ? { before: lower ? below(over) : over, verb: "none" } : null),
  drop: (at) => {
    const order = sidebarData().dropProject(at.dragged, at.over, at.lower);
    if (order) arrange(order);
  },
};

const workspaces: Way = {
  land: (dragged, over, lower) => (sidebarData().dropWorkspace(dragged, over, lower) ? { before: lower ? below(over) : over, verb: "none" } : null),
  drop: (at) => {
    const order = sidebarData().dropWorkspace(at.dragged, at.over, at.lower);
    if (order) arrangeWorkspaces(order);
  },
};

/** The drag props of a thread or a group. */
export const rowDrag = (key: () => string) => drag(key, "thread", threads);

const places = [
  { key: "label:pinned", section: "pinned", label: "Pinned" },
  { key: "label:active", section: "active", label: "Active" },
] as const;

function Place(props: { id: string; label: string }) {
  const { dragValue: _, ...takes } = drag(() => props.id, "thread", threads);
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
        return row.folder ? "active" : (row.thread?.section ?? row.group?.section);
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

/** The thread of a dragged row, if the project that `heading` stands for or is in can take it. */
function movable(dragged: unknown, heading: string): ChatRef | null {
  if (!isKey(dragged)) return null;
  return untracked(() => {
    const thread = sidebarData().row(dragged).thread;
    const project = projectOf(heading);
    if (!thread || !project || thread.project === project) return null;
    const chat = { server: thread.server, thread: thread.thread };
    const known = sidebarData().project(project)?.members.some((member) => member.server === chat.server);
    const menu = known ? sidebarData().menu([chat]) : null;
    return menu?.canMove && menu.running === 0 ? chat : null;
  });
}

function projectOf(heading: string): string | null {
  const { folder, workspace } = untracked(() => sidebarData().row(heading));
  return folder?.project ?? workspace?.project ?? null;
}

/** The drag props of a project or a workspace. A thread of another project dropped on it moves to
 *  this one, after a question; one of its own comes back from Pinned, Snoozed or Settled. */
function headingDrag(key: () => string, kind: "folder" | "workspace", way: Way, stays: () => boolean) {
  const sorted = drag(key, kind, way);
  const listed = drag(key, "thread", threads);
  const isThread = (value: unknown) => isKey(value) && kindOf(value) === "thread";
  const comesBack = (value: unknown) => isKey(value) && isThread(value) && untracked(() => sidebarData().dropTarget(value, key(), true)) != null;
  return {
    get dragValue() {
      return stays() ? undefined : key();
    },
    canDrop: (value: unknown) => sorted.canDrop(value) || movable(value, key()) !== null || comesBack(value),
    onDragOver: (event: { value: unknown; y: number; height: number }) => {
      if (!isThread(event.value)) sorted.onDragOver(event);
      else if (movable(event.value, key())) into.set(key());
      else listed.onDragOver(event);
    },
    onDragLeave: () => {
      if (untracked(into) === key()) into.set(null);
      listed.onDragLeave();
    },
    onDrop: (event: { value: unknown }) => {
      if (untracked(into) !== key()) return (isThread(event.value) ? listed : sorted).onDrop();
      into.set(null);
      const chat = movable(event.value, key());
      if (chat) askMove(chat, projectOf(key()));
    },
  };
}

export const folderDrag = (key: () => string) => headingDrag(key, "folder", projects, () => sidebarData().row(key()).folder?.scratch ?? false);
export const workspaceDrag = (key: () => string) => headingDrag(key, "workspace", workspaces, () => sidebarData().row(key()).workspace?.primary ?? false);
