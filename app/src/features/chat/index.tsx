// The chat: one conversation with an agent.
import { cleanup, computed, effect, keymap, signal, Text, View, type ViewRef } from "nsh";
import { ChatFeed, Live, type ChatClock } from "vanish-native";
import { chatKey, focusWithin, keyContext, registerCommands, registerRegion, setting, type ChatProps, type ChatRef, type Command } from "../../shell/api";
import { Button, cx, EmptyState, Icon } from "../../ui";
import { announceTo } from "./announcer";
import { Find } from "./find";
import { GalleryDialog } from "./images";
import { ErrorBanner, Minimap, ToEnd } from "./overlays";
import { RewindDialog } from "./rewind";
import { selection, SelectionBar } from "./select";
import { sampleOf } from "./samples";
import { Timeline, type Position } from "./Timeline";
import { once, openView, type ChatView } from "./view";
import { widths } from "./widths";

const clocks: Record<string, ChatClock> = { locale: "system", "12-hour": "12-hour", "24-hour": "24-hour" };

// A chat that is here sooner shows no word about loading.
const PATIENCE = 400;

function Notice(props: { view: ChatView }) {
  const late = signal(false);
  const timer = setTimeout(() => late.set(true), PATIENCE);
  cleanup(() => clearTimeout(timer));
  const error = () => props.view.state().error;
  return (
    <If when={!props.view.state().deleted} else={<EmptyState icon="message-square" title="Thread unavailable" description="This thread is no longer available." />}>
      <If when={error()}>
        {(error) => (
          <EmptyState
            title="Could not load this thread"
            description={error()}
            icon="circle-alert"
            actions={<Button variant="outline" size="sm" icon="rotate-ccw" label="Try again" onPress={() => props.view.feed.reload()} />}
          />
        )}
      </If>
      <If when={late() && !error()}>
        <View class={cx("mx-auto w-full select-none flex-row items-center gap-1.5 px-4 pt-6", widths[setting("chatWidth")])} role="status">
          <Icon name="refresh-cw" size="sm" />
          <Text class="text-xs text-muted-foreground">Loading messages...</Text>
        </View>
      </If>
    </If>
  );
}

function Open(props: { chat: ChatRef; embedded: boolean }) {
  const chat = once(() => props.chat);
  const feed = Live.fixtures() ? ChatFeed.sample(sampleOf(chat)) : new ChatFeed(chat.server, chat.thread);
  cleanup(() => feed.dispose());
  const view = openView(chat, feed, once(() => props.embedded));
  effect(() => feed.configure(clocks[setting("timestampFormat")]!, setting("toolCallVisibility")));

  announceTo(view);

  const position = signal<Position | null>(null);
  const finding = signal(false);
  const width = signal(0);
  const column = () => ({ comfortable: 736, wide: 1152, full: Infinity })[setting("chatWidth")];
  const height = signal(0);
  let area: ViewRef | null = null;
  const selected = selection(view, () => area);
  if (!view.embedded) registerRegion("chat", () => area?.focus());
  const inside = focusWithin();
  const scrollKeys = { pageup: () => position()?.page(-1), pagedown: () => position()?.page(1) };
  const endKeys = { home: () => position()?.toStart(), end: () => position()?.toEnd() };
  const bind = (keys: Record<string, () => void>) => cleanup(keymap.bind(keys, { when: "always", overFocused: true, repeat: true }));
  // The page keys turn the chat while the user writes; Home and End only in an empty message.
  effect(() => {
    const writing = !view.embedded && keyContext("composerFocus");
    if (!inside.focused() && !writing) return;
    bind(scrollKeys);
    if (!writing || keyContext("composerEmpty")) bind(endKeys);
  });

  const turn = (step: -1 | 1) => {
    const marks = view.marks();
    const order = view.rows.keys();
    const at = order.indexOf(position()?.first() ?? "");
    const found = step < 0 ? marks.filter((mark) => order.indexOf(mark.key) < at).at(-1) : marks.find((mark) => order.indexOf(mark.key) > at + 1);
    if (found) view.goTo(found.key);
  };
  const commands: Command[] = [
    { id: "chat.find", title: "Find in current thread", icon: "text-search", run: () => (finding() ? view.refind.update((times) => times + 1) : finding.set(true)) },
    { id: "chat.toEnd", title: "Scroll to end", icon: "chevron-down", enabled: () => position()?.away() ?? false, run: () => position()?.toEnd() },
    { id: "thread.previousTurn", title: "Previous turn", icon: "chevron-up", enabled: () => view.marks().length > 1, run: () => turn(-1) },
    { id: "thread.nextTurn", title: "Next turn", icon: "chevron-down", enabled: () => view.marks().length > 1, run: () => turn(1) },
    selected.command,
  ];
  // A chat in the panel takes the shortcuts of the main one only while it has the focus.
  if (!view.embedded) registerCommands(commands);
  else
    effect(() => {
      if (inside.focused()) registerCommands(commands);
    });

  const filled = computed(() => view.rows.keys().length > 0 || view.state().hasEarlier || view.state().working || view.state().parent != null);
  return (
    <View
      class="min-h-0 flex-1"
      onLayout={(event) => {
        width.set(event.bounds.size.width);
        height.set(event.bounds.size.height);
      }}
    >
      <View
        ref={(node: ViewRef) => (area = node)}
        {...inside.handlers}
        class="min-h-0 flex-1 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        focusable
        selectable
        onSelectionChange={(event) => selected.selected.set(event.text ? event : null)}
      >
        <If when={view.state().loaded && !view.state().deleted} else={<Notice view={view} />}>
          <If when={filled()} else={<EmptyState icon="message-square" title="No messages yet" description="Send a message to start the conversation." />}>
            <Timeline view={view} onReady={position.set} />
          </If>
        </If>
      </View>
      <If when={position()}>
        {(at) => (
          <>
            <Minimap view={view} position={at()} room={(width() - column()) / 2} />
            {finding() ? null : <ToEnd position={at()} />}
          </>
        )}
      </If>
      {finding() ? <Find view={view} first={() => position()?.first() ?? null} onClose={() => finding.set(false)} /> : null}
      <SelectionBar of={selected} width={width()} height={height()} />
      <ErrorBanner view={view} />
      <GalleryDialog view={view} />
      <RewindDialog view={view} />
    </View>
  );
}

export function Chat(props: ChatProps) {
  return (
    <Each of={props.chat ? [props.chat] : []} key={chatKey}>
      {(chat) => <Open chat={chat()} embedded={props.embedded ?? false} />}
    </Each>
  );
}
