// What floats over a chat, in a frame that is moved and resized: a page of its browser or the screen of a
// device. There is one per chat, and the panel does not show the same at the same time.
import { computed, effect, signal, Text, untracked, View, type Accessor, type JSX } from "nsh";
import { Button, Icon, type IconName } from "../ui";
import type { Box } from "./browser-sizes";
import type { ChatRef } from "./client";
import type { ChatProps } from "./api";
import { drag } from "./drag";
import { BARS, placed, resized, type Edge, type Frame } from "./float";
import { activateSurface, onPanelsOf, openSurface, panel, panelKey, setPanelOpen, type SurfaceKind } from "./panels";
import { newChat } from "./new-chat";
import { setting } from "./settings";

/** Whose browser or devices: a chat's, or those of the new chat of a project. */
export interface ChatHome {
  /** The panels they belong to. */
  key: string;
  /** Null until the new one is sent. */
  readonly chat: ChatRef | null;
  server: string;
  thread: string;
  project: string | null;
}

/** The home of the chat on screen, one or none, as the list of an `Each` that starts anew for another. */
export function chatHomes(props: ChatProps): Accessor<readonly ChatHome[]> {
  return computed(() => {
    const key = panelKey();
    if (key === null) return [];
    const { server, projectId: project } = props;
    const thread = props.chat?.thread ?? newChat({ server, projectId: project }).thread;
    const home: ChatHome = {
      key,
      // What starts with a new chat goes on when it is sent.
      get chat() {
        return untracked(() => props.chat);
      },
      server,
      thread,
      project,
    };
    return [home];
  });
}
export const homeKey = (home: ChatHome) => `${home.key}/${home.thread}/${home.project}`;

/** The side chats of the panel: what their agents open floats over the chat they are beside. */
export const chatsBeside = () => panel().surfaces.flatMap((surface) => (surface.kind === "thread" && surface.chat ? [surface.chat] : []));

interface Float {
  /** The chat it belongs to: the one on screen, or one beside it. */
  thread: string;
  kind: SurfaceKind;
  resource: string;
  width: number | null;
  at: { x: number; y: number } | null;
}

const floats = signal<ReadonlyMap<string, Float>>(new Map());

/** The surface of this kind that floats over the chat. */
export const floating = (home: ChatHome, kind: SurfaceKind) => {
  const float = floats().get(home.key);
  return float?.kind === kind && float.thread === home.thread ? float.resource : null;
};

/** Shows a surface over the chat, where the one before it was. */
export function float(home: ChatHome, kind: SurfaceKind, resource: string) {
  const now = untracked(floats).get(home.key);
  floats.set(new Map(untracked(floats)).set(home.key, { width: now?.width ?? null, at: now?.at ?? null, thread: home.thread, kind, resource }));
}

export function endFloat(home: ChatHome, kind: SurfaceKind) {
  if (untracked(() => floating(home, kind)) === null) return;
  const next = new Map(untracked(floats));
  next.delete(home.key);
  floats.set(next);
}

/** Shows a surface in the panel instead of over the chat. */
export function showInPanel(home: ChatHome, kind: SurfaceKind, resource: string, title: string, replaces?: string) {
  onPanelsOf(home.key, () => openSurface(kind, { resource, title, replaces }));
  endFloat(home, kind);
}

/** An agent opened something: it floats, or stands in the panel if it is there already and has to be seen. */
export function reveal(home: ChatHome, kind: SurfaceKind, resource: string, force: boolean) {
  onPanelsOf(home.key, () => {
    const { open, surfaces } = untracked(panel);
    const known = surfaces.find((surface) => surface.kind === kind && surface.resource === resource);
    if (known && force) {
      activateSurface(known.id);
      setPanelOpen(true);
    } else if (!known || !open) float(home, kind, resource);
  });
}

/** Keeps the panel and what floats from showing one surface twice, and lets that of a panel that closes float. */
export function floatFromPanel(home: ChatHome, kind: SurfaceKind, canFloat: (resource: string) => boolean) {
  let before: string | null = null;
  effect(() => {
    if (panelKey() !== home.key) {
      before = null;
      return;
    }
    const now = panel();
    const active = now.surfaces.find((surface) => surface.id === now.active);
    const shown = active?.kind === kind ? (active.resource ?? null) : null;
    untracked(() => {
      if (now.open) {
        if (shown !== null && floating(home, kind) === shown) endFloat(home, kind);
        before = shown;
        return;
      }
      const left = before !== null && before === shown ? before : null;
      before = null;
      if (left !== null && setting("browserAutoShowFloatingPreview") && canFloat(left)) float(home, kind, left);
    });
  });
}

const edges: readonly { edge: Edge; place: string; cursor: "ew-resize" | "ns-resize" | "nwse-resize" | "nesw-resize" }[] = [
  { edge: "n", place: "inset-x-2 -top-1 h-2", cursor: "ns-resize" },
  { edge: "s", place: "inset-x-2 -bottom-1 h-2", cursor: "ns-resize" },
  { edge: "w", place: "inset-y-2 -left-1 w-2", cursor: "ew-resize" },
  { edge: "e", place: "inset-y-2 -right-1 w-2", cursor: "ew-resize" },
  { edge: "nw", place: "-left-1 -top-1 size-3", cursor: "nwse-resize" },
  { edge: "ne", place: "-right-1 -top-1 size-3", cursor: "nesw-resize" },
  { edge: "sw", place: "-bottom-1 -left-1 size-3", cursor: "nesw-resize" },
  { edge: "se", place: "-bottom-1 -right-1 size-3", cursor: "nwse-resize" },
];

export interface FloatingFrameProps {
  home: ChatHome;
  kind: SurfaceKind;
  /** What it is, for screen readers. */
  label: string;
  title: string;
  icon: IconName;
  /** The width of the picture by its height. */
  ratio: number;
  /** Not for what the panel cannot show. */
  onPanel?: () => void;
  /** More buttons before those of every frame. */
  actions?: JSX.Element;
  /** The picture, and a bar of 28 under it. */
  children: JSX.Element;
  bar: JSX.Element;
}

function Moved(props: { of: FloatingFrameProps; room: Box }) {
  const home = untracked(() => props.of.home);
  const now = () => floats().get(home.key) ?? { width: null, at: null };
  const frame = () => placed(now(), props.of.ratio, props.room);
  const set = (next: Frame) => {
    const held = untracked(floats).get(home.key);
    if (held) floats.set(new Map(untracked(floats)).set(home.key, { ...held, width: next.width, at: { x: next.x, y: next.y } }));
  };
  const move = drag({ start: () => untracked(frame), move: (from, by) => set({ ...from, x: from.x + by.x, y: from.y + by.y }) });
  const resize = (edge: Edge) =>
    drag({
      // The picture can change its shape meanwhile: the drag keeps the one it began with.
      start: () => untracked(() => ({ frame: frame(), ratio: props.of.ratio, room: props.room })),
      move: (from, by) => set(resized(from.frame, edge, by, from.ratio, from.room)),
    });
  return (
    <View
      class="absolute left-0 top-0 rounded-xl border border-border bg-background shadow-popup"
      style={{ transform: [{ translateX: frame().x }, { translateY: frame().y }], width: frame().width, height: frame().height }}
      role="region"
      accessibilityLabel={props.of.label}
    >
      <View class="h-8 flex-row items-center gap-1 pl-3 pr-1">
        <View class="min-w-0 flex-1 flex-row items-center gap-2 self-stretch" style={{ cursor: "grab" }} {...move}>
          <Icon name={props.of.icon} size="xs" />
          <Text class="min-w-0 flex-1 truncate text-xs font-medium text-foreground">{props.of.title}</Text>
        </View>
        {props.of.actions}
        <If when={props.of.onPanel}>
          <Button variant="ghost" size="icon-xs" icon="panel-right" accessibilityLabel="Open in right panel" hint="Open in right panel" onPress={() => props.of.onPanel?.()} />
        </If>
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close floating preview" hint="Close" onPress={() => endFloat(home, untracked(() => props.of.kind))} />
      </View>
      <View class="overflow-hidden" style={{ height: frame().height - BARS }}>{props.of.children}</View>
      {props.of.bar}
      {edges.map((item) => (
        <View class={`absolute ${item.place}`} style={{ cursor: item.cursor }} accessibilityElementsHidden {...resize(item.edge)} />
      ))}
    </View>
  );
}

/** Fills the chat it floats over, and lets the pointer through beside the frame. */
export function FloatingFrame(props: FloatingFrameProps) {
  const room = signal<Box>({ width: 0, height: 0 });
  return (
    <View class="absolute inset-0 pointer-events-box-none" onLayout={(event) => room.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
      <If when={room().width > 0}>
        <Moved of={props} room={room()} />
      </If>
    </View>
  );
}
