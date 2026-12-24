// A placeholder for the terminal task, which keeps the exports.
import { Placeholder, type PanelProps } from "../../shell/api";

export function TerminalPanel(_props: PanelProps) {
  return <Placeholder name="Terminal" icon="square-terminal" />;
}

/** The drawer under the chat. */
export function TerminalDrawer(_props: { chat: PanelProps["chat"] }) {
  return <Placeholder name="Terminal" icon="square-terminal" />;
}
