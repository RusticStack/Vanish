// What this is, the first steps again, and whose work is in it.
import { appInfo, Text } from "nsh";
import { navigate, setSetting } from "../../shell/api";
import { Button, onPhone, SettingsGroup, SettingsRow } from "../../ui";
import { PageColumn } from "./page";

export function AboutPage() {
  const { version, build } = appInfo();
  return (
    <PageColumn>
      <SettingsGroup title="App">
        <SettingsRow
          title="Version"
          description={`The version of Vanish on this ${onPhone() ? "phone" : "computer"}.`}
          mark={<Text class="font-mono text-xs text-muted-foreground select-text">{`${version ?? "unknown"}${build ? ` (${build})` : ""}`}</Text>}
        />
        {/* A phone's first steps end with its computer. */}
        {onPhone() ? null : (
          <SettingsRow title="First steps" description="See your agents, bring things over from Orca and add a project, as after the first start.">
            <Button variant="outline" size="sm" label="Open" accessibilityLabel="Open the first steps" onPress={() => setSetting("firstRunPending", true)} />
          </SettingsRow>
        )}
      </SettingsGroup>
      <SettingsGroup title="Legal">
        <SettingsRow title="Open source licenses" description="Notices of the programs, fonts and libraries that Vanish is built from.">
          <Button variant="outline" size="sm" label="View licenses" onPress={() => navigate({ name: "settings", page: "licenses" })} />
        </SettingsRow>
      </SettingsGroup>
    </PageColumn>
  );
}
