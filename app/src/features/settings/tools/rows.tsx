// The tables of MCP servers: the ones Vanish gives every agent, and the ones agents bring along.
import { computed, Text, View, type JSX } from "nsh";
import type { FoundServer, McpServerRow, McpTone } from "vanish-native";
import { Button, cx, Icon, onPhone, phone, ProviderIcon, Switch, tooltip, type ProviderName } from "../../../ui";

const dots: Record<McpTone, string> = {
  ready: "bg-muted-foreground/45",
  muted: "bg-muted-foreground/30",
  warning: "bg-warning",
  error: "bg-destructive",
};

/** The first line of a table: what its columns hold. */
export function Columns(props: { from?: boolean }) {
  return (
    <View class={cx("min-h-8 flex-row items-center gap-4 border-b border-border px-4", phone("hidden"))}>
      <Text class="w-48 text-xs text-muted-foreground">Server</Text>
      <Text class="min-w-0 flex-1 text-xs text-muted-foreground">Address or command</Text>
      <If when={props.from}><Text class="w-36 text-xs text-muted-foreground">From</Text></If>
      <If when={props.from}><View class="w-20" /></If>
    </View>
  );
}

export const GroupLine = (props: { title: string }) => (
  <Text class="border-t border-border bg-muted px-4 py-1.5 text-xs font-medium text-muted-foreground first:border-t-0" role="header">
    {props.title}
  </Text>
);

/** What a row says: columns of a table, on a phone under each other. */
const Facts = (props: { children: JSX.Element }) => (onPhone() ? <View class="min-w-0 flex-1 gap-1">{props.children}</View> : <>{props.children}</>);

function Name(props: { name: string; command: boolean; dimmed: boolean }) {
  return (
    <View class={cx(onPhone() ? "w-full" : "w-48", "flex-row items-center gap-2", props.dimmed && "opacity-64")}>
      <Icon name={props.command ? "terminal" : "globe"} size="md" />
      <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{props.name}</Text>
    </View>
  );
}

function Address(props: { text: string; eager?: boolean | null; disabled: boolean; name: string; onEager: (eager: boolean) => void }) {
  return (
    <View class={onPhone() ? "w-full gap-1" : "min-w-0 flex-1 gap-1"}>
      <Text class="font-mono text-xs text-muted-foreground truncate" tooltip={tooltip(props.text)}>{props.text}</Text>
      <If when={typeof props.eager === "boolean"}>
        <View class="flex-row items-center gap-2">
          <Switch checked={props.eager === true} disabled={props.disabled} accessibilityLabel={`Start ${props.name} with every Claude session`} onChange={props.onEager} />
          <Text class="min-w-0 flex-1 text-xs text-muted-foreground">Start with every Claude session</Text>
        </View>
      </If>
    </View>
  );
}

const line = cx("min-h-11 flex-row items-center gap-4 border-t border-border px-4 py-1.5 first:border-t-0", phone("gap-2 py-3 pr-2"));

export function ServerLine(props: { row: McpServerRow; locked: boolean; onEager: (eager: boolean) => void; children: JSX.Element }) {
  return (
    <View class={line} role="group" accessibilityLabel={props.row.name}>
      <Facts>
        <Name name={props.row.name} command={props.row.command} dimmed={props.row.off} />
        <Address text={props.row.address} eager={props.row.eager} disabled={props.locked} name={props.row.name} onEager={props.onEager} />
        <If when={props.row.note}>
          {(note) => (
            <View class="flex-row items-center gap-1.5" tooltip={tooltip(note().detail)} accessibilityLabel={`${note().label}. ${note().detail}`}>
              <View class={cx("size-1.5 rounded-full", dots[note().tone])} />
              <Text class="text-xs text-muted-foreground">{note().label}</Text>
            </View>
          )}
        </If>
      </Facts>
      <View class="flex-row items-center gap-1">{props.children}</View>
    </View>
  );
}

const providers: Record<string, ProviderName> = { claudeAgent: "claude", codex: "codex", antigravity: "antigravity" };

export function FoundLine(props: { row: FoundServer; locked: boolean; onEager: (eager: boolean) => void; onAdd: () => void; onTurnOn: () => void }) {
  // The row is replaced with every check; its buttons stay as long as its state does.
  const state = computed(() => props.row.state);
  const quiet = () => state() !== "new";
  return (
    <View class={line} role="group" accessibilityLabel={props.row.name}>
      <Facts>
        <Name name={props.row.name} command={props.row.command} dimmed={quiet()} />
        <Address text={props.row.address ?? "SSE transport"} eager={props.row.state === "added" ? null : props.row.eager} disabled={props.locked} name={props.row.name} onEager={props.onEager} />
        <View class={cx(onPhone() ? "w-full" : "w-36", "flex-row items-center gap-1.5", quiet() && "opacity-64")} tooltip={tooltip(props.row.files)}>
          <Each of={props.row.agents.filter((agent) => agent in providers)} key={(agent) => agent}>
            {(agent) => <ProviderIcon provider={providers[agent()]!} size="sm" />}
          </Each>
          <Text class="min-w-0 shrink text-xs text-muted-foreground truncate">{props.row.from}</Text>
        </View>
      </Facts>
      <View class="w-20 items-end">
        {state() === "new" ? (
          <Button size="sm" variant="outline" label="Add" accessibilityLabel={`Add ${props.row.name} to Vanish`} disabled={props.locked} onPress={props.onAdd} />
        ) : state() === "off" ? (
          <Button size="sm" variant="outline" label="Turn on" accessibilityLabel={`Turn ${props.row.name} back on for agents in Vanish`} disabled={props.locked} onPress={props.onTurnOn} />
        ) : state() === "added" ? (
          <View class="flex-row items-center gap-1">
            <Icon name="check" size="sm" />
            <Text class="text-xs text-muted-foreground">Added</Text>
          </View>
        ) : (
          <Text class="text-xs text-muted-foreground" tooltip={tooltip("Uses SSE, which Vanish does not support.")}>Unsupported</Text>
        )}
      </View>
    </View>
  );
}
