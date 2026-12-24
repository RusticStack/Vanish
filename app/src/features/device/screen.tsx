// The screen of one device as it is drawn, with what stands in for it. The panel and the floating frame both
// show it.
import { signal, Text, View, type JSX } from "nsh";
import { DeviceScreenView, type Device, type DeviceScreenState, type DeviceScreenViewRef } from "vanish-native";
import type { Box } from "../../shell/api";
import { Button, EmptyState, Spinner, trackEditable } from "../../ui";
import { advice, Trouble } from "./list";
import type { Session } from "./state";

const waiting: DeviceScreenState = { link: "connecting", drawn: false, late: false };
/** The shape of a phone, until the device tells its own. */
const FIRST_RATIO = 9 / 20;

export interface Screen {
  state: () => DeviceScreenState;
  view: () => DeviceScreenViewRef | null;
  ratio: () => number;
  live: () => boolean;
  hear: (state: DeviceScreenState) => void;
  attach: (view: DeviceScreenViewRef) => void;
}

export function useScreen(): Screen {
  const state = signal(waiting);
  const view = signal<DeviceScreenViewRef | null>(null);
  return { state, view, ratio: () => state().ratio ?? FIRST_RATIO, live: () => state().link === "live", hear: state.set, attach: view.set };
}

/** The largest screen of this shape in a room. */
export function fitted(ratio: number, room: Box): Box {
  const width = Math.max(1, Math.min(room.width, room.height * ratio));
  return { width: Math.round(width), height: Math.round(width / ratio) };
}

/** A few words over the picture, which stays as it was. */
const Note = (props: { text: string }) => (
  <View class="pointer-events-none absolute inset-x-2 top-2 items-center">
    <View class="rounded-full border border-border bg-popover px-2.5 py-1 shadow-popup" role="status" accessibilityLiveRegion="polite">
      <Text class="text-center text-xs text-popover-foreground">{props.text}</Text>
    </View>
  </View>
);

function OverScreen(props: { device: Device; screen: Screen }) {
  const state = () => props.screen.state();
  const over = () => state().link === "gone" || state().link === "unavailable";
  const note = () => {
    if (over() || !state().drawn) return null;
    return state().link === "connecting" ? "Input disconnected, reconnecting…" : (state().message ?? null);
  };
  return (
    <>
      <If when={!over() && !state().drawn}>
        <View class="pointer-events-none absolute inset-0 items-center justify-center gap-3 p-4">
          <Spinner label={`Connecting to ${props.device.name}`} tone="muted" />
          <If when={state().message ?? (state().late ? "Waiting for the picture of the device…" : null)}>
            {(text) => <Text class="text-center text-xs text-muted-foreground">{text()}</Text>}
          </If>
        </View>
      </If>
      <If when={note()}>{(text) => <Note text={text()} />}</If>
      <If when={over()}>
        <View class="absolute inset-0 bg-background">
          <EmptyState
            icon="unplug"
            title="The screen is not there"
            description={state().message ?? "The connection to the device ended."}
            actions={<Button variant="outline" size="sm" icon="refresh-cw" label="Reconnect" onPress={() => props.screen.view()?.retry()} />}
          />
        </View>
      </If>
    </>
  );
}

/** The live screen. It fills its view, which has the shape of the screen. */
export function LiveScreen(props: { session: Session; device: Device; screen: Screen; onLeave: () => void; children?: JSX.Element }) {
  const editable = trackEditable();
  return (
    <View class="min-h-0 flex-1 overflow-hidden bg-card" onFocusIn={editable.onFocus} onFocusOut={editable.onBlur}>
      <DeviceScreenView
        class="min-h-0 flex-1"
        ref={props.screen.attach}
        server={props.session.home.server}
        device={props.device.id}
        name={props.device.name}
        onState={props.screen.hear}
        onLeave={() => props.onLeave()}
      />
      {props.children}
      <OverScreen device={props.device} screen={props.screen} />
    </View>
  );
}

/** Why a device has no screen now, and what to do about it. */
export function NotReady(props: { session: Session; device: Device }) {
  const start = () => void props.session.open(props.device.id);
  return (
    <If
      when={props.device.phase === "starting" || props.device.phase === "stopping"}
      else={
        <If
          when={props.device.phase === "stopped"}
          else={<EmptyState icon={props.device.phase === "unauthorized" ? "shield-question" : "unplug"} title={props.device.phase === "unauthorized" ? `${props.device.name} asks you first` : `${props.device.name} is not connected`} description={advice[props.device.phase]} />}
        >
          <View class="flex-1 items-center justify-center gap-4 p-4">
            <EmptyState
              class="flex-none"
              icon="power"
              title={props.device.trouble ? `${props.device.name} did not start` : `${props.device.name} is off`}
              actions={<Button variant="outline" size="sm" icon="power" label={props.device.trouble ? "Try again" : "Start"} onPress={start} />}
            />
            <If when={props.device.trouble}>
              {(trouble) => (
                <View class="w-full max-w-120">
                  <Trouble trouble={trouble()} />
                </View>
              )}
            </If>
          </View>
        </If>
      }
    >
      <View class="flex-1 items-center justify-center gap-3 p-4" accessibilityLiveRegion="polite">
        <Spinner label={props.device.phase === "starting" ? `Starting ${props.device.name}` : `Turning off ${props.device.name}`} tone="muted" />
        <Text class="text-center text-sm text-foreground">{props.device.phase === "starting" ? `Starting ${props.device.name}…` : `Turning off ${props.device.name}…`}</Text>
        <If when={props.device.phase === "starting"}>
          <Text class="text-center text-xs text-muted-foreground">This can take a minute.</Text>
        </If>
      </View>
    </If>
  );
}
