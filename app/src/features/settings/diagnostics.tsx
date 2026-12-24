// What a server does right now, what it used, its version and its logs.
import { client } from "../../shell/api";
import { EmptyState, SettingsGroup } from "../../ui";
import { History } from "./diagnostics/history";
import { VersionsAndLogs } from "./diagnostics/logs";
import { Processes } from "./diagnostics/processes";
import { PageColumn } from "./page";
import { oneServer, ScopeBar } from "./ScopeBar";
import { AwayRow } from "./servers";
import { Target } from "./target";

export function DiagnosticsPage() {
  const shown = () => client().connections().filter((server) => server.server === oneServer());
  return (
    <PageColumn wide>
      <If when={client().connections().length > 1}><ScopeBar one /></If>
      <If when={shown().length === 0}><EmptyState icon="activity" title="No server" description="Connect a server under Environments to see what it does." /></If>
      <Each of={shown()} key={(server) => server.server}>
        {(server) => (
          <If
            when={server().connected}
            else={
              <SettingsGroup>
                <AwayRow label={server().label} />
              </SettingsGroup>
            }
          >
            <Target id="processes"><Processes server={server().server} /></Target>
            <History server={server().server} />
            <VersionsAndLogs server={server().server} />
          </If>
        )}
      </Each>
    </PageColumn>
  );
}
