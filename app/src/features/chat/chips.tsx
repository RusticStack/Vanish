// Files and attached contexts, named in the line of the text.
import { Scroll, signal, Text, View, type JSX } from "nsh";
import { TextView, type TextViewCustomNode } from "nsh/base";
import { ChatLinks, type ChatNamed, type ChatPointed, type ChatPointedPart, type ChatPromptContext, type ChatPull } from "vanish-native";
import { attempt, client, findThread } from "../../shell/api";
import { fileMenu, openDiff, openFile } from "../../shell/files";
import { Button, ContextMenu, cx, fileIcon, HoverCard, Icon, Popover, ProviderIcon, tooltip, type IconName } from "../../ui";
import { ThreadDetails } from "../sidebar/details";
import { assetAt, isPicture, mediaMenu, openOutside, type Asset } from "./assets";
import { partsOf } from "./chip-text";
import { Picture, show } from "./images";
import { Quote } from "./quote";
import { openChat, openPlace, opens, placeOf, places, type ChatPlace } from "./links";
import { appendHere } from "./answer";
import { type ChatView } from "./view";
import { openWeb } from "./web";

type Kind = ChatPromptContext["kind"];
interface Look {
  icon: IconName;
  tone: string;
  tint: string;
  says: string;
}
const kinds: Record<Kind, Look> = {
  picture: { icon: "image", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Image attachment" },
  attachment: { icon: "paperclip", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File attachment" },
  terminal: { icon: "terminal", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Terminal excerpt" },
  element: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Browser element" },
  annotation: { icon: "scan", tone: "text-warning-foreground", tint: "tint-warning-foreground", says: "Preview annotation" },
  review: { icon: "message-circle", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Review comment" },
  excerpt: { icon: "file-text", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File excerpt" },
  pullRequest: { icon: "git-pull-request", tone: "text-foreground", tint: "tint-muted-foreground", says: "Pull request" },
  mention: { icon: "file", tone: "text-info-foreground", tint: "tint-info-foreground", says: "File" },
  skill: { icon: "package", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Skill" },
  thread: { icon: "messages-square", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Thread" },
  environment: { icon: "monitor", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Machine" },
  response: { icon: "quote", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Reply to" },
  other: { icon: "circle-dashed", tone: "text-foreground", tint: "tint-muted-foreground", says: "Context" },
};

export const pulls: Record<ChatPull["state"], Look & { word: string }> = {
  open: { icon: "git-pull-request", tone: "text-success-foreground", tint: "tint-success-foreground", says: "Open pull request", word: "Open" },
  draft: { icon: "git-pull-request", tone: "text-muted-foreground", tint: "tint-muted-foreground", says: "Draft pull request", word: "Draft" },
  merged: { icon: "git-merge", tone: "text-info-foreground", tint: "tint-info-foreground", says: "Merged pull request", word: "Merged" },
  closed: { icon: "git-pull-request-closed", tone: "text-destructive-foreground", tint: "tint-destructive-foreground", says: "Closed pull request", word: "Closed" },
};

/** An icon and a name in the text's own size: a line as high as the font itself stands on the text's line. */
function Label(props: { icon: IconName; label: string; tone: string; tint: string; pressed?: boolean }) {
  return (
    <>
      <Icon name={props.icon} size="sm" class={props.tint} />
      <Text class={cx("min-w-0 shrink truncate text-sm font-medium leading-[17px]", props.tone, props.pressed && "group-hover:underline")}>{props.label}</Text>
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
    (asset.media || isPicture.test(path)) && { label: "Preview media", icon: "image" as const, onSelect: () => show(view, asset) },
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
function AttachmentChip(props: { view: ChatView; context: ChatPromptContext; id: string; beside: readonly ChatPromptContext[] }) {
  const { context, view } = props;
  const look = kinds[context.kind];
  const assetOf = (of: ChatPromptContext, id: string): Asset => ({ ...assetAt(of.title, of.title), kind: "attachment", at: id });
  const asset = assetOf(context, props.id);
  const pictures = () => props.beside.flatMap((other) => (other.kind === "picture" && other.target ? [assetOf(other, other.target)] : []));
  const open = () => {
    if (context.kind === "picture") show(view, asset, pictures());
    else if (asset.media) show(view, asset);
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

function Code(props: { says: string; code: string; language?: string | null; class: string }) {
  return (
    <Scroll class={cx("rounded-md bg-muted", props.class)} accessibilityLabel={props.says}>
      <TextView
        document={{ blocks: [{ type: "codeBlock", language: props.language ?? "text", code: props.code, wrap: true }] }}
        codeBlockLanguageLabel={false}
        codeBlockActions={[]}
        classes={{ codeBlock: "rounded-none border-0 bg-transparent", codeBlockCode: "p-3 font-mono text-xs" }}
      />
    </Scroll>
  );
}

const Said = (props: { text: string }) => (
  <TextView markdown={props.text} options={{ html: false, math: false, preserveLineBreaks: true }} class="text-sm text-popover-foreground" />
);

function PagePart(props: { part: ChatPointedPart }) {
  return (
    <View class="gap-1.5">
      <View class="flex-row items-center gap-2">
        <Text class="min-w-0 flex-1 truncate font-mono text-xs text-popover-foreground">{props.part.name}</Text>
        <If when={props.part.place}>{(place) => <Text class="shrink-0 text-xs text-muted-foreground">{place()}</Text>}</If>
      </View>
      <If when={props.part.html}>{(html) => <Code says="HTML" code={html()} language="html" class="max-h-40" />}</If>
      <If when={props.part.styles}>{(styles) => <Code says="Styles" code={styles()} language="css" class="max-h-32" />}</If>
    </View>
  );
}

/** What the user pointed at on a web page, and what they said to it. */
function Page(props: { view: ChatView; context: ChatPromptContext; page: ChatPointed }) {
  const { context, page } = props;
  return (
    <View class="gap-2">
      <If when={context.kind === "annotation"}>
        <If when={context.target} else={<Text class="text-xs text-muted-foreground">Screenshot unavailable</Text>}>
          {(shot) => <Picture view={props.view} asset={{ kind: "attachment", at: shot(), name: context.title }} class="max-h-64 rounded-md" />}
        </If>
      </If>
      <View class="gap-0.5">
        <Text class="text-sm font-medium text-popover-foreground">{context.title}</Text>
        <If when={page.address}>{(address) => <Text class="truncate text-xs text-muted-foreground">{address()}</Text>}</If>
      </View>
      <If when={context.text}>{(text) => <Said text={text()} />}</If>
      <If when={context.note || page.changes > 0}>
        <View class="flex-row items-center gap-2">
          <Text class="min-w-0 shrink truncate text-xs text-muted-foreground">{context.note ?? ""}</Text>
          <If when={page.changes > 0}>
            <View class="flex-row items-center gap-1" accessible accessibilityLabel={`${page.changes} changed style${page.changes === 1 ? "" : "s"}`}>
              <Icon name="palette" size="xs" />
              <Text class="text-xs text-muted-foreground">{page.changes}</Text>
            </View>
          </If>
        </View>
      </If>
      <Each of={page.parts} key={(_, at) => at}>
        {(part) => <PagePart part={part()} />}
      </Each>
    </View>
  );
}

/** What was attached, on a card. */
function Details(props: { view: ChatView; context: ChatPromptContext }) {
  const look = kinds[props.context.kind];
  return (
    <If
      when={props.context.page}
      else={
        <View class="gap-2">
          <View class="flex-row items-center gap-2">
            <Icon name={look.icon} class={look.tint} />
            <Text class="min-w-0 flex-1 truncate text-sm font-medium text-popover-foreground">{props.context.title}</Text>
            <If when={props.context.note}>{(note) => <Text class="max-w-[50%] shrink-0 truncate text-xs text-muted-foreground">{note()}</Text>}</If>
          </View>
          <If when={props.context.text}>{(text) => <Said text={text()} />}</If>
          <If when={props.context.code}>{(code) => <Code says={look.says} code={code()} language={props.context.language} class="max-h-80" />}</If>
        </View>
      }
    >
      {(page) => <Page view={props.view} context={props.context} page={page()} />}
    </If>
  );
}

/** Lines of a file: the first two, and the rest on a card. */
function Excerpt(props: { view: ChatView; context: ChatPromptContext }) {
  const { context } = props;
  const first = context.line ?? 1;
  const lines = (context.code ?? "").split(/\r?\n/, 2);
  return (
    <Popover
      width="lg"
      padding="compact"
      placement="top"
      align="start"
      trigger={
        <View
          role="button"
          class="w-full gap-0.5 rounded-lg bg-background/60 px-2.5 py-1.5 hover:bg-background focus-visible:ring-2 focus-visible:ring-ring"
          accessibilityLabel={`${kinds.excerpt.says}, ${context.label}. Show details`}
        >
          <Text class="truncate text-xs font-medium text-foreground">{context.label}</Text>
          <Each of={lines} key={(_, at) => at}>
            {(code, at) => (
              <View class="flex-row gap-2">
                <Text class="shrink-0 font-mono text-xs text-muted-foreground">{String(first + at()).padStart(String(first + 1).length)}</Text>
                <Text class="min-w-0 flex-1 truncate font-mono text-xs text-foreground/90">{code()}</Text>
              </View>
            )}
          </Each>
        </View>
      }
    >
      <Details view={props.view} context={context} />
    </Popover>
  );
}

/** A pull request as it was when it was attached. */
function PullChip(props: { context: ChatPromptContext; pull: ChatPull }) {
  const { context, pull } = props;
  const look = pulls[pull.state];
  return (
    <HoverCard
      placement="top"
      trigger={
        <View role="link" accessibilityLabel={`${look.says} ${context.label}: ${context.title}`} class={cx(line, press)} onPress={() => void openWeb(pull.url)}>
          <Label {...look} label={context.label} pressed />
        </View>
      }
    >
      <View class="max-w-80 gap-1">
        <View class="flex-row items-center gap-1.5">
          <Icon name={look.icon} size="sm" class={look.tint} />
          <Text class="text-xs font-medium text-popover-foreground">{`Pull request #${pull.number}`}</Text>
          <Text class={cx("text-xs font-medium", look.tone)}>{look.word}</Text>
        </View>
        <Text class="text-sm text-popover-foreground">{context.title}</Text>
        <View class="flex-row items-center gap-1">
          <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{pull.head}</Text>
          <Icon name="arrow-right" size="xs" />
          <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{pull.base}</Text>
        </View>
      </View>
    </HoverCard>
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
export function ContextChip(props: { view: ChatView; context: ChatPromptContext; /** All that came with the message. */ beside?: readonly ChatPromptContext[] }) {
  const { context, view } = props;
  const look = kinds[context.kind];
  const target = context.target;
  if (context.kind === "mention" && target) return <FileChip view={view} label={context.label} path={target} panel />;
  if ((context.kind === "picture" || context.kind === "attachment") && target) return <AttachmentChip view={view} context={context} id={target} beside={props.beside ?? []} />;
  if (context.kind === "thread" && target) return <ThreadChip view={view} server={context.server} thread={target} title={context.title} />;
  if (context.kind === "skill") return <NamedChip view={view} kind="skill" label={context.label} named={() => view.feed.skill(context.title)} />;
  if (context.quote) return <Quote view={view} quote={context.quote} reply title={context.note ?? undefined} />;
  if (context.pull) return <PullChip context={context} pull={context.pull} />;
  if (context.kind === "excerpt") return <Excerpt view={view} context={context} />;
  if (!context.text && !context.code && !context.page) {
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

const templates: Record<string, { icon: IconName; says: string; use: (skill: string) => string }> = {
  document: { icon: "file-text", says: "Document template", use: (skill) => `Create a document using this ${skill} about…` },
  presentation: { icon: "presentation", says: "Presentation template", use: (skill) => `Create a presentation using the ${skill} template about…` },
  spreadsheet: { icon: "table-2", says: "Spreadsheet template", use: (skill) => `Create a spreadsheet using this ${skill} about…` },
  site: { icon: "globe", says: "Site template", use: (skill) => `Create a Site using this ${skill} about…` },
  "google-docs": { icon: "file-text", says: "Google Doc template", use: (skill) => `Create a Google Doc using this ${skill} about…` },
  "google-slides": { icon: "presentation", says: "Google Slides template", use: (skill) => `Create a Google Slides presentation using this ${skill} about…` },
  "google-sheets": { icon: "table-2", says: "Google Sheet template", use: (skill) => `Create a Google Sheet using this ${skill} about…` },
  image: { icon: "image", says: "Image template", use: (skill) => `Create an image using this ${skill} of…` },
  email: { icon: "mail", says: "Email template", use: (skill) => `Draft an email using this ${skill} about…` },
  slack: { icon: "hash", says: "Slack template", use: (skill) => `Draft a Slack message using this ${skill} about…` },
};

/** A template that Codex offers. */
function Template(props: { view: ChatView; name: string; look: (typeof templates)[string]; skill: string }) {
  return (
    <View role="group" accessibilityLabel={`${props.name} template`} class="w-full flex-row items-center gap-3 rounded-xl border border-border bg-card px-3 py-2.5">
      <View class="size-9 shrink-0 items-center justify-center rounded-lg border border-border bg-background">
        <Icon name={props.look.icon} />
      </View>
      <View class="min-w-0 flex-1">
        <Text class="truncate text-sm font-medium text-foreground">{props.name}</Text>
        <Text class="text-xs text-muted-foreground">{props.look.says}</Text>
      </View>
      <Button variant="outline" size="sm" label="Use template" onPress={() => appendHere(props.view, props.look.use(`$${props.skill}`))} />
    </View>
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
  const context = props.contexts?.find((context) => context.id === target.slice(target.lastIndexOf("/") + 1));
  // Cards take the whole line.
  const wide = kind === "quote" || kind === "template" || context?.quote || context?.kind === "excerpt";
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
    if (kind === "template") {
      const [what = "", skill = ""] = target.split("/");
      const look = templates[what];
      return look ? <Template view={view} name={label} look={look} skill={skill} /> : <Text class="text-sm text-foreground">{source}</Text>;
    }
    if (kind === "chat") {
      const chat = view.feed.linkedChat(target);
      if (chat && (!chat.server || client().connections().some((one) => one.server === chat.server))) return <ThreadChip view={view} server={chat.server} thread={chat.thread} title={label} />;
      return <Unavailable label={label || "Thread on another machine"} why="Thread on another machine" />;
    }
    if (context) return <ContextChip view={view} context={context} beside={props.contexts} />;
    return <Unavailable label={label} why="This context is no longer available." />;
  };
  return (
    <View class={cx("max-w-full align-text-bottom", wide && "w-full")} copyText={source}>
      {chip()}
    </View>
  );
}

/** What came with a message and is not named in its text. */
export function Contexts(props: { view: ChatView; contexts: readonly ChatPromptContext[] }) {
  return (
    <View class="max-w-[80%] flex-row flex-wrap justify-end gap-x-3 gap-y-1 self-end" role="group" accessibilityLabel="Attached to the message">
      <Each of={props.contexts} key={(context) => context.id}>
        {(context) => <ContextChip view={props.view} context={context()} beside={props.contexts} />}
      </Each>
    </View>
  );
}
