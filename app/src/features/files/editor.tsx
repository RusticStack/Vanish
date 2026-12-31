// A text file: its lines with their colors, find and replace, comments that go to the composer.
import { computed, effect, signal, untracked, View, type Signal } from "nsh";
import { Editor, type EditorBlock, type EditorDecoration, type EditorRef } from "nsh/base";
import { Button, CommentCard, CommentForm, cx, emptyQuery, FindBar, focusKeys, popupSurface, trackEditable, type FindQuery } from "../../ui";
import { codeFont, contextId, contextLimits, draftContexts, draftKey, putContext, removeContext, type ReviewComment, type Surface, used } from "../../shell/api";
import type { Document } from "./documents";
import type { Workspace } from "./open";
import { fileName } from "./paths";

/** Lines from 0, both included. */
interface Lines {
  first: number;
  last: number;
}

export interface TextControl {
  find: () => void;
  focus: () => void;
}

const lineHeight = () => Math.round(codeFont().fontSize * 1.55);
const rangeLabel = ({ first, last }: Lines) => (first === last ? `L${first + 1}` : `L${first + 1} to L${last + 1}`);

export function TextEditor(props: {
  document: Document;
  at: Workspace;
  place?: Surface["place"];
  wrap: boolean;
  /** Takes the keyboard as it appears. */
  focus: boolean;
  /** Its lines can go to the agent with a comment. */
  comments: boolean;
  /** The user changed the text. */
  onEdit: () => void;
  control: (control: TextControl) => void;
}) {
  const { rust, state, path } = props.document;
  let editor: EditorRef | undefined;
  const editable = trackEditable();
  const readOnly = () => !state().editable;

  // The text the editor holds is its own; a new one comes only from the disk.
  let generation = untracked(state).generation;
  effect(() => {
    const now = state().generation;
    if (now === generation) return;
    generation = now;
    untracked(() => editor?.setValue(rust.text()));
  });

  // A place that a link asked for, marked until another one is.
  let asked: Lines | null = null;
  const marked = computed(() => {
    const place = props.place;
    if (!place?.line) return asked;
    const last = Math.max(1, untracked(state).lines) - 1;
    const first = Math.min(last, place.line - 1);
    return (asked = { first, last: Math.min(last, Math.max(first, (place.endLine ?? place.line) - 1)) });
  });
  effect(() => {
    if (!props.place?.line) return;
    const caret = { line: marked()!.first, column: Math.max(0, (props.place.column ?? 1) - 1) };
    queueMicrotask(() => {
      editor?.setSelections([{ anchor: caret, head: caret }]);
      editor?.revealPosition(caret, true);
    });
  });

  // Comments: those of this file that wait in the composer, and the one being written.
  const key = draftKey({ chat: props.at.chat, server: props.at.server, projectId: props.at.projectId });
  const section = `file:${path}`;
  const edits = signal(0);
  const comments = computed(() => draftContexts(key).filter((context): context is ReviewComment => context.kind === "review-comment" && context.sectionId === section && context.text !== ""));
  const placed = computed(() => {
    edits();
    return comments().flatMap((comment) => {
      const lines = rust.relocate(comment.diff, comment.startIndex, comment.endIndex);
      return lines ? [{ comment, lines }] : [];
    });
  });
  // A comment follows its lines, also in what is sent.
  effect(() => {
    for (const { comment, lines } of placed()) {
      if (lines.first === comment.startIndex && lines.last === comment.endIndex) continue;
      untracked(() => putContext(key, { ...comment, ...labels(lines), startIndex: lines.first, endIndex: lines.last }));
    }
  });
  const labels = (lines: Lines) => ({ label: `${fileName(path)} ${rangeLabel(lines)}`, rangeLabel: rangeLabel(lines) });
  const writing = signal<(Lines & { diff: string; text: Signal<string> }) | null>(null);
  const draft = computed(() => {
    edits();
    const now = writing();
    return now && rust.relocate(now.diff, now.first, now.last);
  });
  const quoteOf = (lines: Lines) => rust.quote(lines.first, lines.last);
  const tooMany = (quoted: string) => quoted.length > contextLimits.lines;
  const write = (lines: Lines) => {
    bar.set(null);
    writing.set({ ...lines, diff: quoteOf(lines).text, text: signal("") });
  };
  const add = (lines: Lines, text: string) => {
    const quote = quoteOf(lines);
    putContext(key, {
      id: contextId(),
      kind: "review-comment",
      ...labels(lines),
      sectionId: section,
      sectionTitle: text ? "File comment" : "File quote",
      filePath: path,
      startIndex: lines.first,
      endIndex: lines.last,
      text,
      diff: quote.text,
      fenceLanguage: quote.language,
    });
    writing.set(null);
    bar.set(null);
  };
  /** The form says it when they are too many. */
  const quoteAtOnce = (lines: Lines) => (tooMany(quoteOf(lines).text) ? write(lines) : add(lines, ""));
  const heights = signal<Readonly<Record<string, number>>>({});
  const blocks = computed<EditorBlock[]>(() => [
    ...placed().map(({ comment, lines }) => ({ id: comment.id, line: lines.last, height: heights()[comment.id] ?? 38 })),
    ...(draft() ? [{ id: "draft", line: draft()!.last, height: heights().draft ?? 114 }] : []),
  ]);
  const Block = (block: { id: string }) => {
    const comment = () => comments().find((item) => item.id === block.id);
    return (
      <View class="w-full">
        <View
          class="shrink-0"
          onLayout={(event) => {
            const height = Math.ceil(event.bounds.size.height);
            if (untracked(heights)[block.id] !== height) heights.update((now) => ({ ...now, [block.id]: height }));
          }}
        >
          <If
            when={block.id === "draft"}
            else={<CommentCard text={comment()?.text ?? ""} range={comment()?.rangeLabel ?? ""} onDelete={() => removeContext(key, block.id)} />}
          >
            <CommentForm
              range={draft() ? rangeLabel(draft()!) : ""}
              text={untracked(writing)?.text}
              limit={contextLimits.comment}
              tooMany={tooMany(writing()?.diff ?? "")}
              onCancel={() => {
                writing.set(null);
                editor?.focus();
              }}
              onQuote={() => draft() && add(draft()!, "")}
              onSubmit={(text) => draft() && add(draft()!, text)}
            />
          </If>
        </View>
      </View>
    );
  };

  // What can be done with selected lines, beside them once the selection rests.
  const bar = signal<(Lines & { left: number; top: number }) | null>(null);
  let resting: number | null = null;
  let size = { width: 0, height: 0 };
  const selectionChanged = () => {
    if (!props.comments) return;
    bar.set(null);
    if (resting !== null) clearTimeout(resting);
    const selection = props.document.selections?.at(-1);
    if (!selection) return;
    const { anchor, head } = selection;
    if (anchor.line === head.line && anchor.column === head.column) return;
    const down = anchor.line < head.line || (anchor.line === head.line && anchor.column < head.column);
    const [start, end] = down ? [anchor, head] : [head, anchor];
    // A selection that ends before the first letter of a line does not mean that line.
    const last = end.column === 0 && end.line > start.line ? end.line - 1 : end.line;
    resting = setTimeout(async () => {
      const rows = await editor?.rangeBounds({ start, end });
      const at = (down ? rows?.at(-1) : rows?.[0])?.bounds;
      if (!at || props.document.selections?.at(-1) !== selection) return;
      const above = at.origin.y - 36;
      const below = at.origin.y + at.size.height + 6;
      const top = down ? (below + 32 < size.height ? below : above) : above > 0 ? above : below;
      bar.set({ first: start.line, last, left: Math.max(8, Math.min(at.origin.x, size.width - 190)), top: Math.max(4, top) });
    }, 300);
  };

  // Find and replace

  const query = signal<FindQuery | null>(null);
  const replacement = signal<string | null>(null);
  /** Null until the first search is over. */
  const found = signal<{ count: number; current: number | null; error: string | null } | null>(null);
  const result = () => {
    const now = found();
    if (!query()?.text || !now) return "";
    const { count, current, error } = now;
    if (error) return "Invalid expression";
    if (count === 0) return "No results";
    const total = count >= 10_000 ? "10,000+" : String(count);
    return current === null ? `${total} ${count === 1 ? "result" : "results"}` : `${current + 1} of ${total}`;
  };
  let field: { focus: () => void } | undefined;
  const find = async (replacing = false) => {
    if (replacing && !untracked(readOnly)) replacement.set(untracked(replacement) ?? "");
    const selected = (await editor?.selectedText()) ?? "";
    const text = selected && !selected.includes("\n") && selected.length <= 200 ? selected : null;
    if (untracked(query)) {
      if (text) query.update((now) => ({ ...(now ?? emptyQuery), text }));
      field?.focus();
    } else query.set({ ...emptyQuery, text: text ?? "" });
  };
  const closeFind = () => {
    query.set(null);
    found.set(null);
    replacement.set(null);
    editor?.focus();
  };
  props.control({ find: () => void find(), focus: () => editor?.focus() });

  const keys = focusKeys({
    "mod+alt+f": () => void find(true),
    escape: () => {
      if (untracked(query)) closeFind();
      else if (untracked(bar)) bar.set(null);
      else editor?.run("singleSelection");
    },
  });

  let changed: number | null = null;
  const decorations = computed<EditorDecoration[]>(() => {
    const lines = marked();
    return lines ? [{ range: { start: { line: lines.first, column: 0 }, end: { line: lines.last, column: 0 } }, lineClass: "bg-primary/20" }] : [];
  });
  return (
    <View
      class="min-h-0 min-w-0 flex-1"
      onLayout={(event) => (size = { width: event.bounds.size.width, height: event.bounds.size.height })}
      {...keys}
    >
      <Editor
        ref={(ref: EditorRef) => {
          editor = ref;
          const { selections, offset } = props.document;
          // After the press in the tree that opened it, which takes the keyboard itself.
          if (untracked(() => props.focus)) requestAnimationFrame(() => ref.focus());
          queueMicrotask(() => {
            if (untracked(() => props.place?.line)) return;
            if (selections) ref.setSelections(selections);
            ref.setScrollOffset({ x: 0, y: offset });
          });
        }}
        class="min-h-0 flex-1"
        testID="file-text"
        accessibilityLabel={`Contents of ${fileName(path)}`}
        defaultValue={rust.text()}
        language={fileName(path)}
        readOnly={readOnly()}
        softWrap={props.wrap}
        fontSize={codeFont().fontSize}
        fontFamily={codeFont().fontFamily ?? null}
        lineHeight={lineHeight()}
        activeLine={!readOnly()}
        scrollBeyondLastLine={4}
        search={query() ? { query: query()!.text, caseSensitive: query()!.matchCase, wholeWord: query()!.word, regex: query()!.regex } : null}
        decorations={decorations()}
        blocks={blocks()}
        renderBlock={(block) => <Block id={block.id} />}
        classes={{ gutter: "pl-2 pr-3", lineNumber: "text-muted-foreground/70", activeLineNumber: "text-foreground", activeLine: "bg-foreground/4", selection: "bg-primary/30" }}
        onChange={(event) => {
          const unsaved = rust.edit(event.value);
          used();
          if (unsaved) {
            props.document.remember();
            props.onEdit();
          }
          if (changed === null && (untracked(comments).length > 0 || untracked(writing))) {
            changed = setTimeout(() => {
              changed = null;
              edits.set(untracked(edits) + 1);
            }, 150);
          }
        }}
        onSelectionChange={(event) => {
          props.document.selections = event.selections;
          selectionChanged();
        }}
        onScroll={(event) => {
          props.document.offset = event.offset.y;
          if (untracked(bar)) bar.set(null);
        }}
        onSearchChange={(event) => found.set({ count: event.result.count, current: event.result.current ?? null, error: event.result.error ?? null })}
        onLineNumberPress={(event) => props.comments && write({ first: event.line, last: event.line })}
        onFindWithSelection={(event) => query.set({ ...emptyQuery, text: event.query })}
        onFocus={editable.onFocus}
        onBlur={editable.onBlur}
      />
      <If when={query()}>
        {(now) => (
          <FindBar
            ref={(input) => (field = input)}
            query={now()}
            result={result()}
            invalid={now().text !== "" && (found()?.error != null || found()?.count === 0)}
            replacement={replacement() ?? undefined}
            onReplacementChange={replacement.set}
            onReplace={() => editor?.replace(untracked(replacement) ?? "")}
            onReplaceAll={() => void editor?.replaceAll(untracked(replacement) ?? "")}
            onChange={query.set}
            onNext={() => editor?.run("findNext")}
            onPrevious={() => editor?.run("findPrevious")}
            onClose={closeFind}
          />
        )}
      </If>
      <If when={bar()}>
        {(at) => (
          <View class={cx("absolute z-10 flex-row gap-0.5 p-1", popupSurface)} style={{ left: at().left, top: at().top }} role="toolbar" accessibilityLabel="Selection actions">
            <Button variant="ghost" size="xs" icon="quote" label="Quote" accessibilityLabel="Quote selection in composer" onPress={() => quoteAtOnce(at())} />
            <Button variant="ghost" size="xs" icon="message-circle" label="Comment" accessibilityLabel="Comment on selection" onPress={() => write(at())} />
          </View>
        )}
      </If>
    </View>
  );
}
