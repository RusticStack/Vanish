// The line under a new chat's composer: which machine, folder and branch it starts on.
import { cleanup, effect, signal, Text, untracked, View } from "nsh";
import { Button, Dialog, Icon, Menu, type MenuEntry } from "../../ui";
import { draft, draftContexts, draftEdits, draftKey, findProject, findThread, registerCommands } from "../../shell/api";
import { BranchPicker, WorkspacePicker } from "../../shell/git";
import { AddProjectDialog } from "../../shell/projects";
import { moveNewChat, readMessage, startEmptyOn } from "../../shell/unsent";
import type { Composing, Machine, Target } from "./data";
import { PermissionMenu } from "./footer";
import { hasKeys } from "./state";

/** The new chat that was just moved: its machine is chosen. */
let moved: string | null = null;

function MachineMenu(props: { target: Target; data: Composing; onClosed: () => void }) {
  const open = signal(false);
  /** The machine chosen that does not have the project yet. */
  const missing = signal<Machine | null>(null);
  const adding = signal(false);
  const machines = () => props.data.machines();
  const label = () => machines().find((machine) => machine.server === props.target.server)?.label ?? "This device";
  const project = () => findProject(props.target.server, props.target.projectId)?.title ?? "This project";

  // What is written goes along.
  const move = (server: string, projectId: string | null) => {
    moved = draftKey({ chat: null, server, projectId });
    void moveNewChat(props.target, { server, projectId });
  };
  let manual = false;
  const choose = (machine: Machine) => {
    manual = true;
    if (machine.server === props.target.server) return;
    if (props.target.projectId !== null && machine.projectId === null) missing.set(machine);
    else move(machine.server, machine.projectId);
  };
  const close = () => {
    missing.set(null);
    adding.set(false);
    props.onClosed();
  };

  const able = () => machines().filter((machine) => machine.connected && (props.target.projectId === null || machine.projectId !== null));

  // An untouched chat of a project on several machines goes to the least busy one, if the user wants that.
  const key = draftKey(props.target);
  let settled = moved === key || props.target.projectId === null;
  if (moved === key) moved = null;
  let here = true;
  cleanup(() => (here = false));
  const edits = untracked(draftEdits);
  const preferences = () => JSON.stringify([props.data.selection(), props.data.runtimeMode(), props.data.interactionMode()]);
  const untouched = () => here && !manual && draftEdits() === edits && draft(key) === ""
    && props.data.attachments().length === 0 && draftContexts(key).length === 0;
  const place = async () => {
    const initial = preferences();
    const available = () => untouched() && preferences() === initial;
    await readMessage(props.target);
    if (!available()) return;
    const before = able();
    const server = await props.data.leastBusy();
    const machine = before.find((one) => one.server === server);
    if (!machine || machine.server === props.target.server || !available()) return;
    const to = { server: machine.server, projectId: machine.projectId };
    const valid = () => available() && able().some((one) => one.server === to.server && one.projectId === to.projectId);
    await startEmptyOn(props.target, to, valid, () => { moved = draftKey({ chat: null, ...to }); });
  };
  effect(() => {
    if (settled || props.data.selection() === null || able().length < 2) return;
    settled = true;
    if (untracked(untouched)) void untracked(place).catch(() => undefined);
  });

  /** The one after this of those that can take the chat at once. */
  const next = () => {
    const all = able();
    return all.length > 1 ? all[(all.findIndex((machine) => machine.server === props.target.server) + 1) % all.length] : undefined;
  };
  registerCommands([
    { id: "composer.host", title: "Choose the computer", icon: "monitor", enabled: () => machines().length > 1, run: () => { manual = true; open.set(true); } },
    { id: "composer.cycleHost", title: "Start on the next machine", icon: "monitor", enabled: () => next() !== undefined, run: () => choose(next()!) },
  ], hasKeys(props.data));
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
          if (on) manual = true;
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
        project={props.target.projectId === null ? undefined : { server: props.target.server, projectId: props.target.projectId }}
        onAdded={(added) => {
          close();
          move(added.server, added.projectId);
        }}
        onClose={close}
      />
    </If>
  );
}

/** Under a chat that has begun it only names the place; the branch can still change. */
export function Strip(props: { target: Target; data: Composing; several: boolean; words: boolean; onClosed: () => void }) {
  const { chat, server } = props.target;
  const projectId = () => (chat ? (findThread(chat)?.projectId ?? null) : props.target.projectId);
  const machine = () => (props.data.machines().length > 1 ? props.data.machines().find((one) => one.server === server) : undefined);
  return (
    <View class="min-h-8 flex-row items-center gap-1 px-2 pt-1.5" role="group" accessible={false} accessibilityLabel={chat ? "Where the chat works" : "Where the chat starts"} testID="strip">
      {chat ? (
        <If when={machine()}>
          {(at) => (
            <View class="flex-row items-center gap-1.5 px-1.5">
              <Icon name="monitor" size="sm" />
              <Text class="text-xs text-muted-foreground">{at().label}</Text>
            </View>
          )}
        </If>
      ) : (
        <MachineMenu target={props.target} data={props.data} onClosed={props.onClosed} />
      )}
      <If
        when={props.several}
        else={<If when={projectId()}>{(project) => <WorkspacePicker chat={chat} server={server} projectId={project()} layout="composer" onClose={props.onClosed} />}</If>}
      >
        <View class="flex-row items-center gap-1.5 px-1.5">
          <Icon name="folder-git-2" size="sm" />
          <Text class="text-xs text-muted-foreground">New worktree for each model</Text>
        </View>
      </If>
      <View class="flex-1" />
      <If when={projectId()}>{(project) => <BranchPicker chat={chat} server={server} projectId={project()} layout="composer" onClose={props.onClosed} />}</If>
      {chat ? null : <PermissionMenu data={props.data} message={null} size="xs" words={props.words} onClosed={props.onClosed} />}
    </View>
  );
}
