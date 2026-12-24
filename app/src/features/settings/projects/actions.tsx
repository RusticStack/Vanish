// The commands a project offers above a chat, and the ones every project starts with.
import { signal, Text, untracked, View } from "nsh";
import type { ActionDraft, ActionField, ActionIcon, ActionRow } from "vanish-native";
import { attempt, confirm } from "../../../shell/api";
import { Badge, Button, cx, Dialog, Field, Icon, Input, Kbd, Menu, Popover, ScrollArea, SettingsGroup, SettingsRow, ShortcutInput, Switch, type IconName } from "../../../ui";
import { errorText } from "../asked";
import { LoadingRows } from "../servers";
import { settingsData } from "../source";
import { projectValue } from "./use";

export const actionIcons: Record<ActionIcon, { name: IconName; label: string }> = {
  play: { name: "play", label: "Play" },
  test: { name: "flask-conical", label: "Test" },
  lint: { name: "list-checks", label: "Lint" },
  configure: { name: "wrench", label: "Configure" },
  build: { name: "hammer", label: "Build" },
  debug: { name: "bug", label: "Debug" },
};

const empty: ActionDraft = { name: "", command: "", icon: "play", keys: "", onWorktree: false, waits: false, onSettle: false, stopOnSettle: false, preview: "", openPreview: false };

type Switches = { [Key in keyof ActionDraft]: ActionDraft[Key] extends boolean ? Key : never }[keyof ActionDraft];
const switches: readonly { key: Switches; label: string; off?: (draft: ActionDraft) => boolean }[] = [
  { key: "onWorktree", label: "Run by itself when a worktree is created" },
  { key: "waits", label: "Wait for it to finish before the agent starts", off: (draft) => !draft.onWorktree },
  { key: "onSettle", label: "Run in the thread's worktree when the thread settles" },
  { key: "stopOnSettle", label: "Stop this action when the thread settles" },
  { key: "openPreview", label: "Open the preview when this action runs", off: (draft) => draft.preview.trim() === "" },
];

interface ActionDialogProps {
  server: string;
  /** Null: the default list of the server. */
  project: string | null;
  /** Null makes a new one. */
  id: string | null;
  /** What a new one starts with, and why it could not be saved as it is. */
  draft?: ActionDraft;
  error?: string;
  onClose: () => void;
}

function ActionForm(props: ActionDialogProps & { first: ActionDraft }) {
  const actions = settingsData().ProjectActions;
  const { id, first } = props;
  const draft = signal<ActionDraft>(first);
  const tried = signal(false);
  const saving = signal(false);
  const failure = signal<string | null>(props.error ?? null);
  const picking = signal(false);
  const change = (next: Partial<ActionDraft>) => draft.update((now) => ({ ...now, ...next }));
  const problem = () => (tried() ? actions.problem(draft()) : null);
  const at = (field: ActionField) => (problem()?.field === field ? problem()!.text : undefined);
  const submit = async () => {
    tried.set(true);
    const now = untracked(draft);
    if (untracked(saving) || actions.problem(now)) return;
    saving.set(true);
    failure.set(null);
    try {
      await actions.save(props.server, props.project, id, now);
      props.onClose();
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  const remove = async () => {
    if (!(await confirm({ title: `Delete the action ${first.name}?`, description: "This cannot be undone.", confirmLabel: "Delete action", destructive: true }))) return;
    if (await attempt("Could not delete the action", actions.remove(props.server, props.project, id!))) props.onClose();
  };
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={id ? "Edit action" : "Add action"}
      description="A command you run from the bar above a chat, or with a shortcut."
      footer={
        <>
          <If when={id !== null}>
            <Button variant="destructive-outline" label="Delete" disabled={saving()} onPress={() => void remove()} />
            <View class="flex-1" />
          </If>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label={id ? "Save changes" : "Save action"} loading={saving()} onPress={() => void submit()} />
        </>
      }
    >
      <ScrollArea class="max-h-128 min-h-0 shrink" contentClass="gap-4 px-1 pb-1">
        <Field label="Name" error={at("name")}>
          <View class="flex-row items-center gap-2">
            <Popover
              open={picking()}
              onOpenChange={picking.set}
              trigger={
                <Button variant="outline" size="icon" accessibilityLabel={`Icon: ${actionIcons[draft().icon].label}. Change it`}>
                  <Icon name={actionIcons[draft().icon].name} tone="foreground" />
                </Button>
              }
            >
              <View class="w-64 flex-row flex-wrap gap-2 py-1" role="group" accessibilityLabel="Icon">
                {(Object.keys(actionIcons) as ActionIcon[]).map((icon) => (
                  <Button
                    variant={draft().icon === icon ? "secondary" : "ghost"}
                    size="sm"
                    class="w-30 justify-start"
                    icon={actionIcons[icon].name}
                    label={actionIcons[icon].label}
                    selected={draft().icon === icon}
                    onPress={() => {
                      change({ icon });
                      picking.set(false);
                    }}
                  />
                ))}
              </View>
            </Popover>
            <Input class="min-w-0 flex-1" accessibilityLabel="Name" placeholder="Test" value={draft().name} autoFocus={id === null} invalid={at("name") !== undefined} onChange={(name) => change({ name })} />
          </View>
        </Field>
        <Field label="Shortcut" error={at("keys")} help="It works in every project of this server that has this action.">
          <View class="flex-row items-center gap-2">
            <ShortcutInput class="min-w-0 flex-1" accessibilityLabel="Shortcut" placeholder="Press the keys" value={draft().keys} onChange={(keys) => change({ keys })} />
            <If when={draft().keys !== ""}>
              <Button variant="ghost-muted" size="icon-sm" icon="x" accessibilityLabel="Remove the shortcut" hint="Remove the shortcut" onPress={() => change({ keys: "" })} />
            </If>
          </View>
        </Field>
        <Field label="Command" error={at("command")}>
          <Input multiline accessibilityLabel="Command" placeholder="bun test" value={draft().command} invalid={at("command") !== undefined} onChange={(command) => change({ command })} />
        </Field>
        <Field label="Preview address (optional)" error={at("preview")} help="Opens in the preview of the app when this action runs.">
          <Input accessibilityLabel="Preview address" placeholder="http://localhost:5173" value={draft().preview} invalid={at("preview") !== undefined} onChange={(preview) => change({ preview })} />
        </Field>
        <View class="rounded-xl border border-border">
          {switches.map(({ key, label, off }) => (
            <View class={cx("min-h-10 flex-row items-center gap-3 border-t border-border px-3 py-1.5 first:border-t-0", off?.(draft()) && "opacity-64")}>
              <Text class="min-w-0 flex-1 text-sm text-foreground">{label}</Text>
              <Switch accessibilityLabel={label} checked={draft()[key] && !off?.(draft())} disabled={off?.(draft()) ?? false} onChange={(checked) => change({ [key]: checked })} />
            </View>
          ))}
        </View>
        <If when={failure()}>
          <Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{`Not saved: ${failure()}`}</Text>
        </If>
      </ScrollArea>
    </Dialog>
  );
}

/** Makes or changes one action. */
export function ActionDialog(props: ActionDialogProps) {
  const list = projectValue(settingsData().ProjectActions, () => ({ server: props.server, project: props.project }));
  const first = () => (props.id === null ? (props.draft ?? empty) : list()?.rows.find((row) => row.id === props.id));
  return <If when={first()}>{(draft) => <ActionForm {...props} first={untracked(draft)} />}</If>;
}

function Action(props: { action: ActionRow; onEdit: () => void }) {
  return (
    <View class="min-h-12 flex-row items-center gap-3 border-t border-border px-4 py-2 first:border-t-0" role="group" accessibilityLabel={props.action.name}>
      <Icon name={actionIcons[props.action.icon].name} />
      <View class="min-w-0 flex-1 gap-0.5">
        <View class="flex-row items-center gap-1.5">
          <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{props.action.name}</Text>
          <If when={props.action.onWorktree}><Badge class="self-center" variant="outline" label="Setup" /></If>
          <If when={props.action.onSettle}><Badge class="self-center" variant="outline" label="On settle" /></If>
          <If when={props.action.preview}><Badge class="self-center" variant="outline" label="Preview" /></If>
        </View>
        <Text class="font-mono text-xs text-muted-foreground truncate">{props.action.command}</Text>
      </View>
      <If when={props.action.keys}><Kbd keys={props.action.keys} /></If>
      <Button variant="ghost-muted" size="icon-sm" icon="settings" accessibilityLabel={`Edit ${props.action.name}`} hint="Edit" onPress={props.onEdit} />
    </View>
  );
}

/** The default actions of a server, or the actions of one project. */
export function Actions(props: { server: string; project: string | null; title: string; description?: string }) {
  const actions = settingsData().ProjectActions;
  const list = projectValue(actions, () => ({ server: props.server, project: props.project }));
  const editing = signal<Pick<ActionDialogProps, "id" | "draft" | "error"> | null>(null);
  const take = async (row: ActionRow) => {
    const { id: _, ...draft } = row;
    // What cannot be taken over as it is opens in the form, with the reason.
    try {
      await actions.save(props.server, props.project, null, draft);
    } catch (error) {
      editing.set({ id: null, draft, error: errorText(error) });
    }
  };
  return (
    <SettingsGroup
      title={props.title}
      description={props.description}
      actions={
        <If when={(list()?.declared.length ?? 0) > 0}>
          <Menu
            align="end"
            trigger={<Button size="sm" variant="ghost" icon="folder-input" label="Take from the project's file" />}
            items={(list()?.declared ?? []).map((row) => ({ label: row.name, icon: actionIcons[row.icon].name, detail: row.command.slice(0, 40), onSelect: () => void take(row) }))}
          />
        </If>
      }
    >
      <If when={list()} else={<LoadingRows rows={2} />}>
        {(shown) => (
          <View>
            <If when={shown().fileProblem}>
              <SettingsRow title="The project's file cannot be read" description={`Its actions and its picture do not show. ${shown().fileProblem}`} />
            </If>
            <If when={shown().rows.length === 0}>
              <Text class="px-4 py-3 text-sm text-muted-foreground">No actions yet.</Text>
            </If>
            <Each of={shown().rows} key={(row) => row.id}>
              {(row) => <Action action={row()} onEdit={() => editing.set({ id: row().id })} />}
            </Each>
            <SettingsRow
              title="Add action"
              description={props.project ? "It runs in this project's folder or in a worktree of it." : "It runs in the folder of each project or in a worktree of it."}
              mark={
                <If when={props.project !== null && shown().own}>
                  <Button
                    variant="ghost-muted"
                    size="icon-micro"
                    icon="undo-2"
                    accessibilityLabel="Use the default actions again"
                    hint="Use the default actions again"
                    onPress={() => void attempt("Could not reset the actions", actions.reset(props.server, props.project!))}
                  />
                </If>
              }
              note={
                <If when={props.project !== null}>
                  <Text class="text-xs text-muted-foreground">{shown().own ? "This project has a list of its own." : "This is the default list. A change here gives the project its own."}</Text>
                </If>
              }
            >
              <Button variant="outline" size="sm" icon="plus" label="Add" accessibilityLabel="Add an action" onPress={() => editing.set({ id: null })} />
            </SettingsRow>
          </View>
        )}
      </If>
      <If when={editing()}>{(open) => <ActionDialog server={props.server} project={props.project} {...untracked(open)} onClose={() => editing.set(null)} />}</If>
    </SettingsGroup>
  );
}
