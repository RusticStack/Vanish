// "Edit from here": back to before a message, with or without its files.
import { signal, untracked } from "nsh";
import { attempt, draft, draftKey, focusRegion, putContext, setDraft, type DraftContext } from "../../shell/api";
import { Button, Dialog, toast } from "../../ui";
import type { ChatView } from "./view";

const hints = {
  files: "“Revert files too” also undoes your own edits.",
  repositories: "“Revert repositories too” also undoes your own edits in this thread's repository worktrees. Files in the project folder itself stay as they are.",
  none: "Files stay as they are.",
};

export function RewindDialog(props: { view: ChatView }) {
  // The button that was pressed.
  const busy = signal<"chat" | "files" | null>(null);
  const target = () => props.view.rewinding();
  const files = () => (target() ? props.view.feed.rewindsFiles(target()!.turn) : null);
  const words = () => (files() === "repositories" ? "Revert repositories too" : "Revert files too");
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
      description={`Rewind chat to before this message. Your prompt and attachments return to the composer. ${hints[files() ?? "none"]}`}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy() !== null} onPress={close} />
          <If when={files() !== null}>
            <Button variant="destructive-outline" label={words()} loading={busy() === "files"} disabled={busy() !== null} onPress={() => void go("files")} />
          </If>
          <Button label="Revert and keep changes" loading={busy() === "chat"} disabled={busy() !== null} onPress={() => void go("chat")} />
        </>
      }
    />
  );
}
