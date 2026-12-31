// The computers this app works with. Nobody signs in here: this computer and its WSL distributions,
// the owner's others over Tailscale, and servers over ssh.
import { computed, signal, Text, View } from "nsh";
import { confirm, prompt } from "../../shell/api";
import { Button, EmptyState, Icon, Menu, Select, SettingsGroup, SettingsRow, Skeleton, Switch } from "../../ui";
import { attempt, openWebPage, Page, useCopy } from "./accounts/parts";
import { AddServer } from "./connections/add-server";
import type { Machine } from "./connections/data";
import { iconEntry, machineIcon } from "./connections/machine-icon";
import { MachineRow } from "./connections/machine-row";
import { connectionsData } from "./connections/source";

const shares = [
  { value: "100", label: "Prefer" },
  { value: "50", label: "Normal" },
  { value: "25", label: "Less often" },
  { value: "0", label: "Manual only" },
];

const pinnedFirst = (machines: readonly Machine[]) => [...machines.filter((machine) => machine.pinned), ...machines.filter((machine) => !machine.pinned)];

/** Its name is unknown until its server answered once. */
const thisName = (machine: Machine) => machine.address || machine.label;

/** For an agent that Vanish did not start. The header is what the server knows a program of this computer by. */
function AgentAddress(props: { url: string }) {
  const address = useCopy();
  const command = useCopy();
  const line = () => `claude mcp add --transport http vanish ${props.url} --header "x-vanish-app: 1"`;
  return (
    <SettingsRow
      title="Address for agents"
      description={`Gives an agent that you start yourself on this computer Vanish's tools (MCP): ${props.url} with the header x-vanish-app: 1. For Claude Code, run this once:`}
      below={
        <View class="flex-row items-center gap-2 rounded-lg border border-border bg-code py-1 pl-3 pr-1">
          <Text class="min-w-0 flex-1 font-mono text-xs text-foreground">{line()}</Text>
          <Button size="icon-xs" variant="ghost-muted" icon={command.copied() ? "check" : "copy"} accessibilityLabel="Copy the command for Claude Code" hint={command.copied() ? "Copied" : "Copy command"} onPress={() => command.copy(line())} />
        </View>
      }
    >
      <Button size="sm" variant="outline" icon={address.copied() ? "check" : "copy"} label={address.copied() ? "Copied" : "Copy"} accessibilityLabel="Copy the address for agents" onPress={() => address.copy(props.url)} />
    </SettingsRow>
  );
}

function ThisComputer(props: { machine: Machine }) {
  const data = connectionsData();
  const selected = signal<string | null>(null);
  const replacement = () => props.machine.replacement;
  const replace = async () => {
    const id = replacement();
    if (!id || !(await confirm({
      title: "Use the replacement server?",
      description: `After you quit and reopen Vanish, this computer will use server ${id}. Drafts and pending changes stay with the original server. Choosing a server you used before resumes its own waiting changes.`,
      confirmLabel: "Use after restart",
    }))) return;
    if (await attempt("Could not save the selected server", () => data.selectLocalServer(id))) selected.set(id);
  };
  const description = () => {
    if (!props.machine.enabled) return "Off. Agents run only on the computers below.";
    if (replacement()) return selected() === replacement()
      ? "Quit and reopen Vanish to use the selected server."
      : "Vanish couldn't match this server to the saved connection. Reconnect to the original to send waiting changes.";
    return props.machine.diagnosis?.headline ?? "Agents run here.";
  };
  const tailscale = () => data.tailscale();
  const toggle = async (enabled: boolean) => {
    const { id } = props.machine;
    if (!enabled && !(await confirm({ title: "Stop running agents on this computer?", description: "Agents and terminals running here stop, and your other devices cannot reach this computer. Projects and chats stay.", confirmLabel: "Turn off", destructive: true }))) return;
    void attempt("Could not change this computer", () => data.setEnabled(id, enabled));
  };
  const rename = async () => {
    const { id, address } = props.machine;
    const name = await prompt({ title: "Rename this computer", description: "All your devices show this name.", label: "Name", value: address, emptyMeans: "Its own name", confirmLabel: "Rename" });
    if (name !== null) void attempt("Could not rename this computer", () => data.rename(id, name));
  };
  const words = () =>
    ({
      unknown: "Looking for it…",
      on: `On, as “${tailscale().name}”. Your phone and your other computers reach this one without signing in, as long as they use your Tailscale account.`,
      off: "Tailscale is off, so only this computer can use Vanish here. Turn it on to use your phone or another computer.",
      missing: "Not installed. With it, your phone and your other computers reach this one safely, from anywhere and without signing in to Vanish.",
    })[tailscale().phase];
  return (
    <SettingsGroup title="This computer">
      <SettingsRow title={thisName(props.machine)} description={description()}>
        <If when={replacement() && selected() !== replacement()}>
          <Button size="sm" variant="outline" label="Use replacement…" onPress={() => void replace()} />
        </If>
        <Switch checked={props.machine.enabled} accessibilityLabel="Run agents on this computer" onChange={(enabled) => void toggle(enabled)} />
        <Menu align="end" trigger={<Button size="icon-xs" variant="ghost-muted" icon="ellipsis" accessibilityLabel="More for this computer" hint="More" />} items={[iconEntry(props.machine, data), { label: "Rename…", icon: "pencil", disabled: props.machine.phase !== "connected", onSelect: () => void rename() }]} />
      </SettingsRow>
      <SettingsRow title="Tailscale" description={words()}>
        <If when={tailscale().phase === "missing"}>
          <Button size="sm" variant="outline" icon="external-link" label="Get Tailscale" onPress={() => void openWebPage("https://tailscale.com/download")} />
        </If>
        <If when={tailscale().phase === "on" || tailscale().phase === "off"}>
          <View class="flex-row items-center gap-1.5">
            <Icon name={tailscale().phase === "on" ? "circle-check" : "circle-minus"} size="sm" tone={tailscale().phase === "on" ? "success" : "muted"} />
            <Text class="text-sm text-foreground">{tailscale().phase === "on" ? "On" : "Off"}</Text>
          </View>
        </If>
      </SettingsRow>
      <If when={props.machine.enabled ? data.mcpUrl() : null}>{(url) => <AgentAddress url={url()} />}</If>
    </SettingsGroup>
  );
}

function LoadBalancing(props: { machines: readonly Machine[] }) {
  const data = connectionsData();
  const value = () => data.loadBalancing();
  return (
    <SettingsGroup title="New chats">
      <SettingsRow title="Choose the computer automatically" description="A new chat of a project that is on several computers starts on the one with the most free processor and memory.">
        <Switch checked={value().enabled} accessibilityLabel="Choose the computer automatically" onChange={(enabled) => void attempt("Could not save the setting", () => data.setLoadBalancing({ enabled }))} />
      </SettingsRow>
      <If when={value().enabled}>
        <Each of={props.machines} key={(machine) => machine.id}>
          {(machine) => (
            <View class="flex-row items-center gap-3 border-t border-border px-4 py-2">
              <Icon name={machineIcon(machine())} />
              <Text class="min-w-0 flex-1 text-sm text-foreground truncate">{machine().kind === "local" ? thisName(machine()) : machine().label}</Text>
              <Select size="compact" class="w-36" accessibilityLabel={`How often new chats start on ${machine().label}`} options={shares} value={String(value().weights[machine().id] ?? 50)} onChange={(share) => void attempt("Could not save the setting", () => data.setLoadBalancing({ weights: { ...value().weights, [machine().id]: Number(share) } }))} />
            </View>
          )}
        </Each>
      </If>
    </SettingsGroup>
  );
}

export function ConnectionsPage() {
  const data = connectionsData();
  const phase = computed(() => data.phase());
  const adding = signal(false);
  const refreshing = signal(false);
  const of = (kind: Machine["kind"]) => pinnedFirst(data.machines().filter((machine) => machine.kind === kind));
  const used = () => data.machines().filter((machine) => machine.enabled);
  const refresh = async () => {
    refreshing.set(true);
    await attempt("Could not look for computers", () => data.refresh());
    refreshing.set(false);
  };
  void refresh();
  return (
    <Page
      title="Environments"
      description="The computers your projects and agents run on."
      actions={
        phase() === "ready" ? (
          <View class="flex-row items-center gap-1">
            <Button size="icon-sm" variant="ghost-muted" icon="refresh-cw" loading={refreshing()} accessibilityLabel="Look for computers again" hint="Look again" onPress={() => void refresh()} />
            <Button size="sm" variant="outline" icon="plus" label="Add server" onPress={() => adding.set(true)} />
          </View>
        ) : undefined
      }
    >
      {phase() === "loading" ? (
        <View class="gap-3 rounded-2xl border border-border bg-card p-4" accessibilityLabel="Loading computers">
          <Skeleton class="h-4 w-40" />
          <Skeleton class="h-4 w-full" />
          <Skeleton class="h-4 w-2/3" />
        </View>
      ) : phase() === "failed" ? (
        <EmptyState class="min-h-80" icon="circle-alert" title="Computers could not be loaded" description={data.message() ?? undefined} actions={<Button variant="outline" icon="refresh-cw" label="Try again" loading={refreshing()} onPress={() => void refresh()} />} />
      ) : (
        <View class="gap-6">
          <If when={of("local")[0]}>{(machine) => <ThisComputer machine={machine()} />}</If>
          <If when={of("wsl").length > 0}>
            <SettingsGroup title="Linux on this computer" description="WSL distributions. Switch one on to run projects and agents in it. They stop when you quit Vanish, unless something still runs there.">
              <Each of={of("wsl")} key={(machine) => machine.id}>
                {(machine) => <MachineRow machine={machine()} />}
              </Each>
            </SettingsGroup>
          </If>
          <If when={data.tailscale().phase === "on"}>
            <SettingsGroup title="Your other computers" description="Found in your Tailscale network. No sign-in needed.">
              <If when={of("tailscale").length === 0}>
                <SettingsRow title="No other computer found" description="Start Vanish on another computer that uses the same Tailscale account. It then shows here." />
              </If>
              <Each of={of("tailscale")} key={(machine) => machine.id}>
                {(machine) => <MachineRow machine={machine()} />}
              </Each>
            </SettingsGroup>
          </If>
          <SettingsGroup title="Servers" description="Reached with ssh. They keep working when you close the app.">
            <If when={of("ssh").length === 0}>
              <SettingsRow title="No servers yet" description="Add one you can reach with ssh. Vanish installs itself there and runs projects and agents on it.">
                <Button size="sm" variant="outline" icon="plus" label="Add server" onPress={() => adding.set(true)} />
              </SettingsRow>
            </If>
            <Each of={of("ssh")} key={(machine) => machine.id}>
              {(machine) => <MachineRow machine={machine()} />}
            </Each>
          </SettingsGroup>
          <If when={used().length > 1}>
            <LoadBalancing machines={used()} />
          </If>
        </View>
      )}
      <AddServer open={adding()} onClose={() => adding.set(false)} />
    </Page>
  );
}
