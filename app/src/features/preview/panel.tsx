// A browser tab in the right panel: its bar, the page, and what stands in for a page.
import { effect, linkedSignal, signal, Text, untracked, View, type InputRef } from "nsh";
import { Browser, type BrowserNote, type BrowserSize, type BrowserTab } from "vanish-native";
import { browserProfileName, browserProfiles, DEFAULT_PROFILE, drag, fitPageSize, registerCommands, setPanelOpen, setting, type Box, type Surface } from "../../shell/api";
import { Button, cx, EmptyState, emptyQuery, FindBar, Icon, Input, Menu, onPhone, Progress, Spinner, toast, type MenuEntry } from "../../ui";
import { Console, consoleLines } from "./console";
import { DeviceBar } from "./device-bar";
import { keepNote, keepShot, NoteBar } from "./note";
import { drawn, filling, sameSize } from "./sizes";
import { ControlBar, Stage, usePage, type Page } from "./stage";
import { NotShown, openOutside, Start, Unreachable } from "./start";
import { float, like, showInPanel, titleOf, type Session } from "./state";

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
    const { session, surface } = untracked(() => ({ session: props.session, surface: props.surface }));
    if (!(await newTab(session, {}, surface.id))) failed.set(true);
  };
  effect(() => {
    if (asked || !props.session.list().ready) return;
    asked = true;
    void open();
  });
  const again = () => {
    if (!untracked(failed)) return props.session.retry();
    failed.set(false);
    void open();
  };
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
          actions={<Button variant="outline" size="sm" label="Try again" onPress={again} />}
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

/** The search over the page. The page itself marks what is found. */
function Find(props: { page: Page; ref: (input: InputRef) => void; onClose: () => void }) {
  const text = signal("");
  const find = (step: number) => props.page.view()?.find(untracked(text), step);
  const found = () => {
    const found = props.page.state().found;
    return found?.query === text() ? found : null;
  };
  const result = () => {
    const now = found();
    if (!now) return "";
    return now.count === 0 ? "No results" : `${now.at} of ${now.count}${now.more ? "+" : ""}`;
  };
  return (
    <FindBar
      plain
      ref={props.ref}
      placeholder="Find on page"
      query={{ ...emptyQuery, text: text() }}
      result={result()}
      invalid={found()?.count === 0}
      onChange={(query) => {
        text.set(query.text);
        find(0);
      }}
      onNext={() => find(1)}
      onPrevious={() => find(-1)}
      onClose={() => {
        props.page.view()?.find("", 0);
        props.onClose();
      }}
    />
  );
}

interface Actions {
  find: () => void;
  note: () => void;
  navigate: (url: string) => void;
  reload: () => void;
  zoom: (by: 1 | -1 | 0) => void;
  toggleSize: () => void;
  toggleConsole: () => void;
}

function Bar(props: { session: Session; tab: BrowserTab; page: Page; logging: boolean; actions: Actions; ref: (input: InputRef) => void }) {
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
  const record = () => props.page.view()?.record(!untracked(props.page.state).recording);
  const takesNote = () => ours() && opened();
  const popOut = () => {
    setPanelOpen(false);
    float(props.session.home, props.tab.id);
  };
  const takesPicture = () => props.page.state().canOperate && props.page.state().drawn && opened();
  // There is room for few buttons on a phone: the others are in the menu.
  const others = (): MenuEntry[] => {
    if (!onPhone()) return [];
    const { session, tab } = props;
    const tabs = session.list().tabs.filter((item) => !item.quiet);
    return [
      tabs.length > 1 && {
        label: "Tabs",
        icon: "app-window",
        items: tabs.map((item) => ({ label: titleOf(item), checked: item.id === tab.id, onSelect: () => showInPanel(session.home, item.id, titleOf(item)) })),
      },
      { label: "Close tab", icon: "x", onSelect: () => session.close(tab.id) },
      { label: "Forward", icon: "arrow-right", disabled: !ours() || !props.tab.forward, onSelect: () => props.page.view()?.go(1) },
      { label: "Note about the page", icon: "message-square-plus", disabled: !takesNote(), onSelect: props.actions.note },
      { label: "Add a picture to the message", icon: "camera", disabled: !takesPicture(), onSelect: () => props.page.view()?.shoot() },
      { label: "Float preview over chat", icon: "picture-in-picture-2", disabled: !opened(), onSelect: popOut },
      { label: "Open in system browser", icon: "external-link", disabled: !opened(), onSelect: () => void openOutside(props.tab.url) },
      "separator",
    ];
  };
  const menu = (): MenuEntry[] => [
    ...others(),
    {
      label: "New tab in",
      icon: "plus",
      items: browserProfiles().map((profile) => ({ label: profile.name, checked: profile.id === props.tab.profile, onSelect: () => void newTab(props.session, { profile: profile.id }) })),
    },
    { label: "Duplicate tab", icon: "copy", onSelect: () => void newTab(props.session, like(props.tab)) },
    "separator",
    { label: "Hard reload", icon: "refresh-cw", disabled: !ours() || !opened(), onSelect: () => adjust({ hardReload: true }) },
    { label: "Find on page", icon: "text-search", keys: "mod+f", disabled: !ours() || !opened(), onSelect: props.actions.find },
    { label: props.page.state().recording ? "Stop recording" : "Record the page", icon: props.page.state().recording ? "circle-stop" : "film", disabled: !props.page.state().canOperate || !opened(), onSelect: () => record() },
    { label: props.logging ? "Hide console" : "Show console", icon: "square-terminal", disabled: !opened(), onSelect: props.actions.toggleConsole },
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
      <If when={!onPhone()}>
        <Button variant="ghost" size="icon-xs" icon="arrow-right" accessibilityLabel="Forward" hint="Forward" disabled={!ours() || !props.tab.forward} onPress={() => props.page.view()?.go(1)} />
      </If>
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
      <If when={!onPhone()}>
        <>
          <Button
            variant="ghost"
            size="icon-xs"
            icon="message-square-plus"
            accessibilityLabel="Note about the page"
            hint="Mark something on the page for the agent"
            selected={props.page.state().note != null}
            disabled={!takesNote()}
            onPress={props.actions.note}
          />
          <Button
            variant="ghost"
            size="icon-xs"
            icon="camera"
            accessibilityLabel="Add a picture of the page to the message"
            hint="Add a picture of the page to the message"
            disabled={!takesPicture()}
            onPress={() => props.page.view()?.shoot()}
          />
        </>
      </If>
      <If when={props.page.state().recording}>
        <Button variant="ghost" size="icon-xs" icon="circle-stop" selected accessibilityLabel="Stop recording" hint="Stop recording the page" onPress={record} />
      </If>
      <If when={!onPhone()}>
        <>
          <Button variant="ghost" size="icon-xs" icon="external-link" accessibilityLabel="Open in system browser" hint="Open in system browser" disabled={!opened()} onPress={() => void openOutside(props.tab.url)} />
          <Button
            variant="ghost"
            size="icon-xs"
            icon="picture-in-picture-2"
            accessibilityLabel="Float preview over chat"
            hint="Float preview over chat"
            disabled={!opened()}
            onPress={popOut}
          />
        </>
      </If>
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
  // A search ends when somebody else gets the page.
  const finding = linkedSignal(() => (page.ours(), false));
  let search: InputRef | undefined;
  const logging = signal(false);
  const log = consoleLines(id);
  const steps = Browser.zoomSteps();
  const actions: Actions = {
    find: () => {
      if (!untracked(finding)) return finding.set(true);
      search?.focus();
      search?.selectAll();
    },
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
    toggleConsole: () => {
      logging.update((on) => !on);
      page.view()?.console(untracked(logging));
    },
  };

  registerCommands([
    { id: "preview.refresh", title: "Reload the page", icon: "refresh-cw", enabled: () => page.ours() && props.tab.phase !== "empty", run: actions.reload },
    { id: "preview.note", title: "Write a note about the page", icon: "message-square-plus", enabled: () => page.ours() && props.tab.phase === "loaded", run: actions.note },
    { id: "preview.focusUrl", title: "Go to an address in the browser", icon: "globe", run: () => address?.focus() },
    { id: "preview.zoomIn", enabled: page.ours, run: () => actions.zoom(1) },
    { id: "preview.zoomOut", enabled: page.ours, run: () => actions.zoom(-1) },
    { id: "preview.resetZoom", enabled: page.ours, run: () => actions.zoom(0) },
    { id: "preview.find", title: "Find on the page", icon: "text-search", enabled: () => page.ours() && props.tab.phase !== "empty", run: actions.find },
  ]);
  effect(() => {
    if (page.ours() && fresh.delete(id)) address?.focus();
  });

  const popup = (tab: string) => showInPanel(session.home, tab, "New tab");
  let sendNote = false;
  const finishNote = (send: boolean) => {
    sendNote = send;
    page.view()?.noteDone();
  };
  const noted = (note: BrowserNote) => {
    keepNote(session.home, note, untracked(words), sendNote);
    words.set("");
  };
  const closeFind = () => {
    finding.set(false);
    page.view()?.focus();
  };
  return (
    <View class="min-h-0 flex-1">
      <Bar session={session} tab={props.tab} page={page} logging={logging()} actions={actions} ref={(input) => (address = input)} />
      <If when={size()}>
        {(size) => <DeviceBar size={size()} ratio={ratio()} onRatio={ratio.set} onChange={(size) => void resize(size)} onClose={() => actions.toggleSize()} />}
      </If>
      <View class={size() ? "min-h-0 flex-1 items-center bg-muted" : "min-h-0 flex-1"} onLayout={(event) => space.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
        <View
          class={box() ? "min-h-0" : "min-h-0 flex-1"}
          style={box() ? { width: box()!.width + 2 * RAIL, height: box()!.height + RAIL, paddingHorizontal: RAIL, paddingBottom: RAIL } : undefined}
        >
          <Stage home={session.home} tab={props.tab} page={page} followSize onPopup={popup} onOpen={(url) => void newTab(session, { url, profile: props.tab.profile })} onNote={noted} onShot={(shot) => keepShot(session.home, shot)} onConsole={log.add} onLeave={() => address?.focus()} />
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
        <If when={finding()}>
          <Find page={page} ref={(input) => (search = input)} onClose={closeFind} />
        </If>
      </View>
      <If when={page.ours() ? page.state().note : null}>{(marks) => <NoteBar page={page} marks={marks()} words={words()} onWords={words.set} onDone={finishNote} />}</If>
      <If when={logging()}>
        <Console
          lines={log.lines()}
          onClear={log.clear}
          onClose={() => {
            actions.toggleConsole();
            page.view()?.focus();
          }}
        />
      </If>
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
