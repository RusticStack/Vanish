// The terminals of a chat: in the drawer under it, and in the right panel.
import { type PanelProps, closeSurface, setTerminalOpen } from "../../shell/api";
import { onePage } from "../../ui";
import { TerminalArea } from "./area";
import { homeKey, homeOf, panelKeyOf } from "./state";

export { runInTerminal, showTerminal } from "./state";

export function TerminalPanel(props: PanelProps) {
  const home = () => homeOf(props.chat);
  return (
    <Each of={[home()]} key={homeKey}>
      {/* A phone has one place for them, so it is the chat's drawer as well. */}
      {(home) => (
        <TerminalArea
          home={home()}
          place={onePage() ? homeKey(home()) : panelKeyOf(home(), props.surface.id)}
          drawer={onePage()}
          page={props.surface.id}
          onEmpty={() => closeSurface(props.surface.id)}
        />
      )}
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
