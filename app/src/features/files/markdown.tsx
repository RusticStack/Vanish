// A Markdown file as it reads.
import { computed, linkedSignal, signal, Text, untracked, View, effect, type ScrollRef, Scroll } from "nsh";
import { TextView, type TextViewClasses, type TextViewRange, type TextViewRef } from "nsh/base";
import { Files } from "vanish-native";
import { CodeBlock, emptyQuery, FindBar, FittedImage, focusKeys, Icon, toast, type FindQuery } from "../../ui";
import { setting } from "../../shell/api";
import { openWebLink } from "../../shell/browser";
import type { Document } from "./documents";
import type { TextControl } from "./editor";
import type { FilePlace } from "./open";
import { linkedFrom, placeIn } from "./paths";

export const markdownParts: TextViewClasses = {
  heading: "mt-4 font-semibold text-foreground first:mt-0",
  heading1: "text-[22px] leading-[28px]",
  heading2: "text-[18px] leading-[24px]",
  heading3: "text-[16px] leading-[22px]",
  heading4: "text-sm",
  heading5: "text-sm",
  heading6: "text-sm text-muted-foreground",
  strong: "font-bold",
  link: "text-info-foreground no-underline",
  code: "rounded-sm bg-foreground/10 font-mono text-[12px] text-foreground",
  blockquote: "border-l-2 border-foreground/35 pl-3",
  list: "gap-1",
  listMarker: "text-foreground/70 tabular-nums",
  rule: "border-border",
  tableGrid: "border-0",
  tableHead: "bg-transparent",
  tableCell: "border-0 border-b border-border px-3 py-1.5 text-sm",
  tableHeaderCell: "text-sm font-semibold text-foreground",
  alert: "rounded-none border-l-2 bg-transparent py-0 pl-3",
  searchMatch: "bg-warning/30",
  currentSearchMatch: "bg-warning/70",
};

const web = /^(https?|mailto):/i;
// More marks than this are not drawn at once; the current one always is.
const MARKS = 2000;

/** The name a heading is linked by, as GitHub makes it. */
const anchorOf = (heading: string) =>
  heading
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");

function findIn(text: string, query: FindQuery): { ranges: TextViewRange[]; invalid: boolean } {
  if (!query.text) return { ranges: [], invalid: false };
  const body = query.regex ? query.text : query.text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  let expression: RegExp;
  try {
    expression = new RegExp(query.word ? `\\b(?:${body})\\b` : body, query.matchCase ? "gu" : "giu");
  } catch {
    return { ranges: [], invalid: true };
  }
  const ranges: TextViewRange[] = [];
  for (const match of text.matchAll(expression)) if (match[0]) ranges.push({ start: match.index, end: match.index + match[0].length });
  return { ranges, invalid: false };
}

export function MarkdownView(props: {
  document: Document;
  server: string;
  folder: string;
  onOpen: (path: string, place: FilePlace) => void;
  control: (control: TextControl) => void;
}) {
  const { rust, state, path } = props.document;
  let page: ScrollRef | undefined;
  let text: TextViewRef | undefined;
  let height = 0;
  const markdown = computed(() => (state(), rust.markdown()));

  const query = signal<FindQuery | null>(null);
  const plain = computed(() => (query() ? TextView.plainText(TextView.parse(markdown(), { math: setting("mathRenderingEnabled") })) : ""));
  const found = computed(() => findIn(plain(), query() ?? emptyQuery));
  const at = signal(0);
  const current = computed(() => Math.min(at(), found().ranges.length - 1));
  const marks = computed(() => (found().ranges.length > MARKS ? found().ranges.slice(current(), current() + 1) : found().ranges));
  const reveal = () => {
    const range = untracked(found).ranges[untracked(current)];
    if (range) requestAnimationFrame(() => text?.revealRange(range));
  };
  const step = (by: number) => {
    const { length } = untracked(found).ranges;
    if (length === 0) return;
    at.set((untracked(current) + by + length) % length);
    reveal();
  };
  const result = () => {
    if (!query()?.text) return "";
    if (found().invalid) return "Invalid expression";
    return found().ranges.length === 0 ? "No results" : `${current() + 1} of ${found().ranges.length}`;
  };
  let field: { focus: () => void } | undefined;
  let area: { focus: () => void } | undefined;
  const room = signal(0);
  props.control({
    find: () => {
      if (untracked(query)) field?.focus();
      else query.set(emptyQuery);
    },
    focus: () => area?.focus(),
  });
  const close = () => {
    query.set(null);
    area?.focus();
  };

  const toHeading = (anchor: string) => {
    const document = TextView.parse(untracked(markdown));
    const all = TextView.plainText(document);
    let from = 0;
    for (const line of all.split("\n")) {
      if (anchorOf(line) === anchor.toLowerCase()) return text?.revealRange({ start: from, end: from + line.length });
      from += line.length + 1;
    }
  };
  const open = async (url: string) => {
    if (url.startsWith("#")) return toHeading(decodeURIComponent(url.slice(1)));
    if (web.test(url)) {
      await openWebLink(url);
      return;
    }
    const { link, place } = placeIn(url);
    const target = linkedFrom(path, link);
    if (target) props.onOpen(target, place);
    else toast({ type: "error", title: "Unable to open file", description: url });
  };

  const scroll = (by: number) => page?.scrollTo({ y: Math.max(0, props.document.readOffset + by), animated: false });
  const keys = focusKeys(
    {
      space: () => !untracked(query) && scroll(height * 0.9),
      "shift+space": () => !untracked(query) && scroll(-height * 0.9),
      pagedown: () => scroll(height * 0.9),
      pageup: () => scroll(-height * 0.9),
      down: () => scroll(48),
      up: () => scroll(-48),
      home: () => page?.scrollTo({ y: 0, animated: false }),
    },
    { repeat: true },
  );
  return (
    <View class="min-h-0 flex-1" onLayout={(event) => (height = event.bounds.size.height)}>
      <View
        ref={(view) => (area = view)}
        class="min-h-0 flex-1 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        focusable
        role="region"
        accessibilityLabel={`${path}, rendered`}
        {...keys}
      >
        <Scroll
          ref={(ref: ScrollRef) => {
            page = ref;
            requestAnimationFrame(() => ref.scrollTo({ y: props.document.readOffset, animated: false }));
          }}
          class="min-h-0 flex-1"
          contentClass="items-center"
          onScroll={(event) => (props.document.readOffset = event.offset.y)}
        >
          <View class="w-full max-w-224 px-6 py-5">
            <View onLayout={(event) => room.set(event.bounds.size.width)} />
            <TextView
              ref={(ref: TextViewRef) => (text = ref)}
              markdown={markdown()}
              options={{ html: true, math: setting("mathRenderingEnabled") }}
              classes={markdownParts}
              selectable
              searchMatches={marks()}
              currentSearchMatch={found().ranges.length === 0 ? undefined : found().ranges.length > MARKS ? 0 : current()}
              renderCodeBlock={(block) => <CodeBlock code={block.code} language={block.language} />}
              renderImage={(image) => <Picture src={image.src} name={image.alt ?? ""} document={path} server={props.server} folder={props.folder} room={room()} />}
              onLinkPress={(event) => void open(event.url)}
              onTaskPress={(event) => {
                if (!untracked(state).editable) return;
                rust.toggleTask(event.index, event.checked);
                props.document.remember();
              }}
            />
          </View>
        </Scroll>
      </View>
      <If when={query()}>
        {(now) => (
          <FindBar
            ref={(input) => (field = input)}
            query={now()}
            placeholder="Find in file"
            result={result()}
            invalid={now().text !== "" && found().ranges.length === 0}
            onChange={(next) => {
              query.set(next);
              at.set(0);
              reveal();
            }}
            onNext={() => step(1)}
            onPrevious={() => step(-1)}
            onClose={close}
          />
        )}
      </If>
    </View>
  );
}

/** An image of the text: from the web, or a file beside the document. */
function Picture(props: { src: string; name: string; document: string; server: string; folder: string; room: number }) {
  const direct = computed(() => /^(https?:|data:image\/)/i.test(props.src));
  const path = computed(() => (direct() ? null : linkedFrom(props.document, props.src)));
  const url = linkedSignal<string | null>(() => (direct() ? props.src : null));
  const failed = linkedSignal(() => !direct() && path() === null);
  effect(() => {
    const { server, folder } = props;
    const linked = path();
    if (linked === null) return;
    let over = false;
    Files.url(server, folder, linked).then(
      (found) => !over && url.set(found),
      () => !over && failed.set(true),
    );
    return () => (over = true);
  });
  return (
    <If
      when={!failed()}
      else={
        <View class="flex-row items-center gap-1.5 self-start rounded-md border border-border bg-muted px-2 py-1">
          <Icon name="triangle-alert" size="sm" />
          <Text class="text-xs text-muted-foreground">{`Image unavailable${props.name ? ` · ${props.name}` : ""}`}</Text>
        </View>
      }
    >
      <If when={url()}>{(src) => <FittedImage src={src()} most={{ width: props.room || undefined }} class="self-start rounded-md" accessibilityLabel={props.name || "Image"} onError={() => failed.set(true)} />}</If>
    </If>
  );
}
