// Which branch the changes are compared with.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Button as Row } from "nsh/base";
import { Diffs, type RefRow } from "vanish-native";
import { Button, cx, focusKeys, focusRing, Icon, phone, Popover, ScrollArea, SearchInput, Switch, tooltip } from "../../ui";

type Line = { name: string | null; label: string; row: RefRow | null };

export function BasePicker(props: { server: string; folder: string; chosen: string | null; shown: string; onChoose: (base: string | null) => void }) {
  const open = signal(false);
  return (
    <Popover
      open={open()}
      onOpenChange={open.set}
      padding="none"
      align="start"
      trigger={
        <Button
          variant="ghost-muted"
          size="xs"
          class="min-w-9 max-w-48 shrink"
          trailingIcon="chevron-down"
          label={props.shown || "Automatic"}
          accessibilityLabel={`Change comparison target. Currently ${props.shown || "automatic"}`}
          expanded={open()}
        />
      }
    >
      <Refs
        server={props.server}
        folder={props.folder}
        chosen={props.chosen}
        onChoose={(base, close) => {
          props.onChoose(base);
          if (close) open.set(false);
        }}
      />
    </Popover>
  );
}

function Refs(props: { server: string; folder: string; chosen: string | null; onChoose: (base: string | null, close: boolean) => void }) {
  const query = signal("");
  const found = signal<RefRow[] | null>(null);
  const failure = signal<string | null>(null);
  const at = signal(0);
  effect(() => {
    const text = query();
    let current = true;
    Diffs.refs(props.server, props.folder, text).then(
      (rows) => {
        if (!current) return;
        failure.set(null);
        found.set(rows);
        at.set(0);
      },
      (error) => current && failure.set(String(error instanceof Error ? error.message : error)),
    );
    return () => (current = false);
  });
  const lines = computed<Line[]>(() => [
    ...(query().trim() ? [] : [{ name: null, label: "Automatic", row: null }]),
    ...(found() ?? []).map((row) => ({ name: row.name, label: row.name, row })),
  ]);
  const isChosen = (line: Line) => props.chosen === line.name || (line.row?.remote != null && props.chosen === line.row.remote);
  const move = (step: number) => at.set(Math.min(untracked(lines).length - 1, Math.max(0, untracked(at) + step)));
  const keys = focusKeys(
    {
      down: () => move(1),
      up: () => move(-1),
      enter: () => {
        const line = untracked(lines)[untracked(at)];
        if (line) props.onChoose(line.name, true);
      },
    },
    { repeat: true },
  );
  return (
    <View class="w-72">
      <View class="p-1.5" {...keys}>
        <SearchInput autoFocus size="compact" accessibilityLabel="Search refs" placeholder="Search refs..." value={query()} onChange={query.set} />
      </View>
      <View class="flex-row items-center justify-between px-3 pb-1">
        <Text class="text-3xs font-medium uppercase text-muted-foreground">Branch</Text>
        <Text class="text-3xs font-medium uppercase text-muted-foreground">Remote</Text>
      </View>
      <ScrollArea class="max-h-64" contentClass="px-1 pb-1">
        <Each of={lines()} key={(line) => line.name ?? ""}>
          {(line, index) => (
            <View class={cx("min-h-7 flex-row items-center gap-2 rounded-md pr-2 hover:bg-accent", at() === index() && "bg-accent")}>
              <Row
                class={cx("min-h-7 min-w-0 flex-1 flex-row items-center gap-2 rounded-md px-2", phone("min-h-12"), focusRing)}
                selected={isChosen(line())}
                accessibilityLabel={line().label}
                onPress={() => props.onChoose(line().name, true)}
              >
                <Text class="min-w-0 flex-1 truncate text-xs text-popover-foreground">{line().label}</Text>
                <If when={isChosen(line())}>
                  <Icon name="check" size="xs" tone="foreground" />
                </If>
              </Row>
              <If when={line().row?.remote}>
                {(remote) => (
                  <Switch
                    accessibilityLabel={`Use remote version of ${line().label}`}
                    checked={props.chosen === remote()}
                    onChange={(on) => props.onChoose(on ? remote() : line().name, false)}
                  />
                )}
              </If>
              <If when={line().row?.remoteOnly && !line().row?.remote}>
                <View accessible accessibilityLabel="Remote only" tooltip={tooltip("Remote only")}>
                  <Icon name="cloud-download" size="xs" />
                </View>
              </If>
            </View>
          )}
        </Each>
        <If when={failure()}>{(message) => <Text class="px-2 py-3 text-xs text-destructive-foreground">{message()}</Text>}</If>
        <If when={!failure() && found() !== null && lines().length === 0}>
          <Text class="px-2 py-3 text-xs text-muted-foreground">No matching refs.</Text>
        </If>
      </ScrollArea>
    </View>
  );
}
