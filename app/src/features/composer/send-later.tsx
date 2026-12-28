// Sends what was written while a computer was away, once it is back, whatever is on screen.
import { computed, effect, signal, untracked } from "nsh";
import { toast } from "../../ui";
import { composing } from "./data";
import { contentsOf, forgetLater, sentLater, waitingAt, type Later } from "./later";
import { outbox } from "./outbox";
import { composerState } from "./state";

function Message(props: { item: Later }) {
  const { key, target } = untracked(() => props.item);
  const data = composing(target);
  const state = composerState(key);
  const out = outbox({ target, data, state, question: () => null, approvals: () => [], textKey: () => key, files: data.attachments });
  const uploading = () => data.attachments().some((file) => file.state === "preparing" || file.state === "uploading");
  const ready = computed(() => out.ready() && data.connected() && data.blocked() === null && !uploading());
  const tried = signal(false);
  effect(() => {
    // Sending takes it from the list, and with it this component, unless the computer went away again.
    if (tried()) return void (!out.busy() && tried.set(false));
    if (!ready()) return;
    untracked(() => {
      const item = waitingAt(key);
      if (!item || out.busy()) return;
      if (!out.hasContent() || (item.contents !== undefined && item.contents !== contentsOf(key, data.attachments()))) {
        forgetLater(key);
        if (out.hasContent()) toast({ type: "warning", title: "Check the changed draft before sending it again" });
        return;
      }
      out.send("background");
      if (out.busy()) tried.set(true);
      else forgetLater(key);
    });
  });
  return null;
}

/** One for the whole app. */
export function SendLater() {
  return (
    <Each of={sentLater()} key={(item) => item.key}>
      {(item) => <Message item={item()} />}
    </Each>
  );
}
