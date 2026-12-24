// A CSV or TSV file as a table. The rows stay in Rust.
import { computed } from "nsh";
import type { Document } from "./documents";
import { Grid } from "./grid";

export function TableView(props: { document: Document }) {
  const { rust, state } = props.document;
  const table = computed(() => state().table);
  return (
    <Grid
      name="Table"
      numbered
      columns={table()?.columns ?? []}
      rows={table()?.rows ?? 0}
      version={`${state().generation} ${state().bytes}`}
      cells={(row) => rust.cells(row)}
    />
  );
}
