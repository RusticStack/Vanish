// Files and attached contexts, named in the line of the text.
import { Scroll, Text, View } from "nsh";
import { TextView, type MarkdownExtension, type TextViewCustomNode } from "nsh/base";
import { ChatLinks, type ChatPromptContext } from "vanish-native";
import { fileMenu, openFile } from "../../shell/files";
import { ContextMenu, cx, fileIcon, Icon, Popover, tooltip, type IconName } from "../../ui";
import { openChat, placeOf } from "./links";
import type { ChatView } from "./view";

/** What `ChatLinks.marked` writes into a text for each chip. */
export const extensions: MarkdownExtension[] = [{ name: "chip", pattern: "\uE000([^\uE001]*)\uE001([^\uE001]*)\uE001([^\uE001]*)\uE001([^\uE002]*)\uE002" }];

const read = (part: string | undefined) => (part ?? "").replace(/[\uE100-\uE17F]/g, (hidden) => String.fromCharCode(hidden.charCodeAt(0) - 0xe100));

type Kind = ChatPromptContext["kind"];
const kinds: Record<Kind, { icon: IconName; tone: string; tint: string; says: string }> = {
  attachment: { icon: "paperclip", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Attachment" },
  terminal: { icon: "terminal", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Terminal excerpt" },
  element: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Browser element" },
  annotation: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Preview annotation" },
  review: { icon: "message-circle", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Review comment" },
  mention: { icon: "file", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File" },
  skill: { icon: "book-open", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Skill" },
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

function FileChip(props: { view: ChatView; label: string; path: string; panel?: boolean }) {
  const file = ChatLinks.fileLink(props.path);
  const path = file?.path ?? props.path;
  const place = placeOf(file);
  return (
    <ContextMenu
      class="max-w-full"
      items={fileMenu(props.view.chat, path, place)}
      trigger={
        <View role="link" accessibilityLabel={`Open ${props.label}`} class={cx(line, press)} tooltip={tooltip(path)} onPress={() => void openFile(props.view.chat, path, props.panel ? { ...place, in: "panel" } : place)}>
          <Label icon={fileIcon(path)} label={props.label} tone="text-info-foreground" tint="tint-info-foreground" pressed />
        </View>
      }
    />
  );
}

/** What was attached, on a card. */
function Details(props: { context: ChatPromptContext }) {
  const look = kinds[props.context.kind];
  return (
    <View class="gap-2">
      <View class="flex-row items-center gap-2">
        <Icon name={look.icon} class={look.tint} />
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-popover-foreground">{props.context.title}</Text>
        <If when={props.context.note}>{(note) => <Text class="max-w-[50%] shrink-0 truncate text-xs text-muted-foreground">{note()}</Text>}</If>
      </View>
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

/** One thing the user attached. */
export function ContextChip(props: { view: ChatView; context: ChatPromptContext }) {
  const { context, view } = props;
  const look = kinds[context.kind];
  const target = context.target;
  if (context.kind === "mention" && target) return <FileChip view={view} label={context.label} path={target} panel />;
  if (context.kind === "thread" && target) {
    return (
      <View role="link" accessibilityLabel={`${look.says}, ${context.title}`} class={cx(line, press)} tooltip={tooltip(context.title)} onPress={() => openChat(view, target, context.title, false)}>
        <Label {...look} label={context.label} pressed />
      </View>
    );
  }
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
      <Details context={context} />
    </Popover>
  );
}

/** A chip of the text. A context whose record is gone still says what it was called. */
export function Chip(props: { view: ChatView; node: TextViewCustomNode; contexts?: readonly ChatPromptContext[] }) {
  const [kind, label, target, source] = ["1", "2", "3", "4"].map((part) => read(props.node.attributes?.[part])) as [string, string, string, string];
  const context = kind === "file" ? null : props.contexts?.find((context) => context.id === target.slice(target.lastIndexOf("/") + 1));
  return (
    <View class="max-w-full align-middle" copyText={source}>
      {kind === "file" ? (
        <FileChip view={props.view} label={label} path={target} />
      ) : context ? (
        <ContextChip view={props.view} context={context} />
      ) : (
        <View class={line} accessible accessibilityLabel={`Unavailable context, ${label}`} tooltip={tooltip("This context is no longer available.")}>
          <Label icon="circle-dashed" label={label} tone="text-foreground" tint="tint-muted-foreground" />
        </View>
      )}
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
