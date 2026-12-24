// What `ChatLinks.marked` writes into a text for each chip.
import type { MarkdownExtension, TextViewCustomNode } from "nsh/base";

export const extensions: MarkdownExtension[] = [{ name: "chip", pattern: "\uE000([^\uE001]*)\uE001([^\uE001]*)\uE001([^\uE001]*)\uE001([^\uE002]*)\uE002" }];

const read = (part: string | undefined) => (part ?? "").replace(/[\uE100-\uE17F]/g, (hidden) => String.fromCharCode(hidden.charCodeAt(0) - 0xe100));

/** Its kind, its label, where it leads, and the Markdown it stands for. */
export const partsOf = (node: TextViewCustomNode) => ["1", "2", "3", "4"].map((part) => read(node.attributes?.[part])) as [string, string, string, string];

export const sourceOf = (node: TextViewCustomNode) => partsOf(node)[3] || (node.text ?? "");
