// The composer. A placeholder for the composer task, which keeps the export. It shows
// how a feature keeps its draft, tells the shortcuts about its focus and registers its
// area for F6.
import { signal, untracked, View, type InputRef } from "nsh";
import { Button, Input } from "../../ui";
import { attempt, chatKey, client, draft, provideKeyContext, registerRegion, setDraft, type ChatProps } from "../../shell/api";

export function Composer(props: ChatProps) {
  const focused = signal(false);
  const key = () => (props.chat ? chatKey(props.chat) : `new/${props.server}/${props.projectId ?? ""}`);
  const text = () => draft(key());
  let field: InputRef | undefined;
  provideKeyContext("composerFocus", focused);
  provideKeyContext("composerEmpty", () => focused() && !text().trim());
  provideKeyContext("draftThreadRoute", () => focused() && props.chat === null);
  registerRegion("composer", () => field?.focus());
  const send = async () => {
    const value = text().trim();
    if (!value || !props.chat) return;
    const from = key();
    setDraft(from, "");
    const sent = await attempt("Could not send the message", client().sendMessage(props.chat, value));
    // What was typed meanwhile stays; the message comes back in front of it.
    if (!sent) setDraft(from, [value, untracked(() => draft(from))].filter(Boolean).join("\n\n"));
  };
  return (
    <View class="items-center px-6 pb-4" onFocusIn={() => focused.set(true)} onFocusOut={() => focused.set(false)}>
      <View class="w-full max-w-184 flex-row items-end gap-2 rounded-2xl border border-border bg-card p-3">
        <Input
          bare
          multiline
          accessibilityLabel="Message"
          placeholder="Ask anything. @ files, $ skills, / commands"
          value={text()}
          onChange={(value) => setDraft(key(), value)}
          onSubmit={send}
          ref={(ref) => (field = ref)}
          class="flex-1"
        />
        <Button size="icon-sm" icon="arrow-up" accessibilityLabel="Send" disabled={!text().trim() || !props.chat} onPress={send} />
      </View>
    </View>
  );
}
