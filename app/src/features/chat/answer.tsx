// What the agent says.
import { Text, View } from "nsh";
import type { ChatAnswer, ChatAnswerMeta, ChatSent } from "vanish-native";
import { attempt, currentChat, draft, draftKey, navigate, putContext, runCommand, sameChat, setDraft, type ChatRef } from "../../shell/api";
import { Button, cx, toast } from "../../ui";
import { takesMessages } from "./alone";
import { Markdown } from "./markdown";
import { CopyButton, onHover, Time } from "./parts";
import { once, type ChatView } from "./view";

const draftOf = (chat: ChatRef) => draftKey({ chat, server: chat.server, projectId: null });

/** Puts a sentence, or the link of a quote, behind what is typed already. */
export function append(chat: ChatRef, words: string) {
  const key = draftOf(chat);
  const typed = once(() => draft(key));
  setDraft(key, typed && !/\s$/.test(typed) ? `${typed} ${words}` : typed + words);
}

/** Whether the open chat can be written to. If not, it says so. */
export function ready(view: ChatView, doing: "citing the selection" | "replying" | "using the template") {
  if (view.chat && takesMessages(view.chat)) return true;
  toast({ type: "warning", title: "The composer is not ready", description: `Try ${doing} after the connection or pending input is resolved.` });
  return false;
}

/** Puts a sentence to go on with behind what is typed already. */
export function appendHere(view: ChatView, sentence: string) {
  if (!ready(view, "using the template") || !view.chat) return;
  const key = draftOf(view.chat);
  if (!once(() => draft(key)).trimEnd().endsWith(sentence)) append(view.chat, sentence);
  runCommand("composer.focus");
}

/** The next message replies to this answer. */
function replyTo(view: ChatView, message: string) {
  if (!ready(view, "replying") || !view.chat) return;
  const reply = view.feed.reply(message);
  if (!reply) return void toast({ type: "error", title: "Could not reply to this response" });
  putContext(draftOf(view.chat), { kind: "response", ...reply });
  runCommand("composer.focus");
}

export function Meta(props: { view: ChatView; meta: ChatAnswerMeta; always?: boolean }) {
  const text = () => props.view.feed.text(props.meta.id) ?? "";
  // An agent's chat in the panel is only looked at.
  const forks = () => (!props.view.embedded || props.view.state().origin?.kind === "side" ? props.meta.forkRun : null);
  const fork = async (run: string) => {
    let made = "";
    const done = attempt("Failed to fork this response", props.view.feed.fork(run, false, props.meta.forkChat ?? null).then((thread) => (made = thread)));
    if (!(await done) || !made || !props.view.chat) return;
    // Whoever went elsewhere meanwhile stays there.
    if (props.view.embedded || sameChat(once(currentChat), props.view.chat)) navigate({ name: "chat", chat: { server: props.view.chat.server, thread: made } });
  };
  return (
    <View class={cx("min-h-6 select-none flex-row items-center gap-2", !props.always && onHover)}>
      <If when={props.meta.badge}>
        {(badge) => (
          <View class="rounded-full border border-border px-1.5 py-0.5">
            <Text class="font-mono text-3xs text-muted-foreground">{badge()}</Text>
          </View>
        )}
      </If>
      <View class="flex-row gap-0.5">
        <If when={props.meta.canCopy}><CopyButton text={text} label="Copy message" /></If>
        <If when={forks()}>
          {(forkRun) => <Button variant="ghost-muted" size="icon-xs" icon="git-fork" accessibilityLabel="Fork from this response" hint="Fork from this response" onPress={() => void fork(forkRun())} />}
        </If>
        <If when={props.meta.canReply}>
          <Button
            variant="ghost-muted"
            size="icon-xs"
            icon="reply"
            accessibilityLabel="Reply to this response"
            hint="Reply to this response"
            onPress={() => replyTo(props.view, props.meta.id)}
          />
        </If>
      </View>
      <If when={props.meta.time}>{(time) => <Time time={time()} />}</If>
    </View>
  );
}

export function Answer(props: { view: ChatView; answer: ChatAnswer }) {
  return (
    <View class="group w-full gap-1.5 px-1 py-0.5" role="group" accessibilityLabel="Vanish">
      <If when={props.answer.empty} else={<Markdown view={props.view} text={props.answer.text} voice="agent" streaming={props.answer.streaming} item={props.answer.id} sizes={props.answer.sizes} />}>
        <Text class="text-sm text-muted-foreground">(empty response)</Text>
      </If>
      <If when={props.answer.meta}>{(meta) => <Meta view={props.view} meta={meta()} />}</If>
    </View>
  );
}

export function Sent(props: { view: ChatView; sent: ChatSent }) {
  return (
    <View class="w-full px-1 py-0.5">
      <Markdown view={props.view} text={props.sent.text} voice="agent" />
    </View>
  );
}
