// The tables of an SQLite file, only to read. Rust holds the file and reads one page of rows at a time.
import { computed, signal, Text, untracked, View, type Signal } from "nsh";
import { DatabaseFile, type DatabaseInfo, type DatabasePage } from "vanish-native";
import { Button, Select } from "../../ui";
import type { Document } from "./documents";
import { Grid } from "./grid";
import { Failed, LoadingFile, Strip } from "./notices";
import { counted, sizeText } from "./paths";

/** Kept with the file, so that coming back shows the same rows. */
export interface OpenDatabase {
  rust: DatabaseFile;
  info: Signal<DatabaseInfo | null>;
  problem: Signal<string | null>;
  table: Signal<string>;
  page: Signal<number>;
  /** Null: they are being read. */
  rows: Signal<DatabasePage | null>;
}

const why = (error: unknown) => (error instanceof Error ? error.message : String(error));

async function read(database: OpenDatabase, table: string, page: number) {
  const { rust, rows, problem } = database;
  database.table.set(table);
  database.page.set(page);
  problem.set(null);
  rows.set(null);
  const here = () => untracked(database.table) === table && untracked(database.page) === page;
  try {
    const found = await rust.page(table, page);
    if (here()) rows.set(found);
  } catch (error) {
    if (here()) problem.set(why(error));
  }
}

async function open(database: OpenDatabase) {
  database.problem.set(null);
  try {
    const info = await database.rust.open();
    database.info.set(info);
    if (info.tables[0]) await read(database, info.tables[0].name, 0);
  } catch (error) {
    database.problem.set(why(error));
  }
}

function opened(document: Document): OpenDatabase {
  if (!document.database) {
    const rust = new DatabaseFile(document.server, document.folder, document.path);
    document.database = { rust, info: signal(null), problem: signal(null), table: signal(""), page: signal(0), rows: signal(null) };
    void open(document.database);
  }
  return document.database;
}

const plain = (value: number) => value.toLocaleString("en-US");

export function DatabaseView(props: { document: Document }) {
  const database = opened(props.document);
  const { info, problem, page, rows } = database;
  const table = computed(() => info()?.tables.find((one) => one.name === database.table()) ?? null);
  const busy = () => rows() === null && problem() === null;
  const size = () => info()?.page ?? 50;
  const turn = (by: number) => void read(database, untracked(database.table), untracked(page) + by);
  const range = () => {
    const total = table()?.rows ?? 0;
    return total === 0 ? "0 rows" : `${plain(page() * size() + 1)}–${plain(Math.min(total, (page() + 1) * size()))} of ${plain(total)}`;
  };
  return (
    <View class="min-h-0 flex-1">
      <If when={table()}>
        {(now) => (
          <View>
            <View class="min-h-10 flex-row flex-wrap items-center gap-2 border-b border-border/60 px-3 py-1">
              <View class="min-w-32 flex-1 items-start">
                <Select
                  size="xs"
                  accessibilityLabel="Table"
                  value={now().name}
                  options={(info()?.tables ?? []).map((one) => ({ value: one.name, label: `${one.name} (${counted(one.rows, "row")})` }))}
                  onChange={(name) => !untracked(busy) && void read(database, name, 0)}
                />
              </View>
              <Button variant="ghost" size="icon-xs" icon="chevron-left" accessibilityLabel="Previous rows" hint="Previous rows" disabled={busy() || page() === 0} onPress={() => turn(-1)} />
              <Text class="text-xs text-foreground tabular-nums" accessibilityLiveRegion="polite">
                {range()}
              </Text>
              <Button
                variant="ghost"
                size="icon-xs"
                icon="chevron-right"
                accessibilityLabel="Next rows"
                hint="Next rows"
                disabled={busy() || (page() + 1) * size() >= now().rows}
                onPress={() => turn(1)}
              />
            </View>
            <Strip text={`${counted(now().rows, "row")} · ${rows() ? counted(rows()!.columns.length, "column") : "… columns"} · ${sizeText(info()?.bytes ?? 0)}`} />
            <Strip text="Read-only. Up to 50 columns and 1,024 characters per cell. Blob contents are omitted." />
          </View>
        )}
      </If>
      <If
        when={problem() === null}
        else={<Failed message={problem() ?? ""} onRetry={() => void (table() ? read(database, untracked(database.table), untracked(page)) : open(database))} />}
      >
        <If when={info()?.tables.length !== 0} else={<Text class="p-6 text-xs text-muted-foreground">This database has no readable tables.</Text>}>
          <If when={rows()} else={<LoadingFile />}>
            {(now) => (
              <If when={now().rows.length > 0} else={<Text class="p-6 text-xs text-muted-foreground">This table is empty.</Text>}>
                <Grid
                  name={table()?.name ?? ""}
                  wraps
                  columns={now().columns}
                  rows={now().rows.length}
                  version={`${database.table()} ${page()}`}
                  cells={(row) => (now().rows[row] ?? []).map((cell) => cell.text)}
                  isNote={(row, column) => now().rows[row]?.[column]?.note ?? false}
                />
              </If>
            )}
          </If>
        </If>
      </If>
    </View>
  );
}
