// What the agent says.
import { Text, View } from "nsh";
import type { ChatAnswer, ChatAnswerMeta, ChatPlan, ChatSent } from "vanish-native";
import { draftKey, draft, navigate, setDraft, type ChatRef } from "../../shell/api";
import { Button, cx, Menu } from "../../ui";
import { Markdown } from "./markdown";
import { CopyButton, onHover, Time } from "./parts";
import { act, once, type ChatView } from "./view";

/** Puts a quoted text under what is typed already. */
export function quote(chat: ChatRef | null, text: string) {
  if (!chat || !text.trim()) return;
  const key = draftKey({ chat, server: chat.server, projectId: null });
  const quoted = text.trim().split("\n").map((line) => `> ${line}`).join("\n");
  setDraft(key, [once(() => draft(key)).trimEnd(), quoted, ""].filter((part, at) => at > 0 || part).join("\n\n"));
}

const START = 300;

export function Meta(props: { view: ChatView; meta: ChatAnswerMeta; always?: boolean }) {
  const text = () => props.view.feed.text(props.meta.id) ?? "";
  const fork = async (run: string) => {
    let made = "";
    const done = act(props.view, "Failed to fork this response.", props.view.feed.fork(run, false).then((thread) => (made = thread)));
    if ((await done) && made && props.view.chat) navigate({ name: "chat", chat: { server: props.view.chat.server, thread: made } });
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
        <If when={props.meta.forkRun}>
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
              quote(props.view.chat, said.length > START ? `${said.slice(0, START).trimEnd()}…` : said);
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

const FOLDED = 416;

export function Plan(props: { view: ChatView; plan: ChatPlan }) {
  const open = () => props.view.kept(`plan:${props.plan.id}`, false);
  const cut = () => props.plan.foldable && !open()();
  return (
    <View class="group w-full px-1 py-0.5" role="group" accessibilityLabel="Plan">
      <View class="gap-4 rounded-2xl border border-border bg-card p-5">
        <View class="select-none flex-row items-center gap-3">
          <View class="rounded-sm bg-secondary px-1.5 py-px">
            <Text class="text-xs font-medium text-secondary-foreground">Plan</Text>
          </View>
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
            {props.plan.title}
          </Text>
          <CopyButton text={() => props.view.feed.text(props.plan.id)} label="Copy to clipboard" />
          <Menu
            align="end"
            trigger={<Button variant="outline" size="icon-xs" icon="ellipsis" accessibilityLabel="Plan actions" />}
            items={[{ label: "Quote in the composer", icon: "quote", onSelect: () => quote(props.view.chat, props.plan.title) }]}
          />
        </View>
        <View class="overflow-hidden" style={{ maxHeight: cut() ? FOLDED : undefined }}>
          <View class="shrink-0">
            <Markdown view={props.view} text={props.plan.text} voice="agent" runs={false} streaming={props.plan.streaming} item={props.plan.id} />
          </View>
          <If when={cut()}><View class="pointer-events-none absolute inset-x-0 bottom-0 h-24 bg-gradient-to-t from-card to-card/0" /></If>
        </View>
        <If when={props.plan.foldable}>
          <Button
            variant="outline"
            size="sm"
            class="self-center"
            label={open()() ? "Collapse plan" : "Expand plan"}
            expanded={open()()}
            onPress={() => {
              props.view.hold();
              open().set(!open()());
            }}
          />
        </If>
      </View>
    </View>
  );
}
