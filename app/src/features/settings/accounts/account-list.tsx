// The accounts of one computer, in the order of their providers.
import { Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { cx, focusRing, Icon, Switch, tooltip } from "../../../ui";
import { AccountIcon } from "./color";
import type { Account } from "./data";
import { attempt } from "./parts";
import { accountsData } from "./source";
import { statusLabel, statusTone, versionLabel } from "./words";

/** On for the project in view, or with none for all. */
const isUsed = (account: Account, project: string | null) => account.enabled && !(project && account.offIn.includes(project));

function StatusLine(props: { account: Account; project: string | null }) {
  const label = () => (props.account.enabled && !isUsed(props.account, props.project) ? "Not in this project" : statusLabel(props.account));
  return (
    <View class="min-w-0 flex-row items-center gap-1">
      <If when={statusTone(props.account) === "attention"}><Icon name="triangle-alert" size="xs" tone="warning" /></If>
      <Text class="min-w-0 shrink text-xs text-muted-foreground truncate">{label()}</Text>
      <If when={props.account.defaultModel !== null}><Text class="text-xs text-muted-foreground">· New chats</Text></If>
    </View>
  );
}

export function AccountList(props: { server: string; /** Its switches turn accounts on and off for this project only. */ project: string | null; accounts: readonly Account[]; selected: string | null; onSelect: (id: string) => void; onAdd: () => void; class?: string }) {
  const data = accountsData();
  const use = (id: string, on: boolean) => {
    const { server, project } = props;
    void attempt("Could not change the account", () => (project ? data.useInProject(server, id, project, on) : data.change(server, id, { enabled: on })));
  };
  return (
    <View class={cx("shrink-0", props.class)} role="list" accessibilityLabel="Accounts">
      <Each of={props.accounts} key={(account) => `${props.server}/${account.id}`}>
        {(account) => (
          <View class={cx("min-h-16 flex-row items-center gap-3 border-b border-border pr-4", props.selected === account().id ? "bg-accent" : "hover:bg-accent")}>
            <Press
              class={cx("min-h-16 min-w-0 flex-1 flex-row items-center gap-3 rounded-md py-2 pl-4", focusRing)}
              selected={props.selected === account().id}
              accessibilityLabel={`${account().name}, ${statusLabel(account())}`}
              onPress={() => props.onSelect(account().id)}
            >
              <AccountIcon provider={account().provider} color={account().color} dimmed={!isUsed(account(), props.project)} />
              <View class={cx("min-w-0 flex-1 gap-0.5", !isUsed(account(), props.project) && "opacity-64")}>
                <View class="flex-row items-center gap-1.5">
                  <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{account().name}</Text>
                  <If when={account().version && account().enabled}><Text class="text-2xs text-muted-foreground">{versionLabel(account().version)}</Text></If>
                  <If when={account().enabled ? account().update : null}>
                    {(update) => (
                      <View tooltip={tooltip(update().required ? "This version does not work" : "Update available")}>
                        <Icon name={update().required ? "triangle-alert" : "circle-arrow-up"} size="xs" tone={update().required ? "warning" : "info"} />
                      </View>
                    )}
                  </If>
                </View>
                <StatusLine account={account()} project={props.project} />
              </View>
            </Press>
            <Switch checked={isUsed(account(), props.project)} disabled={!!props.project && !account().enabled} accessibilityLabel={`Use ${account().name}${props.project ? " in this project" : ""}`} onChange={(on) => use(account().id, on)} />
          </View>
        )}
      </Each>
      <Press class={cx("min-h-11 flex-row items-center gap-3 rounded-md px-4 hover:bg-accent", focusRing)} accessibilityLabel="Add account to the list" onPress={props.onAdd}>
        <View class="size-5 items-center justify-center">
          <Icon name="plus" />
        </View>
        <Text class="text-sm text-muted-foreground">Add account</Text>
      </Press>
    </View>
  );
}
