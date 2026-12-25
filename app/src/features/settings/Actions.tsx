// What the settings put into the top bar.
import { confirm, deviceDefaults, setSetting, setting, type DeviceSettings, type SettingsPage } from "../../shell/api";
import { Button } from "../../ui";
import { catalogue } from "./catalogue";

/** The settings of this device that are not at their default, by key, with the names people see. */
function changedDeviceSettings(): Map<keyof DeviceSettings, string> {
  const changed = new Map<keyof DeviceSettings, string>();
  for (const { sections } of catalogue) {
    for (const { entries } of sections) {
      for (const { device, title } of entries) if (device && setting(device) !== deviceDefaults[device]) changed.set(device, title);
    }
  }
  // Those that the rows of other settings and the page Notifications of a phone change.
  const others = {
    fontSizePrompt: "Prompt font", fontSizeCode: "Code font", fontSizeTerminal: "Terminal font", browserDefaultProfileId: "Profile for new tabs", noticeSound: "Notification sound",
  } as const;
  for (const key of Object.keys(others) as (keyof typeof others)[]) if (setting(key) !== deviceDefaults[key]) changed.set(key, others[key]);
  return changed;
}

function restore<K extends keyof DeviceSettings>(key: K) {
  setSetting(key, deviceDefaults[key]);
}

export function SettingsActions(props: { page: SettingsPage }) {
  const ask = async () => {
    const changed = changedDeviceSettings();
    const names = [...new Set(changed.values())].join(", ");
    if (!(await confirm({ title: "Restore default settings?", description: `This resets on this device: ${names}. Settings of your servers stay.`, confirmLabel: "Restore defaults", destructive: true }))) return;
    for (const key of changed.keys()) restore(key);
  };
  return (
    <If when={props.page === "general"}>
      <Button variant="ghost" size="xs" icon="undo-2" label="Restore device defaults" disabled={changedDeviceSettings().size === 0} onPress={() => void ask()} />
    </If>
  );
}
