// Sends what was written while a computer was away, once it is back, whatever is on screen.
import { computed, effect, signal, untracked } from "nsh";
import { toast } from "../../ui";
import { composing } from "./data";
import { forgetLater, recoverLater, sentLater, waitingAt, type Later } from "./later";
import { outbox } from "./outbox";
import { composerState } from "./state";

function Message(props: { item: Later }) {
  const { key, target } = untracked(() => props.item);
  const data = composing(target);
  const state = composerState(key);
  const out = outbox({ target, data, state, question: () => null, approvals: () => [], textKey: () => key, files: data.attachments });
  const uploading = () => data.attachments().some((file) => file.state === "preparing" || file.state === "uploading");
  const ready = computed(() => out.ready() && !out.busy() && (!props.item.confirmed || (data.connected() && data.blocked() === null && !uploading())));
  const tried = signal(false);
  let recovering: Later | undefined;
  const recover = (item: Later) => {
    if (waitingAt(key) !== item) return;
    recovering = item;
    void recoverLater(item).then(
      () => toast({ type: "warning", title: "Check the recovered draft before sending it again" }),
      () => toast({ type: "error", title: "Could not recover a message to send later", actions: [{ label: "Retry", onPress: () => recover(item) }] }),
    );
  };
  effect(() => {
    // Sending takes it from the list, and with it this component, unless the computer went away again.
    if (tried()) return void (!out.busy() && tried.set(false));
    if (!ready()) return;
    untracked(() => {
      const item = waitingAt(key);
      if (!item || out.busy()) return;
      if (!item.confirmed) {
        if (recovering !== item) recover(item);
        return;
      }
      if (!out.hasContent()) {
        forgetLater(key);
        return;
      }
      out.send("background", item.id);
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
