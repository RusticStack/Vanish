// The main area: its top bar, the page or chat, and the terminal drawer under it.
import { computed, signal, Text, untracked, View, windowSize, type JSX } from "nsh";
import { titleBar } from "nsh/desktop";
import { Chat } from "../features/chat";
import { BrowserHost } from "../features/preview";
import { SettingsActions, SettingsContent } from "../features/settings";
import { chatEntries, ChatTitle, Crumb, titleTyped } from "../features/sidebar";
import { TerminalDrawer } from "../features/terminal";
import { ScriptCommands, ThreadPanel } from "../features/thread-panel";
import { UsageBar, UsagePage } from "../features/usage";
import { WorkflowsBar, WorkflowsPage } from "../features/workflows";
import { Button, ContextMenu, Split, SplitPanel, type MenuEntry } from "../ui";
import { chatColumn } from "./appearance";
import { chatKey, client, findProject, findThread, sameChat, type ChatRef, type Project } from "./client";
import { runCommand } from "./commands";
import { GalleryPage } from "./GalleryPage";
import { shortcutFor } from "./keys/engine";
import { PullRequestBadge } from "./PullRequestBadge";
import { currentChat, navigate, route } from "./navigation";
import { panel } from "./panels";
import { isPoppedOut, PoppedOut } from "./popout";
import { openProjectSettings } from "./project-settings";
import { hasNoProjects, NewThreadHero, NoProjects, ProjectMark } from "./projects";
import { Reply } from "./Reply";
import { ServerNotice } from "./ServerNotice";
import { setSetting, setting } from "./settings";
import { settingsLabel } from "./settings-nav";
import { BrandCorner } from "./SidebarFrame";
import { Slot } from "./Slot";
import { startNewChat } from "./unsent";

/** What a chat or draft route shows: the draft of `home` is in the first project. It changes
 *  only with what it names, not with every change of the thread. */
const chatTarget = computed<{ chat: ChatRef | null; server: string; projectId: string | null } | null>(() => {
  const at = route();
  if (at.name === "chat") return { chat: at.chat, server: at.chat.server, projectId: findThread(at.chat)?.projectId ?? null };
  if (at.name === "draft") return { chat: null, server: at.server, projectId: at.projectId };
  if (at.name !== "home") return null;
  const project = client().projects()[0];
  return { chat: null, server: project?.server ?? client().connections()[0]?.server ?? "local", projectId: project?.id ?? null };
}, { equals: (a, b) => a === b || (a !== null && b !== null && sameChat(a.chat, b.chat) && a.server === b.server && a.projectId === b.projectId) });

/** Nothing to write to yet; a chat without a project has a route of its own. */
const bare = computed(() => route().name === "home" && hasNoProjects());

const pageTitles = { workflows: "Workflows", usage: "Usage", gallery: "Control gallery" } as const;

/** Pages whose bar has more than a title. */
const ownBars = { workflows: WorkflowsBar, usage: UsageBar } as const;
const ownBar = () => {
  const { name } = route();
  return name === "workflows" || name === "usage" ? name : null;
};

function Title() {
  const at = () => route();
  const target = chatTarget;
  const project = () => {
    const to = target();
    return to ? findProject(to.server, to.projectId) : undefined;
  };
  const name = () => {
    const current = at();
    if (current.name === "settings") return settingsLabel(current.page);
    if (current.name === "chat") return "";
    if (current.name === "draft" || current.name === "home") return "New thread";
    return pageTitles[current.name];
  };
  const chat = () => target()?.chat ?? null;
  const newThread = (project: Project) => void startNewChat({ server: project.server, projectId: project.id });
  const menu = (): MenuEntry[] => {
    const open = chat();
    if (open) return chatEntries(open, () => titleTyped.set(chatKey(open)));
    const shown = project();
    return shown ? [{ label: "Project settings", icon: "settings", onSelect: () => openProjectSettings(shown.server, shown.id) }] : [];
  };
  return (
    <ContextMenu
      disabled={!chat() && !project()}
      items={menu()}
      trigger={
        <View class="min-w-0 shrink flex-row items-center gap-2">
          <If when={at().name === "settings"}><Crumb label="Settings" /></If>
          <If when={project()}>
            {(shown) => (
              <Crumb label={shown().title} hint={`New thread in ${shown().title}`} onPress={chat() ? () => newThread(shown()) : undefined}>
                <ProjectMark server={shown().server} project={shown().id} title={shown().title} />
              </Crumb>
            )}
          </If>
          <If when={chat()} else={<Text class="min-w-0 shrink truncate text-sm font-semibold text-foreground" role="header">{name()}</Text>}>
            {(open) => <ChatTitle chat={open()} />}
          </If>
        </View>
      }
    />
  );
}

/** `rightmost`: no panel beside it, so this bar keeps clear of the window's buttons. */
function TopBar(props: { rightmost: boolean }) {
  const settingsPage = () => {
    const at = route();
    return at.name === "settings" ? at.page : null;
  };
  const openThread = () => (currentChat() ? findThread(currentChat()!) : undefined);
  return (
    <View
      class="flex-row items-center gap-2"
      desktop={{ windowDrag: true }}
      style={{ height: titleBar().height || 40, paddingLeft: setting("sidebarOpen") ? 20 : 8, paddingRight: props.rightmost ? titleBar().right + 8 : 8 }}
    >
      <If when={!setting("sidebarOpen")}>
        <BrandCorner />
      </If>
      <Each of={[ownBar()]} key={(name) => name}>
        {(name) => {
          const own = untracked(name);
          const Bar = own ? ownBars[own] : Title;
          return <Bar />;
        }}
      </Each>
      <If when={openThread()?.pullRequest}>
        {(pullRequest) => (
          <View>
            <PullRequestBadge pullRequest={pullRequest()} />
          </View>
        )}
      </If>
      <If when={!ownBar()}>
        <View class="flex-1" />
      </If>
      <If when={settingsPage()}>{(page) => <SettingsActions page={page()} />}</If>
      <If when={chatTarget() !== null && !bare() && !panel().open}>
        <Button
          variant="ghost"
          size="icon-sm"
          icon="panels-top-left"
          accessibilityLabel="Toggle thread panel"
          hint="Toggle thread panel"
          keys={shortcutFor("threadPanel.toggle")}
          selected={setting("threadPanelOpen")}
          onPress={() => runCommand("threadPanel.toggle")}
        />
      </If>
      <If when={chatTarget() !== null && props.rightmost}>
        <View class="flex-row items-center gap-1">
          <Button variant="ghost" size="icon-sm" icon="panel-bottom" accessibilityLabel="Toggle terminal" hint="Toggle terminal" keys={shortcutFor("terminal.toggle")} selected={panel().terminal} onPress={() => runCommand("terminal.toggle")} />
          <Button variant="ghost" size="icon-sm" icon="panel-right" accessibilityLabel="Toggle right panel" hint="Toggle right panel" keys={shortcutFor("rightPanel.toggle")} selected={panel().open} onPress={() => runCommand("rightPanel.toggle")} />
        </View>
      </If>
    </View>
  );
}

function Page(): JSX.Element {
  const at = () => route();
  const page = () => (at().name === "settings" ? (at() as { page: string }).page : at().name);
  return (
    <Each of={[page()]} key={(value) => value}>
      {() => {
        const current = route();
        switch (current.name) {
          case "workflows":
            return <Slot name="Workflows"><WorkflowsPage /></Slot>;
          case "usage":
            return <Slot name="Usage"><UsagePage /></Slot>;
          case "settings":
            return <Slot name="Settings"><SettingsContent page={current.page} /></Slot>;
          case "gallery":
            return <GalleryPage />;
          default:
            return null;
        }
      }}
    </Each>
  );
}

// The thread panel is a card beside the chat: how wide, how far from the edge and from the chat.
const CARD = 280;
const EDGE = 12;
const CLEAR = 32;
/** What the chat keeps on each side, and how narrow the card may make it. */
const PADDING = 48;
const NARROWEST = 640;

/** The room the chat gives up on the right. It stays in the middle while there is room for both. */
function besideCard(width: number) {
  const right = width - CARD - EDGE - CLEAR;
  const chat = Math.max(0, Math.min(chatColumn(), width - PADDING * 2, right - PADDING));
  const left = Math.max(PADDING, Math.min((width - chat) / 2, right - chat));
  return Math.max(0, width - left * 2 - chat);
}

function Body() {
  const width = signal(windowSize().width);
  const card = () => chatTarget() !== null && setting("threadPanelOpen") && !panel().open && width() >= PADDING + NARROWEST + CLEAR + CARD + EDGE;
  const away = computed(() => {
    const chat = chatTarget()?.chat;
    return chat && isPoppedOut(chat) ? chat : null;
  });
  return (
    <If when={bare() || away() ? null : chatTarget()} else={<If when={away()} else={<If when={bare()} else={<Page />}><NoProjects /></If>}>{(chat) => <PoppedOut chat={chat()} />}</If>}>
      {(target) => (
        // The chat and composer move over, so the card covers neither.
        <View class="min-h-0 flex-1" style={{ paddingRight: card() ? besideCard(width()) : 0 }} onLayout={(event) => width.set(event.bounds.size.width)}>
          <If
            when={target().chat !== null}
            else={
              <Slot name="New thread">
                <View class="flex-1 justify-end">
                  <NewThreadHero server={target().server} projectId={target().projectId} />
                </View>
              </Slot>
            }
          >
            <Slot name="Chat">
              <Chat chat={target().chat} server={target().server} projectId={target().projectId} />
            </Slot>
          </If>
          <Slot name="Composer">
            <Reply chat={target().chat} server={target().server} projectId={target().projectId} />
          </Slot>
          {/* A new chat keeps its question and composer in the middle. */}
          <If when={target().chat === null}>
            <View class="flex-1" />
          </If>
          <ScriptCommands chat={target().chat} server={target().server} projectId={target().projectId} />
          <If when={card()}>
            <View class="absolute bottom-2 right-3 top-2">
              <Slot name="Thread panel">
                <ThreadPanel chat={target().chat} server={target().server} projectId={target().projectId} />
              </Slot>
            </View>
          </If>
          <Slot name="Browser">
            <BrowserHost chat={target().chat} server={target().server} projectId={target().projectId} />
          </Slot>
        </View>
      )}
    </If>
  );
}

export function MainColumn(props: { rightmost: boolean }) {
  const terminal = () => panel().terminal && chatTarget() !== null;
  return (
    <View class="h-full min-w-0 flex-1 bg-background">
      <TopBar rightmost={props.rightmost} />
      <ServerNotice />
      <Split axis="vertical">
        <SplitPanel minSize={200}>
          <Body />
        </SplitPanel>
        <SplitPanel size={setting("terminalHeight")} minSize={180} fixed visible={terminal()} onResize={(event) => setSetting("terminalHeight", event.size)}>
          <If when={terminal()}>
            <View class="min-h-0 flex-1 border-t border-border" role="region" accessibilityLabel="Terminal drawer">
              <Slot name="Terminal">
                <TerminalDrawer chat={currentChat()} />
              </Slot>
            </View>
          </If>
        </SplitPanel>
      </Split>
    </View>
  );
}
