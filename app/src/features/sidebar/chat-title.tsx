// The open chat at the top of the window: where it came from, and its title with its menu.
import { cleanup, signal, Text, untracked, View, type Accessor, type JSX } from "nsh";
import { Live, ThreadOrigins, type ThreadOrigin } from "vanish-native";
import { chatKey, findThread, navigate, type ChatRef } from "../../shell/api";
import { openSurface } from "../../shell/panels";
import { cx, focusRing, Icon, Menu, tooltip } from "../../ui";
import { chatEntries } from "./menus";
import { RenameField } from "./rename-field";

function followOrigin(chat: ChatRef): Accessor<ThreadOrigin | null> {
  if (Live.fixtures()) {
    const from = findThread({ server: chat.server, thread: "queue" });
    return () => (chat.thread === "deploy" && from ? { kind: "fork", id: from.id, title: from.title, description: `Forked from ${from.title}` } : null);
  }
  const feed = new ThreadOrigins(chat.server, chat.thread);
  const origin = signal(feed.now());
  const stop = feed.onChange(() => origin.set(feed.now()));
  cleanup(() => {
    stop();
    feed.dispose();
  });
  return origin;
}

/** A name before the title. With `onPress` it leads somewhere, and `hint` says where. */
export function Crumb(props: { label: string; hint?: string; class?: string; onPress?: () => void; children?: JSX.Element }) {
  const leads = () => props.onPress !== undefined;
  return (
    <>
      <View
        class={cx("group min-w-0 shrink flex-row items-center gap-2 rounded-sm", focusRing, props.class)}
        role={leads() ? "link" : undefined}
        focusable={leads()}
        accessible={leads()}
        accessibilityLabel={leads() ? props.hint : undefined}
        tooltip={leads() && props.hint ? tooltip(props.hint) : undefined}
        onPress={leads() ? () => props.onPress?.() : undefined}
      >
        {props.children}
        <Text class={cx("min-w-0 shrink truncate text-sm text-muted-foreground", leads() && "group-hover:text-foreground")}>{props.label}</Text>
      </View>
      <Text class="shrink-0 text-sm text-muted-foreground">/</Text>
    </>
  );
}

function open(server: string, origin: ThreadOrigin) {
  if (origin.kind === "workflow") openSurface("workflow-run", { resource: origin.id, title: origin.title });
  else navigate({ name: "chat", chat: { server: origin.server ?? server, thread: origin.id } });
}

/** The key of the chat whose title is being typed. */
export const titleTyped = signal<string | null>(null);

function Shown(props: { chat: ChatRef }) {
  const chat = untracked(() => props.chat);
  const origin = followOrigin(chat);
  const title = () => findThread(chat)?.title ?? "Chat";
  const menu = signal(false);
  const key = chatKey(chat);
  const rename = () => titleTyped.set(key);
  cleanup(() => untracked(titleTyped) === key && titleTyped.set(null));
  return (
    <>
      <If when={origin()}>{(from) => <Crumb class="max-w-56" label={from().title} hint={from().description} onPress={() => open(chat.server, from())} />}</If>
      <If
        when={titleTyped() === key}
        else={
          <Menu
            open={menu()}
            onOpenChange={menu.set}
            items={chatEntries(chat, rename)}
            trigger={
              <View
                class={cx("group min-w-0 shrink flex-row items-center gap-1 rounded-sm", focusRing)}
                role="button"
                focusable
                accessibilityLabel={`Thread actions for ${title()}`}
                accessibilityState={{ hasPopup: true, expanded: menu() }}
                tooltip={tooltip(title())}
                onPress={(event) => {
                  if (event.clickCount !== 2) return menu.set(!untracked(menu));
                  menu.set(false);
                  rename();
                }}
              >
                <Text class="min-w-0 shrink truncate text-sm font-semibold text-foreground" role="header">{title()}</Text>
                <Icon name="chevron-down" size="sm" class={cx("group-hover:opacity-100 group-focus-visible:opacity-100", menu() ? "opacity-100" : "opacity-0")} />
              </View>
            }
          />
        }
      >
        <View class="w-90">
          <RenameField chat={chat} title={title()} onDone={() => titleTyped.set(null)} />
        </View>
      </If>
    </>
  );
}

/** Its right click is up to the bar around it, which has the same menu. */
export function ChatTitle(props: { chat: ChatRef }) {
  return <Each of={[props.chat]} key={chatKey}>{(chat) => <Shown chat={chat()} />}</Each>;
}
