// The terminals of one place, the drawer or a panel: the one tab on screen, its splits, and
// what opening, closing and the server's own list do to them.
import { cleanup, effect, signal, Text, untracked, View } from "nsh";
import { Terminals, type TerminalListing } from "vanish-native";
import { attempt, client, confirm, focusRegion, focusWithin, isOpening, liveValue, provideKeyContext, providePageActions, registerCommands, registerRegion, setting } from "../../shell/api";
import { Button, EmptyState, Menu, onePage, onPhone, Split, SplitPanel, trackEditable, type MenuEntry } from "../../ui";
import { activate, activeGroup, add, canSplit, close, ended, follow, freeId, idleTerminal, labelOf, split, step, terminalsOf, type Layout } from "./layout";
import { Pane, type PaneRef } from "./pane";
import { change, closingOf, inPanel, layoutOf, layoutsReady, listFor, phoneSizes, phoneText, setClosing, takeScripts, type Home, type Script } from "./state";
import { Buttons, TerminalList, type Actions } from "./tabs";

/** An area on screen, as the commands need it. */
interface Area {
  focused: () => boolean;
  layout: () => Layout;
  actions: Actions;
  step: (by: 1 | -1) => void;
  pane: () => PaneRef | undefined;
}

// The drawer and the panel can both be on screen: a command goes to the one with the focus,
// else to the one that had it last.
const areas = signal<readonly Area[]>([]);
const current = () => areas().find((area) => area.focused()) ?? areas().at(-1);
const focusedArea = () => areas().some((area) => area.focused());

function useArea(area: Area) {
  areas.set([...untracked(areas), area]);
  cleanup(() => areas.set(untracked(areas).filter((item) => item !== area)));
  effect(() => {
    if (area.focused()) untracked(() => areas.set([...areas().filter((item) => item !== area), area]));
  });
  provideKeyContext("terminalFocus", focusedArea);
  const some = () => (current()?.layout().active ?? null) !== null;
  const open = () => {
    const area = current();
    return area !== undefined && canSplit(area.layout());
  };
  registerCommands([
    { id: "terminal.new", title: "New terminal", icon: "square-terminal", run: () => current()?.actions.add() },
    { id: "terminal.split", title: "Split terminal right", icon: "square-split-horizontal", enabled: open, run: () => current()?.actions.split(false) },
    { id: "terminal.splitVertical", title: "Split terminal down", icon: "square-split-vertical", enabled: open, run: () => current()?.actions.split(true) },
    { id: "terminal.close", title: "Close terminal", icon: "trash-2", enabled: some, run: () => { const area = current(); const active = area?.layout().active; if (area && active) area.actions.close(active); } },
    { id: "terminal.previous", title: "Previous terminal", enabled: some, run: () => current()?.step(-1) },
    { id: "terminal.next", title: "Next terminal", enabled: some, run: () => current()?.step(1) },
    { id: "terminal.find", title: "Find in terminal", icon: "search", enabled: some, run: () => current()?.pane()?.find() },
    { id: "terminal.clear", title: "Clear terminal", icon: "eraser", enabled: some, run: () => current()?.pane()?.clear() },
  ]);
}

export function TerminalArea(props: {
  home: Home;
  /** Where its layout is kept. */
  place: string;
  /** The drawer also shows the terminals of the chat that nobody shows yet. */
  drawer: boolean;
  /** The page it is on a phone, whose header has its menu. */
  page?: string;
  /** Hides it, or takes it away once its last terminal closed. */
  onHide?: () => void;
  onEmpty: () => void;
}) {
  // An area belongs to one chat, also while that is not sent yet: it is made anew for another.
  const { home, place, drawer } = untracked(() => ({ home: props.home, place: props.place, drawer: props.drawer }));
  const area = focusWithin();
  const editable = trackEditable();
  const listing = liveValue<TerminalListing | null>(listFor(home, place));
  const layout = () => layoutOf(place);
  const update = (next: (layout: Layout) => Layout) => change(place, next);
  const panes = new Map<string, PaneRef>();
  const finding = signal(false);
  // Grows when the terminal in front should take the keyboard, and is 0 once it has it: a
  // terminal that merely comes on screen, with its chat or from another window, does not take it.
  const opened = untracked(isOpening);
  const wanted = signal(opened ? 1 : 0);
  const focus = () => wanted.update((n) => n + 1);
  // Not at once: one change can lay the terminals out twice.
  const focused = () => void setTimeout(() => wanted.set(0), 0);

  if (drawer) {
    registerRegion("terminal", focus, area.focused);
    // A drawer that hides while one types in it hands the keyboard to the composer.
    cleanup(() => {
      if (untracked(area.focused) && !onPhone()) requestAnimationFrame(() => focusRegion("composer"));
    });
  }

  const label = (terminal: string) => listing()?.terminals.find((item) => item.id === terminal)?.label || labelOf(terminal);

  const fresh = () =>
    untracked(() => {
      const listed = listing()?.terminals.map((terminal) => terminal.id) ?? [];
      return freeId([...terminalsOf(layout()), ...inPanel(home), ...terminalsOf(layoutOf(`${home.server}/${home.thread}`)), ...closingOf(home), ...listed], listing() === null);
    });

  const bring = (next: (layout: Layout, terminal: string) => Layout) => {
    const terminal = fresh();
    update((layout) => next(layout, terminal));
    return terminal;
  };
  const open = (next: (layout: Layout, terminal: string) => Layout) => {
    const terminal = bring(next);
    focus();
    return terminal;
  };

  const remove = async (terminal: string) => {
    setClosing(home, terminal, true);
    update((layout) => close(layout, terminal));
    if (terminalsOf(untracked(layout)).length === 0) props.onEmpty();
    else focus();
    const gone = await attempt("Could not close the terminal", Terminals.close(home.server, home.thread, terminal));
    setClosing(home, terminal, false);
    // It still runs: it must not be out of sight.
    if (!gone) update((layout) => add(layout, terminal, true));
  };

  const actions: Actions = {
    add: () => void open((layout, terminal) => add(layout, terminal)),
    split: (stacked) => void open((layout, terminal) => split(layout, terminal, stacked)),
    close: async (terminal) => {
      if (setting("confirmTerminalClose")) {
        const sure = await confirm({
          title: `Close terminal "${untracked(() => label(terminal))}"?`,
          description: "This stops the running process and clears its history.",
          confirmLabel: "Close",
          destructive: true,
        });
        if (!sure) return focus();
      }
      await remove(terminal);
    },
    activate: (terminal) => {
      update((layout) => activate(layout, terminal));
      focus();
    },
    get hide() {
      return props.onHide;
    },
  };

  useArea({
    focused: area.focused,
    layout,
    actions,
    step: (by) => {
      update((layout) => step(layout, by));
      focus();
    },
    pane: () => panes.get(untracked(layout).active ?? ""),
  });

  const pane = () => panes.get(untracked(layout).active ?? "");
  const resize = (by: number) => phoneText.change({ size: Math.min(phoneSizes.most, Math.max(phoneSizes.least, untracked(phoneText.now).size + by)) });
  const menu = (): MenuEntry[] => {
    const active = layout().active;
    const { size } = phoneText.now();
    return [
      ...terminalsOf(layout()).map((terminal) => ({ label: label(terminal), icon: "square-terminal" as const, checked: terminal === active, onSelect: () => actions.activate(terminal) })),
      { label: "New terminal", icon: "plus", onSelect: actions.add },
      "separator",
      { label: "Larger text", icon: "a-large-small", detail: `${size}`, disabled: size >= phoneSizes.most, onSelect: () => resize(1) },
      { label: "Smaller text", icon: "a-large-small", disabled: size <= phoneSizes.least, onSelect: () => resize(-1) },
      { label: "Find", icon: "search", disabled: active === null, onSelect: () => pane()?.find() },
      { label: "Select all", icon: "list-checks", disabled: active === null, onSelect: () => pane()?.selectAll() },
      { label: "Clear", icon: "eraser", disabled: active === null, onSelect: () => pane()?.clear() },
      { label: "Restart", icon: "refresh-cw", disabled: active === null, onSelect: () => pane()?.restart() },
      "separator",
      { label: "Close terminal", icon: "trash-2", destructive: true, disabled: active === null, onSelect: () => active !== null && actions.close(active) },
    ];
  };
  const page = untracked(() => props.page);
  if (page) providePageActions(page, () => <Menu items={menu()} align="end" trigger={<Button variant="ghost" size="icon" icon="ellipsis" accessibilityLabel="Terminal options" />} />);

  const runScript = async (script: Script) => {
    // A shell that ends with the chat is its own, and none of those that are there.
    const idle = script.command.stopOnSettle ? null : untracked(() => idleTerminal(layout(), listing(), closingOf(home)));
    const terminal = idle ?? open((layout, terminal) => add(layout, terminal));
    if (idle) actions.activate(idle);
    try {
      await Terminals.run(home.server, home.thread, home.project, terminal, script.command);
      script.done();
    } catch (error) {
      script.failed(error);
    }
  };

  const group = () => activeGroup(layout());
  // A split is laid out anew when its terminals change; what they show is kept in Rust.
  const panesKey = () => (group() ? `${group()!.stacked}/${group()!.terminals.join("/")}` : "");

  const scripts = signal<readonly Script[]>([]);
  let first = true;
  effect(() => {
    const now = listing();
    if (!layoutsReady() || !now) return;
    untracked(() => {
      const shown = terminalsOf(layout()).length;
      const elsewhere = new Set([...closingOf(home), ...(drawer ? inPanel(home) : [])]);
      const [had, laidOut] = [area.focused(), panesKey()];
      update((layout) => follow(layout, now, { elsewhere, adopt: drawer }));
      if (had && panesKey() !== laidOut) focus();
      for (const { id } of ended(now)) {
        if (!elsewhere.has(id)) void Terminals.close(home.server, home.thread, id).catch((error) => console.warn("an ended terminal was not cleared away", error));
      }
      const start = first;
      first = false;
      if (terminalsOf(layout()).length > 0) return;
      // All have closed, perhaps while the chat was not on screen.
      if (shown > 0 && !(start && opened)) props.onEmpty();
      // Opened with nothing to show, unless a script brings its own.
      else if (start && scripts().length === 0) bring((layout, terminal) => add(layout, terminal));
    });
  });

  // Scripts wait until it is known which terminals are idle.
  effect(() => {
    const more = takeScripts(home);
    if (more.length > 0) scripts.set([...untracked(scripts), ...more]);
  });
  effect(() => {
    const next = scripts();
    if (next.length === 0 || !layoutsReady() || listing() === null) return;
    scripts.set([]);
    untracked(() => {
      for (const script of next) void runScript(script);
    });
  });

  const several = () => terminalsOf(layout()).length > 1;
  const connection = () => client().connections().find((item) => item.server === home.server);
  // The list comes at once: until it is late, nothing is said about it.
  const late = signal(false);
  const timer = setTimeout(() => late.set(true), 1000);
  cleanup(() => clearTimeout(timer));
  const soon = () => listing() === null && !late() && connection()?.connected !== false;

  return (
    <View class="min-h-0 flex-1 flex-row bg-background" onFocusIn={() => { area.handlers.onFocusIn(); editable.onFocus(); }} onFocusOut={() => { area.handlers.onFocusOut(); editable.onBlur(); }}>
      <View class="min-h-0 min-w-0 flex-1">
        <If when={!group() && !soon()}>
          <Nothing waits={connection()?.connected === false ? connection()!.text : null} onNew={actions.add} />
        </If>
        {/* A tab from last time whose terminal has closed since would start a shell: the list comes first. */}
        <Each of={group() && !soon() ? [panesKey()] : []} key={(key) => key}>
          {() => {
            const shown = untracked(group)!;
            cleanup(() => finding.set(false));
            return (
              <Split axis={shown.stacked ? "vertical" : "horizontal"}>
                {shown.terminals.map((terminal) => (
                  <SplitPanel minSize={shown.stacked ? 48 : 120}>
                    <View class="min-h-0 min-w-0 flex-1" onFocusIn={() => update((layout) => activate(layout, terminal))}>
                      <Pane
                        home={home}
                        chat={props.home.chat}
                        terminal={terminal}
                        label={label(terminal)}
                        wanted={layout().active === terminal ? wanted() : 0}
                        ref={(pane) => panes.set(terminal, pane)}
                        onFocused={focused}
                        onFinding={finding.set}
                        onClose={() => void actions.close(terminal)}
                      />
                    </View>
                  </SplitPanel>
                ))}
              </Split>
            );
          }}
        </Each>
        <If when={group() !== undefined && !several() && !finding() && !onePage()}>
          <View class="absolute right-2 top-2 flex-row items-center rounded-md border border-border bg-background">
            <Buttons layout={layout()} actions={actions} />
          </View>
        </If>
      </View>
      <If when={several() && !onePage()}>
        <TerminalList layout={layout()} label={label} actions={actions} />
      </If>
    </View>
  );
}

function Nothing(props: { waits: string | null; onNew: () => void }) {
  return (
    <EmptyState
      icon="square-terminal"
      title={props.waits ?? "No terminal is open"}
      description={props.waits ? "The terminals show once the server answers." : undefined}
      actions={
        <If when={!props.waits}>
          <Button variant="outline" size="sm" icon="plus" label="New terminal" onPress={() => props.onNew()} />
        </If>
      }
    />
  );
}
