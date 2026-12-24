// What the phone tells while the app is closed. One quiet connection per computer in Rust
// serves it; without the system's permission there would be nothing to serve.
import { effect, lifecycle, Notifications, signal, Text, untracked, View, type NotificationPermission } from "nsh";
import { AppSettings } from "nsh/mobile";
import { Computers } from "vanish-native";
import { setSetting, setting } from "../../shell/api";
import { Button, Icon, SettingsGroup, SettingsRow, Switch, toast, type IconName } from "../../ui";
import { computers } from "./computers";

const permission = signal<NotificationPermission | null>(null);

/** Reads it again when the user comes back: the system's settings change it. */
export function usePermission() {
  effect(() => {
    if (lifecycle() !== "active") return;
    void Notifications.permission().then(permission.set).catch((error) => console.warn("the permission could not be read", error));
  });
}

/** Asks the system once, then keeps the connection when the app is closed. */
export async function turnOn(): Promise<boolean> {
  const answer = await Notifications.requestPermission().catch(() => "unavailable" as const);
  permission.set(answer);
  if (answer !== "granted") return false;
  if (Computers.stayConnected(true)) return true;
  toast({ type: "error", title: "Android did not let Vanish stay connected", description: "Try again with the app in front." });
  return false;
}

/** The settings of the service's notifications follow the app's. */
export function useNotices() {
  effect(() => Computers.setNotices(setting("noticeSound"), setting("notificationsOnlyWhenNeeded")));
}

const reasons: { icon: IconName; text: string }[] = [
  { icon: "circle-check", text: "An agent finished or failed" },
  { icon: "shield", text: "An agent needs your approval" },
  { icon: "circle-question-mark", text: "An agent asks you something" },
];

/** After the first computer: the moment the question makes sense. */
export function AskNotices(props: { computer: string; onDone: () => void }) {
  const busy = signal(false);
  const on = async () => {
    busy.set(true);
    await turnOn();
    busy.set(false);
    props.onDone();
  };
  return (
    <View class="flex-1 justify-center gap-8 px-6">
      <View class="gap-3">
        <View class="size-14 items-center justify-center rounded-2xl bg-primary/16"><Icon name="bell" size="xl" tone="primary" /></View>
        <Text class="text-2xl font-semibold tracking-tight text-foreground" role="header">Hear from your agents while the app is closed?</Text>
        <Text class="text-base text-muted-foreground">{`The phone then keeps one quiet connection to ${props.computer}. Android shows a small notice for it and asks for your permission.`}</Text>
      </View>
      <View class="gap-3">
        <Each of={reasons} key={(reason) => reason.text}>
          {(reason) => (
            <View class="flex-row items-center gap-3">
              <Icon name={reason().icon} size="lg" />
              <Text class="min-w-0 flex-1 text-base text-foreground">{reason().text}</Text>
            </View>
          )}
        </Each>
      </View>
      <View class="gap-2">
        <Button label="Turn on notifications" loading={busy()} onPress={() => void on()} />
        <Button variant="ghost" label="Not now" onPress={() => props.onDone()} />
      </View>
    </View>
  );
}

export function NoticeSettings() {
  usePermission();
  const on = () => computers().stayConnected;
  const refused = () => permission() === "denied";
  const change = async (next: boolean) => {
    if (!next) return void Computers.stayConnected(false);
    if (!(await turnOn()) && untracked(refused)) void openSystem();
  };
  const openSystem = async () => {
    const opened = await AppSettings.open().catch(() => ({ opened: false }));
    if (!opened.opened) toast({ type: "error", title: "Open the phone’s settings and allow notifications for Vanish" });
  };
  return (
    <View class="gap-7">
      <SettingsGroup title="While the app is closed">
        <SettingsRow title="Notifications" description="Keeps one quiet connection to your computers, also after you swipe the app away. Off: the phone hears nothing until you open Vanish.">
          <Switch checked={on() && !refused()} accessibilityLabel="Notifications while the app is closed" onChange={(next) => void change(next)} />
        </SettingsRow>
        <If when={refused()}>
          <SettingsRow title="Android blocks them" description="Allow notifications for Vanish in the phone’s settings.">
            <Button size="sm" variant="outline" label="Open settings" onPress={() => void openSystem()} />
          </SettingsRow>
        </If>
        <SettingsRow title="Only when an agent needs you" description="Approvals, questions and failures. A finished turn stays quiet.">
          <Switch checked={setting("notificationsOnlyWhenNeeded")} disabled={!on()} accessibilityLabel="Only when an agent needs you" onChange={(next) => setSetting("notificationsOnlyWhenNeeded", next)} />
        </SettingsRow>
        <SettingsRow title="Sound" description="Off: they show without a sound or vibration.">
          <Switch checked={setting("noticeSound")} disabled={!on()} accessibilityLabel="Sound" onChange={(next) => setSetting("noticeSound", next)} />
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup title="While the app is open">
        <SettingsRow title="Notices in the app" description="A short notice at the top when another chat finishes or needs you.">
          <Switch checked={setting("inAppNotificationsEnabled")} accessibilityLabel="Notices in the app" onChange={(next) => setSetting("inAppNotificationsEnabled", next)} />
        </SettingsRow>
      </SettingsGroup>
    </View>
  );
}
