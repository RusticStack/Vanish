// A table of a message, copied in the forms other programs read.
import { TextView, type TextViewInline, type TextViewTable } from "nsh/base";

type Cells = readonly string[];

const plain = (content: TextViewInline[]) => TextView.plainText({ blocks: [{ type: "paragraph", content }] }).trim();

function grid(table: TextViewTable): { head: Cells; rows: Cells[] } {
  return {
    head: table.head.map((cell) => plain(cell.content)),
    rows: (table.rows ?? []).map((row) => row.map((cell) => plain(cell.content))),
  };
}

export function asMarkdown(table: TextViewTable): string {
  const { head, rows } = grid(table);
  const line = (cells: Cells) => `| ${cells.map((cell) => cell.replaceAll("|", "\\|").replaceAll("\n", " ")).join(" | ")} |`;
  const rule = head.map((_, at) => ({ left: ":---", center: ":---:", right: "---:", none: "---" })[table.align?.[at] ?? "none"]);
  return [line(head), line(rule), ...rows.map(line)].join("\n");
}

export function asCsv(table: TextViewTable): string {
  const { head, rows } = grid(table);
  const cell = (text: string) => (/[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text);
  return [head, ...rows].map((row) => row.map(cell).join(",")).join("\r\n");
}

// Chinese, Japanese and Korean characters and emoji take two columns.
const wide = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|\p{Extended_Pictographic}/u;
const columns = (text: string) => [...text].reduce((sum, char) => sum + (wide.test(char) ? 2 : 1), 0);

/** Columns of equal width in a code fence. */
export function asText(table: TextViewTable): string {
  const { head, rows } = grid(table);
  const widths = head.map((title, at) => Math.max(columns(title), ...rows.map((row) => columns(row[at] ?? ""))));
  const line = (cells: Cells) => cells.map((text, at) => text + " ".repeat(Math.max(0, widths[at]! - columns(text)))).join("  ").trimEnd();
  return ["```", line(head), widths.map((width) => "-".repeat(width)).join("  "), ...rows.map(line), "```"].join("\n");
}
