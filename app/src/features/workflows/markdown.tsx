// What questions and agents say, with its headings, lists, code and links.
import { TextView, type TextViewClasses } from "nsh/base";
import { cx } from "../../ui";
import { openWeb } from "./open";

const parts: TextViewClasses = {
  heading: "mt-2 font-semibold text-foreground first:mt-0 text-sm",
  heading1: "text-base",
  heading6: "text-muted-foreground",
  strong: "font-semibold",
  link: "text-info-foreground no-underline",
  code: "rounded-sm bg-foreground/10 font-mono text-[12px] text-foreground",
  codeBlock: "rounded-lg border-0 bg-input/32",
  codeBlockCode: "px-3 py-2 font-mono text-[13px] leading-[18px]",
  blockquote: "border-l-2 border-foreground/35 pl-3",
  list: "gap-1",
  listMarker: "text-foreground/70 tabular-nums",
  rule: "border-border",
  tableCell: "px-3 py-1.5 text-sm",
  tableHeaderCell: "text-sm font-semibold text-foreground",
};

export function Markdown(props: { text: string; server: string; class?: string }) {
  return (
    <TextView
      markdown={props.text}
      class={cx("w-full gap-2 text-sm leading-relaxed text-foreground", props.class)}
      classes={parts}
      onLinkPress={(event) => openWeb(event.url, props.server)}
    />
  );
}
