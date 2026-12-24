// The section Servers of the thread panel: what a terminal or the agent of the chat serves, such as
// a dev server.
import { cleanup, openUrl, signal, Text, untracked, View, type Accessor } from "nsh";
import { attempt, chatKey, modHeld, type ChatRef } from "../../shell/api";
import { openInBrowser } from "../../shell/browser";
import { Button, ContextMenu, cx, focusRing, Icon, onPhone, toast, type MenuEntry } from "../../ui";
import { closeHere, followServers, openHere, stopServer, type DevServer } from "./data";

const FIRST = 4;
const nameOf = (server: DevServer) => `localhost:${server.port}`;

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** `openedHere`: where a port of another computer answers on this one, once it was opened. */
function Line(props: { chat: ChatRef; server: DevServer; thisMachine: boolean; openedHere: string | undefined; onHere: (address: string | null) => void }) {
  const stopping = signal(false);
  // A phone shows them in the panel: its own browser would lose the way as soon as the app sleeps.
  const outside = () => props.thisMachine || !onPhone();
  const openOutside = async () => {
    let address = props.server.url;
    if (!props.thisMachine) {
      try {
        address = await openHere(props.chat.server, props.server);
      } catch (error) {
        toast({ type: "error", title: `Could not open port ${props.server.port}`, description: messageOf(error) });
        return;
      }
      props.onHere(address);
    }
    const { opened } = await openUrl(address).catch(() => ({ opened: false }));
    if (!opened) toast({ type: "error", title: "Could not open the browser", description: address });
  };
  const inPanel = () => {
    if (!openInBrowser(props.server.url) && outside()) void openOutside();
  };
  const open = () => (outside() && untracked(modHeld) ? void openOutside() : inPanel());
  const stop = async () => {
    stopping.set(true);
    await attempt(`Could not stop ${nameOf(props.server)}`, stopServer(props.chat.server, props.server));
    stopping.set(false);
  };
  const items = (): MenuEntry[] => [
    { label: "Open in side panel", icon: "panel-right", onSelect: inPanel },
    outside() && { label: "Open in browser", icon: "arrow-up-right", onSelect: () => void openOutside() },
    props.openedHere !== undefined && { label: "Close port on this computer", icon: "x", onSelect: () => props.onHere(null) },
    props.server.pid != null && "separator",
    props.server.pid != null && { label: `Stop ${nameOf(props.server)}`, icon: "square", destructive: true, onSelect: () => void stop() },
  ];
  return (
    <ContextMenu
      items={items()}
      trigger={
        <View
          class={cx("group min-h-10 flex-row items-center gap-2 rounded-md px-2 py-1 hover:bg-accent", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Open ${nameOf(props.server)}`}
          accessibilityValue={{ text: started(props.server) }}
          onPress={open}
        >
          <Icon name="globe" size="sm" />
          <View class="min-w-0 flex-1">
            <Text class="truncate text-sm font-medium text-foreground">{nameOf(props.server)}</Text>
            <Text class="truncate text-2xs text-muted-foreground">{props.openedHere ? `Here at ${addressOf(props.openedHere)}` : started(props.server)}</Text>
          </View>
          <If when={props.server.pid != null}>
            <View class={cx("shrink-0 flex-row items-center group-hover:flex", stopping() ? "flex" : "hidden")}>
              <Button size="icon-micro" variant="ghost-muted" icon="square" loading={stopping()} hint={`Stop ${nameOf(props.server)}`} onPress={() => void stop()} />
            </View>
          </If>
        </View>
      }
    />
  );
}

const addressOf = (url: string) => url.replace(/^https?:\/\//, "").replace(/\/.*$/, "");

const started = (server: DevServer) => [server.byAgent ? "Agent" : "Terminal", server.process].filter(Boolean).join(" · ");

function Section(props: { chat: ChatRef; thisMachine: boolean }) {
  const chat = untracked(() => props.chat);
  const servers: Accessor<DevServer[]> = followServers(chat);
  const all = signal(false);
  // Ports of another computer that are open here, for as long as this list shows.
  const here = signal<Readonly<Record<number, string>>>({});
  const setHere = (port: number, address: string | null) => {
    if (address === null) closeHere(chat.server, port);
    here.update(({ [port]: _, ...others }) => (address === null ? others : { ...others, [port]: address }));
  };
  cleanup(() => {
    for (const port of Object.keys(untracked(here))) closeHere(chat.server, Number(port));
  });
  const more = () => servers().length - FIRST;
  return (
    <If when={servers().length > 0}>
      <View class="-mx-2 my-1 h-px bg-border" />
      <View class="min-h-7 flex-row items-center pl-2">
        <Text class="text-xs font-medium text-muted-foreground" role="header">Servers</Text>
      </View>
      <Each of={all() ? servers() : servers().slice(0, FIRST)} key={(server) => server.key}>
        {(server) => (
          <Line chat={props.chat} server={server()} thisMachine={props.thisMachine} openedHere={here()[server().port]} onHere={(address) => setHere(server().port, address)} />
        )}
      </Each>
      <If when={more() > 0}>
        <Button class="self-stretch justify-start" size="sm" variant="ghost-muted" icon={all() ? "chevron-up" : "plus"} label={all() ? "Show less" : `Show ${more()} more`} onPress={() => all.update((is) => !is)} />
      </If>
    </If>
  );
}

/** Follows the chat on screen. `thisMachine`: they run on the computer the app is on. */
export function Servers(props: { chat: ChatRef; thisMachine: boolean }) {
  return <Each of={[props.chat]} key={chatKey}>{(chat) => <Section chat={chat()} thisMachine={props.thisMachine} />}</Each>;
}
