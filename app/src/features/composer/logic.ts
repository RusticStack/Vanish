// The composer's rules, without anything drawn.
import type { Answers, Delivery, Marker, ModelSelection, Model, ModelOption, Question, Turn } from "./data";

/** The most characters one message can have. */
const MAX_LENGTH = 120_000;
/** Pasted text from this length on becomes an attachment. */
export const LARGE_PASTE = 32_768;
/** A request that arrives this soon after a keystroke waits, so that typing never answers it. */
export const TYPING_PAUSE = 1_500;

export interface Trigger {
  marker: Marker;
  query: string;
  /** Where the marker is in its line. */
  start: number;
  /** Only the marker's word is typed so far. */
  atStart: boolean;
}

const AMOUNT = /^\d[\d.,]*(?:[kKmMbB]|-\d*|\/\w*)?$/;

/** The list that the word before the caret opens. `line` is the caret's line up to the caret. */
export function triggerAt(line: string, firstLine: boolean, wordStart?: number): Trigger | null {
  let start = wordStart ?? line.length;
  if (wordStart === undefined) {
    while (start > 0 && !/\s/.test(line[start - 1]!)) start -= 1;
  }
  let word = line.slice(start);
  if (word.startsWith("(") && word[1] === "@") {
    start += 1;
    word = word.slice(1);
  }
  if (!/^[@/$:]/.test(word)) return null;
  const query = word.slice(1);
  const atStart = firstLine && line.slice(0, start).trim() === "";
  switch (word[0]) {
    case "@":
      return query.includes(")") ? null : { marker: "@", query, start, atStart };
    case "/":
      return /[/\\]/.test(query) ? null : { marker: "/", query, start, atStart };
    case "$":
      return AMOUNT.test(query) ? null : { marker: "$", query, start, atStart };
    case ":":
      // One letter is a smiley more often than a skill.
      return /^[\p{L}\p{N}_-]{2,}$/u.test(query) ? { marker: ":", query, start, atStart } : null;
    default:
      return null;
  }
}

export function lineOf(text: string, line: number): string {
  let start = 0;
  for (let passed = 0; passed < line; passed++) {
    const at = text.indexOf("\n", start);
    if (at < 0) return "";
    start = at + 1;
  }
  const end = text.indexOf("\n", start);
  return end < 0 ? text.slice(start) : text.slice(start, end);
}

function splitsPair(text: string, at: number) {
  const high = text.charCodeAt(at - 1);
  const low = text.charCodeAt(at);
  return high >= 0xd800 && high <= 0xdbff && low >= 0xdc00 && low <= 0xdfff;
}

// NSH 0.11.1 reports the new value, including after a paste, undo or multi-caret edit.
// Compare equal blocks in the string engine. Typing at the end needs one prefix check.
export function changedRange(previous: string, value: string) {
  const shared = Math.min(previous.length, value.length);
  let start = previous.startsWith(value) || value.startsWith(previous) ? shared : 0;
  let tail = 0;
  const block = 1024;
  while (start + block <= shared && value.startsWith(previous.slice(start, start + block), start)) start += block;
  while (start < shared && previous.charCodeAt(start) === value.charCodeAt(start)) start++;
  while (start + tail + block <= shared && value.endsWith(previous.slice(previous.length - tail - block, previous.length - tail), value.length - tail)) tail += block;
  while (start + tail < shared && previous.charCodeAt(previous.length - tail - 1) === value.charCodeAt(value.length - tail - 1)) tail++;
  if (splitsPair(previous, start) || splitsPair(value, start)) start--;
  if (splitsPair(previous, previous.length - tail) || splitsPair(value, value.length - tail)) tail--;
  // Rust sees only syntax, with one placeholder for each lone unit. The original spelling stays in the editor.
  return { start, end: previous.length - tail, insert: value.slice(start, value.length - tail).replace(/[\ud800-\udfff]/gu, "\ufffd") };
}

const ITEM = /^(\s*)(?:([-*+])|(\d{1,9})([.)]))(\s+)(\[[ xX]\]\s+)?/;

/** Whether Tab indents a line rather than moving the focus. */
export const isListItem = (line: string) => ITEM.test(line);

/**
 * What a new line starts with after `line`: the next marker of its list. An empty item ends
 * the list: its marker goes, `clear` characters of it.
 */
export function continueList(line: string): { insert: string; clear: number } {
  const quote = /^(?:> ?)+/.exec(line)?.[0];
  if (quote) return line.trim() === quote.trim() ? { insert: "", clear: line.length } : { insert: `\n${quote}`, clear: 0 };
  const item = ITEM.exec(line);
  if (!item) return { insert: "\n", clear: 0 };
  const [marker, indent, bullet, number, dot, space, task] = item;
  if (line.trim() === marker.trim()) return { insert: "", clear: line.length };
  return { insert: `\n${indent}${bullet ?? `${Number(number) + 1}${dot}`}${space}${task ? "[ ] " : ""}`, clear: 0 };
}

/** A part of the text shown as what it means: the file of a link, a skill. */
export interface Chip {
  line: number;
  start: number;
  end: number;
  /** Shown in place of the text; null only colors it. */
  label: string | null;
}

export interface ChipSpan {
  line: number;
  start: number;
  end: number;
  offset: number;
  labelLength: number;
}

const CHIPS = /\[((?:[^\]\n\\]|\\.){1,200})\]\([^)\s]+\)|(?<![^\s(])(?:\$[A-Za-z][\w:-]*|model:[\w-]+\/[\w./-]*\w)/g;
/** The link a caret stands right behind. */
export const CHIP_BEFORE = /\[(?:[^\]\n\\]|\\.){1,200}\]\([^)\s]+\)$/;

const unescape = (label: string) => label.replace(/\\(.)/g, "$1").replaceAll("&#91;", "[").replaceAll("&#93;", "]");

const CITED = /^\[[^\]]*\]\(vanish-citation:[^)]*?[?&]text=([^&)]*)/;
/** What a link is called: a quoted answer by its first words. */
function labelOf(link: string, label: string) {
  const cited = CITED.exec(link)?.[1];
  if (!cited) return unescape(label);
  try {
    const words = decodeURIComponent(cited.replaceAll("+", " ")).replace(/\s+/g, " ").trim();
    return `“${words.length > 48 ? `${words.slice(0, 48).trimEnd()}…` : words}”`;
  } catch {
    return unescape(label);
  }
}

export function chipOf(text: string, { line, start, end, offset, labelLength }: ChipSpan): Chip {
  const label = labelLength ? labelOf(text.slice(offset, offset + end - start), text.slice(offset + 1, offset + 1 + labelLength)) : null;
  return { line, start, end, label };
}

/** Every chip of a short text. */
export function chipSpansOf(text: string): ChipSpan[] {
  const chips: ChipSpan[] = [];
  let line = 0;
  let lineStart = 0;
  CHIPS.lastIndex = 0;
  for (let match = CHIPS.exec(text); match && chips.length < 500; match = CHIPS.exec(text)) {
    for (let at = text.indexOf("\n", lineStart); at >= 0 && at < match.index; at = text.indexOf("\n", lineStart)) {
      line += 1;
      lineStart = at + 1;
    }
    const start = match.index - lineStart;
    chips.push({ line, start, end: start + match[0].length, offset: match.index, labelLength: match[1]?.length ?? 0 });
  }
  return chips;
}

/** A part of the text drawn as the Markdown it is. The text keeps its marks, only paler. */
export interface Styled {
  line: number;
  start: number;
  end: number;
  kind: "mark" | "strong" | "emphasis" | "strike" | "code" | "heading" | "quote" | "block";
}

const MAX_STYLED = 500;
const FENCE = /^\s{0,3}(`{3,}|~{3,})/;
/** What a pair of marks makes of the text between them. Code comes first: nothing counts inside it. */
const PAIRS: readonly [RegExp, number, Styled["kind"]][] = [
  [/`([^`]+)`/g, 1, "code"],
  [/\*\*(?=\S)(.+?)(?<=\S)\*\*|(?<!\w)__(?=\S)(.+?)(?<=\S)__(?!\w)/g, 2, "strong"],
  [/~~(?=\S)(.+?)(?<=\S)~~/g, 2, "strike"],
  [/(?<![*\w])\*(?=[^\s*])([^*]*[^\s*])\*(?![*\w])|(?<![_\w])_(?=[^\s_])([^_]*[^\s_])_(?![_\w])/g, 1, "emphasis"],
];

/** The Markdown of a text's lines from `from` to before `to`, up to so many parts: each one costs time with every key.
 *  It reads all of the text: not for every key of a long one. */
export function styledOf(text: string, from: number, to: number): Styled[] {
  const found: Styled[] = [];
  let fence: string | null = null;
  const lines = text.split("\n");
  for (let line = 0; line < Math.min(to, lines.length) && found.length < MAX_STYLED; line++) {
    const whole = lines[line]!;
    // Above them only what opens a block counts.
    const add = (start: number, end: number, kind: Styled["kind"]) => {
      if (end > start && line >= from) found.push({ line, start, end, kind });
    };
    const mark = FENCE.exec(whole)?.[1];
    if (fence !== null) {
      const closes = mark !== undefined && mark.startsWith(fence) && whole.trim() === mark;
      add(0, whole.length, closes ? "mark" : "block");
      if (closes) fence = null;
      continue;
    }
    if (mark) {
      fence = mark;
      add(0, whole.length, "mark");
      continue;
    }
    if (line < from) continue;
    const heading = /^#{1,6} (?=\S)/.exec(whole)?.[0].length;
    if (heading) {
      if (found.length + 2 > MAX_STYLED) break;
      add(0, heading, "mark");
      add(heading, whole.length, "heading");
    } else {
      const quote = /^(?:> ?)+/.exec(whole)?.[0].length;
      if (quote && quote < whole.length && found.length + 2 > MAX_STYLED) break;
      if (quote) add(quote, whole.length, "quote");
      add(0, quote ?? ITEM.exec(whole)?.[0].length ?? 0, "mark");
    }
    let rest = whole;
    const masked: string[] = [];
    let copied = 0;
    for (const [pair, size, kind] of PAIRS) {
      if (!/[`*_~]/.test(rest)) break;
      for (const { 0: all, index } of rest.matchAll(pair)) {
        if (found.length + 3 > MAX_STYLED) return found;
        const end = index + all.length;
        add(index, index + size, "mark");
        add(index + size, end - size, kind);
        add(end - size, end, "mark");
        if (kind === "code") {
          masked.push(whole.slice(copied, index), " ".repeat(all.length));
          copied = end;
        }
      }
      if (kind === "code" && copied) {
        masked.push(whole.slice(copied));
        rest = masked.join("");
      }
    }
  }
  return found;
}

/** How a message goes out while a turn runs. */
export function deliveryFor(turn: Turn, followUp: "steer" | "queue", alternate: boolean): Delivery {
  if (turn.phase === "idle") return "auto";
  if (!turn.canSteer) return "queue";
  if (!alternate) return followUp;
  return followUp === "steer" ? "queue" : "steer";
}

/** How much the controls under the text give way: with all their words, only the model with words, the model without
 *  its options, most of them in one menu, the usage meter there too. */
type FooterStep = 0 | 1 | 2 | 3 | 4;
const STEPS = [450, 350, 295, 245];
// Its buttons are bigger and never have words.
const PHONE_STEPS = [Number.POSITIVE_INFINITY, 380, 355, 310];

/** `width`: of the composer, without what stands there only for now. */
export const footerStep = (width: number, onPhone: boolean) => (onPhone ? PHONE_STEPS : STEPS).filter((least) => width < least).length as FooterStep;

/** What is left for the model's button at a step. `more`: the buttons that stand there only for now. */
export function modelRoom(width: number, step: FooterStep, more: number, onPhone: boolean): number {
  if (width === 0) return Number.POSITIVE_INFINITY;
  const button = onPhone ? 44 : 32;
  const others = [3, 3, 3, 2, 1][step]!;
  // The edges, the button that sends and the one that attaches.
  return width - 16 - button * (2 + others) - more - (step === 0 && !onPhone ? 90 : 0);
}

export function tooLong(length: number): string | null {
  const over = length - MAX_LENGTH;
  if (over <= 0) return null;
  return `Prompt is ${over.toLocaleString("en-US")} ${over === 1 ? "character" : "characters"} over the 120,000-character limit. Shorten or split it before sending.`;
}

/** What one question has so far. */
export interface AnswerDraft {
  selected: readonly string[];
  text: string;
  /** Files are attached to it. */
  files: boolean;
}

export const EMPTY_ANSWER: AnswerDraft = { selected: [], text: "", files: false };

/** How many choices a question wants, where one is not enough. */
export const leastChoices = ({ multiSelect, minSelections, required }: Question) =>
  multiSelect && minSelections !== null && minSelections > 1 ? `Choose at least ${minSelections}${required === false ? ", or none" : ""}` : null;

/** The answer of a question; undefined leaves it out, null means it is not complete. */
export function resolveAnswer(question: Question, draft: AnswerDraft): string | readonly string[] | null | undefined {
  const mustSelect = question.multiSelect && question.required === true && question.minSelections !== null;
  const typed = draft.text.trim();
  if (typed && !mustSelect) return typed;
  // The server says in its place where the files are.
  if (draft.files && !mustSelect && draft.selected.length === 0) return undefined;
  if (question.multiSelect) {
    if (draft.selected.length === 0) return question.required === false ? undefined : null;
    return draft.selected.length >= (question.minSelections ?? 1) ? draft.selected : null;
  }
  return draft.selected[0] ?? (question.required === false ? undefined : null);
}

/** Every answer, or null while one is missing. */
export function resolveAnswers(questions: readonly Question[], drafts: (id: string) => AnswerDraft): Answers | null {
  const answers: Answers = {};
  for (const question of questions) {
    const answer = resolveAnswer(question, drafts(question.id));
    if (answer === null) return null;
    if (answer !== undefined) answers[question.id] = answer;
  }
  return answers;
}

export const optionValue = (option: ModelOption, selection: ModelSelection): string | null =>
  selection.options.find((chosen) => chosen.id === option.id)?.value ?? option.defaultValue;

export function withOption(selection: ModelSelection, id: string, value: string): ModelSelection {
  return { ...selection, options: [...selection.options.filter((option) => option.id !== id), { id, value }] };
}

/** The same choice on another model: options that it has too keep their value. */
export function onModel(selection: ModelSelection | null, instanceId: string, model: Model): ModelSelection {
  const kept = (selection?.options ?? []).filter(({ id, value }) => {
    const option = model.options.find((candidate) => candidate.id === id);
    return option && (option.type === "boolean" || option.choices.some((choice) => choice.id === value));
  });
  return { instanceId, model: model.slug, options: kept };
}

export const reasoningOption = (model: Model | undefined) => model?.options.find((option) => option.role === "reasoning");

const UNITS = ["B", "KB", "MB", "GB"];

export function sizeText(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 10 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${UNITS[unit]}`;
}

export const tokenText = (tokens: number) =>
  tokens >= 1_000_000 ? `${+(tokens / 1_000_000).toFixed(1)}M` : tokens >= 1_000 ? `${Math.round(tokens / 1_000)}k` : String(tokens);

/** "in 2 h 10 min", "in 3 days". */
export function untilText(at: number, now: number): string {
  const minutes = Math.max(0, Math.round((at - now) / 60_000));
  if (minutes < 1) return "in less than a minute";
  if (minutes < 60) return `in ${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return minutes % 60 ? `in ${hours} h ${minutes % 60} min` : `in ${hours} h`;
  return `in ${Math.round(hours / 24)} days`;
}
