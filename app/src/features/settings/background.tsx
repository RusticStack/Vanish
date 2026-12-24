// How often the server works on its own: a profile, or numbers of one's own.
import { signal, Text, View } from "nsh";
import { Button, Dialog, Select, Switch } from "../../ui";
import { bind, type Bound } from "./bound";
import type { Entry } from "./catalogue/types";
import { NumberControl } from "./control";
import { SettingRow } from "./row";

type Profile = "balanced" | "performance" | "battery-saver";
type Pause = "pauseWhenHostLocked" | "pauseWhenHostLowPower" | "pauseWhenClientLowPower" | "pauseWhenOnBattery";
type Interval = "automaticGitFetchInterval" | "providerHealthRefreshInterval" | "hostPowerMonitorActiveInterval" | "hostPowerMonitorIdleInterval";
/** Intervals in milliseconds. */
type Rules = Record<Pause, boolean> & Record<Interval, number>;

export interface BackgroundActivity {
  schemaVersion: 1;
  profile: Profile | "custom";
  baseProfile?: Profile;
  overrides: Partial<Rules>;
}

const S = 1000;
const presets: Record<Profile, Rules> = {
  performance: {
    automaticGitFetchInterval: 15 * S, providerHealthRefreshInterval: 60 * S, hostPowerMonitorActiveInterval: 30 * S, hostPowerMonitorIdleInterval: 120 * S,
    pauseWhenHostLocked: true, pauseWhenHostLowPower: false, pauseWhenClientLowPower: false, pauseWhenOnBattery: false,
  },
  balanced: {
    automaticGitFetchInterval: 30 * S, providerHealthRefreshInterval: 300 * S, hostPowerMonitorActiveInterval: 30 * S, hostPowerMonitorIdleInterval: 300 * S,
    pauseWhenHostLocked: true, pauseWhenHostLowPower: true, pauseWhenClientLowPower: true, pauseWhenOnBattery: false,
  },
  "battery-saver": {
    automaticGitFetchInterval: 0, providerHealthRefreshInterval: 900 * S, hostPowerMonitorActiveInterval: 60 * S, hostPowerMonitorIdleInterval: 600 * S,
    pauseWhenHostLocked: true, pauseWhenHostLowPower: true, pauseWhenClientLowPower: true, pauseWhenOnBattery: true,
  },
};

const profiles: readonly { value: Profile; label: string; text: string }[] = [
  { value: "balanced", label: "Balanced", text: "Works in the background only while you use the app, the computer is unlocked and not saving power." },
  { value: "performance", label: "Performance", text: "Works in the background whenever an app is connected." },
  { value: "battery-saver", label: "Battery saver", text: "Like Balanced, and also stops while the computer runs on battery." },
];

const intervals: readonly { key: Interval; label: string; text: string; min: number }[] = [
  { key: "automaticGitFetchInterval", label: "Git fetch interval", text: "How often remote branches are refreshed. 0 turns it off.", min: 0 },
  { key: "providerHealthRefreshInterval", label: "Provider check interval", text: "How often the agent programs, their versions and sign-ins are checked. 0 turns it off.", min: 0 },
  { key: "hostPowerMonitorActiveInterval", label: "Power check interval", text: "How often battery and lock screen are checked while an app is used.", min: 5 },
  { key: "hostPowerMonitorIdleInterval", label: "Power check interval when idle", text: "The same while no app is used.", min: 5 },
];

const pauses: readonly { key: Pause; label: string }[] = [
  { key: "pauseWhenHostLocked", label: "Pause while the server's screen is locked" },
  { key: "pauseWhenHostLowPower", label: "Pause while the server saves power" },
  { key: "pauseWhenClientLowPower", label: "Pause while this computer saves power" },
  { key: "pauseWhenOnBattery", label: "Pause while on battery" },
];

const baseOf = (value: BackgroundActivity): Profile => (value.profile === "custom" ? value.baseProfile ?? "balanced" : value.profile);

export const rulesOf = (value: BackgroundActivity): Rules => ({ ...presets[baseOf(value)], ...(value.profile === "custom" ? value.overrides : {}) });

const preset = (profile: Profile): BackgroundActivity => ({ schemaVersion: 1, profile, overrides: {} });

/** One rule changed. Rules that equal the profile's are left out; with none left it is the profile again. */
export function withRule(value: BackgroundActivity, change: Partial<Rules>): BackgroundActivity {
  const base = baseOf(value);
  const rules = { ...rulesOf(value), ...change };
  const overrides = Object.fromEntries(Object.entries(rules).filter(([key, rule]) => rule !== presets[base][key as keyof Rules])) as Partial<Rules>;
  return Object.keys(overrides).length === 0 ? preset(base) : { schemaVersion: 1, profile: "custom", baseProfile: base, overrides };
}

function AdvancedDialog(props: { open: boolean; bound: Bound; value: BackgroundActivity; onOpenChange: (open: boolean) => void }) {
  const change = (rules: Partial<Rules>) => props.bound.set(withRule(props.value, rules));
  return (
    <Dialog
      open={props.open}
      onOpenChange={props.onOpenChange}
      title="Background activity"
      description="What the server does on its own, how often, and when it waits."
      footer={
        <>
          <Button variant="outline" label="Reset all" disabled={!props.bound.changed()} onPress={props.bound.reset} />
          <Button label="Done" onPress={() => props.onOpenChange(false)} />
        </>
      }
    >
      <View class="gap-4">
        <View class="flex-row items-center gap-4">
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-medium text-foreground">Based on</Text>
            <Text class="text-xs text-muted-foreground">Rules you do not change follow this profile.</Text>
          </View>
          <Select
            class="w-40"
            size="compact"
            accessibilityLabel="Based on"
            options={profiles.map(({ value, label }) => ({ value, label }))}
            value={baseOf(props.value)}
            onChange={(profile) => props.bound.set(preset(profile as Profile))}
          />
        </View>
        {intervals.map((interval) => (
          <View class="flex-row items-center gap-4">
            <View class="min-w-0 flex-1 gap-0.5">
              <Text class="text-sm font-medium text-foreground">{interval.label}</Text>
              <Text class="text-xs text-muted-foreground">{interval.text}</Text>
            </View>
            <NumberControl
              label={interval.label}
              unit="s"
              min={interval.min}
              max={86_400}
              value={Math.round(rulesOf(props.value)[interval.key] / S)}
              onChange={(seconds) => change({ [interval.key]: seconds * S })}
            />
          </View>
        ))}
        {pauses.map((pause) => (
          <View class="flex-row items-center gap-4">
            <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">{pause.label}</Text>
            <Switch accessibilityLabel={pause.label} checked={rulesOf(props.value)[pause.key]} onChange={(checked) => change({ [pause.key]: checked })} />
          </View>
        ))}
      </View>
    </Dialog>
  );
}

export function BackgroundActivityRow(props: { entry: Entry }) {
  const bound = bind(props.entry);
  const open = signal(false);
  const value = () => (bound.value() as BackgroundActivity | null) ?? preset("balanced");
  const custom = () => value().profile === "custom";
  const base = () => profiles.find((profile) => profile.value === baseOf(value()))!;
  return (
    <SettingRow
      entry={props.entry}
      bound={bound}
      note={
        <Text class="text-xs text-muted-foreground">{custom() ? `Your own rules, based on ${base().label}.` : base().text}</Text>
      }
    >
      <View class="flex-row items-center gap-2">
        <Select
          class="w-40"
          size="compact"
          accessibilityLabel={props.entry.title}
          placeholder="Mixed"
          disabled={bound.locked()}
          options={[...profiles.map(({ value: name, label }) => ({ value: name as string, label })), { value: "custom", label: "Advanced" }]}
          value={bound.server()?.mixed ? null : value().profile}
          onChange={(profile) => (profile === "custom" ? open.set(true) : bound.set(preset(profile as Profile)))}
        />
        <If when={custom()}><Button variant="outline" size="icon-sm" icon="settings-2" hint="Change the rules" accessibilityLabel="Change the background rules" onPress={() => open.set(true)} /></If>
      </View>
      <AdvancedDialog open={open()} bound={bound} value={value()} onOpenChange={open.set} />
    </SettingRow>
  );
}
