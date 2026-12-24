// The terminals of a chat: in the drawer under it, and in the right panel.
import { registerRegion, type PanelProps, closeSurface, setTerminalOpen } from "../../shell/api";
import { TerminalArea } from "./area";
import { homeKey, homeOf, panelKeyOf } from "./state";

export { runInTerminal } from "./state";

export function TerminalPanel(props: PanelProps) {
  const home = () => homeOf(props.chat);
  return (
    <Each of={[home()]} key={homeKey}>
      {(home) => <TerminalArea home={home()} place={panelKeyOf(home(), props.surface.id)} drawer={false} onEmpty={() => closeSurface(props.surface.id)} />}
    </Each>
  );
}

/** The drawer under the chat. */
export function TerminalDrawer(props: { chat: PanelProps["chat"] }) {
  const home = () => homeOf(props.chat);
  const hide = () => setTerminalOpen(false);
  return (
    <Each of={[home()]} key={homeKey}>
      {(home) => <TerminalArea home={home()} place={homeKey(home())} drawer onHide={hide} onEmpty={hide} />}
    </Each>
  );
}
