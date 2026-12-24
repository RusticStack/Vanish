// The text of messages, plans and thoughts.
import { Clipboard, computed, effect, signal, Text, View } from "nsh";
import { TextView, type TextViewClasses, type TextViewCodeBlock, type TextViewRange, type TextViewRef, type TextViewTable } from "nsh/base";
import { Button, cx, Menu, toast } from "../../ui";
import { attempt, setting } from "../../shell/api";
import { runInTerminal } from "../../shell/terminals";
import { ChatLinks, type ChatPromptContext } from "vanish-native";
import { assetAt } from "./assets";
import { Chip, extensions } from "./chips";
import { Media } from "./images";
import { openLink } from "./links";
import { CopyButton } from "./parts";
import { asCsv, asMarkdown, asText } from "./table";
import type { ChatView } from "./view";

/** Who wrote it: people's text is shown closer to how it was typed. */
export type Voice = "agent" | "user" | "thought";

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

const shell = /^(sh|bash|zsh|fish|shell|powershell|pwsh)$/i;

/** Code of a message: its language, and what can be done with it. */
function Code(props: { view: ChatView; block: TextViewCodeBlock; runs: boolean }) {
  const wrapped = signal<boolean | null>(null);
  const wrap = () => wrapped() ?? setting("wordWrap");
  return (
    <View class="w-full overflow-hidden rounded-lg bg-input/32">
      <View class="min-h-8 select-none flex-row items-center gap-0.5 pl-3 pr-1.5 pt-1" role="toolbar" accessibilityLabel="Code block actions">
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{props.block.language ?? "text"}</Text>
        <Button
          variant="ghost-muted"
          size="icon-xs"
          icon="wrap-text"
          selected={wrap()}
          accessibilityLabel={wrap() ? "Disable line wrap" : "Wrap lines"}
          hint={wrap() ? "Disable line wrap" : "Wrap lines"}
          onPress={() => wrapped.set(!wrap())}
        />
        <If when={props.runs && runnable(props.block)}>
          <Button
            variant="ghost-muted"
            size="icon-xs"
            icon="square-terminal"
            accessibilityLabel="Run in terminal"
            hint="Run in terminal"
            onPress={() => void attempt("Unable to run the command", runInTerminal(props.view.chat, props.block.code.trim()))}
          />
        </If>
        <CopyButton text={() => props.block.code} label="Copy code" />
      </View>
      <TextView
        document={{ blocks: [{ type: "codeBlock", language: props.block.language, code: props.block.code, wrap: wrap() }] }}
        codeBlockLanguageLabel={false}
        codeBlockActions={[]}
        classes={{ codeBlock: "rounded-none border-0 bg-transparent", codeBlockCode: "px-3.5 pb-3 pt-1.5 font-mono text-[13px] leading-[18px]" }}
      />
    </View>
  );
}

function TableActions(props: { table: TextViewTable }) {
  const copy = async (text: string) => {
    if ((await Clipboard.writeText(text)) === "failed") toast({ type: "error", title: "Failed to copy" });
  };
  return (
    <View class="absolute right-0 top-0 z-10 select-none rounded-md bg-background opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
      <Menu
        align="end"
        trigger={<Button variant="ghost-muted" size="icon-xs" icon="copy" accessibilityLabel="Copy table" hint="Copy table" />}
        items={[
          { label: "Copy as Markdown", onSelect: () => void copy(asMarkdown(props.table)) },
          { label: "Copy as CSV", onSelect: () => void copy(asCsv(props.table)) },
          { label: "Copy for chat apps", onSelect: () => void copy(asText(props.table)) },
        ]}
      />
    </View>
  );
}

/** A shell command of one line can be run. */
const runnable = (block: TextViewCodeBlock) => shell.test(block.language ?? "") && !/[\n\r]|\\$/.test(block.code) && block.code.trim() !== "";

/** Where a text has what find looks for, in its plain text. Any space is like any other. */
function matches(markdown: string, query: string, options: Parameters<typeof TextView.parse>[1]): TextViewRange[] {
  const words = query.trim().split(/\s+/).map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replaceAll("'", "['‘’]").replaceAll('"', '["“”]'));
  const found = TextView.plainText(TextView.parse(markdown, options, extensions)).matchAll(new RegExp(words.join("\\s+"), "giu"));
  return Array.from(found, (match) => ({ start: match.index, end: match.index + match[0].length }));
}

export function Markdown(props: {
  view: ChatView;
  text: string;
  voice: Voice;
  streaming?: boolean;
  class?: string;
  /** The message find knows it by. */
  item?: string;
  /** Commands in it can be run; those of a plan are the agent's to run. */
  runs?: boolean;
  /** What the text may name. */
  contexts?: readonly ChatPromptContext[];
}) {
  let shown: TextViewRef | null = null;
  const options = computed(() =>
    props.voice === "user"
      ? { html: false, math: false, preserveLineBreaks: true }
      : { math: setting("mathRenderingEnabled"), streaming: props.streaming ?? false },
  );
  const text = computed(() => ChatLinks.marked(props.text) ?? props.text);
  const hits = computed(() => (props.item && props.view.found() ? matches(text(), props.view.found()!.query, options()) : []));
  const current = computed(() => (props.view.found()?.item === props.item && hits().length > 0 ? Math.min(props.view.found()!.occurrence, hits().length - 1) : null));
  effect(() => {
    const at = current();
    if (at !== null) shown?.revealRange(hits()[at]!);
  });
  return (
    <TextView
      ref={(node: TextViewRef) => (shown = node)}
      markdown={text()}
      searchMatches={hits()}
      currentSearchMatch={current()}
      options={options()}
      extensions={extensions}
      renderCustom={(node) => <Chip view={props.view} node={node} contexts={props.contexts} />}
      class={cx("w-full gap-2.5 text-sm leading-relaxed", props.voice === "thought" ? "text-muted-foreground" : "text-foreground", props.class)}
      classes={{ ...parts, table: "group" }}
      codeBlockLanguageLabel={false}
      renderCodeBlock={(block) => <Code view={props.view} block={block} runs={props.runs ?? props.voice === "agent"} />}
      renderTableActions={(table) => <TableActions table={table} />}
      renderImage={(image) => <Media view={props.view} asset={assetAt(image.src, image.alt ?? "")} />}
      contextMenu={[{ id: "openLink", label: "Open link" }, { id: "copyLink", label: "Copy link" }]}
      onLinkPress={(event) => openLink(props.view, event.url)}
    />
  );
}
