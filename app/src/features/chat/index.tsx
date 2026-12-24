// The chat: one conversation with an agent.
import { cleanup, computed, effect, keymap, signal, Text, untracked, View, type ViewRef } from "nsh";
import { currentWindow, focusedWindow } from "nsh/desktop";
import { ChatFeed, Live, type ChatClock } from "vanish-native";
import { chatKey, client, currentChat, findThread, focusRegion, focusWithin, navigate, registerCommands, registerRegion, replace, sameChat, setting, type ChatProps, type ChatRef, type Command } from "../../shell/api";
import { longAway } from "../../shell/away";
import { askedToFind } from "../../shell/find";
import { Button, cx, EmptyState, Icon, onPhone } from "../../ui";
import { announceTo } from "./announcer";
import { Find } from "./find";
import { GalleryDialog } from "./gallery";
import { jumps } from "./jump";
import { ErrorBanner, Minimap, ToEnd } from "./overlays";
import { LinkPullRequest } from "./pulls";
import { RewindDialog } from "./rewind";
import { selection, SelectionBar } from "./select";
import { sampleOf } from "./samples";
import { Timeline, type Position } from "./Timeline";
import { turnsOf } from "./turns";
import { once, openView, type ChatView } from "./view";
import { chatColumn, widths } from "./widths";

const clocks: Record<string, ChatClock> = { locale: "system", "12-hour": "12-hour", "24-hour": "24-hour" };

/** What the column keeps free on each side. */
const EDGE = 16;

// A chat that is here sooner shows no word about loading.
const PATIENCE = 400;

function Notice(props: { view: ChatView }) {
  const late = signal(false);
  const timer = setTimeout(() => late.set(true), PATIENCE);
  cleanup(() => clearTimeout(timer));
  const strange = computed(() => props.view.chat !== null && !client().connections().some((one) => one.server === props.view.chat!.server));
  const error = () => (strange() ? null : props.view.state().error);
  // Without a connection the message field says so.
  const offline = computed(() => client().connections().some((one) => one.server === props.view.chat?.server && !one.connected));
  return (
    <If when={!props.view.state().deleted} else={<EmptyState icon="message-square" title="Thread unavailable" description="This thread is no longer available." />}>
      <If when={strange()}>
        <EmptyState
          icon="message-square"
          title="Thread unavailable"
          description="This thread is on an environment this app is not connected to."
          actions={<Button variant="outline" size="sm" label={onPhone() ? "Open Computers" : "Open Environments"} onPress={() => navigate({ name: "settings", page: "connections" })} />}
        />
      </If>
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
      <If when={late() && !error() && !strange() && !offline()}>
        <View class={cx("mx-auto w-full select-none flex-row items-center gap-1.5 px-4 pt-6", widths[setting("chatWidth")])} role="status">
          <Icon name="refresh-cw" size="sm" />
          <Text class="text-xs text-muted-foreground">Loading messages...</Text>
        </View>
      </If>
    </If>
  );
}

/** A chat on screen in the window in front counts as read, also when its agent finishes there. */
function readWhileSeen(chat: ChatRef) {
  const window = currentWindow().id;
  // The state of its agent and not `unread`: a chat the user marks unread stays so while it is open.
  const status = computed(() => findThread(chat)?.status);
  effect(() => {
    status();
    if (focusedWindow()?.id === window) untracked(() => client().markRead(chat));
  });
}

function Open(props: { chat: ChatRef; embedded: boolean; focused: boolean }) {
  const chat = once(() => props.chat);
  const feed = Live.fixtures() ? ChatFeed.sample(sampleOf(chat)) : new ChatFeed(chat.server, chat.thread);
  const view = openView(chat, feed, once(() => props.embedded));
  cleanup(view.end);
  // Find also counts what is said between tool calls, which Zen hides.
  const calls = () => (view.finding() && setting("toolCallVisibility") === "zen" ? "hideAll" : setting("toolCallVisibility"));
  effect(() => feed.configure(clocks[setting("timestampFormat")]!, calls()));

  announceTo(view);
  jumps(view);

  const position = signal<Position | null>(null);
  const turns = turnsOf(view, position);
  const finding = view.finding;
  const linking = signal(false);
  const width = signal(0);
  const height = signal(0);
  let area: ViewRef | null = null;
  const inside = focusWithin();
  const selected = selection(view, () => area, inside.focused);
  if (!view.embedded) registerRegion("chat", () => area?.focus(), inside.focused);
  readWhileSeen(chat);
  const scrollKeys = { pageup: () => position()?.page(-1), pagedown: () => position()?.page(1), home: () => position()?.toStart(), end: () => position()?.toEnd() };
  effect(() => {
    if (inside.focused()) cleanup(keymap.bind(scrollKeys, { when: "always", overFocused: true, repeat: true }));
  });

  const commands: Command[] = [
    { id: "chat.find", title: "Find in current thread", icon: "text-search", run: () => (finding() ? view.refind.update((times) => times + 1) : finding.set(true)) },
    { id: "chat.toEnd", title: "Scroll to end", icon: "chevron-down", enabled: () => position()?.away() ?? false, run: () => position()?.toEnd() },
    { id: "thread.previousTurn", title: "Previous turn", icon: "chevron-up", enabled: () => turns.previous() !== null, run: () => turns.go(turns.previous()!) },
    { id: "thread.nextTurn", title: "Next turn", icon: "chevron-down", enabled: () => turns.next() !== null, run: () => turns.go(turns.next()!) },
    { id: "thread.linkPullRequest", title: "Link pull request to thread…", icon: "git-pull-request", run: () => linking.set(true) },
    selected.command,
  ];
  // A chat in the panel takes the shortcuts of the main one only while it has the focus.
  if (!view.embedded) registerCommands(commands);
  else
    effect(() => {
      if (props.focused) registerCommands(commands);
    });
  effect(() => {
    if (sameChat(askedToFind()?.chat, chat)) finding.set(true);
  });
  // Someone deleted it, here or elsewhere.
  effect(() => {
    if (view.state().deleted && !view.embedded && sameChat(once(currentChat), chat)) replace({ name: "home" });
  });

  const filled = computed(() => {
    const now = view.state();
    return view.rows.keys().length > 0 || now.hasEarlier || now.working || now.origin != null || now.needs != null || now.waiting != null || now.yours != null || now.rest != null;
  });
  // The keyboard is on the list itself, not on something in it.
  const own = signal(false);
  return (
    <View
      class="min-h-0 flex-1"
      onLayout={(event) => {
        width.set(event.bounds.size.width);
        view.column.set(Math.min(event.bounds.size.width - 2 * EDGE, chatColumn()));
        height.set(event.bounds.size.height);
      }}
    >
      <View
        ref={(node: ViewRef) => (area = node)}
        {...inside.handlers}
        class="min-h-0 flex-1 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        focusable
        selectable
        onFocus={() => own.set(true)}
        onBlur={() => own.set(false)}
        onKeyDown={(event) => {
          // Whoever types or pastes here writes to the agent.
          if (!own() || view.embedded || event.isComposing) return;
          const { control, alt, platform, altGraph } = event.modifiers;
          const types = event.key.length === 1 && !platform && (altGraph || (!control && !alt));
          if (types) focusRegion("composer", { text: event.key });
          else if (event.key.toLowerCase() === "v" && (control || platform) && !alt) focusRegion("composer", "paste");
        }}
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
            <Minimap view={view} turns={turns} room={Math.max(0, (width() - chatColumn()) / 2)} />
            {finding() ? null : <ToEnd view={view} position={at()} />}
          </>
        )}
      </If>
      {finding() ? <Find view={view} first={() => position()?.first() ?? null} onClose={() => finding.set(false)} /> : null}
      <SelectionBar of={selected} width={width()} height={height()} />
      <ErrorBanner view={view} />
      <GalleryDialog view={view} />
      <RewindDialog view={view} />
      <If when={linking()}><LinkPullRequest view={view} onClose={() => linking.set(false)} /></If>
    </View>
  );
}

export function Chat(props: ChatProps) {
  return (
    <Each of={props.chat && !longAway() ? [props.chat] : []} key={chatKey}>
      {(chat) => <Open chat={chat()} embedded={props.embedded ?? false} focused={props.focused ?? false} />}
    </Each>
  );
}
