// The floating player: one page over the chat while the panel is closed or shows something else.
import { signal, Text, untracked, View } from "nsh";
import type { BrowserTab } from "vanish-native";
import type { Box } from "../../shell/api";
import { Button, Icon, onPhone, Spinner } from "../../ui";
import { drag } from "./drag";
import { BARS, placed, resized, type Edge, type Frame } from "./float";
import { ControlBar, Stage, usePage, type Page } from "./stage";
import { NotShown, Unreachable } from "./start";
import { openPageWindow } from "./window";
import { changeFloat, endFloat, float, showInPanel, titleOf, type Float, type Session } from "./state";

const FIRST_RATIO = 1.6;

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

/** A page without a panel, and what stands in for it. */
export function LoosePage(props: { session: Session; tab: BrowserTab; page: Page; onTab: (tab: string) => void }) {
  const { page } = props;
  return (
    <>
      <Stage
        home={props.session.home}
        tab={props.tab}
        page={page}
        followSize={false}
        onPopup={props.onTab}
        onOpen={(url) => void props.session.open({ url, profile: props.tab.profile }).then((opened) => opened && props.onTab(opened))}
        onLeave={() => {}}
      />
      <If when={props.tab.phase === "failed"}>
        <Unreachable tab={props.tab} disabled={!page.ours()} onReload={() => page.view()?.reload()} />
      </If>
      <If when={props.tab.phase === "file"}>
        <NotShown session={props.session} tab={props.tab} />
      </If>
      <If when={page.state().link === "live" && !page.state().drawn && !page.state().stalled && props.tab.phase === "loading"}>
        <View class="pointer-events-none absolute inset-0 items-center justify-center">
          <Spinner label="Loading the page" tone="muted" />
        </View>
      </If>
    </>
  );
}

export function Player(props: { session: Session; float: Float; tab: BrowserTab; room: Box }) {
  // A player belongs to one tab: it is made anew for another.
  const { session, home, tab } = untracked(() => ({ session: props.session, home: props.session.home, tab: props.tab.id }));
  const page = usePage();
  const ratio = () => {
    const { size } = props.tab;
    return page.state().ratio ?? (size ? size.width / size.height : FIRST_RATIO);
  };
  const frame = () => placed(props.float, ratio(), props.room);
  const set = (next: Frame) => changeFloat(home, { width: next.width, at: { x: next.x, y: next.y } });
  const move = drag({ start: () => untracked(frame), move: (from, by) => set({ ...from, x: from.x + by.x, y: from.y + by.y }) });
  const resize = (edge: Edge) =>
    drag({
      // The page can change its shape meanwhile: the drag keeps the one it began with.
      start: () => untracked(() => ({ frame: frame(), ratio: ratio(), room: props.room })),
      move: (from, by) => set(resized(from.frame, edge, by, from.ratio, from.room)),
    });
  const inPanel = () => showInPanel(home, tab, untracked(() => titleOf(props.tab)));
  return (
    <View
      class="absolute left-0 top-0 rounded-xl border border-border bg-background shadow-popup"
      style={{ transform: [{ translateX: frame().x }, { translateY: frame().y }], width: frame().width, height: frame().height }}
      role="region"
      accessibilityLabel="Floating browser preview"
    >
      <View class="h-8 flex-row items-center gap-1 pl-3 pr-1">
        <View class="min-w-0 flex-1 flex-row items-center gap-2 self-stretch" style={{ cursor: "grab" }} {...move}>
          <Icon name="globe" size="xs" />
          <Text class="min-w-0 flex-1 truncate text-xs font-medium text-foreground">{titleOf(props.tab)}</Text>
        </View>
        <If when={!onPhone()}>
          <Button variant="ghost" size="icon-xs" icon="app-window" accessibilityLabel="Open in its own window" hint="Open in its own window" onPress={() => openPageWindow(home, untracked(() => props.tab))} />
        </If>
        <If when={session.role === "chat"}>
          <Button variant="ghost" size="icon-xs" icon="panel-right" accessibilityLabel="Open in right panel" hint="Open in right panel" onPress={inPanel} />
        </If>
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close floating preview" hint="Close" onPress={() => endFloat(home)} />
      </View>
      <View class="overflow-hidden" style={{ height: frame().height - BARS }}>
        <LoosePage session={session} tab={props.tab} page={page} onTab={(tab) => float(home, tab)} />
      </View>
      <ControlBar page={page} />
      {edges.map((item) => (
        <View class={`absolute ${item.place}`} style={{ cursor: item.cursor }} accessibilityElementsHidden {...resize(item.edge)} />
      ))}
    </View>
  );
}

/** Fills the chat it floats over, and lets the pointer through beside the player. */
export function Players(props: { session: Session; float: Float | null }) {
  const room = signal<Box>({ width: 0, height: 0 });
  const shown = () => {
    const { float, session } = props;
    const tab = float && session.find(float.tab);
    return tab && room().width > 0 ? [{ float, tab }] : [];
  };
  return (
    <View class="absolute inset-0 pointer-events-box-none" onLayout={(event) => room.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
      <Each of={shown()} key={({ tab }) => tab.id}>
        {(item) => <Player session={props.session} float={item().float} tab={item().tab} room={room()} />}
      </Each>
    </View>
  );
}
