// The line under a new chat's composer: which machine, folder and branch it starts on.
import { signal, Text, untracked, View } from "nsh";
import { Button, Dialog, Menu, type MenuEntry } from "../../ui";
import { attempt, draftKey, findProject, moveContexts, moveDraft, registerCommands, replace } from "../../shell/api";
import { BranchPicker, WorkspacePicker } from "../../shell/git";
import { AddProjectDialog } from "../../shell/projects";
import type { Composing, Machine, Target } from "./data";
import { PermissionMenu } from "./footer";
import { hasKeys } from "./state";

function MachineMenu(props: { target: Target; data: Composing; onClosed: () => void }) {
  const open = signal(false);
  /** The machine chosen that does not have the project yet. */
  const missing = signal<Machine | null>(null);
  const adding = signal(false);
  const machines = () => props.data.machines();
  const label = () => machines().find((machine) => machine.server === props.target.server)?.label ?? "This device";
  const project = () => findProject(props.target.server, props.target.projectId)?.title ?? "This project";

  // What is written goes along.
  const move = async (server: string, projectId: string | null) => {
    const to: Target = { chat: null, server, projectId };
    if (!(await attempt("Could not take the attachments along", props.data.moveTo(to)))) return;
    moveContexts(draftKey(props.target), draftKey(to));
    moveDraft(draftKey(props.target), draftKey(to));
    replace({ name: "draft", server, projectId });
  };
  const choose = (machine: Machine) => {
    if (machine.server === props.target.server) return;
    if (props.target.projectId !== null && machine.projectId === null) missing.set(machine);
    else void move(machine.server, machine.projectId);
  };
  const close = () => {
    missing.set(null);
    adding.set(false);
    props.onClosed();
  };

  registerCommands([{ id: "composer.host", title: "Choose the machine to run on", icon: "monitor", enabled: () => machines().length > 1, run: () => open.set(true) }], hasKeys(props.data));
  const items = (): MenuEntry[] =>
    machines().map((machine) => ({
      label: !machine.connected
        ? `${machine.label} (offline)`
        : props.target.projectId !== null && machine.projectId === null
          ? `${machine.label} (project not there)`
          : machine.label,
      icon: "monitor",
      checked: machine.server === props.target.server,
      disabled: !machine.connected,
      onSelect: () => choose(machine),
    }));
  return (
    <If when={machines().length > 1}>
      <Menu
        items={items()}
        placement="top"
        open={open()}
        onOpenChange={(on) => {
          open.set(on);
          if (!on && !untracked(missing)) props.onClosed();
        }}
        trigger={<Button variant="ghost-muted" size="xs" icon="monitor" label={label()} accessibilityLabel={`Run on: ${label()}`} hint="Run on" testID="machine" />}
      />
      <View class="h-3 w-px bg-border" />
      <Dialog
        open={missing() !== null && !adding()}
        title={`${project()} is not on ${missing()?.label ?? ""}`}
        onOpenChange={(on) => {
          if (!on && !untracked(adding)) close();
        }}
        footer={
          <>
            <Button variant="outline" label={`Stay on ${label()}`} onPress={close} />
            <Button label="Add it there" onPress={() => adding.set(true)} />
          </>
        }
      >
        <Text class="text-sm text-muted-foreground">Add the project on that machine to start the chat there. What you wrote is kept.</Text>
      </Dialog>
      <AddProjectDialog
        open={adding()}
        server={missing()?.server}
        onAdded={(added) => {
          close();
          void move(added.server, added.projectId);
        }}
        onClose={close}
      />
    </If>
  );
}

export function Strip(props: { target: Target; data: Composing; onClosed: () => void }) {
  const { chat, server, projectId } = props.target;
  return (
    <View class="min-h-8 flex-row items-center gap-1 px-2 pt-1.5" role="group" accessible={false} accessibilityLabel="Where the chat starts" testID="strip">
      <MachineMenu target={props.target} data={props.data} onClosed={props.onClosed} />
      {projectId ? <WorkspacePicker chat={chat} server={server} projectId={projectId} layout="composer" onClose={props.onClosed} /> : null}
      <View class="flex-1" />
      {projectId ? <BranchPicker chat={chat} server={server} projectId={projectId} layout="composer" onClose={props.onClosed} /> : null}
      <PermissionMenu data={props.data} size="xs" disabled={false} onClosed={props.onClosed} />
    </View>
  );
}
