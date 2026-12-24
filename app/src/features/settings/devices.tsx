// Android devices: whether they are used, whether agents may, and what the servers' computers have for them.
import { signal } from "nsh";
import { Devices, type DeviceList } from "vanish-native";
import { attempt, client, liveValue } from "../../shell/api";
import { Badge, Button, SettingsGroup, SettingsRow } from "../../ui";
import { CataloguePage, Hint } from "./page";
import { scope } from "./scope";

const count = (list: DeviceList, kind: "emulator" | "phone") => list.devices.filter((device) => device.kind === kind).length;
const several = (count: number, name: string) => (count === 0 ? [] : [`${count} ${name}${count === 1 ? "" : "s"}`]);

function Part(props: { title: string; there: boolean; what: string; missing: string }) {
  return (
    <SettingsRow title={props.title} description={props.there ? props.what : props.missing}>
      <Badge label={props.there ? "Found" : "Missing"} variant={props.there ? "success" : "warning"} class="self-center" />
    </SettingsRow>
  );
}

/** What one server's computer has. It is looked at only while this page is open. */
function Computer(props: { server: string; label: string }) {
  const devices = new Devices(props.server);
  const list = liveValue<DeviceList>({ now: () => devices.now(), onChange: (listener) => devices.onChange(() => listener(devices.now())) });
  const reading = signal(false);
  const refresh = async () => {
    reading.set(true);
    await attempt(`Could not look for devices on ${props.label}`, devices.refresh());
    reading.set(false);
  };
  void refresh();
  const found = () => [...several(count(list(), "emulator"), "emulator"), ...several(count(list(), "phone"), "phone")];
  return (
    <If when={list().enabled && list().listed}>
      <SettingsGroup title={props.label} actions={<Button variant="outline" size="xs" icon="refresh-cw" label="Look again" loading={reading()} onPress={() => void refresh()} />}>
        <Part title="Android SDK" there={list().sdk != null} what={list().sdk ?? ""} missing="Install it with Android Studio, or set ANDROID_HOME to its folder." />
        <Part title="Platform-Tools" there={list().adb} what="They connect to emulators and phones." missing="Install “Android SDK Platform-Tools” in Android Studio's SDK Manager." />
        <Part title="Android Emulator" there={list().emulator} what="It runs virtual devices." missing="Install “Android Emulator” in Android Studio's SDK Manager. Phones work without it." />
        <Part
          title="Devices"
          there={found().length > 0}
          what={found().join(", ")}
          missing="Create a virtual device in Android Studio's Device Manager, or connect a phone with USB debugging on. A phone in the same network works too, after adb pair and adb connect."
        />
      </SettingsGroup>
    </If>
  );
}

export function DevicesPage() {
  const servers = () => client().connections().filter(({ server, connected }) => connected && (!scope().server || scope().server === server));
  return (
    <CataloguePage
      page="devices"
      scoped="projects"
      after={
        <>
          <Hint>A device that an agent opens floats over the chat. Turn it off with “Auto-show floating preview” in the Browser settings.</Hint>
          <Each of={servers()} key={({ server }) => server}>
            {(connection) => <Computer server={connection().server} label={connection().label} />}
          </Each>
        </>
      }
    />
  );
}
