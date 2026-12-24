// Accounts of Claude Code, Codex and Antigravity, on each connected computer.
import { computed, signal, Text, View } from "nsh";
import { client } from "../../shell/api";
import { Button, EmptyState, onPhone, Select, Skeleton, Tabs } from "../../ui";
import { AccountDetails } from "./accounts/account-details";
import { AccountList } from "./accounts/account-list";
import { AddAccount } from "./accounts/add-account";
import { Advanced } from "./accounts/advanced";
import { attempt, Page, useNow } from "./accounts/parts";
import { UpdateAll } from "./accounts/program";
import { accountsData } from "./accounts/source";
import { ago } from "./accounts/words";
import { DamagedFile } from "./damaged-file";
import { scope, setScope } from "./scope";

/** Below this width the list stands above the details. */
const TWO_PANES = 640;

/** The account last looked at, per computer, kept while other pages are open. */
const looked = signal<Readonly<Record<string, string>>>({});

function Loading() {
  return (
    <View class="flex-row overflow-hidden rounded-2xl border border-border bg-card" accessibilityLabel="Loading accounts">
      <View class="w-68 border-r border-border">
        <Each of={[0, 1, 2, 3]} key={(index) => index}>
          {() => (
            <View class="min-h-16 flex-row items-center gap-3 border-b border-border px-4">
              <Skeleton shape="pill" class="size-5" />
              <View class="flex-1 gap-1.5">
                <Skeleton class="h-3.5 w-24" />
                <Skeleton class="h-3 w-16" />
              </View>
            </View>
          )}
        </Each>
      </View>
      <View class="flex-1 gap-5 p-4">
        <Skeleton class="h-5 w-40" />
        <Skeleton class="h-4 w-full" />
        <Skeleton class="h-4 w-3/4" />
        <Skeleton class="h-4 w-full" />
      </View>
    </View>
  );
}

const ALL = "all";

/** The project chosen here is the one of the other settings pages. Of an account only its use differs. */
function ProjectChoice(props: { server: string; project: string | null }) {
  const projects = () => client().projects().filter((project) => project.server === props.server);
  return (
    <If when={projects().length > 0}>
      <View class="flex-row flex-wrap items-center gap-x-2 gap-y-1 px-1">
        <Text class="text-sm text-muted-foreground">Accounts for</Text>
        <Select
          size="compact"
          class="max-w-64"
          accessibilityLabel="Project"
          value={props.project ?? ALL}
          options={[{ value: ALL, label: "All projects" }, ...projects().map((project) => ({ value: project.id, label: project.title }))]}
          onChange={(value) => setScope(value === ALL ? {} : { server: props.server, project: value })}
        />
        <If when={props.project}>
          <Text class="min-w-0 shrink text-xs text-muted-foreground">Only the switches in the list are for this project. Everything else is for all projects.</Text>
        </If>
      </View>
    </If>
  );
}

export function ProvidersPage() {
  const data = accountsData();
  const now = useNow();
  const width = signal(800);
  const chosen = signal<string | null>(null);
  const adding = signal(false);
  const servers = () => client().connections();
  const server = () => servers().find((item) => item.server === (chosen() ?? scope().server)) ?? servers()[0];
  const id = () => server()?.server ?? "";
  const project = () => (scope().server === id() ? (scope().project ?? null) : null);
  const state = () => data.state(id());
  const accounts = () => data.accounts(id());
  const selected = () => accounts().find((account) => account.id === looked()[id()]) ?? accounts()[0];
  const select = (account: string) => looked.set({ ...looked(), [id()]: account });
  const refresh = () => void attempt("Could not check the accounts", () => data.refresh(id()));
  // A branch is built again when what it reads changes: the parts below change only with these.
  const view = computed(() => (!server() ? "none" : !server()!.connected ? "offline" : state().phase));
  const several = computed(() => servers().length > 1);
  const wide = computed(() => width() >= TWO_PANES);
  return (
    <Page
      title="Providers"
      onWidth={width.set}
      actions={
        view() === "ready" ? (
          <View class="flex-row items-center gap-1">
            <UpdateAll />
            <Button size="xs" variant="ghost-muted" icon="refresh-cw" loading={state().checking} label={state().checking ? "Checking…" : `Checked ${ago(state().checkedAt ?? now(), now())}`} accessibilityLabel="Check accounts now" hint="Check again" onPress={refresh} />
            {/* A phone has no room for it beside the title; the list of accounts ends with the same. */}
            {onPhone() ? null : <Button size="sm" variant="outline" icon="plus" label="Add account" onPress={() => adding.set(true)} />}
          </View>
        ) : undefined
      }
    >
      <If when={several()}><Tabs variant="segmented" accessibilityLabel="Computer" tabs={servers().map((item) => ({ value: item.server, label: item.connected ? item.label : `${item.label} (offline)` }))} value={id()} onChange={chosen.set} /></If>
      <If when={server()?.connected}><DamagedFile server={id()} /></If>
      {view() === "none" ? (
        <EmptyState class="min-h-80" icon="server" title="No computer connected" description="Accounts belong to the computer their programs run on." />
      ) : view() === "offline" ? (
        <EmptyState class="min-h-80" icon="server" title={`${server()?.label} is not connected`} description={`${server()?.text}. Its accounts show again when it is back.`} />
      ) : view() === "loading" ? (
        <Loading />
      ) : view() === "failed" ? (
        <EmptyState class="min-h-80" icon="circle-alert" title="Accounts could not be loaded" description={state().message ?? undefined} actions={<Button variant="outline" icon="refresh-cw" loading={state().checking} label="Try again" onPress={refresh} />} />
      ) : (
        <View class="gap-6">
          <ProjectChoice server={id()} project={project()} />
          <View class={wide() ? "flex-row overflow-hidden rounded-2xl border border-border bg-card" : "overflow-hidden rounded-2xl border border-border bg-card"}>
            <AccountList class={wide() ? "w-68 border-r border-border" : ""} server={id()} project={project()} accounts={accounts()} selected={selected()?.id ?? null} onSelect={select} onAdd={() => adding.set(true)} />
            <Each of={selected() ? [selected()!] : []} key={(account) => `${id()}/${account.id}`}>
              {(account) => <AccountDetails server={id()} account={account()} several={accounts().length > 1} starting={accounts().find((other) => other.defaultModel !== null)?.name ?? null} now={now()} />}
            </Each>
          </View>
          <Text class="px-1 text-xs text-muted-foreground">Signing in and out is done by each vendor's own program. Vanish never reads or stores a login, and never changes the account by itself.</Text>
          <Advanced server={id()} />
        </View>
      )}
      <AddAccount server={id()} computer={server()?.label ?? "this computer"} open={adding()} onClose={() => adding.set(false)} onAdded={select} />
    </Page>
  );
}
