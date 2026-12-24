// The browser: pages of a browser that runs on the server, in the right panel and floating over the chat.
import { computed, untracked, View } from "nsh";
import { provideKeyContext, registerCommands, activateSurface, openSurface, panel, panelKey, setPanelOpen, type ChatProps, type PanelProps } from "../../shell/api";
import { newChat } from "../../shell/new-chat";
import { Spinner } from "../../ui";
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

function Host(props: { home: Home }) {
  const session = startSession(untracked(() => props.home));
  provideKeyContext("previewOpen", () => panel().open && panel().surfaces.some((surface) => surface.id === panel().active && surface.kind === "preview"));
  registerCommands([{ id: "preview.toggle", title: "Toggle browser", icon: "globe", run: toggle }]);
  return (
    <If when={floating(session.home)}>
      <Players session={session} float={floating(session.home)} />
    </If>
  );
}

/** The browser of the chat on screen, for as long as it is: follows its tabs and lets one float over it. */
export function BrowserHost(props: ChatProps) {
  reportProfiles();
  const home = computed((): Home | null => {
    const key = panelKey();
    const { chat, server, projectId } = props;
    return key === null ? null : { key, chat, server, project: projectId, thread: chat?.thread ?? newChat({ server, projectId }).thread };
  });
  return (
    <Each of={home() ? [home()!] : []} key={(home: Home) => `${home.key}/${home.thread}/${home.project}`}>
      {(home) => <Host home={home()} />}
    </Each>
  );
}

/** Opens an address in a new tab of the chat on screen. False without one there. */
export function openInBrowser(url: string): boolean {
  const here = untracked(session);
  if (!here) return false;
  void here.open({ url }).then((tab) => {
    if (tab) showInPanel(here.home, tab, url.replace(/^https?:\/\//, ""));
  });
  return true;
}
