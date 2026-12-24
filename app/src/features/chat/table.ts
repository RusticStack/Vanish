// A table of a message, copied in the forms other programs read.
import { TextView, type TextViewInline, type TextViewTable } from "nsh/base";
import { sourceOf } from "./chip-text";

type Cells = readonly string[];

const plain = (content: TextViewInline[]) => TextView.plainText({ blocks: [{ type: "paragraph", content }] }).trim();

function grid(table: TextViewTable): { head: Cells; rows: Cells[] } {
  return {
    head: table.head.map((cell) => plain(cell.content)),
    rows: (table.rows ?? []).map((row) => row.map((cell) => plain(cell.content))),
  };
}

const marks: Partial<Record<TextViewInline["type"], string>> = { strong: "**", emphasis: "*", strikethrough: "~~" };

/** A cell as Markdown. A chip gives what it was made from. */
const written = (content: TextViewInline[]): string =>
  content
    .map((part) => {
      if (part.type === "code") return `\`${part.code}\``;
      if (part.type === "link") return `[${written(part.content)}](${part.url})`;
      if (part.type === "image") return `![${part.alt ?? ""}](${part.src})`;
      if (part.type === "break") return "<br>";
      if (part.type === "math") return `$${part.tex}$`;
      if (part.type === "custom") return sourceOf(part);
      if (!("content" in part) || !part.content) return plain([part]);
      const mark = marks[part.type] ?? "";
      return mark + written(part.content) + mark;
    })
    .join("");

export function asMarkdown(table: TextViewTable): string {
  const line = (cells: Cells) => `| ${cells.map((cell) => cell.trim().replaceAll("|", "\\|").replaceAll("\n", " ")).join(" | ")} |`;
  const row = (cells: TextViewTable["head"]) => line(cells.map((cell) => written(cell.content)));
  const rule = table.head.map((_, at) => ({ left: ":---", center: ":---:", right: "---:", none: "---" })[table.align?.[at] ?? "none"]);
  return [row(table.head), line(rule), ...(table.rows ?? []).map(row)].join("\n");
}

const escaped = (text: string) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
const tags: Partial<Record<TextViewInline["type"], string>> = { strong: "strong", emphasis: "em", strikethrough: "s", superscript: "sup", subscript: "sub" };

const markup = (content: TextViewInline[]): string =>
  content
    .map((part) => {
      if (part.type === "code") return `<code>${escaped(part.code)}</code>`;
      if (part.type === "link") return `<a href="${escaped(part.url)}">${markup(part.content)}</a>`;
      if (part.type === "break") return "<br>";
      if (!("content" in part) || !part.content) return escaped(plain([part]));
      const tag = tags[part.type];
      return tag ? `<${tag}>${markup(part.content)}</${tag}>` : markup(part.content);
    })
    .join("");

/** For programs that paste tables, in the colors of a page. */
export function asHtml(table: TextViewTable): string {
  const cell = (tag: "th" | "td", content: TextViewInline[], at: number) => {
    const align = table.align?.[at] ?? "none";
    const look = `border:1px solid #d0d7de;padding:6px 12px;color:#1f2328${tag === "th" ? ";background:#f6f8fa;font-weight:600" : ""}${align === "none" ? "" : `;text-align:${align}`}`;
    return `<${tag} style="${look}">${markup(content)}</${tag}>`;
  };
  const row = (tag: "th" | "td", cells: TextViewTable["head"]) => `<tr>${cells.map((one, at) => cell(tag, one.content, at)).join("")}</tr>`;
  return `<table style="border-collapse:collapse"><thead>${row("th", table.head)}</thead><tbody>${(table.rows ?? []).map((cells) => row("td", cells)).join("")}</tbody></table>`;
}

export function asCsv(table: TextViewTable): string {
  const { head, rows } = grid(table);
  const cell = (text: string) => (/[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text);
  return [head, ...rows].map((row) => row.map(cell).join(",")).join("\r\n");
}

// Chinese, Japanese and Korean characters and emoji take two columns.
const wide = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|\p{Extended_Pictographic}/u;
const columns = (text: string) => [...text].reduce((sum, char) => sum + (wide.test(char) ? 2 : 1), 0);

/** The same for programs that take text with its form. */
export const asPre = (table: TextViewTable) => `<pre>${escaped(asText(table).slice(4, -4))}</pre>`;

/** Columns of equal width in a code fence. */
export function asText(table: TextViewTable): string {
  const { head, rows } = grid(table);
  const widths = head.map((title, at) => Math.max(columns(title), ...rows.map((row) => columns(row[at] ?? ""))));
  const line = (cells: Cells) => cells.map((text, at) => text + " ".repeat(Math.max(0, widths[at]! - columns(text)))).join("  ").trimEnd();
  return ["```", line(head), widths.map((width) => "-".repeat(width)).join("  "), ...rows.map(line), "```"].join("\n");
}
