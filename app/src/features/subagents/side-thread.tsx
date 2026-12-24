// The line above the messages of a side chat or of an agent's chat, with its state and actions.
import { cleanup, computed, effect, linkedSignal, signal, Text, untracked, View, type Accessor } from "nsh";
import { Live, SideThreadFeed, type SideThread } from "vanish-native";
import { attempt, client, confirm, navigate, setting, type ChatRef } from "../../shell/api";
import { addChatToMessage } from "../../shell/composer";
import { closeSurfaces, openSurface, panel } from "../../shell/panels";
import { Button, cx } from "../../ui";
import { fixtureSideThread } from "./fixture";
import { Elapsed, inks, Mark, stopLabel, stopRow, timed } from "./parts";

export type { SideThread } from "vanish-native";

/** What a chat is to the one it belongs to; null for a chat of its own. */
export interface Side {
  state: Accessor<SideThread | null>;
  stop(): Promise<void>;
}

/** Follows whichever chat is shown while the caller lives. */
export function followSide(chat: Accessor<ChatRef | null>): Side {
  const feed = computed(() => {
    const shown = chat();
    return shown && !Live.fixtures() ? new SideThreadFeed(shown.server, shown.thread) : null;
  });
  const state = linkedSignal<SideThread | null>(() => {
    const shown = chat();
    return shown && Live.fixtures() ? fixtureSideThread(shown) : (feed()?.now() ?? null);
  });
  effect(() => {
    const followed = feed();
    if (!followed) return;
    const stop = followed.onChange(() => state.set(followed.now()));
    cleanup(() => {
      stop();
      followed.dispose();
    });
  });
  return { state, stop: async () => untracked(feed)?.stop() };
}

function AgentState(props: { side: SideThread }) {
  const row = () => props.side.row;
  return (
    <View class="shrink-0 flex-row items-center gap-1">
      <Text class={cx("text-2xs", row().tone === "done" ? "text-muted-foreground" : inks[row().tone])}>{row().attention ?? row().status}</Text>
      <If when={timed(row())}><Text class="text-2xs text-muted-foreground">·</Text></If>
      <Elapsed row={row()} />
    </View>
  );
}

function StopButton(props: { row: SideThread["row"]; stop: () => Promise<void> }) {
  const stopping = signal(false);
  const stop = async () => {
    stopping.set(true);
    await stopRow(props.row, props.stop);
    stopping.set(false);
  };
  return <Button size="icon-xs" variant="ghost-muted" icon="square" loading={stopping()} hint={stopLabel(props.row)} onPress={() => void stop()} />;
}

/** The line above the messages in a tab of the right panel. */
export function SideThreadHeader(props: { chat: ChatRef; surface: string; side: Side }) {
  const remove = async () => {
    const chat = untracked(() => props.chat);
    const title = untracked(props.side.state)?.row.title ?? "";
    const surface = untracked(() => props.surface);
    if (setting("confirmThreadDelete") && !(await confirm({ title: `Delete side chat “${title}”?`, description: "This permanently clears its conversation history.", confirmLabel: "Delete", destructive: true }))) return;
    if (await attempt("Could not delete the side chat", client().deleteThread(chat))) closeSurfaces([surface]);
  };
  const listed = () => panel().surfaces.some((surface) => surface.kind === "subagents");
  return (
    <If when={props.side.state()}>
      {(side) => (
        <View class="h-9 shrink-0 flex-row items-center gap-1.5 border-b border-border pl-2 pr-1.5">
          <If when={side().row.kind !== "sideChat" && listed()}>
            <Button size="icon-xs" variant="ghost-muted" icon="arrow-left" hint="Back to subagents" onPress={() => openSurface("subagents")} />
          </If>
          <Mark row={side().row} class="border-background" />
          <Text class="ml-1 min-w-0 flex-1 truncate text-xs font-medium text-foreground" role="header">{side().row.title}</Text>
          <If when={side().row.kind !== "sideChat"}><AgentState side={side()} /></If>
          <If when={side().row.kind === "sideChat"}>
            <Button
              size="xs"
              variant="ghost"
              label="Add to chat"
              hint={side().used ? "Adds this side chat to the main thread's next message." : "Available after the first message."}
              disabled={!side().used}
              onPress={() => addChatToMessage({ server: props.chat.server, thread: side().parent }, props.chat, side().row.title)}
            />
          </If>
          <If when={side().row.stops != null}><StopButton row={side().row} stop={props.side.stop} /></If>
          <Button size="icon-xs" variant="ghost-muted" icon="arrow-up-right" hint="Open in main view" onPress={() => navigate({ name: "chat", chat: props.chat })} />
          <If when={side().row.kind === "sideChat"}><Button size="icon-xs" variant="ghost-muted" icon="trash-2" hint="Delete side chat" onPress={() => void remove()} /></If>
        </View>
      )}
    </If>
  );
}
