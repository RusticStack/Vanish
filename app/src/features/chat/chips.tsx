// Files and attached contexts, named in the line of the text.
import { Scroll, signal, Text, View, type JSX } from "nsh";
import { TextView, type TextViewCustomNode } from "nsh/base";
import { ChatLinks, type ChatNamed, type ChatPromptContext } from "vanish-native";
import { attempt, client, findThread } from "../../shell/api";
import { fileMenu, openDiff, openFile } from "../../shell/files";
import { Button, ContextMenu, cx, fileIcon, HoverCard, Icon, Popover, ProviderIcon, tooltip, type IconName } from "../../ui";
import { ThreadDetails } from "../sidebar/details";
import { assetAt, mediaMenu, openOutside, type Asset } from "./assets";
import { partsOf } from "./chip-text";
import { Picture, show } from "./images";
import { Quote } from "./quote";
import { openChat, openPlace, opens, placeOf, places, type ChatPlace } from "./links";
import type { ChatView } from "./view";

type Kind = ChatPromptContext["kind"];
const kinds: Record<Kind, { icon: IconName; tone: string; tint: string; says: string }> = {
  picture: { icon: "image", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Image attachment" },
  attachment: { icon: "paperclip", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File attachment" },
  terminal: { icon: "terminal", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Terminal excerpt" },
  element: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Browser element" },
  annotation: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Preview annotation" },
  review: { icon: "message-circle", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Review comment" },
  excerpt: { icon: "file-text", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File excerpt" },
  mention: { icon: "file", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File" },
  skill: { icon: "package", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Skill" },
  thread: { icon: "messages-square", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Thread" },
  environment: { icon: "monitor", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Machine" },
  response: { icon: "quote", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Reply to" },
  other: { icon: "circle-dashed", tone: "text-foreground", tint: "tint-muted-foreground", says: "Context" },
};

/** An icon and a name in the text's own size. */
function Label(props: { icon: IconName; label: string; tone: string; tint: string; pressed?: boolean }) {
  return (
    <>
      <Icon name={props.icon} size="sm" class={props.tint} />
      <Text class={cx("min-w-0 shrink truncate text-sm font-medium", props.tone, props.pressed && "group-hover:underline")}>{props.label}</Text>
    </>
  );
}

const line = "max-w-full flex-row items-center gap-1 rounded-sm";
const press = "group focus-visible:ring-2 focus-visible:ring-ring";

/** A picture, video or sound can be looked at without the file view, a changed file as its change. */
function fileEntries(view: ChatView, path: string, place: ReturnType<typeof placeOf>) {
  const asset = assetAt(path, path.split(/[\\/]/).at(-1)!);
  const turn = view.feed.turnOf(path);
  return [
    (asset.media || /\.(png|jpe?g|gif|webp|svg|avif|bmp|ico)$/i.test(path)) && { label: "Preview media", icon: "image" as const, onSelect: () => show(view, asset) },
    turn !== null && { label: "Open diff", icon: "file-diff" as const, onSelect: () => openDiff(view.chat, { scope: { kind: "turn", turn }, path }) },
    ...fileMenu(view.chat, path, place),
  ];
}

function FileChip(props: { view: ChatView; label: string; path: string; panel?: boolean }) {
  const file = ChatLinks.fileLink(props.path);
  const path = file?.path ?? props.path;
  const place = placeOf(file);
  return (
    <ContextMenu
      class="max-w-full"
      items={fileEntries(props.view, path, place)}
      trigger={
        <View
          role="link"
          accessibilityLabel={`Open ${props.label}`}
          class={cx(line, press)}
          tooltip={tooltip(path)}
          onPress={(event) => {
            if (event.modifiers.control || !props.panel) openPlace(props.view, { ...place, path }, event.modifiers.control);
            else void openFile(props.view.chat, path, { ...place, in: "panel" });
          }}
        >
          <Label icon={fileIcon(path)} label={props.label} tone="text-info-foreground" tint="tint-info-foreground" pressed />
        </View>
      }
    />
  );
}

/** A picture or a file that came with the message, named in its text. */
function AttachmentChip(props: { view: ChatView; context: ChatPromptContext; id: string }) {
  const { context, view } = props;
  const look = kinds[context.kind];
  const asset: Asset = { ...assetAt(context.title, context.title), kind: "attachment", at: props.id };
  const open = () => {
    if (context.kind === "picture" || asset.media) show(view, asset);
    else void attempt(`Could not open ${context.title}`, openOutside(view, asset));
  };
  return (
    <ContextMenu
      class="max-w-full"
      items={mediaMenu(view, asset)}
      trigger={
        <View role="button" accessibilityLabel={`${look.says}, ${context.title}`} class={cx(line, press)} tooltip={tooltip(context.title)} onPress={open}>
          <Label {...look} icon={asset.media === "video" ? "film" : look.icon} label={context.label} pressed />
        </View>
      }
    />
  );
}

/** What was attached, on a card. */
function Details(props: { view: ChatView; context: ChatPromptContext }) {
  const look = kinds[props.context.kind];
  return (
    <View class="gap-2">
      <View class="flex-row items-center gap-2">
        <Icon name={look.icon} class={look.tint} />
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-popover-foreground">{props.context.title}</Text>
        <If when={props.context.note}>{(note) => <Text class="max-w-[50%] shrink-0 truncate text-xs text-muted-foreground">{note()}</Text>}</If>
      </View>
      <If when={props.context.kind === "annotation" ? props.context.target : null}>
        {(shot) => <Picture view={props.view} asset={{ kind: "attachment", at: shot(), name: props.context.title }} beside={[]} class="max-h-64 rounded-md" />}
      </If>
      <If when={props.context.text}>{(text) => <TextView markdown={text()} options={{ html: false, math: false, preserveLineBreaks: true }} class="text-sm text-popover-foreground" />}</If>
      <If when={props.context.code}>
        {(code) => (
          <Scroll class="max-h-80 rounded-md bg-muted" accessibilityLabel={look.says}>
            <TextView
              document={{ blocks: [{ type: "codeBlock", language: props.context.language ?? "text", code: code(), wrap: true }] }}
              codeBlockLanguageLabel={false}
              codeBlockActions={[]}
              classes={{ codeBlock: "rounded-none border-0 bg-transparent", codeBlockCode: "p-3 font-mono text-xs" }}
            />
          </Scroll>
        )}
      </If>
    </View>
  );
}

/** Another chat, called what it is called now, or else as the text calls it. */
function ThreadChip(props: { view: ChatView; server?: string | null; thread: string; title: string }) {
  const { view } = props;
  const chat = { server: props.server ?? view.chat?.server ?? "local", thread: props.thread };
  const title = () => findThread(chat)?.title || props.title || "Thread";
  const place = (): ChatPlace => ({ ...chat, title: title() });
  return (
    <ContextMenu
      class="max-w-full"
      items={places(view, place())}
      trigger={
        <HoverCard
          placement="top"
          disabled={!findThread(chat)}
          trigger={
            <View role="link" accessibilityLabel={`Thread, ${title()}`} class={cx(line, press)} {...opens(view, place, false)}>
              <Label {...kinds.thread} label={title()} pressed />
            </View>
          }
        >
          <ThreadDetails chat={chat} />
        </HoverCard>
      }
    />
  );
}

/** A skill or a model by its name, and what it is on a card. */
function NamedChip(props: { view: ChatView; kind: "skill" | "model"; label: string; named: () => ChatNamed | null; source?: string }) {
  const open = signal(false);
  const named = () => (props.view.state().names, props.named());
  const label = () => named()?.label ?? props.label;
  return (
    <Popover
      width="md"
      padding="compact"
      placement="top"
      align="start"
      open={open()}
      onOpenChange={open.set}
      trigger={
        <View role="button" accessibilityLabel={`${props.kind === "skill" ? "Skill" : "Model"} ${label()}. Show details`} class={cx(line, press)}>
          <If when={named()?.provider} else={<Icon name="package" size="sm" class={kinds.skill.tint} />}>
            {(provider) => <ProviderIcon provider={provider()} size="sm" />}
          </If>
          <Text class="min-w-0 shrink truncate text-sm font-medium text-info-foreground group-hover:underline">{label()}</Text>
        </View>
      }
    >
      <View class="gap-2">
        <Text class="text-sm font-medium text-popover-foreground">{label()}</Text>
        <Text class="text-sm text-muted-foreground">{named()?.detail ?? "No description is available for this skill."}</Text>
        <If when={props.source}>{(source) => <Text class="font-mono text-xs text-muted-foreground">{source()}</Text>}</If>
        <If when={named()?.path}>
          {(path) => (
            <Button
              variant="outline"
              size="sm"
              class="self-start"
              label="View instructions"
              onPress={() => {
                open.set(false);
                void openFile(props.view.chat, path(), { in: "panel", exact: true });
              }}
            />
          )}
        </If>
      </View>
    </Popover>
  );
}

/** One thing the user attached. */
export function ContextChip(props: { view: ChatView; context: ChatPromptContext }) {
  const { context, view } = props;
  const look = kinds[context.kind];
  const target = context.target;
  if (context.kind === "mention" && target) return <FileChip view={view} label={context.label} path={target} panel />;
  if ((context.kind === "picture" || context.kind === "attachment") && target) return <AttachmentChip view={view} context={context} id={target} />;
  if (context.kind === "thread" && target) return <ThreadChip view={view} server={context.server} thread={target} title={context.title} />;
  if (context.kind === "skill") return <NamedChip view={view} kind="skill" label={context.label} named={() => view.feed.skill(context.title)} />;
  if (context.quote) return <Quote view={view} quote={context.quote} reply />;
  if (!context.text && !context.code) {
    return (
      <View class={line} accessible accessibilityLabel={`${look.says}, ${context.title}`} tooltip={tooltip(context.title)}>
        <Label {...look} label={context.label} />
      </View>
    );
  }
  return (
    <Popover
      width="lg"
      padding="compact"
      placement="top"
      align="start"
      trigger={
        <View role="button" accessibilityLabel={`${look.says}, ${context.label}. Show details`} class={cx(line, press)}>
          <Label {...look} label={context.label} pressed />
        </View>
      }
    >
      <Details view={view} context={context} />
    </Popover>
  );
}

const Unavailable = (props: { label: string; why: string }) => (
  <View class={line} accessible accessibilityLabel={`Unavailable context, ${props.label}`} tooltip={tooltip(props.why)}>
    <Label icon="circle-dashed" label={props.label} tone="text-foreground" tint="tint-muted-foreground" />
  </View>
);

/** A chip of the text. A context whose record is gone still says what it was called. */
export function Chip(props: { view: ChatView; node: TextViewCustomNode; contexts?: readonly ChatPromptContext[] }) {
  const { view } = props;
  const [kind, label, target, source] = partsOf(props.node);
  const chip = (): JSX.Element => {
    if (kind === "file") return <FileChip view={view} label={label} path={target} />;
    if (kind === "named-skill") return <NamedChip view={view} kind="skill" label={label} named={() => view.feed.skill(target)} />;
    if (kind === "named-model") return <NamedChip view={view} kind="model" label={label} named={() => view.feed.model(target)} source={source} />;
    if (kind === "quote") {
      const quote = view.feed.quote(target);
      if (quote) return <Quote view={view} quote={quote} />;
    }
    if (kind === "secret") {
      return (
        <View class={line} accessible accessibilityLabel={`Secret, ${label}`} tooltip={tooltip("Kept out of chat, in a private file this agent's commands can read for 24 hours")}>
          <Label icon="lock" label={label} tone="text-success-foreground" tint="tint-success-foreground" />
        </View>
      );
    }
    if (kind === "chat") {
      const chat = view.feed.linkedChat(target);
      if (chat && (!chat.server || client().connections().some((one) => one.server === chat.server))) return <ThreadChip view={view} server={chat.server} thread={chat.thread} title={label} />;
      return <Unavailable label={label || "Thread on another machine"} why="Thread on another machine" />;
    }
    const context = props.contexts?.find((context) => context.id === target.slice(target.lastIndexOf("/") + 1));
    if (context) return <ContextChip view={view} context={context} />;
    return <Unavailable label={label} why="This context is no longer available." />;
  };
  return (
    <View class={cx("max-w-full align-middle", kind === "quote" && "w-full")} copyText={source}>
      {chip()}
    </View>
  );
}

/** What came with a message and is not named in its text. */
export function Contexts(props: { view: ChatView; contexts: readonly ChatPromptContext[] }) {
  return (
    <View class="max-w-[80%] flex-row flex-wrap justify-end gap-x-3 gap-y-1 self-end" role="group" accessibilityLabel="Attached to the message">
      <Each of={props.contexts} key={(context) => context.id}>
        {(context) => <ContextChip view={props.view} context={context()} />}
      </Each>
    </View>
  );
}
