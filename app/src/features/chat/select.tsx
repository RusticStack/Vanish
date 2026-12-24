// What can be done with text selected in an answer: a bar beside the selection.
import { signal, Text, View, type ViewRef } from "nsh";
import { attempt, runCommand, type Command } from "../../shell/api";
import { Button } from "../../ui";
import { quote, quoteHere } from "./answer";
import { openChat } from "./links";
import { once, type ChatView } from "./view";

/** Longer texts are not quoted. */
const LONGEST = 8000;
const BAR = { width: 230, height: 36, gap: 6, edge: 8 };

interface Box {
  origin: { x: number; y: number };
  size: { width: number; height: number };
}
interface Selected {
  text: string;
  bounds?: Box | null;
  anchor?: { key: string } | null;
  focus?: { key: string } | null;
  dragging: boolean;
}

const citable = new Set(["answer", "sent", "plan"]);

/** Follows the selection of the chat's rows. */
export function selection(view: ChatView, area: () => ViewRef | null) {
  const selected = signal<Selected | null>(null);
  /** The text, when it lies in one answer. */
  const text = () => {
    const now = selected();
    const key = now?.anchor?.key;
    if (!now || !key || now.focus?.key !== key || !now.text.trim()) return null;
    return citable.has(view.rows.find(key)?.body.kind ?? "") ? now.text : null;
  };
  const cite = () => {
    const said = once(text);
    if (said === null || said.length > LONGEST) return;
    if (!quoteHere(view, said, "citing the selection")) return;
    area()?.clearSelection();
    runCommand("composer.focus");
  };
  /** A chat of its own beside this one that knows it and starts with the quote. */
  const aside = async () => {
    const said = once(text);
    if (said === null || said.length > LONGEST || !view.chat) return;
    area()?.clearSelection();
    let thread = "";
    if (!(await attempt("Could not start a side chat", view.feed.fork(null, true, null).then((made) => (thread = made))))) return;
    quote({ server: view.chat.server, thread }, said);
    openChat(view, { thread, title: "Side chat" }, true);
  };
  const command: Command = { id: "chat.citeSelection", title: "Cite selection in composer", icon: "quote", enabled: () => text() !== null, run: cite };
  return { selected, text, cite, aside, command };
}

export function SelectionBar(props: { of: ReturnType<typeof selection>; width: number; height: number }) {
  const shown = () => {
    const now = props.of.selected();
    if (!now || now.dragging || props.of.text() === null) return null;
    const box = now.bounds;
    if (!box) return { left: BAR.edge, top: props.height - BAR.height - BAR.edge };
    const under = box.origin.y + box.size.height + BAR.gap;
    const over = box.origin.y - BAR.gap - BAR.height;
    // The selection is scrolled out of view.
    if (under < 0 || box.origin.y > props.height) return null;
    const top = under + BAR.height + BAR.edge <= props.height ? under : over >= BAR.edge ? over : props.height - BAR.height - BAR.edge;
    return { left: Math.max(BAR.edge, Math.min(box.origin.x, props.width - BAR.width - BAR.edge)), top };
  };
  const long = () => (props.of.text()?.length ?? 0) > LONGEST;
  return (
    <If when={shown()}>
      {(place) => (
        <View class="absolute flex-row gap-0.5 rounded-lg border border-border bg-popover p-1 shadow-lg" role="toolbar" accessibilityLabel="Selection actions" style={place()}>
          <Button
            variant="ghost"
            size="sm"
            icon="quote"
            label={long() ? "Shorten selection" : "Cite"}
            accessibilityLabel={long() ? "Selection is too long to cite" : "Cite selection in composer"}
            disabled={long()}
            onPress={props.of.cite}
          />
          <If when={!long()}>
            <Button variant="ghost" size="sm" icon="messages-square" label="Ask in side chat" onPress={() => void props.of.aside()} />
          </If>
        </View>
      )}
    </If>
  );
}
