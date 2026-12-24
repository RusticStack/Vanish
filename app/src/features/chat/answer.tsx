// What the agent says.
import { Text, View } from "nsh";
import type { ChatAnswer, ChatAnswerMeta, ChatSent } from "vanish-native";
import { attempt, currentChat, draft, draftKey, navigate, runCommand, sameChat, setDraft, type ChatRef } from "../../shell/api";
import { Button, cx, toast } from "../../ui";
import { takesMessages } from "./alone";
import { Markdown } from "./markdown";
import { CopyButton, onHover, Time } from "./parts";
import { once, type ChatView } from "./view";

/** Puts a quoted text under what is typed already. */
export function quote(chat: ChatRef | null, text: string) {
  if (!chat || !text.trim()) return;
  const key = draftKey({ chat, server: chat.server, projectId: null });
  const quoted = text.trim().split("\n").map((line) => `> ${line}`).join("\n");
  setDraft(key, [once(() => draft(key)).trimEnd(), quoted, ""].filter((part, at) => at > 0 || part).join("\n\n"));
}

/** Whether the open chat can be written to. If not, it says so. */
function ready(view: ChatView, doing: string) {
  if (view.chat && takesMessages(view.chat)) return true;
  toast({ type: "warning", title: "The composer is not ready", description: `Try ${doing} after the connection or pending input is resolved.` });
  return false;
}

/** The same in the open chat, which may be one that nobody can write to. */
export function quoteHere(view: ChatView, text: string, doing: "citing the selection" | "replying") {
  if (!ready(view, doing)) return false;
  quote(view.chat, text);
  return true;
}

/** Puts a sentence to go on with behind what is typed already. */
export function appendHere(view: ChatView, sentence: string) {
  if (!ready(view, "using the template") || !view.chat) return;
  const key = draftKey({ chat: view.chat, server: view.chat.server, projectId: null });
  const typed = once(() => draft(key));
  if (!typed.trimEnd().endsWith(sentence)) setDraft(key, typed && !/\s$/.test(typed) ? `${typed} ${sentence}` : typed + sentence);
  runCommand("composer.focus");
}

const START = 300;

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
            onPress={() => {
              const said = text();
              quoteHere(props.view, said.length > START ? `${said.slice(0, START).trimEnd()}…` : said, "replying");
            }}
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
