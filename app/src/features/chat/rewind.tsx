// "Edit from here": back to before a message, with or without its files.
import { signal, untracked } from "nsh";
import { draft, draftKey, setDraft } from "../../shell/api";
import { Button, Dialog } from "../../ui";
import { act, type ChatView } from "./view";

export function RewindDialog(props: { view: ChatView }) {
  const busy = signal(false);
  const close = () => props.view.rewinding.set(null);
  const go = async (files: boolean) => {
    const target = props.view.rewinding();
    if (!target) return;
    busy.set(true);
    const done = await act(props.view, "Could not go back to this message.", props.view.feed.rewind(target.turn, files));
    busy.set(false);
    close();
    if (!done || !props.view.chat) return;
    // The message comes back to be changed; what was typed since stays under it.
    const key = draftKey({ chat: props.view.chat, server: props.view.chat.server, projectId: null });
    setDraft(key, [target.text, untracked(() => draft(key))].filter(Boolean).join("\n\n"));
  };
  return (
    <Dialog
      open={props.view.rewinding() !== null}
      onOpenChange={(open) => {
        if (!open && !busy()) close();
      }}
      title="Edit from here?"
      description="Rewind chat to before this message. Your prompt returns to the composer. “Revert files too” also undoes your own edits."
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={close} />
          <Button variant="destructive-outline" label="Revert files too" disabled={busy()} onPress={() => void go(true)} />
          <Button label="Revert and keep changes" loading={busy()} onPress={() => void go(false)} />
        </>
      }
    />
  );
}
