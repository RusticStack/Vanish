// The main area: its top bar, the page or chat, and the terminal drawer under it.
import { computed, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { titleBar } from "nsh/desktop";
import { SettingsActions, SettingsContent } from "../features/settings";
import { chatEntries, ChatTitle, Crumb, titleTyped } from "../features/sidebar";
import { UsageBar, UsagePage } from "../features/usage";
import { WorkflowsBar, WorkflowsPage } from "../features/workflows";
import { ContextMenu, type MenuEntry } from "../ui";
import { CardToggle, ChatPane, PanelButtons, useCard, WithDrawer, type Card, type Target } from "./chat-pane";
import { chatKey, client, findProject, findThread, sameChat, type Project } from "./client";
import { GalleryPage } from "./GalleryPage";
import { focusWithin } from "./keys/context";
import { PullRequestBadge } from "./PullRequestBadge";
import { currentChat, route } from "./navigation";
import { panelKey } from "./panels";
import { isPoppedOut, PoppedOut } from "./popout";
import { openProjectSettings } from "./project-settings";
import { hasNoProjects, NoProjects, ProjectMark } from "./projects";
import { registerRegion } from "./regions";
import { ServerNotice } from "./ServerNotice";
import { setting } from "./settings";
import { settingsLabel } from "./settings-nav";
import { BrandCorner } from "./SidebarFrame";
import { Slot } from "./Slot";
import { startNewChat } from "./unsent";

/** What a chat or draft route shows: the draft of `home` is in the first project. It changes
 *  only with what it names, not with every change of the thread. */
const chatTarget = computed<Target | null>(() => {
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
function TopBar(props: { rightmost: boolean; card: Card }) {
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
      <If when={panelKey() !== null && !bare()}>
        <CardToggle card={props.card} target={chatTarget()} />
      </If>
      <If when={panelKey() !== null && props.rightmost}>
        <PanelButtons />
      </If>
    </View>
  );
}

function Page(): JSX.Element {
  const at = () => route();
  const page = () => (at().name === "settings" ? (at() as { page: string }).page : at().name);
  let area: ViewRef | null = null;
  const inside = focusWithin();
  registerRegion("page", () => area?.focus(), inside.focused);
  return (
    <View
      ref={(node: ViewRef) => (area = node)}
      class="min-h-0 flex-1 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
      focusable
      role="region"
      accessibilityLabel="Page"
      {...inside.handlers}
    >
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
    </View>
  );
}

function Body(props: { card: Card }) {
  const away = computed(() => {
    const chat = chatTarget()?.chat;
    return chat && isPoppedOut(chat) ? chat : null;
  });
  return (
    <If when={bare() || away() ? null : chatTarget()} else={<If when={away()} else={<If when={bare()} else={<Page />}><NoProjects /></If>}>{(chat) => <PoppedOut chat={chat()} />}</If>}>
      {(target) => <ChatPane target={target()} card={props.card} />}
    </If>
  );
}

export function MainColumn(props: { rightmost: boolean }) {
  const card = useCard(() => panelKey() !== null && !bare());
  return (
    <View class="h-full min-w-0 flex-1 bg-background">
      <TopBar rightmost={props.rightmost} card={card} />
      <ServerNotice />
      <WithDrawer chat={currentChat()} there={panelKey() !== null}>
        <Body card={card} />
      </WithDrawer>
    </View>
  );
}
