// What holds for every account of a computer. Rust keeps these settings: a change shows at once and
// is saved when the server is there.
import { effect, signal, Text, untracked, View } from "nsh";
import { ServerSettings, type Setting } from "vanish-native";
import { Button, Select, SettingsGroup, SettingsRow, Switch } from "../../../ui";
import { rulesOf, type BackgroundActivity } from "../background";
import { reveal } from "../reveal";
import { serverSettings } from "../source";
import { idleCompactionModes } from "./fields";

function serverSetting(server: () => string, path: string) {
  const state = signal<Setting | null>(serverSettings().now({ server: untracked(server) }, path));
  // The listener goes with this run of the effect, when another computer is chosen.
  effect(() => {
    const scope = { server: server() };
    ServerSettings.onChange(scope, path, () => state.set(ServerSettings.now(scope, path)));
  });
  return {
    value: () => state()?.value ?? null,
    failure: () => (state()?.save === "failed" ? (state()!.error ?? "The server refused it.") : null),
    set: (value: unknown) => ServerSettings.set({ server: untracked(server) }, path, value as never),
    retry: () => ServerSettings.retry({ server: untracked(server) }, path),
    discard: () => ServerSettings.discard({ server: untracked(server) }, path),
  };
}

function NotSaved(props: { setting: ReturnType<typeof serverSetting> }) {
  return (
    <If when={props.setting.failure()}>
      {(error) => (
        <View class="flex-row flex-wrap items-center gap-x-2 pt-0.5" accessibilityLiveRegion="polite">
          <Text class="min-w-0 shrink text-xs text-destructive-foreground">{`Not saved: ${error()}`}</Text>
          <Button variant="link" size="micro" label="Try again" onPress={props.setting.retry} />
          <Button variant="link" size="micro" label="Undo" onPress={props.setting.discard} />
        </View>
      )}
    </If>
  );
}

function every(seconds: number) {
  if (seconds === 0) return "Vanish does not ask by itself.";
  const minutes = seconds / 60;
  const time = seconds < 60 ? `${seconds} seconds` : minutes === 1 ? "minute" : `${Math.round(minutes)} minutes`;
  return `Vanish asks the programs every ${time} whether they are signed in and how much is used.`;
}

export function Advanced(props: { server: string }) {
  const server = () => props.server;
  const updates = serverSetting(server, "autoUpdateProviders");
  const idle = serverSetting(server, "idleCompaction");
  const activity = serverSetting(server, "backgroundActivity");
  return (
    <SettingsGroup title="Advanced">
      <SettingsRow title="Update programs automatically" description="Install new versions of Claude Code, Codex and Antigravity when no chat uses them." note={<NotSaved setting={updates} />}>
        <Switch accessibilityLabel="Update programs automatically" checked={updates.value() === true} onChange={updates.set} />
      </SettingsRow>
      <SettingsRow title="Compact idle threads" description="When Claude shortens a long thread you left. Each account can differ." note={<NotSaved setting={idle} />}>
        <Select accessibilityLabel="Compact idle threads" class="w-44" options={idleCompactionModes} value={String(idle.value() ?? "onReturn")} onChange={idle.set} />
      </SettingsRow>
      <SettingsRow title="Check accounts" description={activity.value() ? every(rulesOf(activity.value() as BackgroundActivity).providerHealthRefreshInterval / 1000) : undefined}>
        <Button size="sm" variant="outline" label="Change" accessibilityLabel="Change how often accounts are checked" onPress={() => reveal("maintenance", "background-activity")} />
      </SettingsRow>
    </SettingsGroup>
  );
}
