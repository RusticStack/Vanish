// A table of a message as a picture, drawn as the chat shows it.
import { OffscreenCanvas, untracked, type CanvasRenderingContext2D } from "nsh";
import { TextView, type TextViewInline, type TextViewTable } from "nsh/base";
import theme from "../../../theme.json";
import { paletteColors, setting } from "../../shell/api";
import { partsOf } from "./chip-text";

const MARGIN = 16;
const WIDEST = 420;
const SIZE = 14;
const LINE = 23;
const PAD = { x: 12, y: 8 };

interface Look {
  bold?: boolean;
  slanted?: boolean;
  struck?: boolean;
  code?: boolean;
  color?: string;
}
interface Piece extends Look {
  text: string;
}
interface Placed extends Piece {
  x: number;
  width: number;
}
type Line = { pieces: Placed[]; width: number };

/** The words of a cell with their look; a line break is a piece of its own. */
function piecesOf(content: TextViewInline[], look: Look): Piece[] {
  return content.flatMap((part): Piece[] => {
    if (part.type === "text") return [{ ...look, text: part.text }];
    if (part.type === "code") return [{ ...look, text: part.code, code: true }];
    if (part.type === "break") return [{ text: "\n" }];
    if (part.type === "custom") return [{ ...look, text: partsOf(part)[1] || (part.text ?? ""), color: paletteColors()["info-foreground"] }];
    if (part.type === "link") return piecesOf(part.content, { ...look, color: paletteColors()["info-foreground"] });
    if (!("content" in part) || !part.content) return [{ ...look, text: TextView.plainText({ blocks: [{ type: "paragraph", content: [part] }] }) }];
    return piecesOf(part.content, { ...look, bold: look.bold || part.type === "strong", slanted: look.slanted || part.type === "emphasis", struck: look.struck || part.type === "strikethrough" });
  });
}

function fontOf(piece: Piece) {
  const family = piece.code ? setting("fontFamilyCode") || theme.cssVars.theme["font-mono"] : setting("fontFamilySans") || theme.cssVars.theme["font-sans"];
  return `${piece.slanted ? "italic " : ""}${piece.bold ? 600 : 400} ${piece.code ? 12 : SIZE}px ${family}`;
}

/** Breaks a cell into lines no wider than a column may be. */
function linesOf(cx: CanvasRenderingContext2D, pieces: Piece[]): Line[] {
  const lines: Line[] = [{ pieces: [], width: 0 }];
  for (const piece of pieces) {
    if (piece.text === "\n") {
      lines.push({ pieces: [], width: 0 });
      continue;
    }
    cx.font = fontOf(piece);
    // A space at the end of a text is not measured.
    const end = cx.measureText("|").width;
    const measure = (text: string) => cx.measureText(`${text}|`).width - end + (piece.code ? 10 : 0);
    let placed: Placed | null = null;
    // Code keeps its box in one piece.
    for (const word of piece.code ? [piece.text] : piece.text.split(/(?<=\s)/)) {
      let line = lines.at(-1)!;
      const x: number = placed?.x ?? line.width;
      const text: string = (placed?.text ?? "") + word;
      const width = measure(text);
      if (x + width > WIDEST && line.width > 0) {
        lines.push((line = { pieces: [], width: 0 }));
        placed = null;
      }
      // The words of a line are drawn as one text, as the letters of it stand.
      if (placed) Object.assign(placed, { text, width });
      else line.pieces.push((placed = { ...piece, text: word, x: line.width, width: measure(word) }));
      line.width = placed.x + placed.width;
    }
  }
  return lines;
}

/** The address of a PNG. */
export async function asPicture(table: TextViewTable): Promise<string> {
  const colors = untracked(paletteColors);
  const measure = new OffscreenCanvas(1, 1).getContext("2d");
  // A table written as HTML may have no head.
  const shown = [table.head, ...(table.rows ?? [])].filter((row) => row.length > 0);
  const rows = shown.map((row) => row.map((cell) => linesOf(measure, piecesOf(cell.content, { bold: row === table.head }))));
  const columns = Math.max(...rows.map((row) => row.length));
  const widths = Array.from({ length: columns }, (_, at) => Math.ceil(Math.max(...rows.flatMap((row) => (row[at] ?? []).map((line) => line.width)))) + 2 * PAD.x);
  const heights = rows.map((row) => Math.max(1, ...row.map((lines) => lines.length)) * LINE + 2 * PAD.y);
  const sum = (all: readonly number[]) => all.reduce((total, one) => total + one, 0);
  const width = sum(widths) + 2 * MARGIN;
  const height = sum(heights) + 2 * MARGIN;
  const canvas = new OffscreenCanvas(width, height);
  const cx = canvas.getContext("2d");
  cx.fillStyle = colors.background;
  cx.fillRect(0, 0, width, height);
  cx.textBaseline = "middle";
  let top = MARGIN;
  rows.forEach((row, at) => {
    let left = MARGIN;
    row.forEach((lines, column) => {
      const align = table.align?.[column] ?? "none";
      lines.forEach((line, index) => {
        const free = widths[column]! - 2 * PAD.x - line.width;
        const start = left + PAD.x + (align === "right" ? free : align === "center" ? free / 2 : 0);
        const middle = top + PAD.y + LINE * (index + 0.5);
        for (const piece of line.pieces) {
          const x = start + piece.x;
          if (piece.code) {
            cx.fillStyle = "rgba(245, 245, 245, 0.1)";
            cx.beginPath();
            cx.roundRect(x, middle - 9, piece.width, 18, 4);
            cx.fill();
          }
          cx.font = fontOf(piece);
          cx.fillStyle = piece.color ?? colors.foreground;
          // Windows draws Inter wider than it measures it.
          cx.fillText(piece.text, x + (piece.code ? 5 : 0), middle, piece.width - (piece.code ? 10 : 0));
          if (piece.struck) cx.fillRect(x, middle, piece.width, 1);
        }
      });
      left += widths[column]!;
    });
    top += heights[at]!;
    cx.fillStyle = colors.border;
    cx.fillRect(MARGIN, top - 1, width - 2 * MARGIN, 1);
  });
  // As sharp as the screen allows, within what the platform encodes.
  const scale = Math.min(2, 16_000 / width, 16_000 / height, Math.sqrt(60_000_000 / (width * height)));
  const bytes = new Uint8Array(await (await canvas.convertToBlob({ type: "image/png", scale })).arrayBuffer());
  let binary = "";
  for (let at = 0; at < bytes.length; at += 8192) binary += String.fromCharCode(...bytes.subarray(at, at + 8192));
  return `data:image/png;base64,${btoa(binary)}`;
}
