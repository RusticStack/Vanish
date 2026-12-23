// Accounts of Claude Code, Codex and Antigravity, on each connected computer.
import { computed, signal, Text, View } from "nsh";
import { client } from "../../shell/api";
import { Button, EmptyState, Select, SettingsGroup, SettingsRow, Skeleton, Switch, Tabs } from "../../ui";
import { AccountDetails } from "./accounts/account-details";
import { AccountList } from "./accounts/account-list";
import { AddAccount } from "./accounts/add-account";
import { idleCompactionModes } from "./accounts/fields";
import { attempt, Page, useNow } from "./accounts/parts";
import { accountsData } from "./accounts/source";
import { ago } from "./accounts/words";
import type { ProviderPreferences } from "./accounts/data";

/** Below this width the list stands above the details. */
const TWO_PANES = 640;

/** The account last looked at, per computer, kept while other pages are open. */
const looked = signal<Readonly<Record<string, string>>>({});

const checkChoices = [
  { value: "0", label: "Never" },
  { value: "1", label: "Every minute" },
  { value: "5", label: "Every 5 minutes" },
  { value: "15", label: "Every 15 minutes" },
  { value: "60", label: "Every hour" },
];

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

function Advanced(props: { server: string }) {
  const data = accountsData();
  const preferences = () => data.preferences(props.server);
  const change = (value: Partial<ProviderPreferences>) => void attempt("Could not save the setting", () => data.changePreferences(props.server, value));
  return (
    <SettingsGroup title="Advanced">
      <SettingsRow title="Update programs by themselves" description="Install new versions of Claude Code, Codex and Antigravity when no chat uses them.">
        <Switch accessibilityLabel="Update programs by themselves" checked={preferences().autoUpdate} onChange={(autoUpdate) => change({ autoUpdate })} />
      </SettingsRow>
      <SettingsRow title="Check accounts" description="How often Vanish asks the programs whether they are signed in and how much is used.">
        <Select accessibilityLabel="Check accounts" class="w-44" options={checkChoices} value={String(preferences().checkMinutes)} onChange={(value) => change({ checkMinutes: Number(value) })} />
      </SettingsRow>
      <SettingsRow title="Compact idle threads" description="When Claude shortens a long thread you left. Each account can differ.">
        <Select accessibilityLabel="Compact idle threads" class="w-44" options={idleCompactionModes} value={preferences().idleCompaction} onChange={(value) => change({ idleCompaction: value as ProviderPreferences["idleCompaction"] })} />
      </SettingsRow>
    </SettingsGroup>
  );
}

export function ProvidersPage() {
  const data = accountsData();
  const now = useNow();
  const width = signal(800);
  const chosen = signal<string | null>(null);
  const adding = signal(false);
  const servers = () => client().connections();
  const server = () => servers().find((item) => item.server === chosen()) ?? servers()[0];
  const id = () => server()?.server ?? "";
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
            <Button size="xs" variant="ghost-muted" icon="refresh-cw" loading={state().checking} label={state().checking ? "Checking…" : `Checked ${ago(state().checkedAt ?? now(), now())}`} accessibilityLabel="Check accounts now" hint="Check again" onPress={refresh} />
            <Button size="sm" variant="outline" icon="plus" label="Add account" onPress={() => adding.set(true)} />
          </View>
        ) : undefined
      }
    >
      {several() ? <Tabs variant="segmented" accessibilityLabel="Computer" tabs={servers().map((item) => ({ value: item.server, label: item.connected ? item.label : `${item.label} (offline)` }))} value={id()} onChange={chosen.set} /> : null}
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
          <View class={wide() ? "flex-row overflow-hidden rounded-2xl border border-border bg-card" : "overflow-hidden rounded-2xl border border-border bg-card"}>
            <AccountList class={wide() ? "w-68 border-r border-border" : ""} server={id()} accounts={accounts()} selected={selected()?.id ?? null} onSelect={select} onAdd={() => adding.set(true)} />
            <Each of={selected() ? [selected()!] : []} key={(account) => account.id}>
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
