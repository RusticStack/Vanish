// A chat in a window of its own.
import { effect, Text, untracked, View } from "nsh";
import { currentWindow, Window, windows } from "nsh/desktop";
import { FileDialog } from "../features/files";
import { Button, EmptyState, Split, SplitPanel, Toaster } from "../ui";
import { CardToggle, ChatPane, MAIN_BESIDE_PANEL, PanelButtons, PanelSheet, useCard, usePanelPlace, WithDrawer, type Target } from "./chat-pane";
import { client, findThread, type ChatRef } from "./client";
import { DialogHost } from "./dialogs";
import { popoutInFront, showsChat } from "./front";
import { GitDialogs } from "./git";
import { awaitsUse, used } from "./in-use";
import { navigate, route } from "./navigation";
import { chatWindowId, focusMain } from "./notify";
import { PanelsOf } from "./panels";
import { RightPanel } from "./RightPanel";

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

/** What a press in a popped-out chat opens shows in the window that has it, else in the main one. Call once. */
export function usePopouts() {
  let started = false;
  effect(() => {
    const to = route();
    untracked(() => {
      if (started && popoutInFront()) {
        const own = to.name === "chat" ? Window.get(chatWindowId(to.chat)) : null;
        if (own) own.focus();
        else focusMain();
      }
      started = true;
    });
  });
}

function Panes(props: { chat: ChatRef }) {
  const { chat } = props;
  const window = currentWindow();
  const target = (): Target => ({ chat, server: chat.server, projectId: findThread(chat)?.projectId ?? null });
  const card = useCard(() => true);
  const place = usePanelPlace(() => 0);
  return (
    <>
      <Split>
        <SplitPanel minSize={MAIN_BESIDE_PANEL} visible={!place.maximized()}>
          <View class="h-full min-w-0 flex-1 bg-background">
            <View
              class="h-10 flex-row items-center gap-2 pl-4"
              desktop={{ windowDrag: true }}
              style={{ paddingRight: place.beside() ? 8 : window.titleBar().right + 4 }}
            >
              <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
                {findThread(chat)?.title ?? "Chat"}
              </Text>
              <Button variant="ghost" size="icon-sm" icon="app-window" accessibilityLabel="Return to main window" hint="Return to main window" onPress={() => bringBack(chat)} />
              <CardToggle card={card} target={target()} />
              <If when={!place.beside()}>
                <PanelButtons />
              </If>
            </View>
            <WithDrawer chat={chat} there>
              <ChatPane target={target()} card={card} />
            </WithDrawer>
          </View>
        </SplitPanel>
        <SplitPanel
          size={place.size()}
          minSize={place.least}
          maxSize={place.most()}
          fixed={!place.maximized()}
          visible={place.beside()}
          onResize={(event) => place.resized(event.size)}
        >
          <If when={place.beside()}>
            <RightPanel />
          </If>
        </SplitPanel>
      </Split>
      <PanelSheet open={place.over()} />
    </>
  );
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
    <View class="flex-1 bg-background text-foreground" onKeyDown={used} onMouseMove={awaitsUse() ? used : undefined} onWheel={used}>
      <PanelsOf value={{ chat }}>
        <Panes chat={chat} />
      </PanelsOf>
      <GitDialogs />
      <DialogHost />
      <FileDialog />
      <Toaster />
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
