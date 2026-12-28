// One check per server, shared by GitHub and all its Gitea instances.
import { Text, View } from "nsh";
import { copyReference } from "../../shell/api";
import { Button, Icon, SettingsRow } from "../../ui";
import { ask } from "./asked";
import { EachServer, Unanswered } from "./servers";
import { settingsData } from "./source";

function LoginCommand(props: { site: string; command: string }) {
  return (
    <View class="flex-row items-center gap-2 rounded-lg border border-border bg-code py-1 pl-3 pr-1">
      <Text class="min-w-0 flex-1 font-mono text-xs text-foreground">{props.command}</Text>
      <Button
        size="icon-xs"
        variant="ghost-muted"
        icon="copy"
        accessibilityLabel={`Copy login command for ${props.site}`}
        hint="Copy login command"
        onPress={() => void copyReference(props.command, "Login command")}
      />
    </View>
  );
}

function Accounts(props: { server: string }) {
  const asked = ask(() => settingsData().SourceControl.check(props.server));
  const check = () => (
    <Button variant="outline" size="sm" icon="refresh-cw" label={asked.busy() ? "Checking…" : "Check again"} loading={asked.busy()} onPress={() => void asked.again()} />
  );
  return (
    <If when={asked.value()} else={<Unanswered title="Could not check source control" error={asked.error()} onRetry={() => void asked.again()} />}>
      {(state) => (
        <View>
          <If when={state().gitMissing}>
            {(hint) => <SettingsRow title="Git is not installed" mark={<Icon name="triangle-alert" size="sm" tone="warning" />} description={`Vanish needs it for branches, changes and worktrees. ${hint()} Then check again.`} />}
          </If>
          <If when={!state().providers.length}>
            <SettingsRow title="The server reported no source control accounts">{check()}</SettingsRow>
          </If>
          <Each of={state().providers} key={(row) => `${row.cli}/${row.host ?? ""}`}>
            {(row, index) => (
              <SettingsRow
                title={row().title}
                mark={<Icon name={row().ok ? "circle-check" : "triangle-alert"} size="sm" tone={row().ok ? "success" : "warning"} />}
                description={row().detail ?? undefined}
                note={
                  <View class="flex-row flex-wrap gap-x-3">
                    <Text class="text-xs text-muted-foreground">{row().version ? `${row().cli} ${row().version}` : row().cli}</Text>
                    <If when={row().host}><Text class="min-w-0 shrink text-xs text-muted-foreground">{row().host}</Text></If>
                  </View>
                }
                below={
                  <If when={row().command}>
                    {(command) => <LoginCommand site={row().host ?? row().cli} command={command()} />}
                  </If>
                }
              >
                <If when={index() === 0}>{check()}</If>
              </SettingsRow>
            )}
          </Each>
          <If when={asked.error()}>
            <Text class="px-4 pb-3 text-xs text-destructive-foreground">{`Could not check again: ${asked.error()}`}</Text>
          </If>
        </View>
      )}
    </If>
  );
}

export const SourceControlAccounts = () => <EachServer title="GitHub and Gitea">{(server) => <Accounts server={server} />}</EachServer>;
