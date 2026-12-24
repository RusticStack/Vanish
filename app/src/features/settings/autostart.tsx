// Whether a server starts with its computer. The server says what the computer's own settings say.
import { signal, Text, View } from "nsh";
import { attempt } from "../../shell/api";
import { Button, Switch } from "../../ui";
import { ask } from "./asked";
import type { Entry } from "./catalogue/types";
import { SettingRow } from "./row";
import { serverName } from "./scope";
import { serversInView } from "./servers";
import { settingsData } from "./source";

function useService(server: string) {
  const data = settingsData().ServerInfo;
  const asked = ask(() => data.service(server));
  const saving = signal(false);
  const state = () => asked.value()?.state;
  return {
    asked,
    chosen: () => state() === "on" || state() === "broken",
    fixed: () => saving() || state() === undefined || state() === "unavailable",
    quiet: () => state() === "unavailable",
    problem: () => asked.error() ?? asked.value()?.problem,
    async change(on: boolean) {
      saving.set(true);
      await attempt(on ? "The server does not start with its computer" : "The server still starts with its computer", data.setService(server, on).then(asked.put));
      saving.set(false);
    },
  };
}
type Service = ReturnType<typeof useService>;

const Problem = (props: { of: Service }) => (
  <If when={props.of.problem()}>
    {(text) => (
      <View class="flex-row flex-wrap items-center gap-x-2" accessibilityLiveRegion="polite">
        <Text class={props.of.quiet() ? "min-w-0 shrink text-xs text-muted-foreground" : "min-w-0 shrink text-xs text-warning-foreground"}>{text()}</Text>
        <If when={props.of.asked.error()}><Button variant="link" size="micro" label="Try again" loading={props.of.asked.busy()} onPress={() => void props.of.asked.again()} /></If>
      </View>
    )}
  </If>
);

const Choice = (props: { of: Service; label: string }) => (
  <Switch accessibilityLabel={props.label} checked={props.of.chosen()} disabled={props.of.fixed()} onChange={(on) => void props.of.change(on)} />
);

function OnlyServer(props: { entry: Entry; server: string }) {
  const service = useService(props.server);
  return <SettingRow entry={props.entry} note={<Problem of={service} />}><Choice of={service} label={props.entry.title} /></SettingRow>;
}

function Line(props: { server: string }) {
  const service = useService(props.server);
  return (
    <View class="flex-row items-center gap-4">
      <View class="min-w-0 flex-1 gap-0.5">
        <Text class="text-sm text-foreground truncate">{serverName(props.server)}</Text>
        <Problem of={service} />
      </View>
      <Choice of={service} label={`Start the server with its computer: ${serverName(props.server)}`} />
    </View>
  );
}

export function AutostartRow(props: { entry: Entry }) {
  const servers = () => serversInView().filter((server) => server.connected).map((server) => server.server);
  const several = () => serversInView().length > 1;
  return (
    <If
      when={servers().length > 0 && !several()}
      else={
        <SettingRow
          entry={props.entry}
          note={<If when={servers().length === 0}><Text class="text-xs text-warning-foreground">Connect to a server to see and change this.</Text></If>}
          below={<If when={servers().length > 0}><View class="gap-2"><Each of={servers()} key={(server) => server}>{(server) => <Line server={server()} />}</Each></View></If>}
        />
      }
    >
      <Each of={servers()} key={(server) => server}>{(server) => <OnlyServer entry={props.entry} server={server()} />}</Each>
    </If>
  );
}
