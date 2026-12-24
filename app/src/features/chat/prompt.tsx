// What the user wrote, and what other chats and automations wrote in the user's place.
import { computed, Scroll, signal, Text, View } from "nsh";
import { PromptLinks, type ChatPrompt } from "vanish-native";
import { copyPromptLink } from "../../shell/prompt-links";
import { editSchedule, schedules } from "../../shell/schedules";
import { Button, cx, Icon, tooltip } from "../../ui";
import { Files } from "./attachments";
import { Contexts } from "./chips";
import { openChat } from "./links";
import { Markdown } from "./markdown";
import { CopyButton, onHover, TextButton, Time } from "./parts";
import type { ChatView } from "./view";

/** Longer messages are cut to half of this until they are unfolded. */
const LONG = 352;
/** A quote of an answer in the text. */
const cards = /\]\(vanish-citation:/;

/** That a message goes to another model than the one before it. */
export const ModelSwitch = (props: { words: string | null | undefined }) => (
  <If when={props.words}>{(words) => <Text class="select-none text-xs text-muted-foreground">{words()}</Text>}</If>
);

/** That the agent begins anew with a message, without what was said before. */
export function NewSession() {
  return (
    <View class="w-full select-none flex-row items-center gap-1.5 py-1">
      <Icon name="eraser" class="mx-1" />
      <Text class="text-sm text-muted-foreground">New session</Text>
    </View>
  );
}

function Actions(props: { view: ChatView; prompt: ChatPrompt; beside: boolean }) {
  return (
    <View class={cx("min-h-6 flex-row items-center justify-end gap-2", props.beside ? "min-w-0 flex-1 flex-wrap" : "pr-1")}>
      <View class={cx("select-none flex-row items-center gap-2", onHover)}>
        <If when={props.view.chat ? props.prompt.task : null}>
          {(task) => <TextButton class="text-xs" label="Open automation" onPress={() => editSchedule(props.view.chat!.server, task())} />}
        </If>
        <Time time={props.prompt.time} />
        <View class="flex-row gap-0.5">
          <If when={props.prompt.rewindTo != null}>
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon="pencil"
              accessibilityLabel="Edit from here"
              hint="Edit from here"
              disabled={props.view.state().working}
              onPress={() => props.view.rewinding.set({ message: props.prompt.id, turn: props.prompt.rewindTo! })}
            />
          </If>
          <If when={props.prompt.text}>{(text) => <CopyButton text={() => text()} label="Copy message" />}</If>
          <If when={props.prompt.text}>
            {(text) => (
              <Button
                variant="ghost-muted"
                size="icon-xs"
                icon="link"
                accessibilityLabel="Copy prompt link"
                hint="Copy prompt link"
                onPress={() => copyPromptLink(PromptLinks.write(text()))}
              />
            )}
          </If>
        </View>
      </View>
      <ModelSwitch words={props.prompt.modelSwitch} />
    </View>
  );
}

function Delivery(props: { prompt: ChatPrompt }) {
  return (
    <If when={props.prompt.delivery}>
      {(delivery) => (
        <View class="select-none flex-row items-center gap-1 pr-1" tooltip={delivery().hint ? tooltip(delivery().hint) : undefined}>
          <If when={delivery().steer}><Icon name="redo-2" size="xs" /></If>
          <If when={delivery().steer}><Text class="text-xs text-muted-foreground">{delivery().note ? "Steer ·" : "Steer"}</Text></If>
          <If when={delivery().note}>{(note) => <Text class={cx("text-xs", delivery().failed ? "text-destructive-foreground" : "text-muted-foreground")}>{note()}</Text>}</If>
        </View>
      )}
    </If>
  );
}

function Bubble(props: { view: ChatView; prompt: ChatPrompt }) {
  const full = signal(0);
  // A card in the text is as wide as the line, so the bubble has to have a width of its own.
  const wide = () => props.prompt.contexts.some((context) => context.quote || context.kind === "excerpt") || cards.test(props.prompt.text);
  const open = () => props.view.kept(`message:${props.prompt.id}`, false);
  const long = () => full() >= LONG;
  const cut = () => long() && !open()();
  return (
    <View class={cx("max-w-[80%] items-end gap-1.5 self-end", wide() && "w-[80%]")}>
      <View
        class={cx(
          "max-w-full overflow-hidden rounded-2xl bg-message-surface p-3",
          (props.prompt.groupedWithPrevious || props.prompt.files.length > 0) && "rounded-tr-md",
          props.prompt.groupedWithNext && "rounded-br-md",
          wide() && "w-full",
        )}
        style={{ maxHeight: cut() ? LONG / 2 : undefined }}
      >
        <View class="shrink-0" onLayout={(event) => full.set(event.bounds.size.height)}>
          <Markdown view={props.view} text={props.prompt.text} voice="user" item={props.prompt.id} contexts={props.prompt.contexts} />
        </View>
        <If when={cut()}><View class="pointer-events-none absolute inset-x-0 bottom-0 h-7 bg-gradient-to-t from-message-surface to-message-surface/0" /></If>
      </View>
      <If when={long()}>
        <Button
          variant="ghost-muted"
          size="xs"
          label={open()() ? "Show less" : "Show full message"}
          expanded={open()()}
          class="select-none"
          onPress={() => {
            props.view.hold();
            open().set(!open()());
          }}
        />
      </If>
    </View>
  );
}

/** The files of a message, and what else came with it and is not named in its text. */
function Attached(props: { view: ChatView; prompt: ChatPrompt }) {
  const loose = computed(() => props.prompt.contexts.filter((context) => context.loose));
  return (
    <>
      <If when={props.prompt.files.length > 0}><Files view={props.view} prompt={props.prompt} /></If>
      <If when={loose().length > 0}><Contexts view={props.view} contexts={loose()} /></If>
    </>
  );
}

/** What the scheduled task is called now. */
function TaskTitle(props: { view: ChatView; prompt: ChatPrompt }) {
  const all = schedules(() => props.view.chat!.server);
  const title = () => all()?.tasks.find((task) => task.id === props.prompt.task)?.title;
  return <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{title() || props.prompt.summary}</Text>;
}

/** A message of another chat or of an automation: one line that opens. */
function Relayed(props: { view: ChatView; prompt: ChatPrompt }) {
  const open = () => props.view.kept(`message:${props.prompt.id}`, false);
  const title = () => (props.prompt.author === "automation" ? "Automation" : (props.prompt.sender?.title ?? "Agent"));
  return (
    <View class={cx("max-w-[80%] self-end overflow-hidden rounded-2xl bg-message-surface", open()() && "w-[80%]")}>
      <View
        role="button"
        accessibilityLabel={`${title()}: ${props.prompt.summary}`}
        accessibilityState={{ expanded: open()() }}
        class="select-none flex-row items-center gap-1.5 rounded-2xl px-3 py-2 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        onPress={() => {
          props.view.hold();
          open().set(!open()());
        }}
      >
        <Icon name={props.prompt.author === "automation" ? "calendar-clock" : "messages-square"} />
        <If when={props.prompt.sender} else={<Text class="shrink-0 text-sm text-muted-foreground">{title()}</Text>}>
          {(sender) => <TextButton class="max-w-[50%]" label={title()} hint={`Open thread ${title()}`} onPress={() => openChat(props.view, sender(), false)} />}
        </If>
        <If when={props.view.chat && props.prompt.task} else={<Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.prompt.summary}</Text>}>
          <TaskTitle view={props.view} prompt={props.prompt} />
        </If>
        <Icon name="chevron-down" size="sm" class={cx("transition-transform duration-200 motion-reduce:transition-none", open()() && "rotate-180")} />
      </View>
      <If when={open()()}>
        <Scroll class="max-h-96" contentClass="gap-2 px-3 pb-3">
          <Attached view={props.view} prompt={props.prompt} />
          <Markdown view={props.view} text={props.prompt.text} voice="user" item={props.prompt.id} contexts={props.prompt.contexts} />
        </Scroll>
      </If>
    </View>
  );
}

const names: Record<ChatPrompt["author"], string> = { you: "You", agent: "Agent", vanish: "Vanish", automation: "Automation" };

export function Prompt(props: { view: ChatView; prompt: ChatPrompt }) {
  const relayed = () => props.prompt.author === "agent" || props.prompt.author === "automation";
  // Between two messages of the user, the line would push them apart.
  const beside = () => props.prompt.groupedWithNext && props.view.wide();
  return (
    <View class="group w-full items-end gap-1" role="group" accessibilityLabel={names[props.prompt.author]}>
      <If when={props.prompt.fresh}><NewSession /></If>
      <If when={props.prompt.author === "vanish"}><Text class="select-none pr-1 text-2xs text-muted-foreground/70">Sent by Vanish</Text></If>
      <Delivery prompt={props.prompt} />
      <If when={!relayed()}><Attached view={props.view} prompt={props.prompt} /></If>
      <View class={cx("w-full", beside() ? "flex-row-reverse items-center gap-2" : "items-end gap-1")}>
        <If
          when={relayed()}
          else={
            <If when={props.prompt.text}>
              <Bubble view={props.view} prompt={props.prompt} />
            </If>
          }
        >
          <Relayed view={props.view} prompt={props.prompt} />
        </If>
        <If when={!relayed() || props.view.kept(`message:${props.prompt.id}`, false)()} else={<ModelSwitch words={props.prompt.modelSwitch} />}>
          <Actions view={props.view} prompt={props.prompt} beside={beside()} />
        </If>
      </View>
    </View>
  );
}
