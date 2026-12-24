// MCP servers: the ones Vanish gives every agent, the sign-ins it holds for them, and the ones the
// agents bring along in their own configuration.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import type { FoundServer, McpDraft, McpFailure, McpServerRow, McpState } from "vanish-native";
import { attempt, client, confirm, navigate } from "../../shell/api";
import { Button, SettingsGroup, SettingsRow, Select } from "../../ui";
import { DamagedFiles } from "./damaged-file";
import { PageColumn } from "./page";
import { ScopeBar } from "./ScopeBar";
import { scope } from "./scope";
import { AwayRow, serversInView, serverValue, Unanswered } from "./servers";
import { settingsData } from "./source";
import { Target } from "./target";
import { McpForm, newDraft } from "./tools/form";
import { Columns, FoundLine, GroupLine, ServerLine } from "./tools/rows";
import { McpSignIn, type SignInTarget } from "./tools/sign-in";

const groups = [
  { group: "signedIn", title: "Signed in" },
  { group: "needsSignIn", title: "Needs sign-in" },
  { group: "other", title: "Other servers" },
] as const;

const removeText = (failure: Pick<McpFailure, "origin">, address: boolean) =>
  failure.origin === "agent"
    ? "Agents in Vanish stop loading this server. The agent's own configuration stays. You can turn it back on under Found in your agents."
    : address
      ? "Vanish signs out, unless another configuration uses this sign-in."
      : "Agents stop getting it from Vanish.";

/** Everything about one server of Vanish. */
function ServerTools(props: { server: string; label: string }) {
  const mcp = settingsData().Mcp;
  const project = () => (scope().server === props.server ? (scope().project ?? null) : null);
  const state = serverValue<McpState>(
    { now: (server) => mcp.now(server, project()), onChange: (server, listener) => mcp.onChange(server, project(), listener) },
    () => props.server,
  );
  const form = signal<McpDraft | null>(null);
  const signIn = signal<SignInTarget | null>(null);
  /** A server that was just added: it signs in as soon as its row offers it. */
  const next = signal<string | null>(null);
  const agent = signal("all");
  const several = () => client().connections().length > 1;
  const title = (text: string) => (several() ? `${text} on ${props.label}` : text);
  const locked = () => project() !== null;

  effect(() => {
    const name = next();
    if (name === null || !state().servers?.some((row) => row.name === name && row.canSignIn)) return;
    untracked(() => {
      next.set(null);
      signIn.set({ server: props.server, project: null, name, chat: null });
    });
  });

  const act = (failure: string, work: Promise<void>) => void attempt(failure, work);
  const remove = async (name: string, at: string | null, origin: McpFailure["origin"], address: boolean) => {
    if (!(await confirm({ title: `Remove ${name}?`, description: removeText({ origin }, address), confirmLabel: "Remove", destructive: true }))) return;
    act(`Could not remove ${name}`, mcp.remove(props.server, at, name, origin));
  };
  const open = (origin: "saved" | "agent", source: string) => form.set(mcp.draft(props.server, origin, source));
  const setEager = (name: string, eager: boolean) => act(`Could not change ${name}`, mcp.setEager(props.server, name, eager));

  const Actions = (row: { server: McpServerRow; own: boolean }) => {
    const leaving = signal(false);
    const group = computed(() => row.server.group);
    const at = () => (row.own ? project() : null);
    const name = () => row.server.name;
    const fixed = () => !row.own && locked();
    return (
      <>
        {group() === "signedIn" ? (
          <Button
            size="sm"
            variant="outline"
            label={leaving() ? "Signing out…" : "Sign out"}
            loading={leaving()}
            accessibilityLabel={`Sign out of ${name()}`}
            onPress={async () => {
              leaving.set(true);
              await attempt(`Could not sign out of ${name()}`, mcp.signOut(props.server, at(), name()));
              leaving.set(false);
            }}
          />
        ) : group() === "needsSignIn" ? (
          <Button size="sm" label="Sign in" disabled={!row.server.canSignIn} accessibilityLabel={`Sign in to ${name()}`} onPress={() => signIn.set({ server: props.server, project: at(), name: name(), chat: null })} />
        ) : row.server.unreachable ? (
          <Button
            size="sm"
            variant="outline"
            label={state().checking ? "Checking…" : "Check again"}
            loading={state().checking}
            accessibilityLabel={`Check ${name()} again`}
            onPress={() => act("Could not check your MCP servers", mcp.check(props.server, project()))}
          />
        ) : null}
        {row.server.off && !row.own ? (
          <Button size="sm" variant="outline" label="Turn on" disabled={fixed()} accessibilityLabel={`Turn ${name()} back on for agents in Vanish`} onPress={() => act(`Could not turn on ${name()}`, mcp.turnOn(props.server, name(), false))} />
        ) : null}
        <If when={!row.own}><Button size="icon-sm" variant="ghost-muted" icon="pencil" disabled={fixed()} accessibilityLabel={`Edit ${name()}`} hint="Edit" onPress={() => open("saved", name())} /></If>
        <Button size="icon-sm" variant="ghost-destructive" icon="trash-2" disabled={fixed()} accessibilityLabel={`Remove ${name()} from Vanish`} hint="Remove" onPress={() => void remove(name(), at(), row.own ? "project" : "server", !row.server.command)} />
      </>
    );
  };

  const Rows = (table: { rows: readonly McpServerRow[]; own: boolean }) => {
    const shown = () => groups.map((entry) => ({ ...entry, rows: table.rows.filter((row) => row.group === entry.group) })).filter((entry) => entry.rows.length > 0);
    const titled = () => shown().length > 1 || shown()[0]?.group !== "other";
    return (
      <View>
        <Columns />
        <Each of={shown()} key={(entry) => entry.group}>
          {(entry) => (
            <View class="border-t border-border first:border-t-0">
              <If when={titled()}><GroupLine title={entry().title} /></If>
              <Each of={entry().rows} key={(row) => row.name}>
                {(row) => (
                  <ServerLine row={row()} locked={!table.own && locked()} onEager={(eager) => setEager(row().name, eager)}>
                    <Actions server={row()} own={table.own} />
                  </ServerLine>
                )}
              </Each>
            </View>
          )}
        </Each>
      </View>
    );
  };

  const FailureRow = (row: { failure: McpFailure }) => (
    <SettingsRow
      title={row.failure.project ? `${row.failure.name} in ${row.failure.project}` : row.failure.name}
      description={row.failure.needsSignIn ? `${row.failure.agent} needs a sign-in for it.` : `It did not start in ${row.failure.agent}.`}
    >
      <View class="flex-row items-center gap-2">
        <If when={row.failure.chat}><Button size="sm" variant="ghost" label="Open chat" accessibilityLabel={`Open the chat that needs ${row.failure.name}`} onPress={() => navigate({ name: "chat", chat: { server: props.server, thread: row.failure.chat! } })} /></If>
        <If when={row.failure.needsSignIn}><Button size="sm" label="Sign in" accessibilityLabel={`Sign in to ${row.failure.name} for ${row.failure.agent}`} onPress={() => signIn.set({ server: props.server, project: project(), name: row.failure.name, chat: row.failure.chat ?? null })} /></If>
        <If when={row.failure.removable}><Button size="sm" variant="outline" icon="trash-2" label="Remove" accessibilityLabel={`Remove ${row.failure.name} from Vanish`} onPress={() => void remove(row.failure.name, project(), row.failure.origin, true)} /></If>
      </View>
    </SettingsRow>
  );

  const agents = () => {
    const seen = new Map<string, string>();
    for (const row of state().found ?? []) row.agents.forEach((id, place) => seen.has(id) || seen.set(id, row.from.split(", ")[place]?.split(" · ")[0] ?? id));
    return [...seen].map(([value, label]) => ({ value, label }));
  };
  const shownAgent = () => (agents().some((entry) => entry.value === agent()) ? agent() : "all");
  const found = (): readonly FoundServer[] => (state().found ?? []).filter((row) => shownAgent() === "all" || row.agents.includes(shownAgent()));

  return (
    <View class="gap-7">
      <If when={state().failures.length > 0}>
        <SettingsGroup title={title("Needs attention")}>
          <Each of={state().failures} key={(failure) => failure.key}>
            {(failure) => <FailureRow failure={failure()} />}
          </Each>
        </SettingsGroup>
      </If>
      <If when={state().own.length > 0}>
        <SettingsGroup title="This project's servers" description="Only agents that work in this project get these.">
          <Rows rows={state().own} own />
        </SettingsGroup>
      </If>
      <Target id="mcp-servers">
        <SettingsGroup
          title={title("MCP servers")}
          description={locked() ? "These servers are for all projects. Choose All projects to change them." : undefined}
          actions={<Button size="sm" variant="outline" icon="plus" label="Add server" disabled={locked()} onPress={() => form.set(newDraft())} />}
        >
          <If when={state().gatewayOff}>
            <View class="flex-row items-center gap-3 border-b border-border bg-muted px-4 py-2">
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{state().gatewayOff}</Text>
              <Button size="sm" variant="outline" label="Open Labs" onPress={() => navigate({ name: "settings", page: "labs" })} />
            </View>
          </If>
          <If
            when={state().servers}
            else={<Unanswered title="Could not check your MCP servers" error={state().error} rows={2} onRetry={() => act("Could not check your MCP servers", mcp.check(props.server, project()))} />}
          >
            {(rows) => (
              <If when={rows().length > 0} else={<SettingsRow title="No MCP servers" description="Add one here, or from the servers your agents use below." />}>
                <Rows rows={rows()} own={false} />
              </If>
            )}
          </If>
        </SettingsGroup>
      </Target>
      <Target id="agent-mcp-servers">
        <SettingsGroup
          title={title("Found in your agents")}
          description="Servers from the configuration of your agents. Adding one copies it to Vanish and leaves their files as they are."
          actions={
            <If when={agents().length > 1}>
              <Select size="compact" accessibilityLabel="Agent" value={shownAgent()} options={[{ value: "all", label: "All agents" }, ...agents()]} onChange={agent.set} />
            </If>
          }
        >
          <If
            when={state().found}
            else={<Unanswered title="Could not read the configuration of your agents" error={state().foundError} rows={2} onRetry={() => act("Could not read the configuration of your agents", mcp.check(props.server, project()))} />}
          >
            <If
              when={found().length === 0}
              else={
                <View>
                  <Columns from />
                  <Each of={found()} key={(row) => row.name}>
                    {(row) => (
                      <FoundLine
                        row={row()}
                        locked={locked()}
                        onEager={(eager) => setEager(row().name, eager)}
                        onAdd={() => open("agent", row().name)}
                        onTurnOn={() => act(`Could not turn on ${row().name}`, mcp.turnOn(props.server, row().name, true))}
                      />
                    )}
                  </Each>
                </View>
              }
            >
              <SettingsRow title="No MCP servers found" description="None of Claude, Codex and Antigravity names one in its configuration." />
            </If>
          </If>
        </SettingsGroup>
      </Target>
      <If when={state().approvals.length > 0}>
        <SettingsGroup
          title={title("Always allowed tools")}
          description="Codex uses these tools of Vanish without asking."
          actions={<Button size="sm" variant="ghost" label="Reset all" onPress={() => act("Could not reset them", mcp.revoke(props.server, state().approvals.map((entry) => entry.key)))} />}
        >
          <Each of={state().approvals} key={(entry) => entry.key}>
            {(entry) => (
              <SettingsRow title={entry().tool} description={`${entry().project} · ${entry().agent}`}>
                <Button size="sm" variant="outline" label="Revoke" accessibilityLabel={`Revoke ${entry().tool} in ${entry().project}`} onPress={() => act(`Could not revoke ${entry().tool}`, mcp.revoke(props.server, [entry().key]))} />
              </SettingsRow>
            )}
          </Each>
        </SettingsGroup>
      </If>
      <If when={form()}>{(draft) => <McpForm server={props.server} draft={draft()} onClose={() => form.set(null)} onAdded={next.set} />}</If>
      <If when={signIn()}>{(target) => <McpSignIn target={target()} onClose={() => signIn.set(null)} />}</If>
    </View>
  );
}

export function ToolsPage() {
  return (
    <PageColumn>
      <ScopeBar />
      <DamagedFiles />
      <Each of={serversInView()} key={(server) => server.server}>
        {(server) => (
          <If
            when={server().connected}
            else={
              <SettingsGroup title={`MCP servers on ${server().label}`}>
                <AwayRow label={server().label} />
              </SettingsGroup>
            }
          >
            <ServerTools server={server().server} label={server().label} />
          </If>
        )}
      </Each>
    </PageColumn>
  );
}
