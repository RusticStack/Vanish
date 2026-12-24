// The processes of a server, live, with the ones that can be stopped.
import { computed, List, signal, Text, View } from "nsh";
import type { ProcessRow } from "vanish-native";
import { attempt, confirm } from "../../../shell/api";
import { Button, SettingsGroup, toast, tooltip } from "../../../ui";
import { bytesText } from "../bytes";
import { LoadingRows, serverValue } from "../servers";
import { settingsData } from "../source";
import { cellClass, Facts, Heads, None, Wide, type Col } from "./table";
import { percent, rate } from "./words";

const cols: readonly Col[] = [
  { title: "Process" },
  { title: "Kind", width: "w-24" },
  { title: "CPU", width: "w-14", end: true },
  { title: "Memory", width: "w-18", end: true },
  { title: "Reads", width: "w-20", end: true },
  { title: "Writes", width: "w-20", end: true },
  { title: "PID", width: "w-14", end: true },
  { title: "", width: "w-24", end: true },
];

/** The rows without the ones below a folded one. */
export function openRows(rows: readonly ProcessRow[], folded: ReadonlySet<string>) {
  let below: number | null = null;
  return rows.filter((row) => {
    if (below !== null && row.depth > below) return false;
    below = folded.has(row.key) ? row.depth : null;
    return true;
  });
}

export function Processes(props: { server: string }) {
  const view = serverValue(settingsData().ServerDiagnostics, () => props.server);
  const folded = signal<ReadonlySet<string>>(new Set());
  const stopping = signal<ReadonlySet<string>>(new Set());
  const rows = computed(() => openRows(view()?.rows ?? [], folded()));
  const mark = (at: typeof folded, key: string, on: boolean) =>
    at.update((now) => {
      const next = new Set(now);
      if (on) next.add(key);
      else next.delete(key);
      return next;
    });
  const stop = async (row: ProcessRow, force: boolean) => {
    if (force && !(await confirm({ title: `Kill ${row.name}?`, description: `Process ${row.pid} ends at once and cannot save anything.`, confirmLabel: "Kill", destructive: true }))) return;
    mark(stopping, row.key, true);
    await attempt(
      `Could not stop ${row.name}`,
      settingsData().ServerDiagnostics.stop(props.server, row.key, force).then((note) => {
        if (note) toast({ type: "info", title: note });
      }),
    );
    mark(stopping, row.key, false);
  };
  const number = (index: number, text: () => string) => (
    <View class={cellClass(cols[index]!)}>
      <Text class="text-xs text-foreground tabular-nums">{text()}</Text>
    </View>
  );
  return (
    <SettingsGroup title="Processes" description="The server, its agents and terminals, measured while this page is open.">
      <If when={view()} else={<LoadingRows rows={4} />}>
        {(now) => (
          <View>
            <Facts
              facts={[
                { label: "CPU", value: () => percent(now().cpu) },
                { label: "Memory", value: () => bytesText(now().memory) },
                { label: "Processes", value: () => String(now().rows.length) },
                { label: "Reads", value: () => rate(now().read) },
                { label: "Writes", value: () => rate(now().write), tone: () => (now().write >= 10 * 1024 * 1024 ? "danger" : now().write >= 1024 * 1024 ? "warning" : null) },
                { label: "Server PID", value: () => String(now().serverPid) },
              ]}
            />
            <If when={now().error}><Text class="border-b border-border px-4 py-2 text-xs text-warning-foreground">{now().error}</Text></If>
            <Wide>
              <Heads cols={cols} />
              <If when={rows().length === 0}><None>No processes.</None></If>
              <List each={rows()} viewport="parent" keyExtractor={(row) => row.key} accessibilityLabel="Processes">
                {(row) => (
                  <View class="min-h-9 flex-row items-center gap-3 border-t border-border px-4 hover:bg-muted" role="group" accessibilityLabel={`${row().name}, ${row().kind}`}>
                    <View class={cellClass(cols[0]!)} style={{ paddingLeft: Math.min(row().depth, 7) * 12 }}>
                      <View class="flex-row items-center gap-1">
                        <If
                          when={row().children}
                          else={
                            <View class="w-6" />
                          }
                        >
                          <Button
                            size="icon-xs"
                            variant="ghost-muted"
                            icon={folded().has(row().key) ? "chevron-right" : "chevron-down"}
                            class="aria-expanded:bg-transparent hover:bg-accent"
                            expanded={!folded().has(row().key)}
                            accessibilityLabel={`Processes of ${row().name}`}
                            onPress={() => mark(folded, row().key, !folded().has(row().key))}
                          />
                        </If>
                        <Text class="min-w-0 flex-1 text-xs font-medium text-foreground truncate" tooltip={tooltip(row().command)}>{row().name}</Text>
                      </View>
                    </View>
                    <View class={cellClass(cols[1]!)}>
                      <Text class="text-xs text-muted-foreground truncate">{row().kind}</Text>
                    </View>
                    {number(2, () => percent(row().cpu))}
                    {number(3, () => bytesText(row().memory))}
                    {number(4, () => rate(row().read))}
                    {number(5, () => rate(row().write))}
                    {number(6, () => String(row().pid))}
                    <View class={cellClass(cols[7]!)}>
                      <If when={row().canStop}>
                        <View class="flex-row">
                          <Button size="xs" variant="ghost-muted" label="Stop" accessibilityLabel={`Stop ${row().name} ${row().pid}`} disabled={stopping().has(row().key)} onPress={() => void stop(row(), false)} />
                          <Button size="xs" variant="ghost-destructive" label="Kill" accessibilityLabel={`Kill ${row().name} ${row().pid}`} disabled={stopping().has(row().key)} onPress={() => void stop(row(), true)} />
                        </View>
                      </If>
                    </View>
                  </View>
                )}
              </List>
            </Wide>
          </View>
        )}
      </If>
    </SettingsGroup>
  );
}
