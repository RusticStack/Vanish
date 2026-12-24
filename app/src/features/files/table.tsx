// A CSV or TSV file as a table. The rows stay in Rust; the list asks for those it draws.
import { computed, List, Scroll, Text, View } from "nsh";
import { cx } from "../../ui";
import type { Document } from "./documents";

const LETTER = 7;
const PADDING = 24;
const NARROW = 128;
const WIDE = 320;

const letters = (index: number): string => (index < 26 ? "" : letters(Math.floor(index / 26) - 1)) + String.fromCharCode(65 + (index % 26));

export function TableView(props: { document: Document }) {
  const { rust, state } = props.document;
  const table = computed(() => state().table);
  const columns = () => table()?.columns ?? [];
  const numbers = () => Math.max(56, 16 + 8 * String(table()?.rows ?? 0).length);
  const widths = computed(() => {
    const rows = Array.from({ length: Math.min(20, table()?.rows ?? 0) }, (_, row) => rust.cells(row));
    return columns().map((name, column) => {
      const longest = Math.max(name.length, ...rows.map((cells) => cells[column]?.length ?? 0));
      return Math.min(WIDE, Math.max(NARROW, longest * LETTER + PADDING));
    });
  });
  const width = () => numbers() + widths().reduce((sum, one) => sum + one, 0);
  // The list needs only how many rows there are and which is which.
  const rows = computed(() => {
    const { generation, bytes } = state();
    const length = table()?.rows ?? 0;
    return { length, at: (row: number) => ({ row, generation, bytes }) };
  });
  const Cells = (line: { number: string; cells: readonly string[]; header?: boolean; even?: boolean }) => (
    <View class={cx("min-h-7 flex-row items-stretch border-b border-border/60", line.header ? "bg-muted" : line.even && "bg-muted/30")} role="row">
      <View class="items-end justify-center border-r border-border/60 px-2" style={{ width: numbers() }}>
        <Text class="text-xs text-muted-foreground tabular-nums">{line.number}</Text>
      </View>
      <Each of={widths()} key={(_, column) => column}>
        {(size, column) => (
          <View class="justify-center border-r border-border/60 px-3 py-1" style={{ width: size() }} role={line.header ? "columnheader" : "cell"}>
            <Text class={cx("truncate text-xs text-foreground", line.header && "font-medium")}>{line.cells[column()] || (line.header ? letters(column()) : "")}</Text>
          </View>
        )}
      </Each>
    </View>
  );
  return (
    <Scroll horizontal class="min-h-0 flex-1" contentStyle={{ width: width(), minWidth: "100%" }}>
      <View class="h-full" style={{ width: width() }} role="table" accessibilityLabel="Table">
        <Cells header number="" cells={columns()} />
        <List each={rows()} keyExtractor={(item) => String(item.row)} class="min-h-0 flex-1" estimatedItemSize={29}>
          {(item) => <Cells number={String(item().row + 1)} cells={rust.cells(item().row)} even={item().row % 2 === 1} />}
        </List>
      </View>
    </Scroll>
  );
}
