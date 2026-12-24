// Plain tables of numbers: a line of headings, then lines of the same columns.
import { Scroll, Text, View, type JSX } from "nsh";
import { cx } from "../../../ui";

export interface Col {
  title: string;
  /** The width; without one it shares what is left. */
  width?: string;
  end?: boolean;
}

export const cellClass = (col: Col) => cx(col.width ? cx(col.width, "shrink-0") : "min-w-0 flex-1", col.end && "items-end");

/** Holds a table. Where it does not fit, it moves sideways and its names stay readable. */
export const Wide = (props: { children: JSX.Element }) => (
  <Scroll horizontal contentClass="min-w-full">
    <View class="min-w-208 flex-1">{props.children}</View>
  </Scroll>
);

export function Heads(props: { cols: readonly Col[] }) {
  return (
    <View class="min-h-8 flex-row items-center gap-3 border-b border-border px-4">
      {props.cols.map((col) => (
        <View class={cellClass(col)}>
          <Text class="text-xs text-muted-foreground truncate">{col.title}</Text>
        </View>
      ))}
    </View>
  );
}

export function Line(props: { cols: readonly Col[]; label: string; cells: readonly (JSX.Element | string | (() => string))[] }) {
  return (
    <View class="min-h-9 flex-row items-center gap-3 border-t border-border px-4 py-1.5 first:border-t-0 hover:bg-muted" role="group" accessibilityLabel={props.label}>
      {props.cols.map((col, index) => {
        const cell = props.cells[index];
        return (
          <View class={cellClass(col)}>
            {typeof cell === "string" || typeof cell === "function" ? <Text class="text-xs text-foreground tabular-nums truncate">{typeof cell === "function" ? (cell as () => string)() : cell}</Text> : cell}
          </View>
        );
      })}
    </View>
  );
}

export interface Fact {
  label: string;
  value: () => string;
  tone?: () => "warning" | "danger" | null;
  hint?: string;
}

/** A few numbers side by side. */
export function Facts(props: { facts: readonly Fact[] }) {
  return (
    <View class="flex-row flex-wrap border-b border-border">
      {props.facts.map((fact) => (
        <View class="w-36 gap-0.5 px-4 py-3" role="group" accessibilityLabel={fact.label}>
          <Text class="text-xs text-muted-foreground">{fact.label}</Text>
          <Text class={cx("text-lg font-semibold tabular-nums", fact.tone?.() === "danger" ? "text-destructive-foreground" : fact.tone?.() === "warning" ? "text-warning-foreground" : "text-foreground")}>{fact.value()}</Text>
          <If when={fact.hint}><Text class="text-xs text-muted-foreground">{fact.hint}</Text></If>
        </View>
      ))}
    </View>
  );
}

export const None = (props: { children: string }) => <Text class="px-4 py-6 text-center text-sm text-muted-foreground">{props.children}</Text>;
