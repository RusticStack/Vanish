// One device in the right panel: its screen in the middle, the buttons beside it and the tools on request.
import { effect, signal, untracked, View } from "nsh";
import type { Device, DeviceChange, DeviceFacts } from "vanish-native";
import { attempt, type Box } from "../../shell/api";
import { Rail } from "./rail";
import { fitted, LiveScreen, NotReady, useScreen } from "./screen";
import type { Session } from "./state";
import { Parts, Tools, type Elements } from "./tools";

/** Narrower, the tools cover the screen: beside them nothing of it could be read. */
const BESIDE = 490;
const none: Elements = { shown: false, busy: false, parts: [], cut: false, chosen: null };

function Ready(props: { session: Session; device: Device }) {
  const { session, id } = untracked(() => ({ session: props.session, id: props.device.id }));
  const screen = useScreen();
  const room = signal<Box>({ width: 0, height: 0 });
  const width = signal(0);
  const tools = signal(false);
  const facts = signal<DeviceFacts | null>(null);
  const error = signal<string | null>(null);
  const reading = signal(false);
  const elements = signal(none);

  const read = async () => {
    reading.set(true);
    try {
      facts.set(await session.facts(id));
      error.set(null);
    } catch (failed) {
      error.set(failed instanceof Error ? failed.message : String(failed));
    }
    reading.set(false);
  };
  void read();
  const change = async (change: DeviceChange) => {
    const now = await session.change(id, change);
    if (now) facts.set(now);
    return now !== null;
  };
  const showElements = async (shown: boolean) => {
    if (!shown) return elements.set(none);
    elements.update((now) => ({ ...now, shown: true, busy: true }));
    const reading = session.parts(id).then(({ parts, cut }) => elements.update((now) => (now.shown ? { shown: true, busy: false, parts, cut, chosen: null } : now)));
    if (!(await attempt("Could not read the elements of the screen", reading))) elements.set(none);
  };
  const closeTools = () => {
    tools.set(false);
    elements.set(none);
  };

  let area: { focus(): void } | null = null;
  // A screen that is turned has its elements elsewhere. In another size its ratio is rounded another way.
  let ratio = untracked(screen.ratio);
  effect(() => {
    const now = screen.ratio();
    if (Math.abs(now / ratio - 1) > 0.05) elements.set(none);
    ratio = now;
  });

  const size = () => fitted(screen.ratio(), room());
  const drawer = () => (
    <Tools device={props.device} facts={facts()} error={error()} reading={reading()} onRead={() => void read()} onChange={change} elements={elements()} onElements={(shown) => void showElements(shown)} onClose={closeTools} />
  );
  return (
    <View class="min-h-0 flex-1 flex-row" onLayout={(event) => width.set(event.bounds.size.width)}>
      <View class="min-w-0 flex-1 p-3" focusable ref={(view) => void (area = view)}>
        <View class="min-h-0 flex-1 items-center justify-center" onLayout={(event) => room.set({ width: event.bounds.size.width, height: event.bounds.size.height })}>
          <View class="overflow-hidden rounded-lg border border-border" style={{ width: size().width, height: size().height }}>
            <LiveScreen session={session} device={props.device} screen={screen} onLeave={() => area?.focus()}>
              <If when={elements().shown && screen.live()}>
                <Parts parts={elements().parts} chosen={elements().chosen} onChoose={(chosen) => elements.update((now) => ({ ...now, chosen }))} />
              </If>
            </LiveScreen>
          </View>
        </View>
        <If when={tools() && width() < BESIDE}>
          <View class="absolute inset-y-0 right-0 shadow-popup">{drawer()}</View>
        </If>
      </View>
      <If when={tools() && width() >= BESIDE}>{drawer()}</If>
      <Rail session={session} device={props.device} screen={screen} facts={facts()} onChange={(next) => void change(next)} tools={tools()} onTools={() => (untracked(tools) ? closeTools() : tools.set(true))} />
    </View>
  );
}

export function DeviceTab(props: { session: Session; device: Device }) {
  return (
    <If when={props.device.phase === "ready"} else={<NotReady session={props.session} device={props.device} />}>
      <Ready session={props.session} device={props.device} />
    </If>
  );
}
