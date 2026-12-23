// The accounts of one computer, in the order of their providers.
import { Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { cx, focusRing, Icon, Switch, tooltip } from "../../../ui";
import { AccountIcon } from "./color";
import type { Account } from "./data";
import { attempt } from "./parts";
import { accountsData } from "./source";
import { statusLabel, statusTone, versionLabel } from "./words";

function StatusLine(props: { account: Account; siblings: boolean }) {
  return (
    <View class="min-w-0 flex-row items-center gap-1">
      {statusTone(props.account) === "attention" ? <Icon name="triangle-alert" size="xs" tone="warning" /> : null}
      <Text class="min-w-0 shrink text-xs text-muted-foreground truncate">{statusLabel(props.account)}</Text>
      {props.siblings && props.account.isDefault ? <Text class="text-xs text-muted-foreground">· Default</Text> : null}
    </View>
  );
}

export function AccountList(props: { server: string; accounts: readonly Account[]; selected: string | null; onSelect: (id: string) => void; onAdd: () => void; class?: string }) {
  const data = accountsData();
  const siblings = (account: Account) => props.accounts.filter((other) => other.provider === account.provider).length > 1;
  return (
    <View class={cx("shrink-0", props.class)} role="list" accessibilityLabel="Accounts">
      <Each of={props.accounts} key={(account) => account.id}>
        {(account) => (
          <View class={cx("min-h-16 flex-row items-center gap-3 border-b border-border pr-4", props.selected === account().id ? "bg-accent" : "hover:bg-accent")}>
            <Press
              class={cx("min-h-16 min-w-0 flex-1 flex-row items-center gap-3 rounded-md py-2 pl-4", focusRing)}
              selected={props.selected === account().id}
              accessibilityLabel={`${account().name}, ${statusLabel(account())}`}
              onPress={() => props.onSelect(account().id)}
            >
              <AccountIcon provider={account().provider} color={account().color} dimmed={!account().enabled} />
              <View class={cx("min-w-0 flex-1 gap-0.5", !account().enabled && "opacity-64")}>
                <View class="flex-row items-center gap-1.5">
                  <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{account().name}</Text>
                  {account().version && account().enabled ? <Text class="text-2xs text-muted-foreground">{versionLabel(account().version)}</Text> : null}
                  {account().update && account().enabled ? (
                    <View tooltip={tooltip(account().update!.required ? "This version is too old" : "Update available")}>
                      <Icon name={account().update!.required ? "triangle-alert" : "circle-arrow-up"} size="xs" tone={account().update!.required ? "warning" : "info"} />
                    </View>
                  ) : null}
                </View>
                <StatusLine account={account()} siblings={siblings(account())} />
              </View>
            </Press>
            <Switch checked={account().enabled} accessibilityLabel={`Use ${account().name}`} onChange={(enabled) => void attempt("Could not change the account", () => data.change(props.server, account().id, { enabled }))} />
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
