// Every command with its shortcuts, and changing them. They are kept by the servers, in keybindings.json.
import { cleanup, computed, keymap, List, signal, Text, untracked, View, type ViewRef } from "nsh";
import type { KeyRule } from "vanish-native";
import { attempt, client } from "../../shell/api";
import { Badge, Button, Combobox, cx, EmptyState, Icon, Kbd, Menu, Popover, SearchInput, SettingsGroup, SettingsRow, ShortcutInput } from "../../ui";
import { errorText } from "./asked";
import { assignable, clashes, isUnassigned, keyGroups, keyRows, matching, type KeyRow } from "./keybindings/rows";
import { keybindingSearch } from "./keybindings/search";
import { WhenEditor } from "./keybindings/when-editor";
import { PageColumn } from "./page";
import { ScopeBar } from "./ScopeBar";
import { serverName } from "./scope";
import { serversInView, serverValue } from "./servers";
import { settingsData } from "./source";

/** The row being changed. It stays, with what was entered, until it is saved or given up. */
interface Draft {
  id: string;
  keys: string;
  when: string;
  recording: boolean;
  saving: boolean;
  error: string | null;
}

const rule = (command: string, keys: string, when: string): KeyRule => ({ command, keys, when: when === "" ? null : when });
const ruleOf = (row: KeyRow) => rule(row.command, row.keys, row.when);
const keyText = (keys: string) => {
  try {
    return keymap.label(keys);
  } catch {
    return keys;
  }
};

const writable = () => serversInView().filter((server) => server.connected).map((server) => server.server);
const everywhere = (change: (server: string) => Promise<void>) => Promise.all(untracked(writable).map(change));

function useEditor(rows: () => readonly KeyRow[]) {
  const draft = signal<Draft | null>(null);
  const start = (row: KeyRow, patch: Partial<Draft> = {}) => {
    // A shortcut given to an unassigned row works where the default did.
    const when = isUnassigned(row) ? (row.original?.when ?? "") : row.when;
    draft.set({ id: row.id, keys: isUnassigned(row) ? "" : row.keys, when, recording: false, saving: false, error: null, ...patch });
  };
  const patch = (change: Partial<Draft>) => draft.update((now) => now && { ...now, ...change });
  const save = async (row: KeyRow) => {
    const now = untracked(draft);
    if (!now || now.id !== row.id || now.keys === "") return;
    if (now.keys === row.keys && now.when === row.when) return draft.set(null);
    patch({ saving: true, error: null });
    try {
      await everywhere((server) => settingsData().Keybindings.save(server, rule(row.command, now.keys, now.when), row.keys === "" ? null : ruleOf(row)));
      draft.set(null);
    } catch (error) {
      patch({ saving: false, error: errorText(error) });
    }
  };
  return {
    of: (row: KeyRow) => (draft()?.id === row.id ? draft() : null),
    record: (row: KeyRow) => start(row, { recording: true }),
    /** The recorder lost the keyboard without a new shortcut. */
    stop: (row: KeyRow) => {
      const now = untracked(draft);
      if (now?.id === row.id && now.recording && !now.saving && now.error === null) draft.set(null);
    },
    recorded: (row: KeyRow, keys: string) => {
      if (keys === "") return void unassign(row);
      patch({ keys, recording: false });
      void save(row);
    },
    when: (row: KeyRow, when: string) => {
      start(row, { when });
      void save(row);
    },
    save,
    cancel: () => draft.set(null),
    clashes: (row: KeyRow) => {
      const now = draft();
      return now?.id === row.id && !now.recording ? clashes(rows(), now.keys, now.when, row.id) : row.clashes;
    },
  };
}

type Editor = ReturnType<typeof useEditor>;

const reset = (row: KeyRow) =>
  void attempt(
    "Could not reset the shortcut",
    everywhere((server) => settingsData().Keybindings.save(server, rule(row.command, row.original!.keys, row.original!.when ?? ""), ruleOf(row))),
  );

/** A default stays in the file, with a condition that never holds; one of the user's own goes. */
const unassign = (row: KeyRow) =>
  attempt(
    "Could not remove the shortcut",
    everywhere((server) =>
      row.source === "default" ? settingsData().Keybindings.save(server, rule(row.command, row.keys, "false"), ruleOf(row)) : settingsData().Keybindings.remove(server, ruleOf(row)),
    ),
  );

function When(props: { when: string; label: string; disabled: boolean; onChange: (when: string) => void }) {
  const open = signal(false);
  let next: string | null = null;
  let valid = true;
  const close = (opened: boolean) => {
    open.set(opened);
    if (opened || next === null) return;
    const when = next;
    next = null;
    if (valid && when !== untracked(() => props.when)) props.onChange(when);
  };
  return (
    <Popover
      width="lg"
      open={open()}
      onOpenChange={close}
      trigger={
        <Button
          variant={props.when ? "ghost" : "ghost-muted"}
          size="micro"
          class="min-w-0 shrink font-mono"
          trailingIcon="chevron-down"
          disabled={props.disabled}
          label={props.when || "Always"}
          accessibilityLabel={`When ${props.label} works: ${props.when || "always"}. Change it`}
        />
      }
    >
      <WhenEditor
        value={props.when}
        onChange={(when) => {
          next = when;
        }}
        onValid={(now) => {
          valid = now;
        }}
      />
      <Button size="sm" class="self-end" label="Done" onPress={() => close(false)} />
    </Popover>
  );
}

const focusNow = (node: ViewRef) => queueMicrotask(() => node.focus());

function ShortcutRow(props: { row: KeyRow; editor: Editor; locked: boolean }) {
  const row = () => props.row;
  const draft = () => props.editor.of(row());
  const none = () => isUnassigned(row());
  const clash = () => props.editor.clashes(row());
  const menu = () => [
    row().source === "custom" && row().original !== null && { label: "Reset to default", icon: "undo-2" as const, onSelect: () => reset(row()) },
    !none() && row().source === "default" && { label: "Unassign", icon: "x" as const, destructive: true, onSelect: () => void unassign(row()) },
    !none() && (row().source === "custom" || row().source === "project") && { label: "Remove", icon: "trash-2" as const, destructive: true, onSelect: () => void unassign(row()) },
  ];
  // Which controls stand there. The row and its draft are new objects with every change.
  const lead = computed(() => (draft()?.error ? "failed" : menu().some(Boolean) && !props.locked ? "menu" : "none"));
  const input = computed(() => (row().source === "app" ? "fixed" : draft()?.recording ? "keys" : "button"));
  const about = computed(() => (row().source === "app" ? "fixed" : none() && !draft() ? "none" : "when"));
  return (
    <SettingsRow
      title={row().label}
      mark={row().source === "custom" || row().source === "project" ? <Badge class="self-center" variant="outline" label={row().source === "custom" ? "Custom" : "Project"} /> : null}
      note={
        <View class="gap-0.5">
          {about() === "fixed" ? (
            <Text class="text-xs text-muted-foreground">Always the same. It cannot be changed.</Text>
          ) : about() === "none" ? (
            <Text class="text-xs text-muted-foreground">No shortcut.</Text>
          ) : (
            <View class="flex-row items-center gap-1">
              <Text class="text-xs text-muted-foreground">When</Text>
              <When when={draft()?.when ?? row().when} label={row().label} disabled={props.locked} onChange={(when) => props.editor.when(row(), when)} />
            </View>
          )}
          <If when={clash().length > 0}>
            <Text class="text-xs text-warning-foreground">{`Also used by ${clash().slice(0, 3).join(", ")}${clash().length > 3 ? " and more" : ""}. Where both apply, the newest rule wins.`}</Text>
          </If>
          <If when={draft()?.error}>
            <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">
              {`Not saved: ${draft()!.error}`}
            </Text>
          </If>
        </View>
      }
    >
      <View class="flex-row items-center gap-1.5">
        {lead() === "failed" ? (
          <>
            <Button size="sm" label="Try again" onPress={() => void props.editor.save(row())} />
            <Button variant="outline" size="sm" label="Cancel" onPress={props.editor.cancel} />
          </>
        ) : lead() === "menu" ? (
          <Menu trigger={<Button variant="ghost-muted" size="icon-sm" icon="ellipsis" accessibilityLabel={`More for ${row().label}${none() ? "" : ` ${keyText(row().keys)}`}`} />} items={menu()} />
        ) : null}
        {input() === "fixed" ? (
          <Kbd keys={row().keys} />
        ) : input() === "keys" ? (
          <ShortcutInput
            ref={focusNow}
            value=""
            placeholder="Press the keys"
            accessibilityLabel={`New shortcut for ${row().label}`}
            onChange={(keys) => props.editor.recorded(row(), keys)}
            onBlur={() => props.editor.stop(row())}
          />
        ) : (
          <Button
            variant="ghost"
            size="sm"
            disabled={props.locked}
            loading={draft()?.saving}
            hint="Change the shortcut"
            accessibilityLabel={`Shortcut of ${row().label}: ${none() && !draft() ? "none" : keyText(draft()?.keys ?? row().keys)}. Change it`}
            onPress={() => props.editor.record(row())}
          >
            {none() && !draft() ? <Text class="text-xs text-muted-foreground">Unassigned</Text> : <Kbd keys={draft()?.keys ?? row().keys} />}
          </Button>
        )}
      </View>
    </SettingsRow>
  );
}

function NewShortcut(props: { rows: readonly KeyRow[]; onDone: () => void }) {
  const command = signal<string | null>(null);
  const keys = signal("");
  const when = signal("");
  const saving = signal(false);
  const error = signal<string | null>(null);
  const clash = () => (command() ? clashes(props.rows, keys(), when(), "") : []);
  const shortcuts = (id: string) =>
    props.rows.filter((row) => row.command === id && !isUnassigned(row)).map((row) => keyText(row.keys)).join(", ") || undefined;
  const save = async () => {
    saving.set(true);
    error.set(null);
    try {
      await everywhere((server) => settingsData().Keybindings.save(server, rule(untracked(command)!, untracked(keys), untracked(when)), null));
      props.onDone();
    } catch (reason) {
      error.set(errorText(reason));
    }
    saving.set(false);
  };
  return (
    <SettingsRow
      title="New keybinding"
      note={
        <View class="gap-0.5">
          <View class="flex-row items-center gap-1">
            <Text class="text-xs text-muted-foreground">When</Text>
            <When when={when()} label="the new shortcut" disabled={saving()} onChange={when.set} />
          </View>
          <If when={clash().length > 0}><Text class="text-xs text-warning-foreground">{`Also used by ${clash().slice(0, 3).join(", ")}. Where both apply, the newest rule wins.`}</Text></If>
          <If when={error()}><Text class="text-xs text-destructive-foreground">{`Not saved: ${error()}`}</Text></If>
        </View>
      }
    >
      <View class="flex-row flex-wrap items-center gap-2">
        <Combobox
          class="w-64"
          accessibilityLabel="Command"
          placeholder="Command"
          empty="No command has this name"
          options={assignable(props.rows).map(({ command: value, label }) => ({ value, label, description: shortcuts(value) }))}
          value={command()}
          onChange={command.set}
        />
        <ShortcutInput class="w-32" value={keys()} placeholder="Press the keys" accessibilityLabel="Keys of the new shortcut" onChange={keys.set} />
        <Button size="sm" label="Save" loading={saving()} disabled={command() === null || keys() === ""} onPress={() => void save()} />
        <Button variant="outline" size="sm" label="Cancel" disabled={saving()} onPress={props.onDone} />
      </View>
    </SettingsRow>
  );
}

/** A line of the page: the title of a group, or a shortcut in it. */
interface Line {
  key: string;
  title: string;
  row?: KeyRow;
  first?: boolean;
  last?: boolean;
}

export function KeybindingsPage() {
  const query = keybindingSearch;
  cleanup(() => query.set(""));
  const adding = signal(false);
  const shown = () => (writable()[0] ?? serversInView()[0]?.server ?? "");
  const state = serverValue(settingsData().Keybindings, shown);
  const all = computed(() => keyRows(state()?.rules.map((entry) => ({ command: entry.command, keys: entry.keys, when: entry.when ?? undefined })) ?? null));
  const editor = useEditor(all);
  const locked = () => writable().length === 0;
  const lines = computed<readonly Line[]>(() =>
    keyGroups(matching(all(), query(), keyText)).flatMap(({ title, rows }) => [{ key: title, title }, ...rows.map((row, index) => ({ key: row.id, title, row, first: index === 0, last: index === rows.length - 1 }))]),
  );
  return (
    <PageColumn>
      <ScopeBar projects={false} />
      <SettingsGroup title="Keybindings">
        <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
          <SearchInput class="min-w-48 flex-1" accessibilityLabel="Search keybindings" placeholder="Search keybindings" value={query()} onChange={query.set} />
          <Button variant="outline" icon="plus" label="Add keybinding" disabled={locked() || adding()} onPress={() => adding.set(true)} />
          <Button
            variant="outline"
            size="icon"
            icon="file-json"
            hint="Open keybindings.json"
            accessibilityLabel="Open keybindings.json"
            disabled={locked()}
            onPress={() => void attempt("Could not open keybindings.json", settingsData().Keybindings.open(untracked(shown)))}
          />
        </View>
        <If when={locked()}><SettingsRow title="Shortcuts cannot be changed now" description={client().connections().length === 0 ? "Connect to a server first." : `${serverName(shown())} is away.`} /></If>
        <Each of={state()?.problems ?? []} key={(problem) => problem}>
          {(problem) => (
            <View class="flex-row items-center gap-2 border-t border-border px-4 py-2.5">
              <Icon name="triangle-alert" size="sm" tone="warning" />
              <Text class="min-w-0 flex-1 text-xs text-warning-foreground">{problem()}</Text>
            </View>
          )}
        </Each>
        <If when={adding()}>
          <NewShortcut rows={all()} onDone={() => adding.set(false)} />
        </If>
      </SettingsGroup>
      {/* One list for all groups: a list for each would draw the first rows of every group at once. */}
      <List each={lines()} viewport="parent" estimatedItemSize={71} keyExtractor={(line) => line.key} accessibilityLabel="Keybindings">
        {(line, index) => (
          <If when={line().row} else={<Text class={cx("px-4 pb-3 text-base font-semibold text-foreground", index() > 0 && "pt-8")} role="header">{line().title}</Text>}>
            <View class={cx("border-x border-t border-border bg-card", line().first && "rounded-t-2xl", line().last && "rounded-b-2xl border-b")}>
              <ShortcutRow row={line().row!} editor={editor} locked={locked()} />
            </View>
          </If>
        )}
      </List>
      <If when={lines().length === 0}>
        <EmptyState icon="search" title="No keybindings match your search" actions={<Button variant="outline" size="sm" label="Clear search" onPress={() => query.set("")} />} />
      </If>
    </PageColumn>
  );
}
