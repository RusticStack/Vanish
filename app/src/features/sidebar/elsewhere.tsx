// A project of one server goes to another: its repository is cloned there, and files Git ignores are taken along.
import { List, signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Elsewhere, Live, type ElsewhereFiles, type ElsewhereStart } from "vanish-native";
import { client } from "../../shell/api";
import { Button, CheckMark, cx, Dialog, Field, focusRing, Icon, Input, onPhone, phone, Tabs } from "../../ui";
import { fixtureElsewhere } from "./add-fixture";
import { bringFiles } from "./clones";

interface Place {
  server: string;
  projectId: string;
}

let data: typeof Elsewhere | null = null;
const elsewhere = () => (data ??= Live.fixtures() ? fixtureElsewhere() : Elsewhere);
const reason = (error: unknown) => (error instanceof Error ? error.message : String(error));
const counted = (count: number) => `${count} ${count === 1 ? "file" : "files"}`;
// The server lists as many at once.
const MOST = 200;
const REST = 120;
const ROW = onPhone() ? 48 : 28;

function Side(props: { label: string; folder: string }) {
  return (
    <View class="min-w-0 flex-1 gap-1">
      <View class="flex-row items-center gap-1.5">
        <Icon name="monitor" size="sm" />
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{props.label}</Text>
      </View>
      <Text class="truncate font-mono text-xs text-muted-foreground">{props.folder}</Text>
    </View>
  );
}

/** What adding `from` to a server begins with; null for a project without a Git remote. */
export const startElsewhere = (from: Place, to: string) => elsewhere().start(from.server, from.projectId, to);

export function ElsewhereDialog(props: { from: Place; to: string; start: ElsewhereStart; onAdded: (project: Place, cloning: boolean) => void; onClose: () => void }) {
  const { from, to, start } = untracked(() => ({ from: props.from, to: props.to, start: props.start }));
  const label = untracked(() => client().connections().find((one) => one.server === to)?.label ?? "the other computer");
  const address = signal(start.address);
  const folder = signal(start.into);
  const query = signal("");
  /** All of them, or null while the server looks. */
  const all = signal<ElsewhereFiles | null>(null);
  const shown = signal<ElsewhereFiles | null>(null);
  const unread = signal<string | null>(null);
  const chosen = signal<ReadonlySet<string>>(new Set());
  const busy = signal(false);
  const problem = signal<string | null>(null);
  let asked = 0;
  let timer: number | null = null;

  const look = async () => {
    const turn = ++asked;
    const wanted = untracked(query).trim();
    unread.set(null);
    try {
      const found = await elsewhere().files(from.server, from.projectId, wanted);
      if (turn !== asked) return;
      shown.set(found);
      if (wanted || untracked(all)) return;
      all.set(found);
      chosen.set(new Set(found.files.filter((file) => file.wanted && !file.tooLarge).map((file) => file.path)));
    } catch (error) {
      if (turn === asked) unread.set(reason(error));
    }
  };
  const search = (text: string) => {
    query.set(text);
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => void look(), REST);
  };
  void look();

  const able = () => (shown()?.files ?? []).filter((file) => !file.tooLarge);
  const hasAll = () => able().every((file) => chosen().has(file.path));
  const isFull = () => chosen().size >= MOST;
  const choose = (paths: readonly string[], on: boolean) => {
    const next = new Set(untracked(chosen));
    for (const path of paths) {
      if (!on) next.delete(path);
      else if (next.size < MOST) next.add(path);
    }
    chosen.set(next);
  };

  // Sent before the list is there, the usual files would stay behind without a word.
  const ready = () => all() !== null || unread() !== null;
  const submit = async () => {
    if (!untracked(ready) || untracked(busy)) return;
    busy.set(true);
    problem.set(null);
    try {
      const files = [...untracked(chosen)];
      const projectId = await elsewhere().cloneTo(from.server, from.projectId, to, { address: untracked(address), folder: untracked(folder), files });
      if (files.length > 0) void bringFiles(to, projectId, label, () => elsewhere().bringFiles(to, projectId));
      props.onAdded({ server: to, projectId }, true);
      props.onClose();
    } catch (error) {
      problem.set(reason(error));
      busy.set(false);
    }
  };

  return (
    <Dialog
      open
      size="lg"
      title="Add to another computer"
      description={`Clone ${start.name} and bring the local files Git does not track.`}
      dismissible={!busy()}
      onOpenChange={(open) => !open && props.onClose()}
      footer={
        <>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={() => props.onClose()} />
          <Button label={`Clone to ${label}`} loading={busy()} disabled={!ready()} onPress={() => void submit()} />
        </>
      }
    >
      <View class="flex-row items-center gap-3">
        <Side label={start.server} folder={start.folder} />
        <View class="items-center gap-0.5">
          <Text class="text-xs text-muted-foreground">git clone</Text>
          <Icon name="arrow-right" size="sm" />
          <Text class="text-xs text-muted-foreground">{chosen().size === 0 ? "no files" : `+ ${counted(chosen().size)}`}</Text>
        </View>
        <Side label={label} folder={folder()} />
      </View>
      <View class="gap-1.5">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="text-sm font-medium text-foreground">Clone over</Text>
          <If when={start.ways.length > 0}>
            <Tabs variant="segmented" accessibilityLabel="Clone over" value={address()} tabs={start.ways.map((way) => ({ value: way.address, label: way.label }))} onChange={address.set} />
          </If>
        </View>
        <Text class="truncate font-mono text-xs text-muted-foreground">{address()}</Text>
      </View>
      <Field label={`Folder on ${label}`} error={problem() ?? undefined}>
        <Input accessibilityLabel={`Folder on ${label}`} autoFocus value={folder()} onChange={folder.set} onSubmit={() => void submit()} />
      </Field>
      <View class="gap-1.5">
        <View class="min-h-7 flex-row items-center gap-2">
          <Text class="flex-1 text-sm font-medium text-foreground">Copy ignored files</Text>
          <If when={able().length > 0}>
            <Text class="text-xs text-muted-foreground">{`${chosen().size} of ${all()?.files.length ?? 0}${all()?.more ? "+" : ""}`}</Text>
            <Button variant="ghost" size="xs" label={hasAll() ? "None" : "All"} accessibilityLabel={hasAll() ? "Copy none of them" : "Copy all of them"} onPress={() => choose(untracked(able).map((file) => file.path), !untracked(hasAll))} />
          </If>
        </View>
        <If when={all()?.more}>
          <Input size="sm" icon="search" accessibilityLabel="Search ignored files" placeholder="Search ignored files" value={query()} onChange={search} />
        </If>
        <If
          when={(shown()?.files.length ?? 0) > 0 && unread() === null}
          else={
            <View class="flex-row items-center gap-2">
              <Text class={cx("min-w-0 flex-1 text-xs", unread() ? "text-destructive-foreground" : "text-muted-foreground")}>
                {unread() ?? (!shown() ? "Finding ignored files…" : query().trim() ? "No ignored files match." : "No ignored files to copy.")}
              </Text>
              <If when={unread()}>
                <Button variant="outline" size="xs" label="Try again" onPress={() => void look()} />
              </If>
            </View>
          }
        >
          <List each={shown()?.files ?? []} keyExtractor={(file) => file.path} estimatedItemSize={ROW} style={{ height: Math.min(6.5, shown()?.files.length ?? 0) * ROW + 10 }} class="rounded-lg border border-border" contentClass="p-1" accessibilityLabel="Ignored files">
            {(file) => {
              const isOn = () => chosen().has(file().path);
              return (
                <Press
                  class={cx("h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent/50 disabled:opacity-64", phone("h-12"), focusRing)}
                  role="checkbox"
                  accessibilityState={{ checked: isOn() }}
                  accessibilityLabel={`${file().path}, ${file().size}`}
                  disabled={file().tooLarge || (isFull() && !isOn())}
                  onPress={() => choose([untracked(file).path], !untracked(isOn))}
                >
                  <CheckMark checked={isOn()} />
                  <Text class="min-w-0 flex-1 truncate font-mono text-xs text-foreground">{file().path}</Text>
                  <Text class="shrink-0 text-xs text-muted-foreground">{file().size}</Text>
                </Press>
              );
            }}
          </List>
        </If>
        <If when={shown()?.more && unread() === null}>
          <Text class="text-xs text-muted-foreground">{`Showing the first ${counted(shown()?.files.length ?? 0)}. Search to find the rest.`}</Text>
        </If>
        <Text class="text-xs text-muted-foreground">Files are copied after the clone finishes. Folders Git ignores whole, like node_modules, are left out.</Text>
      </View>
    </Dialog>
  );
}
