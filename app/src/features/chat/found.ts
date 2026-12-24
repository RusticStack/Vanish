// What find looks for, in one text.
import type { TextViewDocument, TextViewInline, TextViewRange } from "nsh/base";

/** Where a plain text has the words. Any space is like any other, and so are quotes. */
export function matches(text: string, query: string): TextViewRange[] {
  const words = query.trim().split(/\s+/).map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replaceAll("'", "['‘’]").replaceAll('"', '["“”]'));
  return Array.from(text.matchAll(new RegExp(words.join("\\s+"), "giu")), (match) => ({ start: match.index, end: match.index + match[0].length }));
}

/** A text whose inline code can show matches, which NSH leaves unmarked: it becomes text of the part `textStyle`. Null without inline code. */
export function withOpenCode(document: TextViewDocument): TextViewDocument | null {
  let some = false;
  const open = (node: unknown): unknown => {
    if (Array.isArray(node)) return node.map(open);
    if (typeof node !== "object" || node === null) return node;
    const { type, code } = node as { type?: string; code?: string };
    if (type !== "code") return Object.fromEntries(Object.entries(node).map(([key, part]) => [key, open(part)]));
    some = true;
    return { type: "textStyle", content: [{ type: "text", text: code }] };
  };
  const opened = open(document) as TextViewDocument;
  return some ? opened : null;
}

/** Code with its matches marked, the one that begins at `current` more than the others. */
export function markedCode(code: string, query: string, current: number | null): TextViewInline[] {
  const parts: TextViewInline[] = [];
  let from = 0;
  for (const { start, end } of matches(code, query)) {
    if (start > from) parts.push({ type: "text", text: code.slice(from, start) });
    const word: TextViewInline[] = [{ type: "text", text: code.slice(start, end) }];
    parts.push(start === current ? { type: "highlight", content: word, color: "#f59e0b99" } : { type: "highlight", content: word });
    from = end;
  }
  if (from < code.length) parts.push({ type: "text", text: code.slice(from) });
  return parts;
}
