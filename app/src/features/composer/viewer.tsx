// Text and changes to read before an answer: all of it, however long, without drawing all of it.
import { computed, Text, View, windowSize } from "nsh";
import { DiffView, Editor, type EditorDecoration } from "nsh/base";
import { cx } from "../../ui";
import type { TextMark } from "./data";

const ROW = 20;
const roomy = () => Math.max(8, Math.floor((windowSize().height * 0.5) / ROW));

/** A request's text. It scrolls after `rows` rows, or uses half the window when `expanded`. */
export function RequestText(props: {
  text: string;
  language: string | null;
  marks: readonly TextMark[];
  accessibilityLabel: string;
  rows: number;
  expanded: boolean;
}) {
  const marks = computed((): EditorDecoration[] =>
    props.marks.map((mark) => ({
      range: { start: { line: mark.line, column: mark.start }, end: { line: mark.line, column: mark.end } },
      label: mark.label,
      labelClass: "mx-0.5 rounded-sm bg-warning/16 px-1 text-warning-foreground",
    })),
  );
  return (
    <View class="rounded-lg border border-border bg-background px-2.5 py-2">
      <Editor
        defaultValue={props.text}
        readOnly
        language={props.language}
        decorations={marks()}
        softWrap
        lineNumbers={false}
        folding={false}
        activeLine={false}
        indentGuides={false}
        scrollBeyondLastLine={false}
        minRows={1}
        maxRows={props.expanded ? roomy() : props.rows}
        fontFamily={props.language === null ? "Inter" : undefined}
        fontSize={props.language === null ? 14 : 13}
        lineHeight={ROW}
        accessibilityLabel={props.accessibilityLabel}
      />
    </View>
  );
}

/** A change, as a unified diff. */
export function RequestPatch(props: { patch: string; expanded: boolean }) {
  const rows = computed(() => {
    let count = 1;
    for (let at = props.patch.indexOf("\n"); at >= 0 && count < 200; at = props.patch.indexOf("\n", at + 1)) count += 1;
    return count;
  });
  // Where each part begins in the new file; several files have no single count.
  const starts = computed(() => {
    const files = props.patch.match(/^\+\+\+ /gm)?.length ?? 0;
    return files > 1 ? [] : Array.from(props.patch.matchAll(/^@@ -\d+(?:,\d+)? \+(\d+)/gm), (found) => found[1]!);
  });
  return (
    <View
      class={cx("overflow-hidden rounded-lg border border-border bg-background")}
      style={{ height: Math.min(rows() + 1, props.expanded ? roomy() : 11) * ROW }}
    >
      <DiffView
        patch={props.patch}
        layout="unified"
        lineHeight={ROW}
        softWrap
        class="flex-1"
        renderSeparator={(part) => (
          <View class="h-full flex-row items-center gap-2 bg-muted px-3">
            <Text class="shrink-0 text-xs text-muted-foreground">{starts()[part.gap] ? `Line ${starts()[part.gap]}` : "…"}</Text>
            <Text class="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">{part.header ?? ""}</Text>
          </View>
        )}
      />
    </View>
  );
}

/** Whether a request has more to read than its box shows at first. */
export function isLong(text: string, patch: string | null, rows: number): boolean {
  const lines = (value: string) => {
    let count = 1;
    for (let at = value.indexOf("\n"); at >= 0 && count <= 12; at = value.indexOf("\n", at + 1)) count += 1;
    return count;
  };
  return lines(text) > rows || text.length > rows * 80 || (patch !== null && lines(patch) > 11);
}
