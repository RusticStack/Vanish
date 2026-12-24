// Sends what was written while a computer was away, once it is back, whatever is on screen.
import { computed, effect, signal, untracked } from "nsh";
import { composing } from "./data";
import { forgetLater, sentLater, type Later } from "./later";
import { outbox } from "./outbox";
import { composerState } from "./state";

function Message(props: { item: Later }) {
  const { key, target } = untracked(() => props.item);
  const data = composing(target);
  const state = composerState(key);
  const out = outbox({ target, data, state, question: () => null, approvals: () => [], textKey: () => key, files: data.attachments });
  const uploading = () => data.attachments().some((file) => file.state === "preparing" || file.state === "uploading");
  const ready = computed(() => data.connected() && data.blocked() === null && !uploading());
  const sent = signal(false);
  effect(() => {
    if (sent()) {
      // The connection to its state in Rust goes with this component.
      if (!state.sending()) untracked(() => forgetLater(key));
    } else if (ready()) {
      untracked(() => out.send("background"));
      sent.set(true);
    }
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
