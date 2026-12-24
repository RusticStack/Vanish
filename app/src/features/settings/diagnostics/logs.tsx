// Which versions are at work, and where the logs are.
import { appInfo, Text, View } from "nsh";
import { Diagnostics } from "vanish-native";
import { attempt } from "../../../shell/api";
import { Button, SettingsGroup, SettingsRow } from "../../../ui";
import { useCopy } from "../accounts/parts";
import { serverValue } from "../servers";
import { settingsData } from "../source";
import { Target } from "../target";

const Mono = (props: { children: string }) => <Text class="font-mono text-xs text-muted-foreground select-text">{props.children}</Text>;

export function VersionsAndLogs(props: { server: string }) {
  const facts = serverValue(settingsData().ServerInfo, () => props.server);
  const { version, build } = appInfo();
  const app = `${version ?? "unknown"}${build ? ` (${build})` : ""}`;
  const versions = useCopy();
  const folder = useCopy();
  return (
    <>
      <Target id="versions">
        <SettingsGroup
          title="Versions"
          description="What a report about a fault needs."
          actions={
            <Button
              size="sm"
              variant="outline"
              icon={versions.copied() ? "check" : "copy"}
              label={versions.copied() ? "Copied" : "Copy"}
              accessibilityLabel={versions.copied() ? "Copied" : "Copy the versions"}
              disabled={!facts()}
              onPress={() => versions.copy(`App ${app}\nServer ${facts()!.version}\n${facts()!.system}`)}
            />
          }
        >
          <SettingsRow title="App" description="Vanish on this computer.">
            <Mono>{app}</Mono>
          </SettingsRow>
          <SettingsRow title="Server" description={facts() ? `Runs on ${facts()!.system}.` : "It has not said yet what it is."}>
            <Mono>{facts()?.version ?? ""}</Mono>
          </SettingsRow>
        </SettingsGroup>
      </Target>
      <Target id="logs">
        <SettingsGroup title="Logs" description="They stay where they are written. Nothing in them is sent anywhere.">
          <SettingsRow title="Server log" description={facts() ? `What the server did and what failed, in ${facts()!.logs}.` : "What the server did and what failed."}>
            <View class="flex-row items-center gap-1.5">
              <Button
                size="icon-sm"
                variant="ghost-muted"
                icon={folder.copied() ? "check" : "copy"}
                accessibilityLabel={folder.copied() ? "Copied" : "Copy the path of the logs folder"}
                hint="Copy path"
                disabled={!facts()}
                onPress={() => folder.copy(facts()!.logs)}
              />
              <Button size="sm" variant="outline" icon="folder-open" label="Open folder" accessibilityLabel="Open the logs folder of the server" onPress={() => void attempt("Could not open the folder", settingsData().ServerDiagnostics.openLogs(props.server))} />
            </View>
          </SettingsRow>
          <SettingsRow title="App log" description="Starts, ends and faults of the app on this computer.">
            <Button size="sm" variant="outline" label="Open" accessibilityLabel="Open the log of the app" onPress={() => Diagnostics.openLog()} />
          </SettingsRow>
        </SettingsGroup>
      </Target>
    </>
  );
}
