// The text field. It is NSH's editor without a code editor's parts: only the rows in view are
// made, so a key costs the same in a short text and in one of 100,000 characters.
import { cleanup, computed, effect, keymap, signal, untracked, View, type PasteEvent } from "nsh";
import { Editor, type EditorDecoration, type EditorPosition, type EditorRef } from "nsh/base";
import { editableFocus, trackEditable } from "../../ui";
import { draft, setDraft } from "../../shell/api";
import type { ChatScroll } from "../../shell/chat-scroll";
import type { Suggestion } from "./data";
import { CHIP_BEFORE, chipsOf, continueList, isListItem, lineOf, triggerAt, type Trigger } from "./logic";

const FONT_SIZE = 14;
const LINE = 22;
/** Chips are found again this long after the last key: that reads the whole text. */
const CHIPS_AFTER = 300;

export interface FieldHandle {
  focus(): void;
  insert(text: string): void;
  /** Takes what is in the clipboard, as its key does. */
  paste(): void;
  /** The same, with a space on each side. */
  insertWord(text: string): void;
  /** Puts a suggestion in the place of the word that asked for it. */
  accept(suggestion: Suggestion, trigger: OpenTrigger): void;
  /** Puts the caret behind the text. */
  toEnd(): void;
}

/** A trigger with its line. */
export type OpenTrigger = Trigger & { line: number };

export interface FieldProps {
  /** Where the text is kept. */
  textKey: string;
  placeholder: string;
  accessibilityLabel: string;
  readOnly?: boolean;
  /** Plain Enter makes a new line. */
  requiresModifier: boolean;
  /** Suggestions are off: the answer to a question that starts with a text. */
  literal?: boolean;
  /** The list of suggestions is on screen and takes the arrow keys. */
  menuOpen: boolean;
  onMenuKey: (key: "up" | "down" | "accept" | "close") => void;
  onTrigger: (trigger: OpenTrigger | null) => void;
  onTyped: (text: string) => void;
  onEnter: () => void;
  /** Tab leaves the field: 1 forward, -1 back. */
  onLeave: (step: 1 | -1) => void;
  /** True when it took what was pasted. */
  onPaste: (paste: PasteEvent, plain: boolean) => boolean;
  /** The message the user sent `steps` ago. */
  recall: (steps: number) => Promise<string | null>;
  /** False when there is no chat to scroll. */
  onScrollChat: (to: ChatScroll) => boolean;
  onFocus: () => void;
  onBlur: () => void;
  ref: (field: FieldHandle | null) => void;
}

const nothing = () => {};
const before = (a: EditorPosition, b: EditorPosition) => a.line < b.line || (a.line === b.line && a.column <= b.column);
const samePlace = (a: EditorPosition, b: EditorPosition) => a.line === b.line && a.column === b.column;

export function Field(props: FieldProps) {
  const key = props.textKey;
  const editable = trackEditable();
  const focused = signal(false);
  const selecting = signal(false);
  const empty = computed(() => draft(key) === "");
  const chips = signal<EditorDecoration[]>([]);
  const chipBefore = signal(0);
  const recalled = signal<{ steps: number; text: string } | null>(null);
  let editor: EditorRef | undefined;
  let text = untracked(() => draft(key));
  let caret: EditorPosition = { line: 0, column: 0 };
  let anchor = caret;
  let edited = false;
  let opened: OpenTrigger | null = null;
  let dismissed: { line: number; start: number } | null = null;
  let plainPaste = false;
  let timer: number | null = null;

  const readChips = () => {
    timer = null;
    chips.set(
      chipsOf(text).map((chip) => ({
        range: { start: { line: chip.line, column: chip.start }, end: { line: chip.line, column: chip.end } },
        label: chip.label,
        class: chip.label === null ? "text-info-foreground" : null,
        labelClass: chip.label === null ? null : "rounded-sm bg-info/16 px-1 text-info-foreground",
      })),
    );
  };
  const chipsSoon = () => {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(readChips, CHIPS_AFTER);
  };
  readChips();
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
    props.ref(null);
  });

  // Text set from outside: a restored draft, a taken back message, an emptied field.
  effect(() => {
    const value = draft(key);
    if (value === text) return;
    text = value;
    edited = false;
    editor?.setValue(value);
    editor?.run("moveDocumentEnd");
    // A quote of an answer, a message taken back: it is there to be gone on with.
    if (value && !untracked(editableFocus)) editor?.focus();
    readChips();
  });

  const look = (selected: boolean) => {
    const line = selected ? "" : lineOf(text, caret.line).slice(0, caret.column);
    chipBefore.set(line.endsWith(")") ? (CHIP_BEFORE.exec(line)?.[0].length ?? 0) : 0);
    const found = selected || props.literal ? null : triggerAt(line, caret.line === 0);
    const at = found && { ...found, line: caret.line };
    if (!at || at.line !== dismissed?.line || at.start !== dismissed.start) dismissed = null;
    // Typing opens the list; moving the caret only closes it.
    const next = at && !dismissed && (edited || (opened?.line === at.line && opened.start === at.start)) ? at : null;
    edited = false;
    if (next === null && opened === null) return;
    opened = next;
    props.onTrigger(next);
  };

  const newLine = () => {
    const line = lineOf(text, caret.line).slice(0, caret.column);
    const { insert, clear } = continueList(line);
    if (clear > 0) editor!.edit([{ range: { start: { line: caret.line, column: 0 }, end: caret }, text: "" }]);
    else editor!.insert(insert);
  };

  /** Puts a Markdown mark around the selection, or takes it away. */
  const mark = (sign: string) => {
    const [from, to] = before(anchor, caret) ? [anchor, caret] : [caret, anchor];
    const outer = { from: { line: from.line, column: from.column - sign.length }, to: { line: to.line, column: to.column + sign.length } };
    const marked =
      outer.from.column >= 0 &&
      lineOf(text, from.line).slice(outer.from.column, from.column) === sign &&
      lineOf(text, to.line).slice(to.column, outer.to.column) === sign;
    if (marked) {
      editor!.edit([
        { range: { start: outer.from, end: from }, text: "" },
        { range: { start: to, end: outer.to }, text: "" },
      ]);
      return;
    }
    const shift = (at: EditorPosition) => ({ line: at.line, column: at.column + (at.line === from.line ? sign.length : 0) });
    const selection = { anchor: shift(from), head: shift(to) };
    editor!.edit([
      { range: { start: from, end: from }, text: sign },
      { range: { start: to, end: to }, text: sign },
    ]);
    editor!.setSelections([selection]);
  };

  const recall = async (step: 1 | -1) => {
    const steps = (untracked(recalled)?.steps ?? -1) + step;
    if (steps < 0) {
      recalled.set(null);
      setDraft(key, "");
      return;
    }
    const found = await props.recall(steps);
    if (found === null) return;
    recalled.set({ steps, text: found });
    setDraft(key, found);
  };
  const recalling = computed(() => empty() || recalled()?.text === draft(key));

  /** The page keys move the text while it goes on in that direction, and then the chat. */
  const page = async (step: -1 | 1) => {
    const { start, end } = await editor!.visibleRange();
    const all = step < 0 ? start.line === 0 && start.column === 0 : (await editor!.positionToOffset(end)) >= text.length;
    if (!all || !props.onScrollChat(step < 0 ? "pageUp" : "pageDown")) editor!.run(step < 0 ? "movePageUp" : "movePageDown");
  };

  effect(() => {
    if (!focused()) return;
    const bind = (keys: Record<string, () => void>, repeat = false) => cleanup(keymap.bind(keys, { when: "always", overFocused: true, repeat }));
    // Keys of a code editor that would surprise in a message.
    bind({ "mod+/": nothing, "shift+alt+a": nothing, "shift+alt+i": nothing, "mod+.": nothing, f12: nothing });
    const mustModify = props.requiresModifier;
    bind({ enter: () => (mustModify ? newLine() : props.onEnter()), "shift+enter": newLine });
    bind({
      "mod+shift+v": () => {
        plainPaste = true;
        editor!.run("paste");
      },
      "mod+i": () => mark("*"),
      "mod+e": () => mark("`"),
    });
    // Without a selection it is the sidebar's.
    if (selecting()) bind({ "mod+b": () => mark("**") });
    bind({
      tab: () => (isListItem(lineOf(text, caret.line)) ? editor!.run("indent") : props.onLeave(1)),
      "shift+tab": () => (isListItem(lineOf(text, caret.line)) ? editor!.run("outdent") : props.onLeave(-1)),
    });
    bind({ pageup: () => void page(-1), pagedown: () => void page(1) }, true);
    if (empty()) bind({ home: () => void props.onScrollChat("start"), end: () => void props.onScrollChat("end") });
    if (chipBefore() > 0) {
      const length = chipBefore();
      bind({ backspace: () => editor!.edit([{ range: { start: { line: caret.line, column: caret.column - length }, end: caret }, text: "" }]) });
    }
    if (recalling() && !props.menuOpen) bind({ up: () => void recall(1), down: () => void recall(-1) });
    if (props.menuOpen) {
      bind({ up: () => props.onMenuKey("up"), down: () => props.onMenuKey("down") }, true);
      bind({
        enter: () => props.onMenuKey("accept"),
        tab: () => props.onMenuKey("accept"),
        escape: () => {
          dismissed = opened && { line: opened.line, start: opened.start };
          opened = null;
          props.onMenuKey("close");
        },
      });
    }
  });

  props.ref({
    focus: () => editor?.focus(),
    insert: (value) => editor?.insert(value),
    paste: () => editor?.run("paste"),
    insertWord: (value) => {
      const apart = /\S$/.test(lineOf(text, caret.line).slice(0, caret.column)) ? " " : "";
      editor?.insert(`${apart}${value} `);
      queueMicrotask(readChips);
    },
    toEnd: () => editor?.run("moveDocumentEnd"),
    accept: (suggestion, trigger) => {
      const end = { line: trigger.line, column: trigger.start + 1 + trigger.query.length };
      opened = null;
      editor!.edit([{ range: { start: { line: trigger.line, column: trigger.start }, end }, text: suggestion.insert && `${suggestion.insert} ` }]);
      queueMicrotask(readChips);
    },
  });

  return (
    <View class="px-4 pt-3.5">
      <Editor
        ref={(made: EditorRef) => {
          editor = made;
          if (text) queueMicrotask(() => made.run("moveDocumentEnd"));
        }}
        defaultValue={text}
        readOnly={props.readOnly}
        language="markdown"
        highlighting={false}
        softWrap
        lineNumbers={false}
        folding={false}
        autoClose={false}
        autoIndent={false}
        activeLine={false}
        indentGuides={false}
        scrollBeyondLastLine={false}
        minRows={2}
        maxRows={9}
        fontFamily="Inter"
        fontSize={FONT_SIZE}
        lineHeight={LINE}
        placeholder={props.placeholder}
        accessibilityLabel={props.accessibilityLabel}
        decorations={chips()}
        classes={{ placeholder: "text-muted-foreground" }}
        pasteBehavior="report"
        testID="message"
        onFocus={() => {
          editable.onFocus();
          focused.set(true);
          props.onFocus();
        }}
        onBlur={() => {
          editable.onBlur();
          focused.set(false);
          props.onBlur();
        }}
        onPaste={(paste) => {
          const plain = plainPaste;
          plainPaste = false;
          if (props.onPaste(paste, plain)) return;
          if (paste.text) editor!.insert(paste.text.replaceAll("\r\n", "\n"));
        }}
        onChange={({ value }) => {
          if (value === text) return;
          text = value;
          edited = true;
          setDraft(key, value);
          chipsSoon();
          props.onTyped(value);
        }}
        onSelectionChange={({ selections }) => {
          const last = selections.at(-1)!;
          anchor = last.anchor;
          caret = last.head;
          const some = selections.length > 1 || !samePlace(anchor, caret);
          selecting.set(some);
          look(some);
        }}
      />
    </View>
  );
}
