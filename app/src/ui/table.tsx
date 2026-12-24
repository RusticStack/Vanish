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
  accessibilityLabel: string;
  empty?: JSX.Element;
  class?: string;
  onRowPress?: (row: T) => void;
}) {
  const cell = (column: Column<T>) => cx("px-2", column.width === undefined && "min-w-0 flex-1", column.align === "end" && "items-end");
  return (
    <View class={cx("min-h-0 flex-1", props.class)} role="grid" accessibilityLabel={props.accessibilityLabel}>
      <View class="min-h-10 flex-row items-center border-b border-border">
        <Each of={props.columns} key={(column) => column.key}>
          {(column) => (
            <View class={cell(column())} style={{ width: column().width }}>
              <Text class="text-sm font-medium text-muted-foreground truncate">
                {column().header}
              </Text>
            </View>
          )}
        </Each>
      </View>
      <List each={props.rows} keyExtractor={(row) => props.rowKey(row)} class="flex-1" empty={props.empty}>
        {(row) => (
          <Base
            class={cx("min-h-9 flex-row items-center border-b border-border hover:bg-muted selected:bg-accent", focusRing)}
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
                      <Text class="text-sm text-foreground truncate">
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
