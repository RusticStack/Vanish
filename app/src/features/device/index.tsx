// Android emulators and phones of the server's computer, in the right panel and floating over the chat.
import { untracked, View } from "nsh";
import { activateSurface, chatHomes, chatsBeside, homeKey, openSurface, panel, registerCommands, setPanelOpen, type ChatHome, type ChatProps, type ChatRef, type PanelProps } from "../../shell/api";
import { Spinner } from "../../ui";
import { DeviceTab } from "./device";
import { DeviceList } from "./list";
import { Players } from "./player";
import { KIND, session, startSession, type Session } from "./state";

const Loading = (props: { label: string }) => (
  <View class="flex-1 items-center justify-center">
    <Spinner label={props.label} tone="muted" />
  </View>
);

function Panel(props: { session: Session; surface: PanelProps["surface"] }) {
  const device = () => (props.surface.resource === undefined ? undefined : props.session.find(props.surface.resource));
  return (
    <If when={props.surface.resource !== undefined} else={<DeviceList session={props.session} surface={props.surface} />}>
      <If when={device()} else={<Loading label={`Opening ${props.surface.title}`} />}>
        {(device) => <DeviceTab session={props.session} device={device()} />}
      </If>
    </If>
  );
}

export function DevicePanel(props: PanelProps) {
  return (
    <>
      <If when={!session()}>
        <Loading label="Looking for devices" />
      </If>
      <Each of={session() ? [session()!] : []} key={(session: Session) => `${homeKey(session.home)}/${props.surface.id}`}>
        {(session) => <Panel session={session()} surface={props.surface} />}
      </Each>
    </>
  );
}

/** Shows the device used last, or all of them. */
function toggle() {
  const { open, active, surfaces } = untracked(panel);
  const tabs = surfaces.filter((surface) => surface.kind === KIND);
  if (open && tabs.some((surface) => surface.id === active)) return setPanelOpen(false);
  const last = tabs.find((surface) => surface.id === active) ?? tabs.at(-1);
  if (!last) return openSurface(KIND);
  activateSurface(last.id);
  setPanelOpen(true);
}

/** The devices of a side chat. */
function Beside(props: { of: string; chat: ChatRef; project: string | null }) {
  const session = untracked(() => startSession({ key: props.of, chat: props.chat, server: props.chat.server, thread: props.chat.thread, project: props.project }, true));
  return <Players session={session} />;
}

function Host(props: { home: ChatHome }) {
  const session = startSession(untracked(() => props.home));
  registerCommands([{ id: "device.toggle", title: "Toggle devices", icon: "smartphone", run: toggle }]);
  return (
    <>
      <Players session={session} />
      <Each of={chatsBeside()} key={(chat) => `${chat.server}/${chat.thread}`}>
        {(chat) => <Beside of={session.home.key} chat={chat()} project={session.home.project} />}
      </Each>
    </>
  );
}

/** The devices of the chat on screen, for as long as it is: follows them and lets one float over it. */
export function DeviceHost(props: ChatProps) {
  const homes = chatHomes(props);
  return (
    <Each of={homes()} key={homeKey}>
      {(home) => <Host home={home()} />}
    </Each>
  );
}
