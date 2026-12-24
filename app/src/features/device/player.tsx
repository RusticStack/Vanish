// A device that floats over the chat while the panel is closed or shows something else.
import { untracked, View } from "nsh";
import type { Device } from "vanish-native";
import { floating, FloatingFrame, showInPanel } from "../../shell/api";
import { Button } from "../../ui";
import { buttons } from "./rail";
import { LiveScreen, NotReady, useScreen } from "./screen";
import { KIND, type Session } from "./state";

function Player(props: { session: Session; device: Device }) {
  const { home, beside, id } = untracked(() => ({ home: props.session.home, beside: props.session.beside, id: props.device.id }));
  const screen = useScreen();
  return (
    <FloatingFrame
      home={home}
      kind={KIND}
      label="Floating device preview"
      title={props.device.name}
      icon="smartphone"
      ratio={screen.ratio()}
      onPanel={beside ? undefined : () => showInPanel(home, KIND, id, untracked(() => props.device.name))}
      bar={
        <View class="h-7 flex-row items-center justify-center gap-2" role="toolbar" accessibilityLabel="Device controls">
          {buttons.map(({ button, label, icon }) => (
            <Button variant="ghost" size="icon-xs" icon={icon} accessibilityLabel={label} hint={label} disabled={!screen.live()} onPress={() => screen.view()?.press(button)} />
          ))}
        </View>
      }
    >
      <If when={props.device.phase === "ready"} else={<NotReady session={props.session} device={props.device} />}>
        <LiveScreen session={props.session} device={props.device} screen={screen} onLeave={() => {}} />
      </If>
    </FloatingFrame>
  );
}

export function Players(props: { session: Session }) {
  const shown = () => {
    const device = props.session.find(floating(props.session.home, KIND) ?? "");
    return device ? [device] : [];
  };
  return (
    <Each of={shown()} key={(device) => device.id}>
      {(device) => <Player session={props.session} device={device()} />}
    </Each>
  );
}
