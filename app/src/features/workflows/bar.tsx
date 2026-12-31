// What the bar above the Workflows page shows: where it is, and what can be done there.
import { batch, Clipboard, signal, Text, untracked, View, windowSize } from "nsh";
import { client } from "../../shell/api";
import { editorEntries } from "../../shell/files";
import { Button, ContextMenu, Menu, onPhone, Select, Tabs, toast, type MenuEntry } from "../../ui";
import { openedFile, type OpenFile } from "./files";
import { TextCrumb } from "./parts";
import { pickServer, place, scope, server, type Scope } from "./state";

const EVERYWHERE = "";

function Servers() {
  const all = () => client().connections();
  const files = () => place().name === "files";
  const everywhere = () => {
    const at = place();
    return at.name === "files" && at.everywhere;
  };
  return (
    <If when={all().length > 1 && place().name !== "file"}>
      <Select
        size="compact"
        class="min-w-32"
        accessibilityLabel="Environment"
        options={[...(files() ? [{ value: EVERYWHERE, label: "All servers" }] : []), ...all().map((connection) => ({ value: connection.server, label: connection.label }))]}
        value={everywhere() ? EVERYWHERE : server()}
        onChange={(picked) =>
          batch(() => {
            if (untracked(files)) place.set({ name: "files", everywhere: picked === EVERYWHERE });
            if (picked !== EVERYWHERE) pickServer(picked);
          })
        }
      />
    </If>
  );
}

function FileActions(props: { file: OpenFile; compact: boolean }) {
  const draft = () => props.file.draft;
  const status = () => {
    if (draft().queued()) return "Waiting for connection";
    if (props.file.away()) return "Not connected";
    if (draft().saving()) return "Checking…";
    if (draft().dirty()) return "Unsaved changes";
    return draft().running() ? "Saved and running" : "";
  };
  const locked = () => draft().saving() || props.file.away();
  const unavailable = () => !draft().dirty() || draft().saving() || draft().queued() || (props.file.away() && draft().stale());
  return (
    <>
      <If when={!props.compact}>
        <Text class="shrink-0 text-xs text-muted-foreground" role="status">{status()}</Text>
        <If when={draft().dirty()}>
          <Button size="sm" variant="ghost" label="Discard changes" disabled={draft().saving()} onPress={props.file.discard} />
        </If>
        <If when={props.file.saved()}>
          <Button size="sm" variant="ghost" label="Delete" disabled={locked()} onPress={props.file.remove} />
        </If>
      </If>
      <Button size="sm" label={props.compact && draft().queued() ? "Queued" : "Save"} hint="Save" keys="mod+s" disabled={unavailable()} onPress={props.file.save} />
      <If when={props.compact && (draft().dirty() || props.file.saved())}>
        <Menu
          align="end"
          trigger={<Button variant="ghost" size="icon-sm" icon="ellipsis" accessibilityLabel="File actions" />}
          items={[
            !!status() && { note: status() },
            draft().dirty() && { label: "Discard changes", disabled: draft().saving(), onSelect: props.file.discard },
            props.file.saved() && { label: "Delete", destructive: true, disabled: locked(), onSelect: props.file.remove },
          ]}
        />
      </If>
    </>
  );
}

export function WorkflowsBar() {
  const compact = signal(onPhone() || windowSize().width < 760);
  const runs = () => place().name === "runs";
  const file = () => {
    const at = place();
    return at.name === "file" ? at : null;
  };
  const menu = (name: string): MenuEntry[] => {
    const open = openedFile();
    const editors = open?.saved() ? editorEntries(open.server, open.path(), {}) : [];
    return [
      editors.length > 0 && { label: "Open with", icon: "square-arrow-out-up-right", items: editors },
      { label: "Copy path", icon: "copy", onSelect: () => void copyPath(open?.path() ?? name) },
    ];
  };
  const copyPath = async (path: string) => {
    if ((await Clipboard.writeText(path)) === "failed") toast({ type: "error", title: "Failed to copy" });
  };
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-2" onLayout={(event) => compact.set(onPhone() || event.bounds.size.width < 760)}>
      <If when={!compact() || !file()}>
        <TextCrumb label="Workflows" current={runs()} onPress={() => place.set({ name: "runs" })} />
        <If when={!runs()}><Text class="text-sm text-muted-foreground">/</Text></If>
      </If>
      <If when={!runs()}>
        <TextCrumb label="Definitions" current={!file()} onPress={() => place.update((at) => (at.name === "file" ? { name: "files", everywhere: at.everywhere } : at))} />
      </If>
      <If when={file()}>
        {(at) => (
          <>
            <Text class="text-sm text-muted-foreground">/</Text>
            <ContextMenu
              items={menu(at().file)}
              trigger={<Text class="min-w-0 shrink truncate font-mono text-sm text-foreground">{at().file}</Text>}
            />
          </>
        )}
      </If>
      <View class="flex-1" />
      <Servers />
      <If when={runs()}>
        <Tabs
          accessibilityLabel="How to show workflows"
          tabs={[{ value: "needsYou", label: "Needs you" }, { value: "all", label: "All runs" }]}
          value={scope()}
          onChange={(next) => scope.set(next as Scope)}
        />
        <Button
          size={onPhone() ? "icon-sm" : "sm"}
          variant={onPhone() ? "ghost" : "outline"}
          icon="file-code"
          label={onPhone() ? undefined : "Definitions"}
          accessibilityLabel="Definitions"
          onPress={() => place.set({ name: "files", everywhere: false })}
        />
      </If>
      <If when={file() && openedFile()}>{(open) => <FileActions file={open()} compact={compact()} />}</If>
    </View>
  );
}
