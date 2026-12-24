// All devices of the server's computer: turning them on, what is missing, and opening one.
import { signal, Text, untracked, View } from "nsh";
import type { Device, DeviceTrouble } from "vanish-native";
import { client, confirm, navigate, type Surface } from "../../shell/api";
import { Button, EmptyState, Icon, ListRow, ScrollArea, SectionHeader, Skeleton, Spinner, Switch } from "../../ui";
import type { Session } from "./state";

/** The server's name inside a sentence. */
const serverName = (session: Session) => {
  const label = client().connections().find((connection) => connection.server === session.home.server)?.label ?? "the server";
  return label === "This computer" ? "this computer" : label;
};

/** What went wrong, with what the program said on request. */
export function Trouble(props: { trouble: DeviceTrouble; onRetry?: () => void }) {
  const open = signal(false);
  return (
    <View class="gap-2 rounded-lg border border-border bg-card px-3 py-2" role="alert">
      <View class="flex-row items-start gap-2">
        <View class="h-5 justify-center">
          <Icon name="triangle-alert" size="sm" tone="warning" />
        </View>
        <Text class="min-w-0 flex-1 text-sm text-foreground">{props.trouble.message}</Text>
      </View>
      <If when={open() ? props.trouble.details : null}>
        {(details) => (
          <View class="rounded-md bg-code p-2" selectable>
            <Text class="font-mono text-xs text-muted-foreground">{details()}</Text>
          </View>
        )}
      </If>
      <If when={props.trouble.details || props.onRetry}>
        <View class="flex-row justify-end gap-1">
          <If when={props.trouble.details}>
            <Button variant="ghost-muted" size="xs" label="Details" expanded={open()} onPress={() => open.update((now) => !now)} />
          </If>
          <If when={props.onRetry}>
            <Button variant="outline" size="xs" label="Try again" onPress={() => props.onRetry?.()} />
          </If>
        </View>
      </If>
    </View>
  );
}

/** Devices are off until somebody wants them. */
function Setup(props: { session: Session }) {
  const agents = signal(false);
  const busy = signal(false);
  const turnOn = async () => {
    busy.set(true);
    const { session } = untracked(() => ({ session: props.session }));
    if (await session.turnOn(untracked(agents))) await session.refresh();
    busy.set(false);
  };
  return (
    <ScrollArea contentClass="min-h-full items-center justify-center p-6">
      <View class="w-full max-w-90 gap-5">
        <View class="items-center gap-3">
          <View class="size-10 items-center justify-center rounded-xl border border-border bg-card">
            <Icon name="smartphone" size="lg" />
          </View>
          <View class="gap-1">
            <Text class="text-center text-base font-medium text-foreground" role="header">
              Android devices beside your chats
            </Text>
            <Text class="text-center text-sm text-muted-foreground">
              {`See and control the emulators and phones on ${serverName(props.session)}. Vanish uses the Android SDK that is installed there and downloads nothing.`}
            </Text>
          </View>
        </View>
        <View class="flex-row items-center gap-3 rounded-lg border border-border bg-card px-3 py-2.5">
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-medium text-foreground">Agents can use devices</Text>
            <Text class="text-xs text-muted-foreground">They see the screen, tap, type, and install apps. You can change it in the settings.</Text>
          </View>
          <Switch accessibilityLabel="Agents can use devices" checked={agents()} onChange={agents.set} />
        </View>
        <Button class="self-center" label="Turn on devices" loading={busy()} onPress={() => void turnOn()} />
      </View>
    </ScrollArea>
  );
}

const standing: Record<Device["phase"], string> = {
  stopped: "Off",
  starting: "Starting…",
  ready: "On",
  stopping: "Turning off…",
  unauthorized: "Not allowed yet",
  offline: "Not connected",
  noPermission: "No access",
};

/** What a person can do so that a phone can be used. */
export const advice: Partial<Record<Device["phase"], string>> = {
  unauthorized: "Unlock the phone and confirm “Allow USB debugging”. Its screen then shows by itself.",
  offline: "Check the phone's cable, and that USB debugging is on.",
  noPermission: "This computer does not let you use the phone over USB. Add yourself to the group plugdev and install the Android udev rules of your distribution, then connect the phone again.",
};

export async function turnOff(session: Session, devices: readonly Device[]) {
  const name = devices.length === 1 ? devices[0]!.name : `${devices.length} emulators`;
  const sure = await confirm({
    title: `Turn off ${name}?`,
    description: devices.length === 1 ? "It closes in every chat that shows it." : "They close in every chat that shows them.",
    confirmLabel: "Turn off",
    destructive: true,
  });
  if (sure) await session.shutDown(devices.map((device) => device.id));
}

function Row(props: { session: Session; surface: Surface; device: Device }) {
  const usable = () => props.device.phase === "stopped" || props.device.phase === "starting" || props.device.phase === "ready";
  const open = () => void props.session.open(props.device.id, untracked(() => props.surface.id));
  const about = () => [props.device.version, standing[props.device.phase]].filter(Boolean).join(" · ");
  return (
    <View>
      <ListRow
        title={props.device.name}
        subtitle={about()}
        icon="smartphone"
        accessibilityLabel={`${props.device.name}, ${about()}`}
        onPress={open}
        trailing={
          <View class="flex-row items-center gap-1">
            <If when={props.device.phase === "starting" || props.device.phase === "stopping"}>
              <Spinner size="sm" tone="muted" />
            </If>
            <If when={props.device.kind === "emulator" && props.device.phase === "ready"}>
              <Button variant="ghost-muted" size="icon-xs" icon="power" accessibilityLabel={`Turn off ${props.device.name}`} hint="Turn off" onPress={() => void turnOff(props.session, [props.device])} />
            </If>
            <If when={usable()}>
              <Button variant="outline" size="xs" label={props.device.phase === "stopped" ? "Start" : "Open"} accessibilityLabel={`${props.device.phase === "stopped" ? "Start" : "Open"} ${props.device.name}`} onPress={open} />
            </If>
          </View>
        }
      />
      <If when={advice[props.device.phase]}>{(advice) => <Text class="pb-1 pl-8.5 pr-2.5 text-xs text-muted-foreground">{advice()}</Text>}</If>
      <If when={props.device.trouble}>
        {(trouble) => (
          <View class="py-1">
            <Trouble trouble={trouble()} />
          </View>
        )}
      </If>
    </View>
  );
}

function Group(props: { session: Session; surface: Surface; label: string; devices: readonly Device[] }) {
  return (
    <If when={props.devices.length > 0}>
      <View class="gap-0.5">
        <SectionHeader label={props.label} />
        <Each of={props.devices} key={(device) => device.id}>
          {(device) => <Row session={props.session} surface={props.surface} device={device()} />}
        </Each>
      </View>
    </If>
  );
}

function Rows(props: { session: Session; surface: Surface }) {
  const list = () => props.session.list();
  const reading = signal(false);
  const refresh = async () => {
    reading.set(true);
    await untracked(() => props.session).refresh();
    reading.set(false);
  };
  // The server looks only while somebody wants to know.
  void refresh();
  const kind = (kind: Device["kind"]) => list().devices.filter((device) => device.kind === kind);
  const running = () => kind("emulator").filter((device) => device.phase === "ready");
  const again = () => <Button variant="outline" size="sm" icon="refresh-cw" label="Look again" loading={reading()} onPress={() => void refresh()} />;
  return (
    <If
      when={list().adb || list().devices.length > 0 || !list().listed}
      else={<EmptyState icon="smartphone" title="Android tools are missing" description={list().trouble?.message ?? "The Android SDK was not found."} actions={again()} />}
    >
      <If
        when={list().devices.length > 0 || !list().listed || list().trouble}
        else={
          <EmptyState
            icon="smartphone"
            title="No Android devices"
            description="Create a virtual device in Android Studio's Device Manager, or connect a phone with USB debugging on."
            actions={again()}
          />
        }
      >
        <ScrollArea contentClass="items-center p-3">
          <View class="w-full max-w-160 gap-3">
            <View class="min-h-8 flex-row items-center gap-1 pl-2">
              <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
                {`Devices on ${serverName(props.session)}`}
              </Text>
              <If when={running().length > 1}>
                <Button variant="ghost-muted" size="xs" label="Turn off all" onPress={() => void turnOff(props.session, running())} />
              </If>
              <Button variant="ghost" size="icon-xs" icon="settings" accessibilityLabel="Device settings" hint="Device settings" onPress={() => navigate({ name: "settings", page: "devices" })} />
              <Button variant="ghost" size="icon-xs" icon="refresh-cw" accessibilityLabel="Look for devices" hint="Look again" loading={reading()} onPress={() => void refresh()} />
            </View>
            <If when={list().trouble}>{(trouble) => <Trouble trouble={trouble()} onRetry={() => void refresh()} />}</If>
            <If when={!list().listed}>
              <View class="gap-2 px-2" accessible accessibilityLabel="Looking for devices">
                <Skeleton class="h-8" />
                <Skeleton class="h-8" />
              </View>
            </If>
            <Group session={props.session} surface={props.surface} label="Emulators" devices={kind("emulator")} />
            <If when={list().listed && list().adb && !list().emulator}>
              <Text class="px-2 text-xs text-muted-foreground">The SDK has no emulator. Install “Android Emulator” in Android Studio's SDK Manager to start virtual devices here.</Text>
            </If>
            <Group session={props.session} surface={props.surface} label="Phones" devices={kind("phone")} />
          </View>
        </ScrollArea>
      </If>
    </If>
  );
}

export function DeviceList(props: { session: Session; surface: Surface }) {
  const list = () => props.session.list();
  return (
    <If
      when={list().ready}
      else={
        <If
          when={list().error}
          else={
            <View class="flex-1 items-center justify-center">
              <Spinner label="Looking for devices" tone="muted" />
            </View>
          }
        >
          {(error) => (
            <EmptyState
              icon="smartphone"
              title="Could not look for devices"
              description={error()}
              actions={<Button variant="outline" size="sm" label="Try again" onPress={() => void props.session.refresh()} />}
            />
          )}
        </If>
      }
    >
      <If when={list().enabled} else={<Setup session={props.session} />}>
        <Rows session={props.session} surface={props.surface} />
      </If>
    </If>
  );
}
