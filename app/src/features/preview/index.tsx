// The browser: pages of a browser that runs on the server, in the right panel and floating over the chat.
import { untracked, View } from "nsh";
import { provideKeyContext, registerCommands, activateSurface, chatHomes, chatsBeside, homeKey, openSurface, panel, setPanelOpen, type ChatHome, type ChatProps, type ChatRef, type PanelProps } from "../../shell/api";
import { Spinner } from "../../ui";
import { Panel } from "./panel";
import { Players } from "./player";
import { reportProfiles } from "./profiles";
import { session, showInPanel, startSession, type Session } from "./state";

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
  const session = untracked(() => startSession({ key: props.of, chat: props.chat, server: props.chat.server, thread: props.chat.thread, project: props.project }, "beside"));
  return <Players session={session} />;
}

function Host(props: { home: ChatHome }) {
  const session = startSession(untracked(() => props.home));
  provideKeyContext("previewOpen", () => panel().open && panel().surfaces.some((surface) => surface.id === panel().active && surface.kind === "preview"));
  registerCommands([{ id: "preview.toggle", title: "Toggle browser", icon: "globe", run: toggle }]);
  return (
    <>
      <Players session={session} />
      <Each of={chatsBeside()} key={(chat) => `${chat.server}/${chat.thread}`}>
        {(chat) => <Beside of={session.home.key} chat={chat()} project={session.home.project} />}
      </Each>
    </>
  );
}

/** The browser of the chat on screen, for as long as it is: follows its tabs and lets one float over it. */
export function BrowserHost(props: ChatProps) {
  reportProfiles();
  const homes = chatHomes(props);
  return (
    <Each of={homes()} key={homeKey}>
      {(home) => <Host home={home()} />}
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
