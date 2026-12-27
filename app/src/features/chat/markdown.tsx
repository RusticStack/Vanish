// The text of messages, plans and thoughts.
import { cleanup, Clipboard, computed, effect, signal, View, type ClipboardWrite, type JSX } from "nsh";
import { TextView, type TextViewClasses, type TextViewDocument, type TextViewInline, type TextViewRange, type TextViewRef, type TextViewTable } from "nsh/base";
import { ChatLinks, type ChatPromptContext, type ChatSize } from "vanish-native";
import { setting } from "../../shell/api";
import { copyFileOf, fullPath, openFavorite, openFile, relativePath, revealIn, revealLabelOf, saveCopyOf } from "../../shell/files";
import { Button, cx, Menu, toast } from "../../ui";
import { assetAt, type Asset } from "./assets";
import { extensions } from "./chip-text";
import { Chip } from "./chips";
import { Code } from "./code";
import { matches, withOpenCode } from "./found";
import { Media } from "./images";
import { openLink, placeOf } from "./links";
import { asCsv, asHtml, asMarkdown, asPre, asText } from "./table";
import { asPicture } from "./table-picture";
import { once, type ChatView } from "./view";
import { openWeb } from "./web";

/** Who wrote it: people's text is shown closer to how it was typed. */
type Voice = "agent" | "user" | "thought";

const inlineCode = "rounded-sm bg-foreground/10 px-[5px] py-0.5 font-mono text-[12px] text-foreground";
const parts: TextViewClasses = {
  heading: "mt-2.5 font-semibold text-foreground first:mt-0",
  heading1: "text-[20px] leading-[26px]",
  heading2: "text-[18px] leading-[24px]",
  heading3: "text-[16px] leading-[21px]",
  heading4: "text-sm",
  heading5: "text-sm",
  heading6: "text-sm text-muted-foreground",
  strong: "font-bold",
  link: "text-info-foreground no-underline",
  code: inlineCode,
  textStyle: inlineCode,
  blockquote: "border-l-2 border-foreground/35 pl-3",
  list: "gap-1",
  listMarker: "text-foreground/90 tabular-nums",
  rule: "border-border",
  // The copy button is below the table.
  table: "flex-col-reverse",
  // The cells of the first and last column end where the text around the table does, and so do the lines.
  tableScroll: "-mx-3",
  tableGrid: "border-0",
  tableRow: "mx-3 border-b border-border/60",
  tableHead: "bg-transparent",
  tableCell: "border-0 px-3 py-[7.7px] text-sm leading-relaxed",
  tableHeaderCell: "py-[9.3px] text-sm font-semibold text-foreground/90",
  alert: "rounded-none border-l-2 bg-transparent py-0 pl-3",
  alertNote: "border-info/70",
  alertTip: "border-success/70",
  alertImportant: "border-violet-500/70",
  alertWarning: "border-warning/70",
  alertCaution: "border-destructive/70",
  searchMatch: "bg-warning/30",
  currentSearchMatch: "bg-warning/70",
};

function TableActions(props: { table: TextViewTable }) {
  const copied = signal(false);
  let timer: number | null = null;
  const stop = () => {
    if (timer !== null) clearTimeout(timer);
  };
  cleanup(stop);
  const copy = async (written: Promise<ClipboardWrite>) => {
    if ((await written) === "failed") {
      toast({ type: "error", title: "Failed to copy" });
      return;
    }
    copied.set(true);
    stop();
    timer = setTimeout(() => copied.set(false), 1000);
  };
  const copyPicture = async () => {
    const picture = await asPicture(props.table).catch((error) => (console.warn("the table could not be drawn", error), null));
    if (!picture) return toast({ type: "error", title: "Failed to copy" });
    await copy(Clipboard.writeImage(picture).then(() => "written"));
  };
  const text = (as: (table: TextViewTable) => string) => () => void copy(Clipboard.writeText(as(props.table)));
  return (
    <View class="select-none items-end pt-[3px]">
      <Menu
        align="end"
        trigger={<Button variant="ghost-muted" size="icon-xs" icon={copied() ? "check" : "copy"} accessibilityLabel={copied() ? "Copied" : "Copy table"} hint={copied() ? "Copied" : "Copy table"} />}
        items={[
          { label: "Copy as Markdown", onSelect: text(asMarkdown) },
          { label: "Copy as CSV", onSelect: text(asCsv) },
          { label: "Copy as HTML", onSelect: () => void copy(Clipboard.write({ text: asText(props.table), html: asHtml(props.table) })) },
          { label: "Copy as PNG", onSelect: () => void copyPicture() },
          { label: "Copy for chat apps", onSelect: () => void copy(Clipboard.write({ text: asText(props.table), html: asPre(props.table) })) },
        ]}
      />
    </View>
  );
}

/** The code blocks of a text and where each begins in its plain text. */
function codesOf(document: TextViewDocument, plain: string): { code: string; start: number }[] {
  let from = 0;
  return nodesOf(document.blocks, (node) => (node.type === "codeBlock" ? (node as { code?: string }).code : undefined)).map((code) => {
    const start = Math.max(from, plain.indexOf(code, from));
    from = start + code.length;
    return { code, start };
  });
}

/** GitHub's name of a heading. */
const slug = (words: string) => words.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replace(/\s/g, "-");

/** Where in the plain text of a message its own link leads: to a heading or a footnote. */
function placeOfAnchor(document: TextViewDocument, all: string, anchor: string): TextViewRange | null {
  const wordsOf = (content: TextViewInline[]) => TextView.plainText({ blocks: [{ type: "paragraph", content }] }).trim();
  const note = document.footnotes?.find((one) => `footnote-${one.label}` === anchor);
  const heading = document.blocks.flatMap((block) => (block.type === "heading" ? [{ anchor: block.anchor, words: wordsOf(block.content) }] : [])).find((one) => (one.anchor ?? slug(one.words)) === anchor);
  const words = note ? TextView.plainText({ blocks: note.children }).trim() : heading?.words;
  if (!words) return null;
  const at = note ? all.lastIndexOf(words) : `\n${all}\n`.indexOf(`\n${words}\n`);
  return at < 0 ? null : { start: at, end: at + words.length };
}

/** What `take` finds in a document, in order. Nothing is looked for inside of it. */
function nodesOf<T>(blocks: unknown, take: (node: { type?: string }) => T | undefined): T[] {
  const found: T[] = [];
  const look = (node: unknown) => {
    if (Array.isArray(node)) return node.forEach(look);
    if (typeof node !== "object" || node === null) return;
    const taken = take(node);
    if (taken === undefined) Object.values(node).forEach(look);
    else found.push(taken);
  };
  look(blocks);
  return found;
}

/** Every picture of a text, in order. */
const picturesOf = (document: TextViewDocument): Asset[] =>
  nodesOf(document.blocks, (node) => {
    const image = node as { type?: string; src?: string; alt?: string };
    return image.type === "image" && image.src ? assetAt(image.src, image.alt ?? "") : undefined;
  }).filter((asset) => !asset.media);

const USER_OPTIONS: NonNullable<Parameters<typeof TextView.parse>[1]> = { html: false, math: false, preserveLineBreaks: true };
const EMPTY_MATCHES: TextViewRange[] = [];

const buildMenu = (reveal: string | null) => [
  { id: "openLink", label: "Open link" },
  { id: "here", label: "Open in Vanish", linkSchemes: ["http", "https"] },
  { id: "outside", label: "Open in your browser", linkSchemes: ["http", "https"] },
  { id: "panel", label: "Open in side panel", linkSchemes: ["path", "file"] },
  { id: "editor", label: "Open in editor", linkSchemes: ["path", "file"] },
  ...(reveal ? [{ id: "copyFile", label: "Copy file", linkSchemes: ["path", "file"] }] : []),
  { id: "save", label: "Save a copy…", linkSchemes: ["path", "file"] },
  { id: "copyLink", label: "Copy link" },
  { id: "copyRelative", label: "Copy relative path", linkSchemes: ["path", "file"] },
  { id: "copyPath", label: "Copy full path", linkSchemes: ["path", "file"] },
  ...(reveal ? [{ id: "reveal", label: reveal, linkSchemes: ["path", "file"] }] : []),
];
const menus = new WeakMap<ChatView, { reveal: string | null; items: ReturnType<typeof buildMenu> }>();
const menu = (view: ChatView) => {
  const reveal = revealLabelOf(view.chat);
  const cached = menus.get(view);
  if (cached && cached.reveal === reveal) return cached.items;
  const items = buildMenu(reveal);
  menus.set(view, { reveal, items });
  return items;
};

export function Markdown(props: {
  view: ChatView;
  text: string;
  voice: Voice;
  streaming?: boolean;
  /** The message find knows it by. */
  item?: string;
  /** Commands in it can be run; those of a plan are the agent's to run. */
  runs?: boolean;
  /** What the text may name. */
  contexts?: readonly ChatPromptContext[];
  /** The pictures whose size is known before they are loaded. */
  sizes?: readonly ChatSize[];
}): JSX.Element {
  let shown: TextViewRef | null = null;
  const options = computed(() =>
    props.voice === "user"
      ? USER_OPTIONS
      : { math: setting("mathRenderingEnabled"), streaming: props.streaming ?? false, preserveLineBreaks: props.text.includes("★ Insight") },
  );
  const text = computed(() => (props.view.state().names, props.view.feed.marked(props.text) ?? props.text));
  const parsed = computed(() => TextView.parse(text(), options(), extensions));
  const plain = computed(() => TextView.plainText(parsed()));
  const codes = computed(() => codesOf(parsed(), plain()));
  const pictures = computed(() => picturesOf(parsed()));
  const hits = computed(() => (props.item && props.view.found() ? matches(plain(), props.view.found()!.query) : EMPTY_MATCHES));
  const marked = computed(() => (hits().length > 0 ? withOpenCode(parsed()) : null));
  const current = computed(() => (props.view.found()?.item === props.item && hits().length > 0 ? Math.min(props.view.found()!.occurrence, hits().length - 1) : null));
  effect(() => {
    const at = current();
    if (at !== null) shown?.revealRange(hits()[at]!);
  });
  /** Where in a code block the match is that find is on. */
  const placeIn = (code: string): number | null => {
    const at = current();
    const hit = at === null ? null : hits()[at]!.start;
    const block = hit === null ? undefined : codes().find((block) => block.code === code && hit >= block.start && hit < block.start + code.length);
    return block ? hit! - block.start : null;
  };
  const pressed = (url: string, other: boolean) => {
    const anchor = url.startsWith("#") ? once(() => placeOfAnchor(parsed(), plain(), decodeURIComponent(url.slice(1)))) : null;
    if (!anchor) return openLink(props.view, url, other);
    props.view.hold();
    void shown?.revealRange(anchor);
  };
  const chosen = async (id: string, url: string | null | undefined) => {
    if (url && (id === "here" || id === "outside")) return openWeb(props.view, url, id);
    const file = url ? ChatLinks.fileLink(url) : null;
    if (!file) return;
    if (id === "panel") void openFile(props.view.chat, file.path, { ...placeOf(file), in: "panel" });
    if (id === "editor") void openFavorite(props.view.chat, file.path, placeOf(file));
    if (id === "copyFile") copyFileOf(props.view.chat, file.path)?.();
    if (id === "save") void saveCopyOf(props.view.chat, file.path);
    if (id === "copyRelative") await Clipboard.writeText(relativePath(props.view.chat, file.path) ?? (await fullPath(props.view.chat, file.path)));
    if (id === "reveal") revealIn(props.view.chat, file.path);
    if (id === "copyPath") await Clipboard.writeText(await fullPath(props.view.chat, file.path));
  };
  return (
    <TextView
      ref={(node: TextViewRef) => (shown = node)}
      markdown={marked() ? null : text()}
      document={marked()}
      searchMatches={hits()}
      currentSearchMatch={current()}
      options={options()}
      extensions={extensions}
      renderCustom={(node) => <Chip view={props.view} node={node} contexts={props.contexts} />}
      class={cx("w-full gap-2.5 text-sm leading-relaxed", props.voice === "thought" ? "text-muted-foreground" : props.voice === "agent" ? "text-foreground/90" : "text-foreground")}
      classes={parts}
      codeBlockLanguageLabel={false}
      renderCodeBlock={(block) => (
        <Code
          view={props.view}
          block={block}
          text={props.text}
          item={props.item}
          answer={props.voice === "agent" && props.runs !== false}
          streaming={props.streaming ?? false}
          found={props.item && hits().length > 0 ? props.view.found()!.query : null}
          at={placeIn(block.code)}
          rendered={(markdown) => <Markdown view={props.view} text={markdown} voice="agent" runs={false} />}
        />
      )}
      renderTableActions={(table) => <TableActions table={table} />}
      renderImage={(image, context) => (
        <Media
          view={props.view}
          asset={assetAt(image.src, image.alt ?? "")}
          beside={pictures()}
          size={props.sizes?.find((size) => size.at === image.src)}
          link={context.link?.url}
        />
      )}
      contextMenu={menu(props.view)}
      onLinkPress={(event) => pressed(event.url, event.modifiers.control)}
      onContextMenuSelect={(event) => void chosen(event.id, event.url)}
    />
  );
}
