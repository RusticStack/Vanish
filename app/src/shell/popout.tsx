// A chat in a window of its own, as the web app's pop-out.
import { Text, View } from "nsh";
import { currentWindow, Window, windows } from "nsh/desktop";
import { Chat } from "../features/chat";
import { Button, EmptyState } from "../ui";
import { findThread, type ChatRef } from "./client";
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

function PopoutContent(props: { chat: ChatRef }) {
  const window = currentWindow();
  const back = () => {
    navigate({ name: "chat", chat: props.chat });
    focusMain();
    window.close();
  };
  return (
    <View class="flex-1 bg-background">
      <View class="h-10 flex-row items-center gap-2 pl-4" desktop={{ windowDrag: true }} style={{ paddingRight: window.titleBar().right + 4 }}>
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
          {findThread(props.chat)?.title ?? "Chat"}
        </Text>
        <Button variant="ghost" size="compact" icon="app-window" label="Return to main window" onPress={back} />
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
