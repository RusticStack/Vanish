// The lines of a comparison: files under their names, what is between the changes, comments.
import { computed, effect, signal, Text, untracked, View, type ViewRef } from "nsh";
import { DiffView, type DiffDecoration, type DiffFile, type DiffLineRange, type DiffSeparator, type DiffViewRef } from "nsh/base";
import type { ComparisonState, DiffHeader, Quote } from "vanish-native";
import { Button, CommentCard, CommentForm, ContextMenu, cx, emptyQuery, FindBar, focusRing, Icon, onePage, onPhone, tooltip, type FindQuery, type IconName, type IconTone } from "../../ui";
import { attempt, codeFont, contextId, diffColors, DiffStat, draftContexts, draftKey, putContext, focusRegion, removeContext, setting, type ChatRef, type ReviewComment } from "../../shell/api";
import { fileMenu, openFile } from "../../shell/files";
import type { Shown } from "./comparison";
import { CopyPath } from "./copy-path";

/** A row of code and of a file's name. */
const lineHeight = () => Math.round(codeFont().fontSize * 1.55);

const statusIcons: Record<DiffHeader["status"], { icon: IconName; tone: IconTone; label: string }> = {
  added: { icon: "square-plus", tone: "success", label: "Added" },
  deleted: { icon: "square-minus", tone: "destructive", label: "Deleted" },
  modified: { icon: "square-dot", tone: "muted", label: "Modified" },
  renamed: { icon: "square-arrow-right", tone: "muted", label: "Renamed" },
};

export interface CodeControl {
  /** Unfolds a file and puts its name at the top. */
  reveal: (path: string) => void;
  find: () => void;
}

export function Code(props: {
  chat: ChatRef;
  shown: Shown;
  wrap: boolean;
  /** What the comments say they are about. */
  section: { id: string; title: string };
  windows: boolean;
  /** Another repository than the chat's folder: the paths are from there. */
  root: string | null;
  control: (control: CodeControl) => void;
}) {
  const rust = props.shown.rust;
  const state = props.shown.state;
  const drawing = computed(() => state().drawing);
  const text = computed(() => (drawing(), rust.text()));
  /** The lines selected on their numbers. */
  let picked: DiffLineRange | null = null;
  const writing = signal<Quote | null>(null);
  // What is written stays while its lines are out of view.
  const written = signal("");
  // The file whose name has scrolled away above its lines.
  const top = signal<number | null>(null);
  let view: DiffViewRef | undefined;

  // Files

  const fold = (path: string, open: boolean) => {
    // Not the header's own index: the list may have changed since it was drawn.
    const index = rust.indexOf(path);
    if (index === null) return;
    rust.setOpen(index, open);
    // The lines above the pointer are gone: stay at the file.
    if (!open && untracked(top) === index) requestAnimationFrame(() => view?.scrollToFile(path));
  };
  const reveal = (path: string) => {
    if (rust.reveal(path) !== null) requestAnimationFrame(() => view?.scrollToFile(path));
  };

  // Comments

  const key = draftKey({ chat: props.chat, server: props.chat.server, projectId: null });
  const comments = computed(() =>
    draftContexts(key).filter((context): context is ReviewComment => context.kind === "review-comment" && context.sectionId === props.section.id && context.text !== ""),
  );
  const placed = computed(() => {
    drawing();
    return comments().flatMap((comment) => {
      const quote = rust.relocate(comment.filePath, comment.diff, comment.startIndex, comment.endIndex);
      return quote && quote.line >= 0 ? [{ comment, quote }] : [];
    });
  });
  // A comment follows its lines, also in what is sent.
  effect(() => {
    for (const { comment, quote } of placed()) {
      if (quote.first === comment.startIndex && quote.last === comment.endIndex && quote.label === comment.rangeLabel) continue;
      untracked(() => putContext(key, { ...comment, label: quote.chip, startIndex: quote.first, endIndex: quote.last, rangeLabel: quote.label, diff: quote.diff }));
    }
  });
  const draft = computed(() => {
    drawing();
    const now = writing();
    if (!now) return null;
    const quote = rust.relocate(now.path, now.diff, now.first, now.last);
    return quote && quote.line >= 0 ? quote : null;
  });
  // The lines it is about stay marked while it is written.
  let more = 0;
  const mark = (now: Quote) => view?.setSelectedLines({ side: now.side, start: Math.max(0, now.line - more), end: now.line });
  effect(() => {
    const now = draft();
    if (!now) return;
    mark(now);
    return () => view?.setSelectedLines(null);
  });
  const annotations = computed(() => [
    ...placed().map(({ comment, quote }) => ({ id: comment.id, side: quote.side, line: quote.line })),
    ...(draft() ? [{ id: "draft", side: draft()!.side, line: draft()!.line }] : []),
  ]);
  const write = (range: DiffLineRange) => {
    const quote = rust.quote(range.side, range.start, range.end);
    if (!quote) return;
    more = range.end - range.start;
    writing.set(quote);
    written.set("");
    picked = null;
  };
  const add = (comment: string) => {
    const quote = untracked(draft);
    if (!quote) return;
    putContext(key, {
      id: contextId(),
      kind: "review-comment",
      label: quote.chip,
      sectionId: props.section.id,
      sectionTitle: props.section.title,
      filePath: quote.path,
      startIndex: quote.first,
      endIndex: quote.last,
      rangeLabel: quote.label,
      text: comment,
      diff: quote.diff,
      fenceLanguage: "diff",
    });
    writing.set(null);
  };

  // Find

  const query = signal<FindQuery | null>(null);
  const hits = signal({ count: 0, more: false, failure: null as string | null, serial: 0 });
  const current = signal(-1);
  const visible = signal<{ old: Lines[]; new: Lines[] }>({ old: [], new: [] });
  let field: { focus(): void } | undefined;

  const goTo = (index: number) => {
    const count = untracked(hits).count;
    if (count === 0) return;
    const at = (index + count) % count;
    const hit = rust.hit(at);
    if (!hit) return;
    current.set(at);
    if (rust.header(hit.file)?.open === false) rust.setOpen(hit.file, true);
    requestAnimationFrame(() => view?.revealLine(hit.side, hit.line - 1, { path: hit.path, vertical: "center", animated: false }));
  };
  effect(() => {
    const now = query();
    drawing();
    if (!now) return;
    let alive = true;
    void rust.find(now.text, now.matchCase, now.word, now.regex).then((found) => {
      if (!alive) return;
      hits.update((last) => ({ count: found.hits, more: found.more, failure: found.failure ?? null, serial: last.serial + 1 }));
      if (untracked(current) >= found.hits) current.set(-1);
    });
    return () => (alive = false);
  });
  const search = (next: FindQuery) => {
    current.set(-1);
    query.set(next);
  };
  const result = () => {
    const { count, more, failure } = hits();
    if (failure) return failure;
    if (!query()?.text) return "";
    if (count === 0) return "No results";
    const total = more ? `${count}+` : String(count);
    return current() < 0 ? `${total} ${count === 1 ? "result" : "results"}` : `${current() + 1} of ${total}`;
  };
  const marks = computed<DiffDecoration[]>(() => {
    if (!query()?.text || hits().count === 0) return [];
    const now = current() < 0 ? null : rust.hit(current());
    const { old, new: fresh } = visible();
    const found: DiffDecoration[] = [];
    for (const [side, runs] of [["old", old], ["new", fresh]] as const) {
      for (const run of runs) {
        if (!run.path) continue;
        for (const hit of rust.hitsIn(run.path, side, run.start, run.end)) {
          const on = now !== null && now.path === hit.path && now.side === hit.side && now.line === hit.line && now.start === hit.start;
          found.push({
            side,
            path: hit.path,
            range: { start: { line: hit.line - 1, column: hit.start }, end: { line: hit.line - 1, column: hit.end } },
            class: on ? "bg-warning/70 text-black" : "bg-warning/30",
          });
        }
      }
    }
    return found;
  });
  const find = () => {
    if (untracked(query)) field?.focus();
    else query.set(emptyQuery);
  };

  props.control({ reveal, find });

  const whole = (path: string) => (props.root ? `${props.root}/${path}` : path);
  const show = (path: string) => void openFile(props.chat, whole(path), { in: "panel", preview: true });
  // The name under the pointer: only its menu is made.
  const pointed = signal("");

  // Drawing

  let again: string | null = null;
  const Header = (header: { index: number; sticky?: boolean }) => {
    const file = computed(() => (drawing(), rust.header(header.index)));
    return (
      <If when={file()}>
        {(now) => {
          const status = () => statusIcons[now().status];
          const toggle = () => fold(now().path, !now().open);
          // A new patch makes the headers anew: the button that was used gets the focus back.
          const useButton = () => {
            again = now().path;
            toggle();
          };
          return (
            <View
              class={cx("group h-full w-full flex-row items-center gap-1 bg-card pl-1 pr-3 font-sans hover:bg-message-surface", header.sticky && "border-b border-border")}
              onPress={toggle}
              accessibilityElementsHidden={header.sticky}
            >
              <Button
                ref={(button: ViewRef) => {
                  if (header.sticky || again !== untracked(now).path) return;
                  again = null;
                  queueMicrotask(() => button.focus());
                }}
                variant="ghost-muted"
                size="icon-micro"
                icon={now().open ? "chevron-down" : "chevron-right"}
                expanded={now().open}
                accessibilityLabel={`${now().open ? "Collapse" : "Expand"} ${now().path}`}
                hint={now().open ? "Collapse diff" : "Expand diff"}
                onPress={useButton}
              />
              <View accessible accessibilityLabel={status().label} tooltip={tooltip(status().label)}>
                <Icon name={status().icon} size="sm" tone={status().tone} />
              </View>
              <ContextMenu
                class="min-w-0 shrink"
                items={pointed() === now().path ? fileMenu(props.chat, whole(now().path)) : []}
                trigger={
                  <View
                    class={cx("min-w-0 shrink flex-row items-center rounded-sm px-1", focusRing)}
                    role="link"
                    focusable
                    accessible
                    accessibilityLabel={`Open ${now().path}`}
                    hitSlop={onPhone() ? 12 : undefined}
                    onMouseEnter={() => pointed.set(now().path)}
                    onTouchStart={() => pointed.set(now().path)}
                    onFocus={() => pointed.set(now().path)}
                    onPress={() => show(now().path)}
                  >
                    <If when={now().previous}>
                      <Text class="min-w-0 shrink truncate font-sans text-xs text-muted-foreground">{`${now().previous} → `}</Text>
                    </If>
                    <Text class="min-w-0 shrink truncate font-sans text-xs text-foreground hover:underline">{now().path}</Text>
                  </View>
                }
              />
              <CopyPath path={now().path} windows={props.windows} />
              <If when={now().failure}>
                <Button variant="ghost-destructive" size="icon-micro" icon="rotate-cw" accessibilityLabel="Retry loading diff" hint="Retry loading diff" onPress={() => rust.retry(header.index)} />
              </If>
              <If when={now().cut}>
                <View accessible accessibilityLabel="Partial diff preview" tooltip={tooltip("This file is too large to show in full. Counts include all changes.")}>
                  <Icon name="info" size="xs" />
                </View>
              </If>
              <View class="flex-1" />
              <If when={now().open && now().expandable}>
                <Button
                  variant="ghost-muted"
                  size="micro"
                  icon={now().whole ? "minimize-2" : "maximize-2"}
                  label={now().whole ? "Changes only" : "Whole file"}
                  class="opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                  onPress={() => {
                    again = now().path;
                    void attempt("Could not show the whole file", rust.showWhole(header.index, !now().whole));
                  }}
                />
              </If>
              <DiffStat added={now().added} deleted={now().deleted} />
            </View>
          );
        }}
      </If>
    );
  };

  const Between = (separator: { index: number }) => {
    const row = computed(() => (drawing(), rust.row(separator.index)));
    const open = (how: "all" | "up" | "down") => {
      focusRegion("panel");
      void attempt("Could not show more lines", rust.openGap(separator.index, how));
    };
    const label = () => {
      const now = row();
      if (!now) return "";
      if (now.note) return now.note;
      if (now.lines == null) return "More unchanged context may be available";
      return now.lines === 0 ? "" : `${now.lines} unmodified ${now.lines === 1 ? "line" : "lines"}`;
    };
    return (
      <View class={cx("h-full w-full flex-row items-center gap-1 px-2 font-sans", row()?.note ? "" : "bg-card/70")}>
        <If when={row()?.opens && row()!.steps && row()!.opens !== "up"}>
          <Button variant="ghost-muted" size="icon-micro" icon="chevron-down" accessibilityLabel="Show 100 lines below" hint="Show 100 more lines" onPress={() => open("down")} />
        </If>
        <If when={row()?.opens && row()!.steps && row()!.opens !== "down"}>
          <Button variant="ghost-muted" size="icon-micro" icon="chevron-up" accessibilityLabel="Show 100 lines above" hint="Show 100 more lines" onPress={() => open("up")} />
        </If>
        <If when={row()?.opens && row()!.steps}>
          <Button variant="ghost-muted" size="micro" label="Expand all" onPress={() => open("all")} />
        </If>
        <If when={row()?.opens && !row()!.steps}>
          <Button variant="ghost-muted" size="icon-micro" icon="chevrons-up-down" accessibilityLabel={`Show ${label()}`} hint="Show these lines" onPress={() => open("all")} />
        </If>
        <Text class={cx("min-w-0 truncate font-sans text-2xs text-muted-foreground", !row()?.image && "flex-1")}>{label()}</Text>
        <If when={row()?.image}>
          <Button variant="ghost-muted" size="micro" icon="image" label="Show image" onPress={() => show(rust.header(row()!.file)!.path)} />
        </If>
      </View>
    );
  };

  const classes = () => {
    const blue = setting("diffColorScheme") === "blue-orange";
    return {
      side: "bg-background",
      line: "",
      lineAdded: blue ? "bg-blue-400/12" : "bg-success/12",
      lineDeleted: blue ? "bg-orange-400/12" : "bg-destructive/12",
      indicatorAdded: blue ? "bg-blue-400" : "bg-success",
      indicatorDeleted: blue ? "bg-orange-400" : "bg-destructive",
      lineNumber: "text-muted-foreground/70",
      lineNumberAdded: diffColors().added,
      lineNumberDeleted: diffColors().deleted,
      filler: "bg-muted",
      lineSelected: "bg-primary/25",
      separator: "bg-background",
      fileHeader: "bg-background",
    };
  };

  // One line waits for the button beside it: a press on a number can also be meant to copy the line.
  const released = () => {
    const now = untracked(draft);
    if (now) mark(now);
    else if (picked && picked.end > picked.start) write(picked);
    picked = null;
  };
  return (
    <View class="min-h-0 min-w-0 flex-1" onTouchEnd={released}>
      <DiffView
        ref={(ref: DiffViewRef) => {
          view = ref;
          if (props.shown.offset > 0) ref.setScrollOffset({ x: 0, y: props.shown.offset });
        }}
        class="min-h-0 flex-1"
        testID="diff"
        accessibilityLabel="Changed lines"
        patch={text()}
        layout={setting("diffLayout") === "split" && !onePage() ? "split" : "unified"}
        softWrap={props.wrap}
        indicators="bars"
        inline="none"
        lineHeight={lineHeight()}
        fontSize={codeFont().fontSize}
        fontFamily={codeFont().fontFamily ?? null}
        classes={classes()}
        contentInset={{ bottom: 24 }}
        annotations={annotations()}
        decorations={marks()}
        renderFileHeader={(file: DiffFile) => <Header index={file.index} />}
        renderSeparator={(separator: DiffSeparator) => <Between index={separator.gap} />}
        renderAddAnnotation={(range: DiffLineRange) => (
          <If when={!draft()}>
            <Button size="icon-micro" icon="plus" accessibilityLabel="Comment on these lines" onPress={() => write(range)} />
          </If>
        )}
        renderAnnotation={(annotation) => (
          <If when={annotation.id === "draft"} else={<Comment id={annotation.id} comments={comments()} onDelete={() => removeContext(key, annotation.id)} />}>
            <CommentForm text={written} range={untracked(draft)?.label ?? ""} onCancel={() => writing.set(null)} onQuote={() => add("")} onSubmit={add} />
          </If>
        )}
        onLineSelectionChange={(event) => (picked = event.range)}
        onScroll={(event) => {
          props.shown.offset = event.offset.y;
        }}
        onVisibleRangeChange={(event) => {
          const { old, new: fresh } = event.visibleRange;
          visible.set({ old, new: fresh });
          const first = old[0]?.path ?? fresh[0]?.path;
          const near = first && rust.indexOf(first);
          if (typeof near === "number") rust.setNear(near);
          const above = ([["old", old[0]], ["new", fresh[0]]] as const).flatMap(([side, run]) => (run?.path ? (rust.passed(run.path, side, run.start) ?? []) : []));
          top.set(above.length > 0 ? Math.min(...above) : null);
        }}
      />
      <Each of={top() === null ? [] : [top()!]} key={(index) => index}>
        {(index) => (
          <View class="absolute left-0 right-0 top-0" style={{ height: lineHeight() }}>
            <Header index={index()} sticky />
          </View>
        )}
      </Each>
      <If when={query()}>
        {(now) => (
        <FindBar
          ref={(input) => (field = input)}
          query={now()}
          result={result()}
          invalid={hits().failure !== null || (now().text !== "" && hits().count === 0)}
          onChange={search}
          onNext={() => goTo(untracked(current) + 1)}
          onPrevious={() => goTo(untracked(current) < 0 ? -1 : untracked(current) - 1)}
          onClose={() => query.set(null)}
        />
        )}
      </If>
    </View>
  );
}

interface Lines {
  path?: string | null;
  start: number;
  end: number;
}

function Comment(props: { id: string; comments: readonly ReviewComment[]; onDelete: () => void }) {
  const comment = () => props.comments.find((item) => item.id === props.id);
  return <CommentCard text={comment()?.text ?? ""} range={comment()?.rangeLabel ?? ""} onDelete={() => props.onDelete()} />;
}

export type { ComparisonState };
