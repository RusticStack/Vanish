// Says that a server runs on defaults, because it cannot read its settings file.
import { effect, Text, untracked } from "nsh";
import { attempt } from "../../shell/api";
import { Button, dismissToast, Icon, SettingsGroup, SettingsRow } from "../../ui";
import { serverInText } from "./scope";
import { serversInView, serverValue } from "./servers";
import { settingsData } from "./source";

/** Names the notice about it, which shows on the other pages. */
export const damagedNotice = (server: string) => `settings-file/${server}`;

export function DamagedFile(props: { server: string }) {
  const fault = serverValue(settingsData().SettingsFile, () => props.server);
  // Said here now; the notice would cover it.
  effect(() => {
    if (fault()) untracked(() => dismissToast(damagedNotice(props.server)));
  });
  return (
    <If when={fault()}>
      {(held) => (
        <SettingsGroup>
          <SettingsRow
            title={`The settings file of ${serverInText(props.server)} is damaged`}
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
