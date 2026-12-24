// The project's scripts: one to run at a press, the others and a new one behind the chevron.
import { signal, Text, untracked, View } from "nsh";
import { confirm, registerCommands, type ChatRef } from "../../shell/api";
import { runInTerminal } from "../../shell/terminals";
import { Button, Checkbox, cx, Dialog, Field, focusRing, Icon, Input, toast } from "../../ui";
import { panelData, type Script } from "./data";
import { SplitRow } from "./split-row";

const reason = (error: unknown) => (error instanceof Error ? error.message : String(error));

function ScriptDialog(props: { chat: ChatRef; script: Script | null; onClose: () => void }) {
  const from = untracked(() => props.script);
  const name = signal(from?.name ?? "");
  const command = signal(from?.command ?? "");
  const onWorktree = signal(from?.onWorktree ?? false);
  const saving = signal(false);
  const problem = signal<string | null>(null);
  const ready = () => name().trim() !== "" && command().trim() !== "";
  const save = async () => {
    if (!ready() || saving()) return;
    saving.set(true);
    problem.set(null);
    try {
      await panelData().saveScript(props.chat, { id: from?.id ?? null, name: name().trim(), command: command().trim(), onWorktree: onWorktree() });
      props.onClose();
    } catch (error) {
      // What was typed stays, so it can be tried again.
      problem.set(reason(error));
      saving.set(false);
    }
  };
  const remove = async () => {
    if (!from || !(await confirm({ title: `Delete script "${from.name}"?`, confirmLabel: "Delete", destructive: true }))) return;
    try {
      await panelData().deleteScript(props.chat, from.id);
      props.onClose();
    } catch (error) {
      problem.set(reason(error));
    }
  };
  return (
    <Dialog
      open
      title={from ? "Edit script" : "Add project script"}
      description="Runs in the terminal of the chat, in the folder it works in."
      onOpenChange={(open) => !open && props.onClose()}
      footer={
        <>
          {from ? <Button variant="ghost-destructive" label="Delete" onPress={() => void remove()} /> : null}
          <View class="flex-1" />
          <Button variant="outline" label="Cancel" onPress={() => props.onClose()} />
          <Button label="Save" loading={saving()} disabled={!ready()} onPress={() => void save()} />
        </>
      }
    >
      <Field label="Name">
        <Input accessibilityLabel="Name" placeholder="Dev server" autoFocus value={name()} onChange={name.set} onSubmit={() => void save()} />
      </Field>
      <Field label="Command" error={problem() ?? undefined}>
        <Input accessibilityLabel="Command" placeholder="npm run dev" value={command()} onChange={command.set} onSubmit={() => void save()} />
      </Field>
      <Checkbox label="Run when a worktree is made" checked={onWorktree()} onChange={onWorktree.set} />
    </Dialog>
  );
}

const run = (chat: ChatRef, script: Script) =>
  void runInTerminal(chat, script.command).catch((error) => toast({ type: "error", title: `Could not run ${script.name}`, description: reason(error) }));

/** The project's scripts as commands: in the palette, and for shortcuts to `script.<id>.run`. */
export function ScriptCommands(props: { chat: ChatRef }) {
  return (
    <Each of={panelData().panel(props.chat)?.scripts ?? []} key={(script) => script.id}>
      {(script) => {
        registerCommands([
          {
            id: `script.${untracked(script).id}.run`,
            get title() {
              return `Run ${script().name}`;
            },
            icon: "play",
            keywords: ["script", "terminal"],
            run: () => run(props.chat, untracked(script)),
          },
        ]);
        return null;
      }}
    </Each>
  );
}

export function Scripts(props: { chat: ChatRef; scripts: readonly Script[] }) {
  // Undefined: closed. Null: a new script.
  const editing = signal<Script | null | undefined>(undefined);
  return (
    <>
      <If
        when={props.scripts[0]}
        else={
          <View class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", focusRing)} role="button" focusable accessible accessibilityLabel="Add project script" onPress={() => editing.set(null)}>
            <Icon name="plus" size="sm" />
            <Text class="text-sm font-medium text-foreground">Add project script</Text>
          </View>
        }
      >
        {(first) => (
          <SplitRow
            icon="play"
            label={first().name}
            accessibilityLabel={`Run ${first().name}`}
            choose="Script actions"
            onPress={() => run(props.chat, first())}
            items={[
              ...props.scripts.map((script) => ({ label: script.name, icon: "play" as const, onSelect: () => run(props.chat, script) })),
              "separator",
              { label: "Edit", icon: "pencil", items: props.scripts.map((script) => ({ label: script.name, onSelect: () => editing.set(script) })) },
              { label: "Add project script", icon: "plus", onSelect: () => editing.set(null) },
            ]}
          />
        )}
      </If>
      {editing() === undefined ? null : <ScriptDialog chat={props.chat} script={editing() ?? null} onClose={() => editing.set(undefined)} />}
    </>
  );
}
