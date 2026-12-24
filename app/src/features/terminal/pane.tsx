// One terminal: its screen, what it says when its shell ended, the search over it, its menu.
import { computed, effect, keymap, signal, Text, untracked, View, type InputRef } from "nsh";
import { TerminalView, type TerminalFind, type TerminalHeld, type TerminalLink, type TerminalState, type TerminalViewRef } from "vanish-native";
import { contextId, contextLimits, draftKey, focusWithin, putContext, shiftHeld, terminalFont, type ChatRef } from "../../shell/api";
import { openWebLink } from "../../shell/browser";
import { openFile } from "../../shell/files";
import { Button, ContextMenu, cx, Input, onPhone, toast, type MenuEntry } from "../../ui";
import { KeyRow } from "./keys";
import { phoneText, type Home } from "./state";

/** What an area asks of the terminal in front. */
export interface PaneRef {
  focus(): void;
  find(): void;
  clear(): void;
  paste(): void;
  selectAll(): void;
  restart(): void;
}

function FindBar(props: { found: TerminalFind; onQuery: (query: string) => void; onStep: (older: boolean) => void; onClose: () => void; ref: (input: InputRef) => void }) {
  const query = signal("");
  const area = focusWithin();
  // The field keeps Enter for itself and reports it without its modifiers.
  effect(() => {
    if (!area.focused()) return;
    const unbind = [
      keymap.bind("shift+enter", () => props.onStep(false), { when: "always", overFocused: true, repeat: true }),
      keymap.bind("escape", () => props.onClose(), { when: "always", overFocused: true }),
    ];
    return () => unbind.forEach((remove) => remove());
  });
  const none = () => query() !== "" && props.found.count === 0;
  const count = () => (query() === "" ? "" : none() ? "No results" : `${props.found.current}/${props.found.count}`);
  return (
    <View
      class="absolute right-2 top-2 w-80 max-w-full flex-row items-center gap-0.5 rounded-lg border border-border bg-popover pr-1 shadow-popup"
      role="search"
      accessibilityLabel="Find in terminal"
      {...area.handlers}
    >
      <Input
        bare
        size="sm"
        class="min-w-0 flex-1"
        accessibilityLabel="Find in terminal"
        placeholder="Find in terminal"
        autoFocus
        keepsFocus
        ref={props.ref}
        value={query()}
        onChange={(value) => {
          query.set(value);
          props.onQuery(value);
        }}
        onSubmit={() => props.onStep(true)}
      />
      <Text class={cx("text-xs tabular-nums", none() ? "text-destructive-foreground" : "text-muted-foreground")} accessibilityLiveRegion="polite">
        {count()}
      </Text>
      <Button variant="ghost" size="icon-xs" icon="chevron-up" accessibilityLabel="Older match" hint="Older match" keys="enter" disabled={props.found.count === 0} onPress={() => props.onStep(true)} />
      <Button variant="ghost" size="icon-xs" icon="chevron-down" accessibilityLabel="Newer match" hint="Newer match" keys="shift+enter" disabled={props.found.count === 0} onPress={() => props.onStep(false)} />
      <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close search" hint="Close search" keys="escape" onPress={() => props.onClose()} />
    </View>
  );
}

/** Why nothing runs here, or null while a shell does. */
function ending(state: TerminalState): { text: string; again: string } | null {
  switch (state.status) {
    case "exited":
      if (state.signal != null) return { text: `The shell was ended by signal ${state.signal}.`, again: "Restart" };
      return { text: `The shell ended with code ${state.exitCode ?? 0}.`, again: "Restart" };
    case "closed":
      return { text: "This terminal was closed.", again: "Open again" };
    case "failed":
      return { text: state.message ?? "The terminal could not be opened.", again: "Try again" };
    default:
      return null;
  }
}

export function Pane(props: {
  home: Home;
  /** The chat as it is now: `home` can be from before it was sent. */
  chat: ChatRef | null;
  terminal: string;
  label: string;
  /** Not 0 while the terminal in front should take the keyboard, and more at each request. */
  wanted: number;
  /** It took the keyboard. */
  onFocused: () => void;
  ref: (pane: PaneRef) => void;
  /** The search came up or went, over the corner that the area's buttons use. */
  onFinding: (open: boolean) => void;
  onClose: () => void;
}) {
  const view = signal<TerminalViewRef | null>(null);
  const state = signal<TerminalState>({ status: "connecting", exitCode: null, signal: null, message: null });
  const selected = signal(false);
  const held = signal<TerminalHeld>({ ctrl: false, alt: false });
  const finding = signal(false);
  const found = signal<TerminalFind>({ current: 0, count: 0 });
  // A shell usually answers faster than a word can be read.
  const slow = signal(false);
  let field: InputRef | null = null;

  const over = () => ending(state());
  const starting = () => state().status === "connecting" || state().status === "starting";
  effect(() => {
    slow.set(false);
    if (!starting()) return;
    const timer = setTimeout(() => slow.set(true), 600);
    return () => clearTimeout(timer);
  });

  const wanted = computed(() => props.wanted);
  // Windows ignores a call for the keyboard from a view that has no size yet.
  const placed = signal(false);
  effect(() => {
    const here = view();
    if (wanted() === 0 || !here || !placed()) return;
    here.focus();
    untracked(() => props.onFocused());
  });

  const openFind = () => {
    if (untracked(finding)) field?.focus();
    finding.set(true);
    props.onFinding(true);
  };
  const closeFind = () => {
    finding.set(false);
    props.onFinding(false);
    found.set({ current: 0, count: 0 });
    untracked(view)?.stopFind();
    untracked(view)?.focus();
  };

  untracked(() => props.ref)({
    focus: () => untracked(view)?.focus(),
    find: openFind,
    clear: () => untracked(view)?.clear(),
    paste: () => untracked(view)?.paste(),
    selectAll: () => untracked(view)?.selectAll(),
    restart: () => untracked(view)?.restart(),
  });

  const open = async (link: TerminalLink) => {
    if (link.kind === "file") {
      openFile(props.chat, link.target, { line: link.line ?? undefined, column: link.column ?? undefined });
      return;
    }
    // What a program printed: only web pages are opened. Ctrl is what makes it a link here.
    if (/^https?:\/\/[^\s]+$/i.test(link.target)) await openWebLink(link.target, shiftHeld());
    else toast({ type: "error", title: "Could not open the link", description: link.target });
  };

  const addToChat = async () => {
    const part = await untracked(view)?.selection();
    if (!part?.text.trim()) return;
    const lines = part.firstLine === part.lastLine ? `line ${part.firstLine}` : `lines ${part.firstLine}-${part.lastLine}`;
    putContext(draftKey({ chat: props.chat, server: props.home.server, projectId: props.home.project }), {
      kind: "terminal",
      id: contextId(),
      label: `${props.label} ${lines}`,
      terminalId: props.terminal,
      terminalLabel: props.label,
      lineStart: part.firstLine,
      lineEnd: part.lastLine,
      text: part.text.slice(0, contextLimits.excerpt),
    });
    if (!onPhone()) return;
    untracked(view)?.deselect();
    toast({ type: "success", title: "Added to your message" });
  };

  const menu = (): MenuEntry[] => [
    { label: "Add to chat", icon: "message-square-plus", disabled: !selected(), onSelect: () => void addToChat() },
    { label: "Copy", icon: "copy", keys: "ctrl+shift+c", disabled: !selected(), onSelect: () => view()?.copy() },
    { label: "Paste", icon: "clipboard", keys: "ctrl+shift+v", disabled: over() !== null, onSelect: () => view()?.paste() },
    { label: "Select all", keys: "ctrl+shift+a", onSelect: () => view()?.selectAll() },
    "separator",
    { label: "Find", icon: "search", keys: "ctrl+shift+f", onSelect: openFind },
    { label: "Jump to latest", icon: "arrow-down", keys: "ctrl+shift+end", onSelect: () => view()?.jumpToEnd() },
    { label: "Clear", icon: "eraser", onSelect: () => view()?.clear() },
    "separator",
    { label: "Restart", icon: "refresh-cw", onSelect: () => view()?.restart() },
    { label: "Close", icon: "trash-2", destructive: true, onSelect: () => props.onClose() },
  ];

  const screen = (
    <View class="min-h-0 flex-1">
      <TerminalView
        class="min-h-0 flex-1"
        ref={view.set}
        server={props.home.server}
        thread={props.home.thread}
        project={props.home.project}
        terminal={props.terminal}
        fontFamily={terminalFont().fontFamily ?? null}
        fontSize={onPhone() ? phoneText.now().size : terminalFont().fontSize}
        accessibilityLabel={props.label}
        onState={state.set}
        onLink={(link) => void open(link)}
        onSelection={(event) => selected.set(event.selected)}
        onHeld={held.set}
        onFind={found.set}
        onFindRequest={openFind}
        onFailure={(event) => toast({ type: "error", title: event.title, description: event.message })}
      />
    </View>
  );

  return (
    <View class="min-h-0 min-w-0 flex-1" onLayout={(event) => placed.set(event.bounds.size.height > 0)}>
      {/* A finger that rests on a terminal selects; what can be done is in the row of keys and the header. */}
      {onPhone() ? screen : <ContextMenu items={menu()} trigger={screen} />}
      <If when={slow() && starting()}>
        <View class="pointer-events-none absolute inset-0 items-center justify-center">
          <Text class="text-sm text-muted-foreground">{state().status === "connecting" ? "Connecting…" : "Starting the shell…"}</Text>
        </View>
      </If>
      <If when={over()}>
        {(end) => (
          <View class="flex-row items-center gap-2 border-t border-border bg-card px-3 py-1.5" role="status">
            <View class="min-w-0 flex-1" selectable>
              <Text class="text-xs text-foreground">{end().text}</Text>
            </View>
            <Button variant="outline" size="xs" label={end().again} onPress={() => view()?.restart()} />
            <Button variant="ghost" size="xs" label="Close" onPress={() => props.onClose()} />
          </View>
        )}
      </If>
      <If when={finding()}>
        <FindBar
          found={found()}
          ref={(input) => (field = input)}
          onQuery={(query) => view()?.find(query)}
          onStep={(older) => view()?.findNext(older)}
          onClose={closeFind}
        />
      </If>
      <If when={onPhone() && !over()}>
        <KeyRow
          view={view()}
          held={held()}
          selected={selected()}
          onHold={(next) => {
            held.set(next);
            untracked(view)?.hold(next.ctrl, next.alt);
          }}
          onAddToChat={() => void addToChat()}
        />
      </If>
    </View>
  );
}
