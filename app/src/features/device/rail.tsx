// The buttons beside a device's screen: those of the device, what is changed often, and everything else.
import { signal, untracked, View } from "nsh";
import type { Device, DeviceButton, DeviceChange, DeviceFacts, DeviceText, DeviceTurn } from "vanish-native";
import { closeSurface, float, setPanelOpen } from "../../shell/api";
import { Button, Menu, type IconName, type MenuEntry } from "../../ui";
import { turnOff } from "./list";
import type { Screen } from "./screen";
import { KIND, showAll, type Session } from "./state";

export const buttons: readonly { button: DeviceButton; label: string; icon: IconName }[] = [
  { button: "back", label: "Back", icon: "arrow-left" },
  { button: "home", label: "Home", icon: "house" },
  { button: "recents", label: "Recent apps", icon: "layers-3" },
];

const turns: readonly { value: DeviceTurn; label: string }[] = [
  { value: "portrait", label: "Upright" },
  { value: "landscapeLeft", label: "Turned left" },
  { value: "landscapeRight", label: "Turned right" },
  { value: "portraitUpsideDown", label: "Upside down" },
];

export const textSizes: readonly { value: DeviceText; label: string }[] = [
  { value: "small", label: "Small" },
  { value: "default", label: "Default" },
  { value: "large", label: "Large" },
  { value: "extraLarge", label: "Extra large" },
];

const Line = () => <View class="my-1 h-px w-5 bg-border" />;

export function Rail(props: {
  session: Session;
  device: Device;
  screen: Screen;
  facts: DeviceFacts | null;
  onChange: (change: DeviceChange) => void;
  tools: boolean;
  onTools: () => void;
}) {
  const taking = signal(false);
  const live = () => props.screen.live();
  const press = (button: DeviceButton) => props.screen.view()?.press(button);
  const screenshot = async () => {
    taking.set(true);
    await untracked(() => props.session.screenshot(props.device.id));
    taking.set(false);
  };
  const over = () => {
    setPanelOpen(false);
    float(props.session.home, KIND, props.device.id);
  };
  const dark = () => props.facts?.theme === "dark";
  const more = (): MenuEntry[] => [
    { label: "Float over chat", icon: "picture-in-picture-2", onSelect: over },
    { label: "All devices", icon: "smartphone", onSelect: showAll },
    "separator",
    { label: "Volume up", icon: "volume-2", disabled: !live(), onSelect: () => press("volumeUp") },
    { label: "Volume down", icon: "volume-1", disabled: !live(), onSelect: () => press("volumeDown") },
    { label: "Power button", icon: "power", disabled: !live(), onSelect: () => press("power") },
    "separator",
    { label: "Close", icon: "x", onSelect: () => closeSurface(`${KIND}:${props.device.id}`) },
    props.device.kind === "emulator" && { label: `Turn off ${props.device.name}…`, icon: "power", destructive: true, onSelect: () => void turnOff(props.session, [props.device]) },
  ];
  return (
    <View class="w-10 items-center gap-1 border-l border-border py-2" role="toolbar" accessibilityLabel="Device controls">
      {buttons.map(({ button, label, icon }) => (
        <Button variant="ghost" size="icon-sm" icon={icon} accessibilityLabel={label} hint={label} disabled={!live()} onPress={() => press(button)} />
      ))}
      <Line />
      <Menu
        placement="left"
        trigger={<Button variant="ghost" size="icon-sm" icon="rotate-cw-square" accessibilityLabel="Turn the device" hint="Turn the device" />}
        items={turns.map(({ value, label }) => ({ label, onSelect: () => props.onChange({ turn: value }) }))}
      />
      <Button
        variant="ghost"
        size="icon-sm"
        icon={dark() ? "moon" : "sun"}
        accessibilityLabel="Dark mode"
        hint={dark() ? "Change to light mode" : "Change to dark mode"}
        selected={dark()}
        disabled={!props.facts?.theme}
        onPress={() => props.onChange({ theme: dark() ? "light" : "dark" })}
      />
      <Menu
        placement="left"
        trigger={<Button variant="ghost" size="icon-sm" icon="a-large-small" accessibilityLabel="Text size" hint="Text size" disabled={!props.facts?.text} />}
        items={textSizes.map(({ value, label }) => ({ label, checked: props.facts?.text === value, onSelect: () => props.onChange({ text: value }) }))}
      />
      <Button variant="ghost" size="icon-sm" icon="sliders-horizontal" accessibilityLabel="Device tools" hint="Device tools" expanded={props.tools} onPress={() => props.onTools()} />
      <Line />
      <Button variant="ghost" size="icon-sm" icon="camera" accessibilityLabel="Add a screenshot to the message" hint="Add a screenshot to the message" loading={taking()} onPress={() => void screenshot()} />
      <Menu align="end" placement="left" trigger={<Button variant="ghost" size="icon-sm" icon="ellipsis" accessibilityLabel="More about the device" hint="More" />} items={more()} />
    </View>
  );
}
