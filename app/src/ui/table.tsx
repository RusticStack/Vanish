import { List, Text, View, type JSX } from "nsh";
import { Button as Base } from "nsh/base";
import { cx, focusRing } from "./cx";

export interface Column<T> {
  key: string;
  header: string;
  /** Points; a column without one shares what is left. */
  width?: number;
  align?: "start" | "end";
  /** The cell's text, or `render` for anything else. */
  text?: (row: T) => string;
  render?: (row: () => T) => JSX.Element;
}

/** A virtualized table for tens to thousands of rows. */
export function Table<T>(props: {
  columns: readonly Column<T>[];
  rows: readonly T[];
  rowKey: (row: T) => string;
  selected?: string | null;
  /** Small text and low rows, for a panel. */
  compact?: boolean;
  accessibilityLabel: string;
  empty?: JSX.Element;
  class?: string;
  onRowPress?: (row: T) => void;
}) {
  const cell = (column: Column<T>) => cx(props.compact ? "px-3" : "px-2", column.width === undefined && "min-w-0 flex-1", column.align === "end" && "items-end");
  return (
    <View class={cx("min-h-0 flex-1", props.class)} role="grid" accessibilityLabel={props.accessibilityLabel}>
      <View class={cx("flex-row items-center border-b border-border", props.compact ? "min-h-8" : "min-h-10")}>
        <Each of={props.columns} key={(column) => column.key}>
          {(column) => (
            <View class={cell(column())} style={{ width: column().width }}>
              <Text class={cx("text-muted-foreground truncate", props.compact ? "text-xs" : "text-sm font-medium")}>
                {column().header}
              </Text>
            </View>
          )}
        </Each>
      </View>
      <List each={props.rows} keyExtractor={(row) => props.rowKey(row)} class="flex-1" empty={props.empty}>
        {(row) => (
          <Base
            class={cx("flex-row items-center border-b border-border hover:bg-muted selected:bg-accent", props.compact ? "min-h-8" : "min-h-9", focusRing)}
            selected={props.selected === props.rowKey(row())}
            accessibilityLabel={props.columns.map((column) => column.text?.(row()) ?? "").filter(Boolean).join(", ")}
            onPress={() => props.onRowPress?.(row())}
          >
            <Each of={props.columns} key={(column) => column.key}>
              {(column) => (
                <View class={cell(column())} style={{ width: column().width }}>
                  <If
                    when={column().render !== undefined}
                    else={
                      <Text class={cx("text-foreground truncate", props.compact ? "text-xs" : "text-sm")}>
                        {column().text?.(row()) ?? ""}
                      </Text>
                    }
                  >
                    {column().render!(row)}
                  </If>
                </View>
              )}
            </Each>
          </Base>
        )}
      </List>
    </View>
  );
}
