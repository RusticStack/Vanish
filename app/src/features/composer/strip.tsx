// The line under a new chat's composer: which machine, folder and branch it starts on.
import { signal, View } from "nsh";
import { Button, Menu, type MenuEntry } from "../../ui";
import { client, navigate, registerCommands } from "../../shell/api";
import { BranchPicker, WorkspacePicker } from "../../shell/git";
import type { Composing, Target } from "./data";
import { PermissionMenu } from "./footer";

function MachineMenu(props: { target: Target; onClosed: () => void }) {
  const open = signal(false);
  const machines = () => client().connections();
  const label = () => machines().find((machine) => machine.server === props.target.server)?.label ?? "This device";
  // The same project on another machine is another project: found by its name.
  const move = (server: string) => {
    const title = client().projects().find((project) => project.server === props.target.server && project.id === props.target.projectId)?.title;
    const there = client().projects().find((project) => project.server === server && project.title === title);
    navigate({ name: "draft", server, projectId: there?.id ?? null });
  };
  registerCommands([{ id: "composer.host", title: "Choose the machine to run on", icon: "monitor", enabled: () => machines().length > 1, run: () => open.set(true) }]);
  const items = (): MenuEntry[] =>
    machines().map((machine) => ({
      label: machine.label,
      icon: "monitor",
      checked: machine.server === props.target.server,
      disabled: !machine.connected,
      onSelect: () => move(machine.server),
    }));
  return (
    <If when={machines().length > 1}>
      <Menu
        items={items()}
        open={open()}
        onOpenChange={(on) => {
          open.set(on);
          if (!on) props.onClosed();
        }}
        trigger={<Button variant="ghost-muted" size="xs" icon="monitor" label={label()} accessibilityLabel={`Run on: ${label()}`} hint="Run on" />}
      />
      <View class="h-3 w-px bg-border" />
    </If>
  );
}

export function Strip(props: { target: Target; data: Composing; onClosed: () => void }) {
  const { chat, server, projectId } = props.target;
  return (
    <View class="min-h-8 flex-row items-center gap-1 px-2 pt-1.5" role="group" accessible={false} accessibilityLabel="Where the chat starts" testID="strip">
      <MachineMenu target={props.target} onClosed={props.onClosed} />
      {projectId ? <WorkspacePicker chat={chat} server={server} projectId={projectId} layout="composer" onClose={props.onClosed} /> : null}
      <View class="flex-1" />
      {projectId ? <BranchPicker chat={chat} server={server} projectId={projectId} layout="composer" onClose={props.onClosed} /> : null}
      <PermissionMenu data={props.data} size="xs" disabled={false} onClosed={props.onClosed} />
    </View>
  );
}
