// The browser: pages of a browser that runs on the server, in the right panel and floating over the chat.
import { computed, untracked, View } from "nsh";
import { provideKeyContext, registerCommands, activateSurface, openSurface, panel, panelKey, setPanelOpen, type ChatProps, type ChatRef, type PanelProps } from "../../shell/api";
import { onPhone, Spinner } from "../../ui";
import { Panel } from "./panel";
import { Players } from "./player";
import { reportProfiles } from "./profiles";
import { floating, session, showInPanel, startSession, type Home, type Session } from "./state";

export function PreviewPanel(props: PanelProps) {
  return (
    <>
      <If when={!session()}>
        <View class="flex-1 items-center justify-center">
          <Spinner label="Opening the browser" tone="muted" />
        </View>
      </If>
      <Each of={session() ? [session()!] : []} key={(session: Session) => `${session.home.key}/${session.home.thread}`}>
        {(session) => <Panel session={session()} surface={props.surface} />}
      </Each>
    </>
  );
}

/** Shows the tab used last, or opens one. */
function toggle() {
  const { open, active, surfaces } = untracked(panel);
  const tabs = surfaces.filter((surface) => surface.kind === "preview");
  if (open && tabs.some((surface) => surface.id === active)) return setPanelOpen(false);
  const last = tabs.find((surface) => surface.id === active) ?? tabs.at(-1);
  if (!last) return openSurface("preview");
  activateSurface(last.id);
  setPanelOpen(true);
}

/** The browser of a side chat: what its agent opens floats over the chat it is beside. */
function Beside(props: { of: string; chat: ChatRef; project: string | null }) {
  const session = untracked(() => startSession({ key: props.of, chat: props.chat, server: props.chat.server, thread: props.chat.thread, project: props.project }, true));
  return (
    <If when={floating(session.home)}>
      <Players session={session} float={floating(session.home)} />
    </If>
  );
}

function Host(props: { home: Omit<Home, "chat">; chat: ChatRef | null }) {
  const session = startSession({
    ...untracked(() => props.home),
    // A new chat gets one when it is sent.
    get chat() {
      return untracked(() => props.chat);
    },
  });
  provideKeyContext("previewOpen", () => panel().open && panel().surfaces.some((surface) => surface.id === panel().active && surface.kind === "preview"));
  registerCommands([{ id: "preview.toggle", title: "Toggle browser", icon: "globe", run: toggle }]);
  const beside = () => panel().surfaces.flatMap((surface) => (surface.kind === "thread" && surface.chat ? [surface.chat] : []));
  return (
    // A phone has no room for a second page beside the chat.
    <If when={!onPhone()}>
      <>
        <If when={floating(session.home)}>
          <Players session={session} float={floating(session.home)} />
        </If>
        <Each of={beside()} key={(chat) => `${chat.server}/${chat.thread}`}>
          {(chat) => <Beside of={session.home.key} chat={chat()} project={session.home.project} />}
        </Each>
      </>
    </If>
  );
}

/** The browser of the chat on screen, for as long as it is: follows its tabs and lets one float over it. */
export function BrowserHost(props: ChatProps) {
  reportProfiles();
  const home = computed((): Omit<Home, "chat"> | null => {
    const key = panelKey();
    const { chat, server, projectId } = props;
    return key === null ? null : { key, server, project: projectId, thread: chat?.thread ?? `new-${projectId ?? "chat"}` };
  });
  return (
    <Each of={home() ? [home()!] : []} key={(home) => `${home.key}/${home.thread}/${home.project}`}>
      {(home) => <Host home={home()} chat={props.chat} />}
    </Each>
  );
}

/** Opens an address in a new tab of the chat on screen. False without one there. */
export function openInBrowser(url: string): boolean {
  const here = untracked(session);
  if (!here) return false;
  void here.open({ url }).then((tab) => {
    if (tab) showInPanel(here.home, tab, url.replace(/^https?:\/\//, "").replace(/^\/api\/assets\/.*\//, ""));
  });
  return true;
}

/** Where the browser of the chat on screen runs, also of one that is not sent yet. Reactive. */
export const browserServer = () => session()?.home.server ?? null;
