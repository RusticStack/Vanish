// Rows and columns of text that stay where they come from: the list asks for those it draws.
import { computed, List, Scroll, Text, View } from "nsh";
import { cx } from "../../ui";

const LETTER = 7;
const PADDING = 24;
const NARROW = 128;
const WIDE = 320;

const letters = (index: number): string => (index < 26 ? "" : letters(Math.floor(index / 26) - 1)) + String.fromCharCode(65 + (index % 26));

export function Grid(props: {
  name: string;
  columns: readonly string[];
  rows: number;
  /** Another value whenever the cells are others. */
  version: string;
  cells: (row: number) => readonly string[];
  /** Rows start with their number. */
  numbered?: boolean;
  /** Long cells take several lines instead of being cut. */
  wraps?: boolean;
  /** The cell only says what is there. */
  isNote?: (row: number, column: number) => boolean;
}) {
  const numbers = () => (props.numbered ? Math.max(56, 16 + 8 * String(props.rows).length) : 0);
  const widths = computed(() => {
    // The cells changed with it.
    void props.version;
    const rows = Array.from({ length: Math.min(20, props.rows) }, (_, row) => props.cells(row));
    return props.columns.map((name, column) => {
      const longest = Math.max(name.length, ...rows.map((cells) => cells[column]?.length ?? 0));
      return Math.min(WIDE, Math.max(NARROW, longest * LETTER + PADDING));
    });
  });
  const width = () => numbers() + widths().reduce((sum, one) => sum + one, 0);
  // The list needs only how many rows there are and which is which.
  const rows = computed(() => {
    const { version, rows: length } = props;
    return { length, at: (row: number) => ({ row, version }) };
  });
  const Cells = (line: { row: number | null; cells: readonly string[] }) => (
    <View class={cx("min-h-7 flex-row items-stretch border-b border-border/60", line.row === null ? "bg-muted" : line.row % 2 === 1 && "bg-muted/30")} role="row">
      <If when={props.numbered}>
        <View class="items-end justify-center border-r border-border/60 px-2" style={{ width: numbers() }}>
          <Text class="text-xs text-muted-foreground tabular-nums">{line.row === null ? "" : String(line.row + 1)}</Text>
        </View>
      </If>
      <Each of={widths()} key={(_, column) => column}>
        {(size, column) => (
          <View
            class={cx("border-r border-border/60 px-3 py-1", !(props.wraps && line.row !== null) && "justify-center")}
            style={{ width: size() }}
            role={line.row === null ? "columnheader" : "cell"}
          >
            <Text
              class={cx(
                "text-xs",
                !(props.wraps && line.row !== null) && "truncate",
                line.row === null && "font-medium",
                line.row !== null && props.isNote?.(line.row, column()) ? "text-muted-foreground" : "text-foreground",
              )}
            >
              {line.cells[column()] || (line.row === null ? letters(column()) : "")}
            </Text>
          </View>
        )}
      </Each>
    </View>
  );
  return (
    <Scroll horizontal class="min-h-0 flex-1" contentStyle={{ width: width(), minWidth: "100%" }}>
      <View class="h-full" style={{ width: width() }} role="table" accessibilityLabel={props.name}>
        <Cells row={null} cells={props.columns} />
        <List each={rows()} keyExtractor={(item) => String(item.row)} class="min-h-0 flex-1" estimatedItemSize={29}>
          {(item) => <Cells row={item().row} cells={props.cells(item().row)} />}
        </List>
      </View>
    </Scroll>
  );
}
