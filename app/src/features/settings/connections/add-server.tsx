// Adding a server: a name from the ssh config or an address, a look at it, then installing Vanish there.
import { computed, resource, signal, Text, untracked, View } from "nsh";
import { registerCommands, shortcutFor } from "../../../shell/api";
import { Button, Dialog, Field, Icon, Input, Kbd, ListRow, ScrollArea, SearchInput, Skeleton, Spinner } from "../../../ui";
import { attempt } from "../accounts/parts";
import type { DiscoveredHost, Probe, SshTarget } from "./data";
import { connectionsData } from "./source";

const hostAddress = (host: DiscoveredHost) => `${host.username ? `${host.username}@` : ""}${host.hostname}${host.port ? `:${host.port}` : ""}`;

function formProblem(target: SshTarget) {
  if (!target.host) return "Enter a server.";
  if (/\s/.test(target.host) || target.host.startsWith("-")) return "A server name has no spaces and does not start with a dash.";
  if (target.port && !(/^\d+$/.test(target.port) && Number(target.port) >= 1 && Number(target.port) <= 65_535)) return "A port is a number from 1 to 65535.";
  return null;
}

function Form(props: { target: SshTarget; problem: string | null; onChange: (change: Partial<SshTarget>) => void; onSubmit: () => void }) {
  const data = connectionsData();
  const hosts = resource(() => data.hosts());
  const added = () => new Set(data.machines().filter((machine) => machine.kind === "ssh").map((machine) => machine.address));
  const matches = computed(() => {
    const query = props.target.host.trim().toLowerCase();
    return (hosts() ?? []).filter((host) => !added().has(hostAddress(host)) && (!query || host.alias.toLowerCase().includes(query) || host.hostname.toLowerCase().includes(query)));
  });
  const choose = (host: DiscoveredHost) => props.onChange({ host: host.alias, username: host.username ?? "", port: host.port ? String(host.port) : "" });
  // The shortcuts of the first nine threads choose a server while this list is there.
  const jumps = Array.from({ length: 9 }, (_, index) => `thread.jump.${index + 1}`);
  registerCommands(jumps.map((id, index) => ({ id, enabled: () => index < matches().length, run: () => choose(untracked(matches)[index]!) })));
  const list = computed(() => (hosts.state() === "pending" ? "loading" : hosts.error() ? "failed" : matches().length > 0 ? "some" : hosts()?.length && props.target.host.trim() ? "noMatch" : "none"));
  return (
    <View class="gap-4">
      <Field label="Server" help="A name from your ssh config, or an address." error={props.problem ?? undefined}>
        <SearchInput accessibilityLabel="Server" placeholder="devbox or 10.0.4.17" value={props.target.host} invalid={props.problem !== null} onChange={(host) => props.onChange({ host })} onSubmit={props.onSubmit} autoFocus />
      </Field>
      {list() === "loading" ? (
        <View class="gap-2" accessibilityLabel="Reading your ssh config">
          <Skeleton class="h-7 w-full" />
          <Skeleton class="h-7 w-full" />
        </View>
      ) : list() === "failed" ? (
        <Text class="text-xs text-muted-foreground">Your ssh config could not be read. An address still works.</Text>
      ) : list() === "some" ? (
        <ScrollArea class="max-h-44 rounded-lg border border-border">
          <View class="p-1" role="list" accessibilityLabel="Known servers">
            <Each of={matches()} key={(host) => `${host.source}:${host.alias}:${host.port ?? ""}`}>
              {(host, index) => (
                <ListRow
                  title={host().alias}
                  icon="server"
                  selected={props.target.host === host().alias}
                  accessibilityLabel={`${host().alias}, ${hostAddress(host())}`}
                  trailing={
                    <>
                      <If when={hostAddress(host()) !== host().alias}><Text class="min-w-0 shrink text-xs text-muted-foreground truncate">{hostAddress(host())}</Text></If>
                      <If when={jumps[index()] && shortcutFor(jumps[index()]!)}>{(keys) => <Kbd keys={keys()} />}</If>
                    </>
                  }
                  onPress={() => choose(host())}
                />
              )}
            </Each>
          </View>
        </ScrollArea>
      ) : list() === "noMatch" ? (
        <Text class="text-xs text-muted-foreground">{`No server in your ssh config matches “${props.target.host.trim()}”. An address still works.`}</Text>
      ) : null}
      <View class="flex-row gap-3">
        <Field class="min-w-0 flex-1" label="User name">
          <Input accessibilityLabel="User name" placeholder="From your ssh config" value={props.target.username} onChange={(username) => props.onChange({ username })} onSubmit={props.onSubmit} />
        </Field>
        <Field class="w-28" label="Port">
          <Input accessibilityLabel="Port" placeholder="22" value={props.target.port} onChange={(port) => props.onChange({ port })} onSubmit={props.onSubmit} />
        </Field>
      </View>
    </View>
  );
}

function Fact(props: { label: string; value: string }) {
  return (
    <View class="flex-row gap-3">
      <Text class="w-24 shrink-0 text-sm text-muted-foreground">{props.label}</Text>
      <Text class="min-w-0 flex-1 text-sm text-foreground">{props.value}</Text>
    </View>
  );
}

export function AddServer(props: { open: boolean; onClose: () => void }) {
  const data = connectionsData();
  const empty: SshTarget = { host: "", username: "", port: "" };
  const target = signal(empty);
  const problem = signal<string | null>(null);
  const looking = signal(false);
  const failure = signal<string | null>(null);
  const probe = signal<Probe | null>(null);
  const label = signal("");
  // A look that was cancelled may still answer.
  let turn = 0;

  const close = () => {
    turn += 1;
    if (untracked(looking)) data.cancelProbe();
    props.onClose();
    target.set(empty);
    problem.set(null);
    failure.set(null);
    probe.set(null);
    looking.set(false);
  };
  const look = async () => {
    const wanted = { host: untracked(target).host.trim(), username: untracked(target).username.trim(), port: untracked(target).port.trim() };
    problem.set(formProblem(wanted));
    if (untracked(problem) || untracked(looking)) return;
    const mine = ++turn;
    failure.set(null);
    looking.set(true);
    try {
      const found = await data.probe(wanted);
      if (mine !== turn) return;
      label.set(wanted.host);
      probe.set(found);
    } catch (error) {
      if (mine === turn) failure.set(error instanceof Error ? error.message : String(error));
    }
    if (mine === turn) looking.set(false);
  };
  const connect = () => {
    const wanted = untracked(target);
    const name = untracked(label).trim() || wanted.host;
    close();
    void attempt("Could not add the server", () => data.addSsh(wanted, name));
  };
  const plan = (found: Probe) => {
    if (found.running) return "It runs there already. Vanish only connects.";
    if (!found.installed) return "Not installed. Vanish copies its program to ~/.vanish of this user and starts it. Nothing else on the server changes.";
    const own = data.machines().find((machine) => machine.kind === "local")?.version;
    return `Version ${found.installed} is installed, but not running. Vanish ${own && own !== found.installed ? `installs version ${own} and starts it` : "starts it"}.`;
  };
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) close();
      }}
      size="lg"
      title={probe() ? `Connect to ${probe()!.address}` : "Add server"}
      description={probe() ? undefined : "Vanish uses the ssh of this computer, with its config, keys and agent. It never reads or saves a key or a password."}
      footer={
        probe() ? (
          <>
            <Button variant="outline" label="Back" onPress={() => probe.set(null)} />
            <Button label="Connect" disabled={probe()!.sameAs !== null} onPress={connect} />
          </>
        ) : (
          <>
            <Button variant="outline" label="Cancel" onPress={close} />
            <Button label="Continue" loading={looking()} onPress={() => void look()} />
          </>
        )
      }
    >
      <If
        when={probe()}
        else={
          <View class="gap-4">
            <Form
              target={target()}
              problem={problem()}
              onChange={(change) => {
                target.set({ ...target(), ...change });
                problem.set(null);
              }}
              onSubmit={() => void look()}
            />
            {looking() ? (
              <View class="flex-row items-center gap-2" accessibilityLiveRegion="polite">
                <Spinner size="sm" />
                <Text class="text-sm text-muted-foreground">Signing in with ssh and looking what is there…</Text>
              </View>
            ) : null}
            {failure() ? (
              <View class="flex-row items-start gap-2" accessibilityLiveRegion="assertive">
                <Icon name="circle-alert" size="sm" tone="destructive" class="mt-0.5" />
                <Text class="min-w-0 flex-1 text-sm text-destructive-foreground">{failure()}</Text>
              </View>
            ) : null}
          </View>
        }
      >
        {(found) => (
          <View class="gap-4">
            <View class="gap-2 rounded-lg border border-border bg-card p-3">
              <Fact label="System" value={found().platform} />
              <Fact label="Vanish" value={plan(found())} />
            </View>
            {found().sameAs ? (
              <View class="flex-row items-start gap-2">
                <Icon name="triangle-alert" size="sm" tone="warning" class="mt-0.5" />
                <Text class="min-w-0 flex-1 text-sm text-foreground">{`This is the same machine as “${found().sameAs}”, which is in the list already.`}</Text>
              </View>
            ) : (
              <Field label="Name" help="Shown wherever the server can be chosen.">
                <Input accessibilityLabel="Name" value={label()} onChange={label.set} onSubmit={connect} autoFocus />
              </Field>
            )}
          </View>
        )}
      </If>
    </Dialog>
  );
}
