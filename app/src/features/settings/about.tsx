// What this is, the first steps again, and whose work is in it.
import { appInfo, Text, View } from "nsh";
import { lookedForUpdate, lookForUpdate, navigate, newVersion, openPrivacyPolicy, ReleaseNotes, setSetting, timeAgo, UpdateButton, UpdateProgress, updatesItself, updateStep, updateText } from "../../shell/api";
import { Button, onPhone, SettingsGroup, SettingsRow } from "../../ui";
import { PageColumn } from "./page";

function UpdateRow() {
  const said = () => {
    if (!updatesItself()) return onPhone() ? "If you installed Vanish from Google Play, check for updates there." : "Only an installed copy of Vanish updates itself.";
    if (updateText()) return updateText()!;
    const found = newVersion();
    if (found) return onPhone() ? `Vanish ${found.version} is available.` : `Vanish ${found.version} is available. It starts once no agent on this computer works.`;
    if (lookedForUpdate() === 0) return "Vanish looks for a new version when you open it, at most once a day.";
    return `This is the newest version. Vanish looked ${timeAgo(lookedForUpdate())}.`;
  };
  return (
    <SettingsRow
      title="Updates"
      description={said()}
      below={<If when={newVersion()}>{(found) => <View class="gap-3"><UpdateProgress /><ReleaseNotes notes={found().notes} /></View>}</If>}
    >
      <If when={updatesItself()}>
        <If when={newVersion()} else={<Button variant="outline" size="sm" label="Look now" accessibilityLabel="Look for a new version now" loading={updateStep() === "looking"} disabled={updateStep() !== "idle"} onPress={() => void lookForUpdate()} />}>
          <UpdateButton />
        </If>
      </If>
    </SettingsRow>
  );
}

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
        <UpdateRow />
        {/* A phone's first steps end with its computer. */}
        {onPhone() ? null : (
          <SettingsRow title="First steps" description="See your agents, bring things over from Orca and add a project, as after the first start.">
            <Button variant="outline" size="sm" label="Open" accessibilityLabel="Open the first steps" onPress={() => setSetting("firstRunPending", true)} />
          </SettingsRow>
        )}
      </SettingsGroup>
      <SettingsGroup title="Legal">
        <SettingsRow title="Privacy policy" description="What stays on your devices and what you share when you connect.">
          <Button variant="outline" size="sm" label="Read policy" onPress={() => void openPrivacyPolicy()} />
        </SettingsRow>
        <SettingsRow title="Open source licenses" description="Notices of the programs, fonts and libraries that Vanish is built from.">
          <Button variant="outline" size="sm" label="View licenses" onPress={() => navigate({ name: "settings", page: "licenses" })} />
        </SettingsRow>
      </SettingsGroup>
    </PageColumn>
  );
}
