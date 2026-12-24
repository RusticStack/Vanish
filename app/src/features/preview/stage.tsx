// One page of the browser as it is drawn, with everything the page asks over it. The panel and the
// floating player both show it.
import { cleanup, computed, signal, Text, untracked, View, type JSX } from "nsh";
import { FileDialog } from "nsh/desktop";
import { Browser, BrowserPageView, type BrowserConsoleLine, type BrowserDialog, type BrowserDownload, type BrowserMenu, type BrowserNote, type BrowserPageState, type BrowserPageViewRef, type BrowserPlace, type BrowserPointer, type BrowserShot, type BrowserTab } from "vanish-native";
import { attempt, copyReference, saveAs, type ChatHome } from "../../shell/api";
import { Button, Card, CodeBlock, EmptyState, Icon, Input, Menu, toast, trackEditable, type MenuEntry } from "../../ui";

const waiting: BrowserPageState = { link: "connecting", canOperate: false, recording: false, drawn: false, stalled: false };

/** A page and what its viewer may do with it. */
export interface Page {
  state: () => BrowserPageState;
  view: () => BrowserPageViewRef | null;
  /** Connected, and this app has the page. */
  ours: () => boolean;
  /** Hears of the page from here on. */
  hear: (state: BrowserPageState) => void;
  attach: (view: BrowserPageViewRef) => void;
}

export function usePage(): Page {
  const state = signal(waiting);
  const view = signal<BrowserPageViewRef | null>(null);
  const ours = computed(() => state().link === "live" && state().controller === "you");
  return { state, view, ours, hear: state.set, attach: view.set };
}

/** Who has the page, and the button that changes it. */
export function ControlBar(props: { page: Page }) {
  const state = () => props.page.state();
  const text = () => {
    if (state().link !== "live" || !state().controller) return "Connecting…";
    if (!state().canOperate) return "Read-only";
    switch (state().controller) {
      case "you":
        return "You have control";
      case "agent":
        return "Agent has control";
      case "other":
        return "Another viewer has control";
      default:
        return "Watching";
    }
  };
  const live = () => state().link === "live" && state().canOperate;
  return (
    <View class="h-7 flex-row items-center gap-2 pl-3 pr-1">
      <Icon name={state().controller === "agent" ? "bot" : state().canOperate ? "mouse-pointer-2" : "eye"} size="xs" />
      <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground" accessibilityLiveRegion="polite">
        {text()}
      </Text>
      <If when={live()}>
        <Button
          variant="ghost"
          size="xs"
          label={props.page.ours() ? "Release control" : "Take control"}
          disabled={state().controller === "other"}
          onPress={() => (props.page.ours() ? props.page.view()?.releaseControl() : props.page.view()?.takeControl())}
        />
      </If>
    </View>
  );
}

/** Over the page until it is answered. */
function Cover(props: { label: string; children: JSX.Element }) {
  return (
    <View class="absolute inset-0 items-center justify-center bg-backdrop p-4" role="alertdialog" accessibilityLabel={props.label}>
      <View class="w-full max-w-96">{props.children}</View>
    </View>
  );
}

const asks: Record<BrowserDialog["kind"], { title: string; yes: string; no: string | null }> = {
  alert: { title: "This page says", yes: "OK", no: null },
  confirm: { title: "This page asks", yes: "OK", no: "Cancel" },
  prompt: { title: "This page asks", yes: "OK", no: "Cancel" },
  leave: { title: "Leave this page?", yes: "Leave", no: "Stay" },
  signIn: { title: "Sign in", yes: "Sign in", no: "Cancel" },
};

function Question(props: { dialog: BrowserDialog; page: Page }) {
  // What is typed belongs to this question: the component is made anew for the next.
  const text = signal(untracked(() => props.dialog.text));
  const name = signal("");
  const password = signal("");
  const words = () => asks[props.dialog.kind];
  const answer = (accept: boolean) => {
    props.page.view()?.answer(
      props.dialog.kind === "signIn" && accept ? { accept, name: name(), password: password() } : { accept, text: props.dialog.kind === "prompt" ? text() : undefined },
    );
    props.page.view()?.focus();
  };
  const ours = () => props.page.ours();
  return (
    <Cover label={words().title}>
      <Card
        title={words().title}
        footer={
          <>
            <If when={!ours()}>
              <Text class="min-w-0 flex-1 self-center text-xs text-muted-foreground">Take control to respond.</Text>
            </If>
            <If when={words().no}>{(no) => <Button variant="outline" size="sm" label={no()} disabled={!ours()} onPress={() => answer(false)} />}</If>
            <Button size="sm" label={words().yes} disabled={!ours()} onPress={() => answer(true)} />
          </>
        }
      >
        <View class="gap-3">
          <If when={props.dialog.message || (props.dialog.kind === "leave" ? "Changes you made may not be saved." : "")}>
            {(message) => (
              <View selectable>
                <Text class="text-sm text-foreground">{message()}</Text>
              </View>
            )}
          </If>
          <If when={props.dialog.kind === "prompt"}>
            <Input accessibilityLabel="Dialog response" autoFocus disabled={!ours()} value={text()} onChange={text.set} onSubmit={() => answer(true)} />
          </If>
          <If when={props.dialog.kind === "signIn"}>
            <Input accessibilityLabel="Username" placeholder="Username" autoFocus disabled={!ours()} value={name()} onChange={name.set} />
            <Input accessibilityLabel="Password" placeholder="Password" masked disabled={!ours()} value={password()} onChange={password.set} onSubmit={() => answer(true)} />
          </If>
        </View>
      </Card>
    </Cover>
  );
}

function Chooser(props: { home: ChatHome; tab: string; chooser: NonNullable<BrowserPageState["chooser"]>; page: Page }) {
  const busy = signal(false);
  const send = async (files: string[]) => {
    busy.set(true);
    await attempt("Could not send the files to the page", Browser.giveFiles(props.home.server, props.home.thread, props.tab, props.chooser.id, files));
    busy.set(false);
  };
  const pick = async () => {
    const { endings, multiple } = props.chooser;
    const filters = endings.length > 0 ? [{ name: "Files", extensions: endings }] : null;
    const files = multiple ? await FileDialog.openFiles({ filters }) : [await FileDialog.openFile({ filters })].filter((file) => file !== null);
    // The dialog was closed: the page still waits.
    if (files.length > 0) await send(files);
  };
  return (
    <Cover label="The page asks for files">
      <Card
        title={props.chooser.multiple ? "The page asks for files." : "The page asks for a file."}
        footer={
          <>
            <Button variant="outline" size="sm" label="Cancel" disabled={!props.page.ours() || busy()} onPress={() => void send([])} />
            <Button size="sm" label={props.chooser.multiple ? "Choose files" : "Choose file"} loading={busy()} disabled={!props.page.ours()} onPress={() => void pick()} />
          </>
        }
      />
    </Cover>
  );
}

/** The options of a dropdown in the page, at its place. The browser draws none itself. */
function Options(props: { menu: BrowserMenu; page: Page }) {
  const choose = (option: number) => props.page.view()?.choose(props.menu.id, option);
  return (
    <View class="absolute" style={{ left: props.menu.x, top: props.menu.y, width: Math.max(1, props.menu.width), height: Math.max(1, props.menu.height) }}>
      <Menu
        open
        trigger={<View class="size-full" accessibilityLabel="Page select options" />}
        items={props.menu.options.map((option, at) => ({ label: option.label || " ", checked: at === props.menu.selected, disabled: option.disabled, onSelect: () => choose(at) }))}
        onOpenChange={(open) => {
          if (!open) choose(-1);
        }}
      />
    </View>
  );
}

const web = /^https?:/i;

/** The menu of a right click, unless the page has one. The browser draws none itself. */
function PlaceMenu(props: { place: BrowserPlace; tab: BrowserTab; page: Page; onOpen: (url: string) => void; onClose: () => void }) {
  const view = () => props.page.view();
  const items = (): MenuEntry[] => {
    const { link, image, selected, editable } = props.place;
    const about = [
      link && web.test(link) && { label: "Open link in new tab", icon: "plus", onSelect: () => props.onOpen(link) },
      link && { label: "Copy link", icon: "copy", onSelect: () => void copyReference(link, "Link") },
      image && { label: "Open picture in new tab", icon: "image", onSelect: () => props.onOpen(image) },
      image && { label: "Copy picture address", icon: "copy", onSelect: () => void copyReference(image, "Picture address") },
      editable && selected && { label: "Cut", icon: "scissors", keys: "mod+x", onSelect: () => view()?.edit("cut") },
      selected && { label: "Copy", icon: "copy", keys: "mod+c", onSelect: () => view()?.edit("copy") },
      editable && { label: "Paste", icon: "clipboard", keys: "mod+v", onSelect: () => view()?.edit("paste") },
    ] satisfies (MenuEntry | "" | null | undefined)[];
    return [
      ...about.filter((entry) => !!entry),
      about.some(Boolean) && "separator",
      { label: "Back", icon: "arrow-left", disabled: !props.tab.back, onSelect: () => view()?.go(-1) },
      { label: "Forward", icon: "arrow-right", disabled: !props.tab.forward, onSelect: () => view()?.go(1) },
      { label: "Reload", icon: "refresh-cw", keys: "mod+r", onSelect: () => view()?.reload() },
      { label: "Select all", icon: "list-checks", keys: "mod+a", onSelect: () => view()?.edit("selectAll") },
    ];
  };
  return (
    <View class="absolute size-px" style={{ left: props.place.x, top: props.place.y }}>
      <Menu open trigger={<View class="size-full" accessibilityLabel="Page menu" />} items={items()} onOpenChange={(open) => !open && props.onClose()} />
    </View>
  );
}

const needs = {
  sandbox: "This server's host blocks the sandbox its browser runs in. Run this once on the host, then try again:",
  libraries: "This server's host is missing libraries its browser needs. Run this once on the host, then try again:",
};

/** Why there is no page to draw. */
function Trouble(props: { page: Page }) {
  const state = () => props.page.state();
  const again = () => <Button variant="outline" size="sm" label="Try again" onPress={() => props.page.view()?.retry()} />;
  return (
    <>
      <If when={state().link === "unavailable"}>
        <View class="absolute inset-0 bg-background">
          <EmptyState icon="globe" title="The browser isn't available" description={state().message ?? undefined} actions={again()} />
        </View>
      </If>
      <If when={state().link === "setup" ? state().setup : null}>
        {(setup) => (
          <View class="absolute inset-0 items-center justify-center gap-3 bg-background p-6">
            <Text class="max-w-96 text-center text-sm text-muted-foreground">{needs[setup().need]}</Text>
            <View class="w-full max-w-120">
              <CodeBlock code={setup().command} language="sh" />
            </View>
            {again()}
          </View>
        )}
      </If>
      <If when={state().stalled && state().dialog?.kind !== "signIn"}>
        <View class="absolute inset-0 bg-background">
          <EmptyState
            icon="eye-off"
            title="The page is not drawn"
            description="The server's browser loaded this page but is not drawing it. Try reloading, or open the page in a browser on this computer."
            actions={<Button variant="outline" size="sm" icon="refresh-cw" label="Reload" disabled={!props.page.ours()} onPress={() => props.page.view()?.reload()} />}
          />
        </View>
      </If>
    </>
  );
}

const CURSOR = 700;

/** Where an agent points. It is gone soon after the agent rests. */
function AgentCursor(props: { at: BrowserPointer | null; seen: boolean }) {
  return (
    <If when={props.at}>
      {(at) => (
        <View
          class={`pointer-events-none absolute left-0 top-0 transition duration-150 motion-reduce:transition-none ${props.seen ? "opacity-100" : "opacity-0"}`}
          style={{ transform: [{ translateX: at().x }, { translateY: at().y }, { scale: at().click ? 0.85 : 1 }] }}
          accessibilityElementsHidden
        >
          <View class="size-5 items-center justify-center rounded-full bg-primary shadow-popup">
            <Icon name="mouse-pointer-2" size="xs" tone="primary-foreground" />
          </View>
        </View>
      )}
    </If>
  );
}

export function saveDownload(home: ChatHome, tab: string, file: { id: string; name: string }) {
  void attempt("Could not save the file", saveAs(file.name, (target) => Browser.saveFile(home.server, home.thread, tab, file.id, target)));
}

export function Stage(props: {
  home: ChatHome;
  tab: BrowserTab;
  page: Page;
  /** The page takes the size of this view while this app has it. */
  followSize: boolean;
  /** The page opened another tab. */
  onPopup: (tab: string) => void;
  /** A link should open in a tab of its own. */
  onOpen: (url: string) => void;
  onNote?: (note: BrowserNote) => void;
  onShot?: (shot: BrowserShot) => void;
  onConsole?: (lines: BrowserConsoleLine[]) => void;
  /** The keyboard should go on in the app. */
  onLeave: () => void;
}) {
  const editable = trackEditable();
  const state = () => props.page.state();
  // Where the agent points stays while the pointer fades.
  const pointer = signal<BrowserPointer | null>(null);
  const pointing = signal(false);
  let rests: ReturnType<typeof setTimeout> | undefined;
  const pointed = (at: BrowserPointer | null) => {
    clearTimeout(rests);
    if (at) {
      pointer.set(at);
      rests = setTimeout(() => pointing.set(false), CURSOR);
    }
    pointing.set(at !== null);
  };
  cleanup(() => clearTimeout(rests));
  const place = signal<BrowserPlace | null>(null);
  const changed = (now: BrowserPageState) => {
    props.page.hear(now);
    // What was under the pointer is another matter once somebody else had the page.
    if (!props.page.ours()) place.set(null);
  };
  const downloaded = (file: BrowserDownload) =>
    toast({ title: `Downloaded ${file.name}`, actions: [{ label: "Save", onPress: () => saveDownload(props.home, props.tab.id, file) }] });
  return (
    <View class="min-h-0 flex-1" onFocusIn={editable.onFocus} onFocusOut={editable.onBlur}>
      <BrowserPageView
        class="min-h-0 flex-1"
        ref={props.page.attach}
        server={props.home.server}
        thread={props.home.thread}
        tab={props.tab.id}
        followSize={props.followSize}
        onState={changed}
        onPointer={pointed}
        onPopup={(event) => props.onPopup(event.tab)}
        onDownload={downloaded}
        onNote={(note) => props.onNote?.(note)}
        onShot={(shot) => props.onShot?.(shot)}
        onConsole={(event) => props.onConsole?.(event.lines)}
        onProblem={(event) => toast({ type: "error", title: "The page could not be captured", description: event.message })}
        onPlace={place.set}
        onLeave={() => props.onLeave()}
      />
      <AgentCursor at={pointer()} seen={pointing() && !props.page.ours()} />
      <Trouble page={props.page} />
      <If when={props.page.ours() ? state().menu : null}>{(menu) => <Options menu={menu()} page={props.page} />}</If>
      <If when={props.page.ours() ? place() : null}>
        {(at) => (
          <PlaceMenu
            place={at()}
            tab={props.tab}
            page={props.page}
            onOpen={props.onOpen}
            onClose={() => {
              place.set(null);
              props.page.view()?.focus();
            }}
          />
        )}
      </If>
      <If when={state().chooser}>{(chooser) => <Chooser home={props.home} tab={props.tab.id} chooser={chooser()} page={props.page} />}</If>
      <Each of={state().dialog ? [state().dialog!] : []} key={(dialog) => dialog.id}>
        {(dialog) => <Question dialog={dialog()} page={props.page} />}
      </Each>
    </View>
  );
}
