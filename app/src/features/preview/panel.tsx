// A browser tab in the right panel: its bar, the page, and what stands in for a page.
import { effect, signal, Text, untracked, View, type InputRef } from "nsh";
import { Browser, type BrowserNote, type BrowserSize, type BrowserTab } from "vanish-native";
import { browserProfileName, browserProfiles, DEFAULT_PROFILE, fitPageSize, registerCommands, setPanelOpen, setting, type Box, type Surface } from "../../shell/api";
import { Button, cx, EmptyState, Icon, Input, Menu, onPhone, Progress, Spinner, toast, type MenuEntry } from "../../ui";
import { DeviceBar } from "./device-bar";
import { drag } from "./drag";
import { keepNote, NoteBar } from "./note";
import { drawn, filling, sameSize } from "./sizes";
import { ControlBar, Stage, usePage, type Page } from "./stage";
import { NotShown, openOutside, Start, Unreachable } from "./start";
import { float, like, showInPanel, type Session } from "./state";

// Tabs made by the "+" of the panel: their address field takes the keyboard.
const fresh = new Set<string>();

async function newTab(session: Session, start: Parameters<Session["open"]>[0], replaces?: string) {
  const tab = await session.open(start);
  if (tab === null) return false;
  if (!start?.url) fresh.add(tab);
  showInPanel(session.home, tab, "New tab", replaces);
  return true;
}

/** A surface without a tab yet: it opens one and gives it its place. */
function Opening(props: { session: Session; surface: Surface }) {
  const failed = signal(false);
  let asked = false;
  const open = async () => {
    failed.set(false);
    const { session, surface } = untracked(() => ({ session: props.session, surface: props.surface }));
    if (!(await newTab(session, {}, surface.id))) failed.set(true);
  };
  effect(() => {
    if (asked || !props.session.list().ready) return;
    asked = true;
    void open();
  });
  const error = () => (failed() ? "The server did not open a tab." : props.session.list().error);
  return (
    <If
      when={error()}
      else={
        <View class="flex-1 items-center justify-center">
          <Spinner label="Opening the browser" tone="muted" />
        </View>
      }
    >
      {(error) => (
        <EmptyState
          icon="globe"
          title="Unable to open browser"
          description={error()}
          actions={<Button variant="outline" size="sm" label="Try again" onPress={() => (failed() ? void open() : props.session.retry())} />}
        />
      )}
    </If>
  );
}

const percent = (zoom: number) => `${Math.round(zoom * 100)}%`;

const ZOOM_SHOWN = 1500;

/** Says the zoom for a moment after it changed. */
function ZoomNote(props: { zoom: number }) {
  const shown = signal(false);
  let last = untracked(() => props.zoom);
  effect(() => {
    if (Math.abs(props.zoom - last) < 0.001) return;
    last = props.zoom;
    shown.set(true);
    const timer = setTimeout(() => shown.set(false), ZOOM_SHOWN);
    return () => clearTimeout(timer);
  });
  return (
    <View
      class={`pointer-events-none absolute right-3 top-3 rounded-full border border-border bg-popover px-2.5 py-1 shadow-popup transition duration-200 motion-reduce:transition-none ${shown() ? "opacity-100" : "-translate-y-1 opacity-0"}`}
      accessibilityElementsHidden={!shown()}
    >
      <Text class="text-xs font-medium tabular-nums text-popover-foreground">{percent(props.zoom)}</Text>
    </View>
  );
}

const appearances = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
] as const;

interface Actions {
  note: () => void;
  navigate: (url: string) => void;
  reload: () => void;
  zoom: (by: 1 | -1 | 0) => void;
  toggleSize: () => void;
}

function Bar(props: { session: Session; tab: BrowserTab; page: Page; actions: Actions; ref: (input: InputRef) => void }) {
  const typed = signal<string | null>(null);
  let field: InputRef | undefined;
  const ours = () => props.page.ours();
  const loading = () => props.tab.phase === "loading";
  const opened = () => props.tab.phase !== "empty";
  const submit = () => {
    const text = untracked(typed)?.trim();
    if (!text) return;
    try {
      props.actions.navigate(Browser.address(text, setting("browserSearchEngine"), setting("browserCustomSearchUrl")));
      typed.set(null);
    } catch (error) {
      toast({ type: "error", title: "Could not open this address", description: error instanceof Error ? error.message : String(error) });
    }
  };
  const adjust = (change: Parameters<Session["adjust"]>[1]) => props.session.adjust(props.tab.id, change);
  const note = { label: "Note about the page", icon: "message-square-plus" as const, onSelect: () => props.actions.note() };
  const outside = { label: "Open in system browser", icon: "external-link" as const, onSelect: () => void openOutside(props.tab.url) };
  const floats = {
    label: "Float preview over chat",
    icon: "picture-in-picture-2" as const,
    onSelect: () => {
      setPanelOpen(false);
      float(props.session.home, props.tab.id);
    },
  };
  const forward = () => props.page.view()?.go(1);
  const menu = (): MenuEntry[] => [
    // A phone's bar has no room for these.
    ...(onPhone()
      ? [
          { label: "Forward", icon: "arrow-right" as const, disabled: !ours() || !props.tab.forward, onSelect: forward },
          { ...note, disabled: !ours() || !opened() },
          { ...floats, disabled: !opened() },
          { ...outside, disabled: !opened() },
          "separator" as const,
        ]
      : []),
    {
      label: "New tab in",
      icon: "plus",
      items: browserProfiles().map((profile) => ({ label: profile.name, checked: profile.id === props.tab.profile, onSelect: () => void newTab(props.session, { profile: profile.id }) })),
    },
    { label: "Duplicate tab", icon: "copy", onSelect: () => void newTab(props.session, like(props.tab)) },
    "separator",
    { label: "Hard reload", icon: "refresh-cw", disabled: !ours() || !opened(), onSelect: () => adjust({ hardReload: true }) },
    { label: props.tab.size ? "Hide device toolbar" : "Show device toolbar", icon: "smartphone", disabled: !ours(), onSelect: () => props.actions.toggleSize() },
    {
      label: "Appearance",
      icon: "palette",
      disabled: !ours(),
      items: appearances.map(({ value, label }) => ({ label, checked: props.tab.appearance === value, onSelect: () => adjust({ appearance: value }) })),
    },
    {
      label: "Zoom",
      icon: "search",
      detail: percent(props.tab.zoom),
      disabled: !ours(),
      items: [
        { label: "Zoom in", icon: "plus", keys: "mod+=", onSelect: () => props.actions.zoom(1) },
        { label: "Zoom out", icon: "minus", keys: "mod+-", onSelect: () => props.actions.zoom(-1) },
        { label: "Reset zoom", icon: "rotate-ccw", keys: "mod+0", disabled: props.tab.zoom === 1, onSelect: () => props.actions.zoom(0) },
      ],
    },
    "separator",
    { note: `Profile: ${browserProfileName(props.tab.profile)}` },
    { label: "Clear cookies", icon: "eraser", disabled: !ours(), onSelect: () => adjust({ clear: "cookies" }) },
    { label: "Clear cache", icon: "eraser", disabled: !ours(), onSelect: () => adjust({ clear: "cache" }) },
  ];
  return (
    <View class={cx("flex-row items-center gap-1 border-b border-border px-2", onPhone() ? "h-14" : "h-10")} role="toolbar" accessibilityLabel="Browser">
      <Button variant="ghost" size="icon-xs" icon="arrow-left" accessibilityLabel="Back" hint="Back" disabled={!ours() || !props.tab.back} onPress={() => props.page.view()?.go(-1)} />
      {onPhone() ? null : <Button variant="ghost" size="icon-xs" icon="arrow-right" accessibilityLabel="Forward" hint="Forward" disabled={!ours() || !props.tab.forward} onPress={forward} />}
      <Button
        variant="ghost"
        size="icon-xs"
        icon={loading() ? "x" : "refresh-cw"}
        accessibilityLabel={loading() ? "Stop loading" : "Refresh"}
        hint={loading() ? "Stop loading" : "Refresh"}
        keys={loading() ? undefined : "mod+r"}
        disabled={!ours() || !opened()}
        onPress={() => (loading() ? props.page.view()?.stop() : props.actions.reload())}
      />
      <Input
        class="min-w-0 flex-1"
        size="compact"
        accessibilityLabel="Address"
        placeholder="Search or enter URL"
        disabled={!ours()}
        ref={(input) => {
          field = input;
          props.ref(input);
        }}
        value={typed() ?? props.tab.url}
        onChange={typed.set}
        onFocus={() => requestAnimationFrame(() => field?.selectAll())}
        onBlur={() => typed.set(null)}
        onSubmit={submit}
        onKeyDown={(key) => {
          if (key !== "Escape") return;
          typed.set(null);
          props.page.view()?.focus();
        }}
        trailing={
          <If when={props.tab.profile !== DEFAULT_PROFILE}>
            <View class="flex-row items-center gap-1" accessible accessibilityLabel={`Profile: ${browserProfileName(props.tab.profile)}`}>
              <Icon name="user-round" size="xs" />
              <Text class="max-w-24 truncate text-xs text-muted-foreground">{browserProfileName(props.tab.profile)}</Text>
            </View>
          </If>
        }
      />
      {onPhone() ? null : (
        <>
          <Button
            variant="ghost"
            size="icon-xs"
            icon={note.icon}
            accessibilityLabel={note.label}
            hint="Mark something on the page for the agent"
            selected={props.page.state().note != null}
            disabled={!ours() || !opened()}
            onPress={note.onSelect}
          />
          <Button variant="ghost" size="icon-xs" icon={outside.icon} accessibilityLabel={outside.label} hint={outside.label} disabled={!opened()} onPress={outside.onSelect} />
          <Button variant="ghost" size="icon-xs" icon={floats.icon} accessibilityLabel={floats.label} hint={floats.label} disabled={!opened()} onPress={floats.onSelect} />
        </>
      )}
      <Menu align="end" trigger={<Button variant="ghost" size="icon-xs" icon="ellipsis" accessibilityLabel="Preview menu" hint="More" />} items={menu()} />
      <If when={loading()}>
        <Progress accessibilityLabel="Loading the page" class="absolute inset-x-0 bottom-0 h-0.5" />
      </If>
    </View>
  );
}

const RAIL = 10;
type Rail = "e" | "w" | "s" | "se" | "sw";
const rails: readonly { edge: Rail; name: string; place: string; cursor: "ew-resize" | "ns-resize" | "nwse-resize" | "nesw-resize" }[] = [
  { edge: "e", name: "right edge", place: "bottom-2.5 right-0 top-0 w-2.5", cursor: "ew-resize" },
  { edge: "w", name: "left edge", place: "bottom-2.5 left-0 top-0 w-2.5", cursor: "ew-resize" },
  { edge: "s", name: "bottom edge", place: "bottom-0 left-2.5 right-2.5 h-2.5", cursor: "ns-resize" },
  { edge: "se", name: "lower right corner", place: "bottom-0 right-0 size-2.5", cursor: "nwse-resize" },
  { edge: "sw", name: "lower left corner", place: "bottom-0 left-0 size-2.5", cursor: "nesw-resize" },
];

function TabPanel(props: { session: Session; tab: BrowserTab }) {
  const id = untracked(() => props.tab.id);
  const { session } = untracked(() => ({ session: props.session }));
  const page = usePage();
  const space = signal<Box>({ width: 0, height: 0 });
  const ratio = signal<number | null>(null);
  // The size while an edge is dragged, and the scale it is drawn at, which stays the same until then.
  const dragged = signal<{ size: BrowserSize; scale: number } | null>(null);
  let address: InputRef | undefined;

  const size = () => dragged()?.size ?? props.tab.size ?? null;
  const room = () => ({ width: Math.max(1, space().width - 2 * RAIL), height: Math.max(1, space().height - RAIL) });
  const box = () => {
    const now = size();
    if (!now) return null;
    const held = dragged();
    const all = drawn(now, props.tab.zoom, room());
    return held ? { width: now.width * props.tab.zoom * held.scale, height: now.height * props.tab.zoom * held.scale, scale: held.scale } : all;
  };
  const resize = async (size: BrowserSize | null) => {
    await session.resize(id, size);
    dragged.set(null);
  };
  const edge = (rail: Rail) =>
    drag({
      start: () => {
        const now = untracked(() => ({ size: size()!, scale: box()!.scale }));
        dragged.set(now);
        return now;
      },
      move: (from, by) => {
        const step = props.tab.zoom * from.scale;
        // The page stays in the middle: its other side moves as much.
        const x = rail.includes("e") ? 2 * by.x : rail.includes("w") ? -2 * by.x : 0;
        const y = rail.includes("s") ? by.y : 0;
        const next = fitPageSize(from.size.width + x / step, from.size.height + y / step, untracked(ratio), rail === "s" ? "height" : "width");
        dragged.set({ size: next, scale: from.scale });
      },
      end: () => {
        const now = untracked(dragged);
        if (now && !sameSize(now.size, props.tab.size)) void resize(now.size);
        else dragged.set(null);
      },
    });

  // Kept while the note is given up and taken up again.
  const words = signal("");
  const steps = Browser.zoomSteps();
  const actions: Actions = {
    note: () => {
      page.view()?.note(untracked(page.state).note ? null : "select");
      page.view()?.focus();
    },
    navigate: (url) => {
      if (page.view()?.navigate(url)) page.view()?.focus();
      else toast({ type: "error", title: "Unable to change the browser tab", description: "The connection to its page is not there." });
    },
    reload: () => page.view()?.reload(),
    zoom: (by) => {
      const now = props.tab.zoom;
      const next = by === 0 ? 1 : by > 0 ? steps.find((step) => step > now + 0.001) : steps.findLast((step) => step < now - 0.001);
      if (next !== undefined && next !== now) session.adjust(id, { zoom: next });
    },
    toggleSize: () => {
      ratio.set(null);
      if (props.tab.size) return void resize(null);
      void resize(setting("browserDefaultViewport") ?? filling({ width: room().width, height: Math.max(1, room().height - 38) }, props.tab.zoom));
    },
  };

  registerCommands([
    { id: "preview.refresh", title: "Reload the page", icon: "refresh-cw", enabled: () => page.ours() && props.tab.phase !== "empty", run: actions.reload },
    { id: "preview.note", title: "Write a note about the page", icon: "message-square-plus", enabled: () => page.ours() && props.tab.phase === "loaded", run: actions.note },
    { id: "preview.focusUrl", title: "Go to an address in the browser", icon: "globe", run: () => address?.focus() },
    { id: "preview.zoomIn", enabled: page.ours, run: () => actions.zoom(1) },
    { id: "preview.zoomOut", enabled: page.ours, run: () => actions.zoom(-1) },
    { id: "preview.resetZoom", enabled: page.ours, run: () => actions.zoom(0) },
    { id: "preview.find", run: () => toast({ id: "preview.find", title: "Find on page isn't available for this page" }) },
  ]);
  effect(() => {
    if (page.ours() && fresh.delete(id)) address?.focus();
  });

  const popup = (tab: string) => showInPanel(session.home, tab, "New tab");
  const noted = (note: BrowserNote) => {
    keepNote(session.home, note, untracked(words));
    words.set("");
  };
  return (
    <View class="min-h-0 flex-1">
      <Bar session={session} tab={props.tab} page={page} actions={actions} ref={(input) => (address = input)} />
      <If when={size()}>
        {(size) => <DeviceBar size={size()} ratio={ratio()} onRatio={ratio.set} onChange={(size) => void resize(size)} onClose={() => actions.toggleSize()} />}
      </If>
      <View class={size() ? "min-h-0 flex-1 items-center bg-muted" : "min-h-0 flex-1"} onLayout={(event) => space.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
        <View
          class={box() ? "min-h-0" : "min-h-0 flex-1"}
          style={box() ? { width: box()!.width + 2 * RAIL, height: box()!.height + RAIL, paddingHorizontal: RAIL, paddingBottom: RAIL } : undefined}
        >
          <Stage home={session.home} tab={id} page={page} followSize onPopup={popup} onNote={noted} onLeave={() => address?.focus()} />
          <If when={size() && page.ours()}>
            <>
              {rails.map((rail) => (
                <View class={`absolute items-center justify-center ${rail.place}`} style={{ cursor: rail.cursor }} accessibilityLabel={`Resize the page from its ${rail.name}`} {...edge(rail.edge)}>
                  <View class={rail.edge === "e" || rail.edge === "w" ? "h-8 w-1 rounded-full bg-border" : rail.edge === "s" ? "h-1 w-8 rounded-full bg-border" : "size-1 rounded-full bg-border"} />
                </View>
              ))}
            </>
          </If>
        </View>
        <If when={props.tab.phase === "empty"}>
          <Start session={session} disabled={!page.ours()} onOpen={actions.navigate} />
        </If>
        <If when={props.tab.phase === "failed"}>
          <Unreachable tab={props.tab} disabled={!page.ours()} onReload={actions.reload} />
        </If>
        <If when={props.tab.phase === "file"}>
          <NotShown session={session} tab={props.tab} />
        </If>
        <ZoomNote zoom={props.tab.zoom} />
      </View>
      <If when={page.ours() ? page.state().note : null}>{(marks) => <NoteBar page={page} marks={marks()} words={words()} onWords={words.set} />}</If>
      <View class="border-t border-border">
        <ControlBar page={page} />
      </View>
    </View>
  );
}

export function Panel(props: { session: Session; surface: Surface }) {
  const tab = () => (props.surface.resource === undefined ? undefined : props.session.find(props.surface.resource));
  return (
    <If when={props.surface.resource !== undefined} else={<Opening session={props.session} surface={props.surface} />}>
      <If
        when={tab()}
        else={
          <View class="flex-1 items-center justify-center">
            <Spinner label={`Opening ${props.surface.title}`} tone="muted" />
          </View>
        }
      >
        {(tab) => <TabPanel session={props.session} tab={tab()} />}
      </If>
    </If>
  );
}
