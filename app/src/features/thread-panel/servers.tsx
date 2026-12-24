// The section Servers of the thread panel: what a terminal or the agent of the chat serves, such as
// a dev server.
import { openUrl, signal, Text, untracked, View, type Accessor } from "nsh";
import { attempt, chatKey, modHeld, type ChatRef } from "../../shell/api";
import { openInBrowser } from "../../shell/browser";
import { Button, ContextMenu, cx, focusRing, Icon, toast, type MenuEntry } from "../../ui";
import { followServers, stopServer, type DevServer } from "./data";

const FIRST = 4;
const nameOf = (server: DevServer) => `localhost:${server.port}`;

async function openOutside(server: DevServer) {
  const { opened } = await openUrl(server.url).catch(() => ({ opened: false }));
  if (!opened) toast({ type: "error", title: "Could not open the browser", description: server.url });
}

function Line(props: { chat: ChatRef; server: DevServer; outside: boolean }) {
  const stopping = signal(false);
  const inPanel = () => {
    if (!openInBrowser(props.server.url) && props.outside) void openOutside(props.server);
  };
  const open = () => (props.outside && untracked(modHeld) ? void openOutside(props.server) : inPanel());
  const stop = async () => {
    stopping.set(true);
    await attempt(`Could not stop ${nameOf(props.server)}`, stopServer(props.chat.server, props.server));
    stopping.set(false);
  };
  const items = (): MenuEntry[] => [
    { label: "Open in side panel", icon: "panel-right", onSelect: inPanel },
    props.outside && { label: "Open in browser", icon: "arrow-up-right", onSelect: () => void openOutside(props.server) },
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
            <Text class="truncate text-2xs text-muted-foreground">{started(props.server)}</Text>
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

const started = (server: DevServer) => [server.byAgent ? "Agent" : "Terminal", server.process].filter(Boolean).join(" · ");

function Section(props: { chat: ChatRef; outside: boolean }) {
  const servers: Accessor<DevServer[]> = followServers(untracked(() => props.chat));
  const all = signal(false);
  const more = () => servers().length - FIRST;
  return (
    <If when={servers().length > 0}>
      <View class="-mx-2 my-1 h-px bg-border" />
      <View class="min-h-7 flex-row items-center pl-2">
        <Text class="text-xs font-medium text-muted-foreground" role="header">Servers</Text>
      </View>
      <Each of={all() ? servers() : servers().slice(0, FIRST)} key={(server) => server.key}>
        {(server) => <Line chat={props.chat} server={server()} outside={props.outside} />}
      </Each>
      <If when={more() > 0}>
        <Button class="self-stretch justify-start" size="sm" variant="ghost-muted" icon={all() ? "chevron-up" : "plus"} label={all() ? "Show less" : `Show ${more()} more`} onPress={() => all.update((is) => !is)} />
      </If>
    </If>
  );
}

/** Follows the chat on screen. `outside`: the computer's own browser reaches these servers too. */
export function Servers(props: { chat: ChatRef; outside: boolean }) {
  return <Each of={[props.chat]} key={chatKey}>{(chat) => <Section chat={chat()} outside={props.outside} />}</Each>;
}
