// A chat on the phone, and a new one: the same chat and composer as on a desk, with the header
// and the room for the keyboard of a phone.
import { effect, keyboardFrame, safeArea, signal, View, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import { Chat } from "../../features/chat";
import { rowKey, sidebarData } from "../../features/sidebar/data";
import { threadEntries } from "../../features/sidebar/menus";
import { DeviceHost } from "../../features/device";
import { BrowserHost } from "../../features/preview";
import { ScriptCommands, ThreadPanel } from "../../features/thread-panel";
import { BottomSheet, Button, cx, focusRing, Menu, type MenuEntry } from "../../ui";
import { client, findProject, findThread, type ChatRef } from "../client";
import { runCommand } from "../commands";
import { commandEntry } from "../menu";
import type { Route } from "../navigation";
import { openSurface, panel } from "../panels";
import { NewThreadHero } from "../projects";
import { Reply } from "../Reply";
import { Slot } from "../Slot";
import { useStanding } from "./connection";
import { Page } from "./page";
import { surfacePages } from "./surfaces";

/** Ends above the keyboard, or above the system's bar while there is none. */
function AboveKeyboard(props: { children: JSX.Element }) {
  return (
    <View class="min-h-0 flex-1 pb-[env(keyboard-inset-height)]">
      {props.children}
      <View style={{ height: keyboardFrame().height > 0 ? 0 : safeArea().bottom }} />
    </View>
  );
}

/** What a thread's row offers; one that is folded away in the list still has the usual. */
function entriesOf(chat: ChatRef): readonly MenuEntry[] {
  const row = sidebarData().keys().includes(rowKey(chat)) ? sidebarData().row(rowKey(chat)).thread : null;
  const rest: MenuEntry[] = [commandEntry("preview.toggle", "Browser"), commandEntry("device.toggle", "Devices"), commandEntry("chat.find"), commandEntry("thread.openPullRequest"), "separator"];
  if (row) return [...rest, ...threadEntries(row)];
  return [...rest, commandEntry("thread.rename"), commandEntry("thread.pin"), commandEntry("thread.settle"), "separator", commandEntry("thread.delete")];
}

const serverName = (server: string) => client().connections().find((connection) => connection.server === server)?.label;

/** The folder, the branch and what else belongs to the chat. */
function About(props: { chat: ChatRef | null; server: string; projectId: string | null }) {
  const open = signal(false);
  // What it opened lies over the chat now, and back should lead there.
  effect(() => {
    if (surfacePages().length > 0) open.set(false);
  });
  return (
    <>
      <Button variant="ghost" size="icon-sm" icon="git-branch" accessibilityLabel="Branch, changes and scripts" expanded={open()} onPress={() => open.set(true)} />
      <BottomSheet open={open()} onOpenChange={open.set} title="This chat" padding="px-3">
        <ThreadPanel chat={props.chat} server={props.server} projectId={props.projectId} />
      </BottomSheet>
    </>
  );
}

export function ChatPage(props: { chat: ChatRef }) {
  const thread = () => findThread(props.chat);
  const projectId = () => thread()?.projectId ?? null;
  const several = () => client().connections().length > 1;
  const standing = useStanding();
  const subtitle = () => standing()?.text ?? [findProject(props.chat.server, projectId())?.title, several() && serverName(props.chat.server)].filter(Boolean).join(" · ");
  return (
    <Page
      title={thread()?.title ?? "Chat"}
      subtitle={subtitle()}
      wrap={(title) => (
        <Menu
          items={entriesOf(props.chat)}
          trigger={
            <Press class={cx("min-w-0 flex-1 rounded-lg", focusRing)} accessibilityLabel={`${thread()?.title ?? "Chat"}. Actions`}>
              {title}
            </Press>
          }
        />
      )}
      actions={
        <View class="flex-row">
          <If when={panel().surfaces.some((surface) => surface.kind === "preview")}>
            <Button variant="ghost" size="icon-sm" icon="globe" accessibilityLabel="Browser" onPress={() => void runCommand("preview.toggle")} />
          </If>
          <If when={panel().surfaces.some((surface) => surface.kind === "device")}>
            <Button variant="ghost" size="icon-sm" icon="smartphone" accessibilityLabel="Devices" onPress={() => void runCommand("device.toggle")} />
          </If>
          <Button variant="ghost" size="icon-sm" icon="files" accessibilityLabel="Files" onPress={() => openSurface("files")} />
          <About chat={props.chat} server={props.chat.server} projectId={projectId()} />
          <Button variant="ghost" size="icon-sm" icon="square-terminal" accessibilityLabel="Terminal" onPress={() => openSurface("terminal")} />
        </View>
      }
    >
      <AboveKeyboard>
        <Slot name="Chat"><Chat chat={props.chat} server={props.chat.server} projectId={projectId()} /></Slot>
        <Slot name="Composer"><Reply chat={props.chat} server={props.chat.server} projectId={projectId()} /></Slot>
      </AboveKeyboard>
      <ScriptCommands chat={props.chat} server={props.chat.server} projectId={projectId()} />
      <Slot name="Browser"><BrowserHost chat={props.chat} server={props.chat.server} projectId={projectId()} /></Slot>
      <Slot name="Devices"><DeviceHost chat={props.chat} server={props.chat.server} projectId={projectId()} /></Slot>
    </Page>
  );
}

export function DraftPage(props: { route: Extract<Route, { name: "draft" }> }) {
  return (
    <Page
      title="New chat"
      subtitle={client().connections().length > 1 ? serverName(props.route.server) : undefined}
      actions={<About chat={null} server={props.route.server} projectId={props.route.projectId} />}
    >
      <AboveKeyboard>
        <Slot name="New chat">
          <View class="min-h-0 flex-1 justify-center">
            <NewThreadHero server={props.route.server} projectId={props.route.projectId} />
          </View>
        </Slot>
        <Slot name="Composer"><Reply chat={null} server={props.route.server} projectId={props.route.projectId} /></Slot>
      </AboveKeyboard>
      <ScriptCommands chat={null} server={props.route.server} projectId={props.route.projectId} />
      <Slot name="Browser"><BrowserHost chat={null} server={props.route.server} projectId={props.route.projectId} /></Slot>
      <Slot name="Devices"><DeviceHost chat={null} server={props.route.server} projectId={props.route.projectId} /></Slot>
    </Page>
  );
}
