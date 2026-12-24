// Says that a server runs on defaults, because it cannot read its settings file.
import { Text } from "nsh";
import { attempt } from "../../shell/api";
import { Button, Icon, SettingsGroup, SettingsRow } from "../../ui";
import { serverName } from "./scope";
import { serversInView, serverValue } from "./servers";
import { settingsData } from "./source";

export function DamagedFile(props: { server: string }) {
  const fault = serverValue(settingsData().SettingsFile, () => props.server);
  return (
    <If when={fault()}>
      {(held) => (
        <SettingsGroup>
          <SettingsRow
            title={`The settings file of ${serverName(props.server)} is damaged`}
            mark={<Icon name="triangle-alert" size="sm" tone="warning" />}
            description="Until it is repaired, Vanish uses careful defaults there and saves no setting. A repaired file is used at once."
            note={<Text class="text-xs text-warning-foreground">{`${held().path}: ${held().message}`}</Text>}
          >
            <Button variant="outline" size="sm" icon="file-json" label="Open file" onPress={() => void attempt("Could not open the settings file", settingsData().SettingsFile.open(props.server))} />
          </SettingsRow>
        </SettingsGroup>
      )}
    </If>
  );
}

/** For a page about the settings of several servers. */
export const DamagedFiles = () => (
  <Each of={serversInView().filter((server) => server.connected)} key={(server) => server.server}>
    {(server) => <DamagedFile server={server().server} />}
  </Each>
);
