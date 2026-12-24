// "Edit from here": back to before a message, with or without its files.
import { signal, untracked } from "nsh";
import { attempt, draft, draftKey, focusRegion, putContext, setDraft, type DraftContext } from "../../shell/api";
import { Button, Dialog, toast } from "../../ui";
import type { ChatView } from "./view";

export function RewindDialog(props: { view: ChatView }) {
  // The button that was pressed.
  const busy = signal<"chat" | "files" | null>(null);
  const target = () => props.view.rewinding();
  const close = () => props.view.rewinding.set(null);
  const go = async (what: "chat" | "files") => {
    const { chat, feed } = props.view;
    const { message, turn } = untracked(target)!;
    busy.set(what);
    const done = await attempt(
      "Could not go back to this message",
      feed.rewind(message, turn, what === "files").then((back) => {
        if (!chat) return;
        // The message comes back to be changed, under what was typed since.
        const key = draftKey({ chat, server: chat.server, projectId: null });
        for (const part of back.parts) putContext(key, JSON.parse(part) as DraftContext);
        setDraft(key, [untracked(() => draft(key)).trimEnd(), back.text].filter(Boolean).join("\n\n"));
        if (back.kept.length > 0) {
          toast({
            type: "warning",
            title: "Some repositories were not rewound",
            description: `${back.kept.join(", ")} had no snapshot from before these turns, so ${back.kept.length === 1 ? "it keeps" : "they keep"} the changes. Check the uncommitted changes there.`,
          });
        }
      }),
    );
    busy.set(null);
    close();
    if (done && !props.view.embedded) focusRegion("composer");
  };
  return (
    <Dialog
      open={target() !== null}
      onOpenChange={(open) => {
        if (!open && !busy()) close();
      }}
      title="Edit from here?"
      description="Rewind chat to before this message. Your prompt and attachments return to the composer. “Revert files too” also undoes your own edits."
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy() !== null} onPress={close} />
          <Button
            variant="destructive-outline"
            label="Revert files too"
            loading={busy() === "files"}
            disabled={busy() !== null || !target() || !props.view.feed.rewindsFiles(target()!.turn)}
            onPress={() => void go("files")}
          />
          <Button label="Revert and keep changes" loading={busy() === "chat"} disabled={busy() !== null} onPress={() => void go("chat")} />
        </>
      }
    />
  );
}
