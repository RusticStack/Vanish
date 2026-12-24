// A chat in a window of its own, as the web app's pop-out.
import { effect, Text, View } from "nsh";
import { currentWindow, Window, windows } from "nsh/desktop";
import { Chat } from "../features/chat";
import { Button, EmptyState } from "../ui";
import { client, findThread, type ChatRef } from "./client";
import { showsChat } from "./front";
import { navigate } from "./navigation";
import { chatWindowId, focusMain } from "./notify";
import { Reply } from "./Reply";
import { Slot } from "./Slot";

/** Reactive. */
export const isPoppedOut = (chat: ChatRef) => windows().some((window) => window.id === chatWindowId(chat));

/** What the main window shows of a chat that is in a window of its own. */
export function PoppedOut(props: { chat: ChatRef }) {
  const window = () => Window.get(chatWindowId(props.chat));
  return (
    <EmptyState
      title="This thread is in its own window"
      actions={
        <>
          <Button size="sm" label="Bring back here" onPress={() => window()?.close()} />
          <Button variant="outline" size="sm" label="Show window" onPress={() => window()?.focus()} />
        </>
      }
    />
  );
}

/** Shows a popped-out chat in the main window again. */
export function bringBack(chat: ChatRef) {
  navigate({ name: "chat", chat });
  focusMain();
  Window.get(chatWindowId(chat))?.close();
}

function PopoutContent(props: { chat: ChatRef }) {
  const window = currentWindow();
  const { chat } = props;
  showsChat(window.id, chat);
  effect(() => {
    const title = findThread(chat)?.title;
    if (title) window.set({ title });
  });
  // A chat that is deleted or archived leaves the list of its server; one that never was in it says so.
  let listed = false;
  effect(() => {
    if (findThread(chat)) listed = true;
    else if (listed && client().connections().some((one) => one.server === chat.server && one.connected)) window.close();
  });
  return (
    <View class="flex-1 bg-background">
      <View class="h-10 flex-row items-center gap-2 pl-4" desktop={{ windowDrag: true }} style={{ paddingRight: window.titleBar().right + 4 }}>
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
          {findThread(props.chat)?.title ?? "Chat"}
        </Text>
        <Button variant="ghost" size="compact" icon="app-window" label="Return to main window" onPress={() => bringBack(chat)} />
      </View>
      <Slot name="Chat">
        <Chat chat={props.chat} server={props.chat.server} projectId={findThread(props.chat)?.projectId ?? null} />
        <Reply chat={props.chat} server={props.chat.server} projectId={findThread(props.chat)?.projectId ?? null} />
      </Slot>
    </View>
  );
}

export function popOut(chat: ChatRef) {
  Window.open(() => <PopoutContent chat={chat} />, {
    id: chatWindowId(chat),
    title: findThread(chat)?.title ?? "Vanish",
    titleBar: { style: "hidden", height: 40 },
    defaultSize: { width: 1080, height: 800 },
    minSize: { width: 480, height: 360 },
  }).focus();
}
