// What the user wrote, and what other chats and automations wrote in the user's place.
import { Scroll, signal, Text, View } from "nsh";
import type { ChatFile, ChatPrompt } from "vanish-native";
import { Button, cx, Icon, tooltip, type IconName } from "../../ui";
import { openChat } from "./links";
import { Markdown } from "./markdown";
import { CopyButton, onHover, TextButton, Time } from "./parts";
import type { ChatView } from "./view";

/** Longer messages are cut to half of this until they are unfolded. */
const LONG = 352;

const fileIcons: Record<ChatFile["kind"], IconName> = { image: "image", video: "play", audio: "play", file: "paperclip" };

function File(props: { file: ChatFile }) {
  return (
    <View class="w-64 flex-row items-center gap-3 rounded-2xl bg-message-surface py-2 pl-2 pr-3" tooltip={tooltip(`${props.file.name}\n${props.file.size}`)}>
      <View class="size-9 items-center justify-center rounded-lg bg-background/60">
        <Icon name={fileIcons[props.file.kind]} />
      </View>
      <View class="min-w-0 flex-1">
        <Text class="truncate text-sm font-medium text-foreground">{props.file.name}</Text>
        <Text class="truncate text-xs text-muted-foreground">{props.file.size}</Text>
      </View>
    </View>
  );
}

function Files(props: { view: ChatView; prompt: ChatPrompt }) {
  const all = props.view.kept(`files:${props.prompt.id}`, false);
  const shown = () => (all() || props.prompt.files.length <= 4 ? props.prompt.files : props.prompt.files.slice(0, 3));
  return (
    <View class="items-end gap-1">
      <Each of={shown()} key={(file) => file.id}>
        {(file) => <File file={file()} />}
      </Each>
      {props.prompt.files.length > 4 ? (
        <Button variant="ghost-muted" size="xs" label={all() ? "Show less" : `Show ${props.prompt.files.length - 3} more`} expanded={all()} onPress={() => all.set(!all())} />
      ) : null}
    </View>
  );
}

function Actions(props: { view: ChatView; prompt: ChatPrompt }) {
  return (
    <View class="min-h-6 flex-row items-center justify-end gap-2 pr-1">
      <View class={cx("select-none flex-row items-center gap-2", onHover)}>
        <Time time={props.prompt.time} />
        <View class="flex-row gap-0.5">
          {props.prompt.rewindTo != null ? (
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon="pencil"
              accessibilityLabel="Edit from here"
              hint="Edit from here"
              disabled={props.view.state().working}
              onPress={() => props.view.rewinding.set({ turn: props.prompt.rewindTo!, text: props.prompt.text })}
            />
          ) : null}
          {props.prompt.text ? <CopyButton text={() => props.prompt.text} label="Copy message" /> : null}
        </View>
      </View>
      {props.prompt.modelSwitch ? <Text class="select-none text-xs text-muted-foreground">{props.prompt.modelSwitch}</Text> : null}
    </View>
  );
}

function Delivery(props: { prompt: ChatPrompt }) {
  return (
    <If when={props.prompt.delivery}>
      {(delivery) => (
        <View class="select-none flex-row items-center gap-1 pr-1" tooltip={delivery().hint ? tooltip(delivery().hint) : undefined}>
          {delivery().steer ? <Icon name="redo-2" size="xs" /> : null}
          {delivery().steer ? <Text class="text-xs text-muted-foreground">{delivery().note ? "Steer ·" : "Steer"}</Text> : null}
          {delivery().note ? <Text class={cx("text-xs", delivery().failed ? "text-destructive-foreground" : "text-muted-foreground")}>{delivery().note}</Text> : null}
        </View>
      )}
    </If>
  );
}

function Bubble(props: { view: ChatView; prompt: ChatPrompt }) {
  const full = signal(0);
  const open = () => props.view.kept(`message:${props.prompt.id}`, false);
  const long = () => full() >= LONG;
  const cut = () => long() && !open()();
  return (
    <View class="max-w-[80%] items-end gap-1.5 self-end">
      <View
        class={cx(
          "overflow-hidden rounded-2xl bg-message-surface p-3",
          (props.prompt.groupedWithPrevious || props.prompt.files.length > 0) && "rounded-tr-md",
          props.prompt.groupedWithNext && "rounded-br-md",
        )}
        style={{ maxHeight: cut() ? LONG / 2 : undefined }}
      >
        <View class="shrink-0" onLayout={(event) => full.set(event.bounds.size.height)}>
          <Markdown view={props.view} text={props.prompt.text} voice="user" item={props.prompt.id} />
        </View>
        {cut() ? <View class="pointer-events-none absolute inset-x-0 bottom-0 h-7 bg-gradient-to-t from-message-surface to-message-surface/0" /> : null}
      </View>
      {long() ? (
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
      ) : null}
    </View>
  );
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
        {props.prompt.sender ? (
          <TextButton class="max-w-[50%]" label={title()} hint={`Open thread ${title()}`} onPress={() => openChat(props.view, props.prompt.sender!.thread, props.prompt.sender!.title, false)} />
        ) : (
          <Text class="shrink-0 text-sm text-muted-foreground">{title()}</Text>
        )}
        <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.prompt.summary}</Text>
        <Icon name="chevron-down" size="sm" class={cx("transition-transform duration-200 motion-reduce:transition-none", open()() && "rotate-180")} />
      </View>
      {open()() ? (
        <Scroll class="max-h-96" contentClass="px-3 pb-3">
          <Markdown view={props.view} text={props.prompt.text} voice="user" />
        </Scroll>
      ) : null}
    </View>
  );
}

const names: Record<ChatPrompt["author"], string> = { you: "You", agent: "Agent", vanish: "Vanish", automation: "Automation" };

export function Prompt(props: { view: ChatView; prompt: ChatPrompt }) {
  const relayed = () => props.prompt.author === "agent" || props.prompt.author === "automation";
  return (
    <View class="group w-full items-end gap-1" role="group" accessibilityLabel={names[props.prompt.author]}>
      {props.prompt.fresh ? (
        <View class="w-full select-none flex-row items-center gap-1.5 py-1">
          <Icon name="eraser" class="mx-1" />
          <Text class="text-sm text-muted-foreground">New session</Text>
        </View>
      ) : null}
      {props.prompt.author === "vanish" ? <Text class="select-none pr-1 text-2xs text-muted-foreground/70">Sent by Vanish</Text> : null}
      <Delivery prompt={props.prompt} />
      {props.prompt.files.length > 0 ? <Files view={props.view} prompt={props.prompt} /> : null}
      {relayed() ? <Relayed view={props.view} prompt={props.prompt} /> : props.prompt.text ? <Bubble view={props.view} prompt={props.prompt} /> : null}
      <Actions view={props.view} prompt={props.prompt} />
    </View>
  );
}
