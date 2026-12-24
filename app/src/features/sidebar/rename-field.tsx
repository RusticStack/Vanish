// The title of a thread while it is typed: in its row, and at the top of its chat.
import { untracked, type InputRef } from "nsh";
import type { ChatRef } from "../../shell/api";
import { Input } from "../../ui";
import { act } from "./actions";

/** `onDone` comes once, when the new title was sent or the old one stays. */
export function RenameField(props: { chat: ChatRef; title: string; onDone: () => void }) {
  let text = untracked(() => props.title);
  let isOpen = true;
  const finish = (save: boolean) => {
    if (!isOpen) return;
    isOpen = false;
    const title = text.trim();
    if (save && title && title !== untracked(() => props.title)) void act([untracked(() => props.chat)], { verb: "rename", title });
    props.onDone();
  };
  return (
    <Input
      class="min-w-0 flex-1"
      size="compact"
      accessibilityLabel="Thread title"
      defaultValue={text}
      autoFocus
      ref={(input: InputRef) => {
        input.focus();
        input.setSelection(0, text.length);
      }}
      onChange={(value) => (text = value)}
      onKeyDown={(key) => key === "Escape" && finish(false)}
      onSubmit={() => finish(true)}
      onBlur={() => finish(true)}
    />
  );
}
