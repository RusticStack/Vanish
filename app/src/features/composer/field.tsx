// The text field. It is NSH's editor without a code editor's parts: only the rows in view are
// made, so a key costs the same in a short text and in one of 100,000 characters.
import { cleanup, computed, effect, keymap, signal, untracked, View, type PasteEvent } from "nsh";
import { Editor, type EditorDecoration, type EditorPosition, type EditorRef } from "nsh/base";
import { ComposerText } from "vanish-native";
import { Button, editableFocus, trackEditable } from "../../ui";
import { codeFont, draft, promptFont, setDraft, setting, used } from "../../shell/api";
import type { ChatScroll } from "../../shell/chat-scroll";
import type { Suggestion } from "./data";
import { CHIP_BEFORE, changedRange, chipOf, chipSpansOf, continueList, isListItem, lineOf, styledOf, triggerAt, type ChipSpan, type Styled, type Trigger } from "./logic";

/** The height of a line, by the size of its text. */
const LINE = 22 / 14;
/** The editor carries decorations through edits. Refresh them after a burst of typing. */
const READ_AFTER = 300;
/** A shorter text is read in place with every key. */
const SHORT = 2_000;
const MONO = "Consolas";

const styles: Record<Styled["kind"], () => Partial<EditorDecoration>> = {
  mark: () => ({ class: "text-muted-foreground/50" }),
  strong: () => ({ fontWeight: 650 }),
  emphasis: () => ({ class: "italic" }),
  strike: () => ({ class: "text-muted-foreground line-through" }),
  code: () => ({ class: "bg-muted", fontFamily: codeFont().fontFamily ?? MONO }),
  heading: () => ({ fontWeight: 650, fontSize: promptFont().fontSize * 1.2 }),
  quote: () => ({ class: "text-muted-foreground" }),
  block: () => ({ lineClass: "bg-muted/50", fontFamily: codeFont().fontFamily ?? MONO }),
};

export interface FieldHandle {
  focus(): void;
  insert(text: string): void;
  /** Takes what is in the clipboard, as its key does. */
  paste(): void;
  /** As `insert`, with a space on each side. */
  insertWord(text: string): void;
  /** Puts a suggestion in the place of the word that asked for it. */
  accept(suggestion: Suggestion, trigger: OpenTrigger): void;
  /** Puts the caret behind the text. */
  toEnd(): void;
}

export type OpenTrigger = Trigger & { line: number };

interface FieldProps {
  /** Where the text is kept. */
  textKey: string;
  placeholder: string;
  accessibilityLabel: string;
  readOnly?: boolean;
  /** Enter makes a new line, and Ctrl+Enter sends. */
  requiresModifier: boolean;
  /** Suggestions are off: the answer to a question that starts with a text. */
  literal?: boolean;
  /** Markdown is drawn as it is typed, and its lists go on by themselves. */
  rich: boolean;
  /** What the user may want to write, shown while the field is empty. */
  offered?: string | null;
  onDismissOffered: () => void;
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
  ref: (field: FieldHandle) => () => void;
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
  const drawn = signal<EditorDecoration[]>([]);
  const chipBefore = signal(0);
  const recalled = signal<{ steps: number; text: string } | null>(null);
  let editor: EditorRef | undefined;
  let text = "";
  let caret: EditorPosition = { line: 0, column: 0 };
  let anchor = caret;
  let edited = false;
  let opened: OpenTrigger | null = null;
  let dismissed: { line: number; start: number } | null = null;
  let plainPaste = false;
  let timer: number | null = null;
  let index: ComposerText | undefined;
  let revision = 0;
  let request = 0;
  let closed = false;
  let placed = false;
  let wantsFocus = false;
  const focus = () => {
    if (closed) return;
    // Windows ignores focus on a newly mounted editor until it has a size.
    wantsFocus = !placed || !editor;
    if (!wantsFocus) editor?.focus();
  };

  const replace = (value: string) => {
    request++;
    if (value.length > SHORT) {
      const { start, end, insert } = changedRange(index ? text : "", value);
      index ??= new ComposerText();
      if (!index.edit(++revision, start, end, insert)) {
        index.dispose();
        index = new ComposerText();
        revision = 1;
        index.edit(revision, 0, 0, changedRange("", value).insert);
      }
    } else if (index) {
      index.dispose();
      index = undefined;
      revision = 0;
    }
    text = value;
  };
  const atLine = (line: number) => {
    if (!index) return lineOf(text, line);
    const start = index.lineStart(line);
    const end = text.indexOf("\n", start);
    return text.slice(start, end < 0 ? undefined : end);
  };

  const draw = (stylesInView: Styled[], labels: ChipSpan[]) => {
    const range = (part: { line: number; start: number; end: number }) => ({ start: { line: part.line, column: part.start }, end: { line: part.line, column: part.end } });
    const markdown = stylesInView.map((part): EditorDecoration => ({ range: range(part), ...untracked(styles[part.kind]) }));
    const chips = labels.map((part): EditorDecoration => {
      const chip = chipOf(text, part);
      return {
        range: range(chip),
        label: chip.label,
        class: chip.label === null ? "text-info-foreground" : null,
        labelClass: chip.label === null ? null : "rounded-sm bg-info/16 px-1 text-info-foreground",
      };
    });
    if (markdown.length + chips.length + untracked(drawn).length > 0) drawn.set([...markdown, ...chips]);
  };
  const readLong = async (field: EditorRef, draft: ComposerText, rich: boolean, current: number) => {
    const { start, end } = await field.visibleRange();
    if (current !== request) return;
    const spans = await draft.read(revision, start.line, end.line, rich);
    if (current === request && spans?.revision === revision) draw(spans.markdown, spans.chips);
  };
  const read = (rich = untracked(() => props.rich)) => {
    if (closed) return;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    if (!index) draw(rich ? styledOf(text, 0, Number.POSITIVE_INFINITY) : [], chipSpansOf(text));
    else if (editor) void readLong(editor, index, rich, ++request).catch(nothing);
  };
  const readSoon = () => {
    if (timer !== null) clearTimeout(timer);
    if (!index) read();
    else timer = setTimeout(read, READ_AFTER);
  };
  replace(untracked(() => draft(key)));
  effect(() => read(props.rich));
  cleanup(() => {
    closed = true;
    request++;
    if (timer !== null) clearTimeout(timer);
    index?.dispose();
  });

  // Text set from outside: a restored draft, a taken back message, an emptied field.
  effect(() => {
    const value = draft(key);
    if (value === text) return;
    replace(value);
    edited = false;
    editor?.setValue(value);
    editor?.run("moveDocumentEnd");
    // A quote of an answer, a message taken back: it is there to be gone on with.
    if (value && !untracked(editableFocus)) focus();
    read();
  });

  const look = (selected: boolean) => {
    const line = selected ? "" : atLine(caret.line).slice(0, caret.column);
    chipBefore.set(line.endsWith(")") ? (CHIP_BEFORE.exec(line)?.[0].length ?? 0) : 0);
    const found = selected || props.literal ? null : triggerAt(line, caret.line === 0, index?.wordStart(caret.line, caret.column));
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
    const line = atLine(caret.line).slice(0, caret.column);
    const { insert, clear } = untracked(() => props.rich) ? continueList(line) : { insert: "\n", clear: 0 };
    if (clear > 0) editor!.edit([{ range: { start: { line: caret.line, column: 0 }, end: caret }, text: "" }]);
    else editor!.insert(insert);
  };

  /** Puts a Markdown mark around the selection, or takes it away. */
  const mark = (sign: string) => {
    const [from, to] = before(anchor, caret) ? [anchor, caret] : [caret, anchor];
    const outer = { from: { line: from.line, column: from.column - sign.length }, to: { line: to.line, column: to.column + sign.length } };
    const marked =
      outer.from.column >= 0 &&
      atLine(from.line).slice(outer.from.column, from.column) === sign &&
      atLine(to.line).slice(to.column, outer.to.column) === sign;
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
  const offered = computed(() => (empty() && !props.readOnly ? (props.offered ?? null) : null));
  const take = () => {
    const value = untracked(offered);
    if (value) editor!.insert(value);
  };
  const recalling = computed(() => empty() || recalled()?.text === draft(key));

  /** The page keys move the text while it goes on in that direction, and then the chat. */
  const page = async (step: -1 | 1) => {
    const { start, end } = await editor!.visibleRange();
    const all = step < 0 ? start.line === 0 && start.column === 0 : (await editor!.positionToOffset(end)) >= text.length;
    if (!all || !props.onScrollChat(step < 0 ? "pageUp" : "pageDown")) editor!.run(step < 0 ? "movePageUp" : "movePageDown");
  };

  const bindWhenFocused = (keys: Record<string, () => void>, repeat = false) => cleanup(keymap.bind(keys, { when: "always", overFocused: true, repeat }));
  effect(() => {
    if (!focused()) return;
    const mustModify = props.requiresModifier && !props.readOnly;
    const { rich } = props;
    const inList = () => rich && isListItem(atLine(caret.line));
    const base: Record<string, () => void> = {
      // Keys of a code editor that would surprise in a message.
      "mod+/": nothing,
      "shift+alt+a": nothing,
      "shift+alt+i": nothing,
      "mod+.": nothing,
      f12: nothing,
      enter: () => (untracked(() => props.menuOpen) ? acceptMenu() : mustModify ? newLine() : props.onEnter()),
      "shift+enter": newLine,
      "mod+shift+v": () => {
        plainPaste = true;
        editor!.run("paste");
      },
      tab: () => (untracked(() => props.menuOpen) ? acceptMenu() : untracked(offered) ? take() : inList() ? editor!.run("indent") : props.onLeave(1)),
      "shift+tab": () => (inList() ? editor!.run("outdent") : props.onLeave(-1)),
    };
    if (rich) {
      base["mod+i"] = () => mark("*");
      base["mod+e"] = () => mark("`");
    }
    bindWhenFocused(base);
    bindWhenFocused({ pageup: () => void page(-1), pagedown: () => void page(1) }, true);
  });
  const acceptMenu = () => props.onMenuKey("accept");
  effect(() => {
    if (!focused() || !props.requiresModifier || props.readOnly || empty()) return;
    bindWhenFocused({ "mod+enter": props.onEnter });
  });
  effect(() => {
    // Without a selection it is the sidebar's.
    if (!focused() || !props.rich || !selecting()) return;
    bindWhenFocused({ "mod+b": () => mark("**") });
  });
  effect(() => {
    if (!focused() || !offered()) return;
    bindWhenFocused({ right: take, escape: props.onDismissOffered });
  });
  effect(() => {
    if (!focused() || !empty()) return;
    bindWhenFocused({ home: () => void props.onScrollChat("start"), end: () => void props.onScrollChat("end") });
  });
  effect(() => {
    const length = chipBefore();
    if (!focused() || length <= 0) return;
    bindWhenFocused({ backspace: () => editor!.edit([{ range: { start: { line: caret.line, column: caret.column - length }, end: caret }, text: "" }]) });
  });
  effect(() => {
    if (!focused() || !recalling() || props.menuOpen) return;
    bindWhenFocused({ up: () => void recall(1), down: () => void recall(-1) });
  });
  effect(() => {
    if (!focused() || !props.menuOpen) return;
    bindWhenFocused({ up: () => props.onMenuKey("up"), down: () => props.onMenuKey("down") }, true);
    bindWhenFocused({
      escape: () => {
        dismissed = opened && { line: opened.line, start: opened.start };
        opened = null;
        props.onMenuKey("close");
      },
    });
  });

  cleanup(props.ref({
    focus,
    insert: (value) => editor?.insert(value),
    paste: () => editor?.run("paste"),
    insertWord: (value) => {
      const apart = /\S$/.test(atLine(caret.line).slice(0, caret.column)) ? " " : "";
      editor?.insert(`${apart}${value} `);
      queueMicrotask(read);
    },
    toEnd: () => editor?.run("moveDocumentEnd"),
    accept: (suggestion, trigger) => {
      const end = { line: trigger.line, column: trigger.start + 1 + trigger.query.length };
      opened = null;
      editor!.edit([{ range: { start: { line: trigger.line, column: trigger.start }, end }, text: suggestion.insert && `${suggestion.insert} ` }]);
      queueMicrotask(read);
    },
  }));

  return (
    <View class="px-4 pt-3.5" onLayout={({ bounds }) => {
      placed = bounds.size.height > 0;
      if (placed && wantsFocus) focus();
    }}>
      <Editor
        ref={(made: EditorRef) => {
          editor = made;
          if (wantsFocus) focus();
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
        fontFamily={promptFont().fontFamily ?? (setting("fontFamilySans") || "Inter")}
        fontSize={promptFont().fontSize}
        lineHeight={Math.round(promptFont().fontSize * LINE)}
        placeholder={offered() ?? props.placeholder}
        accessibilityLabel={props.accessibilityLabel}
        decorations={drawn()}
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
          replace(value);
          edited = true;
          used();
          setDraft(key, value);
          readSoon();
          props.onTyped(value);
        }}
        onScroll={() => {
          if (!index) return;
          request++;
          readSoon();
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
      <If when={offered()}>
        <View class="absolute right-2 top-2.5">
          <Button
            variant="ghost-muted"
            size="xs"
            label="Tab"
            accessibilityLabel="Use the suggested message"
            hint="Write the suggested message (Tab)"
            onPress={() => {
              take();
              editor?.focus();
            }}
          />
        </View>
      </If>
    </View>
  );
}
