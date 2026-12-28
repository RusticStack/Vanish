// The notice under the list that a computer is short of memory, disk or processors, with the
// largest agents there.
import { signal, Text, View } from "nsh";
import { askPlace, attempt, chatInFront, type ChatRef } from "../../shell/api";
import { Button, Popover, toast } from "../../ui";
import { openThread } from "./actions";
import { sidebarData } from "./data";
import { machines, type MachineWarning } from "./machines";

type Machine = MachineWarning["machines"][number];
type Agent = Machine["agents"][number];

const HOUR = 3_600_000;

/** Nine in the morning, as the snooze choice "Tomorrow". */
function tomorrow() {
  const day = new Date();
  day.setHours(9, 0, 0, 0);
  day.setDate(day.getDate() + 1);
  return day.getTime();
}

function moveFor(at: ChatRef | null) {
  const menu = at && sidebarData().menu([at]);
  if (!at || !menu) return null;
  if (menu.moveAfterRun) return { chat: at, schedule: { run: menu.moveAfterRun, stopFirst: false } };
  return menu.canMoveAway && menu.running === 0 ? { chat: at, schedule: undefined } : null;
}

function AgentLine(props: { machine: Machine; agent: Agent; close: () => void }) {
  const stopping = signal(false);
  const chat = (): ChatRef | null => (props.agent.thread == null ? null : { server: props.machine.server, thread: props.agent.thread });
  const stop = async (chat: ChatRef) => {
    stopping.set(true);
    await attempt("Could not force stop the agent", machines().stop(chat).then((said) => said && toast({ type: "info", title: said.title, description: said.text ?? undefined })));
    stopping.set(false);
  };
  return (
    <View class="min-h-6 flex-row items-center gap-2">
      <If when={chat()} else={<Text class="min-w-0 flex-1 truncate text-xs text-foreground">{props.agent.name}</Text>}>
        {(at) => (
          <View class="min-w-0 flex-1 flex-row">
            <Button variant="link" size="xs" class="min-w-0 shrink" accessibilityLabel={props.agent.name} onPress={() => { props.close(); openThread(at()); }}>
              <Text class="min-w-0 shrink truncate text-xs font-medium">{props.agent.name}</Text>
            </Button>
          </View>
        )}
      </If>
      <Text class="shrink-0 text-xs tabular-nums text-muted-foreground">{props.agent.usage}</Text>
      <If when={moveFor(chat())}>
        {(at) => <Button variant="ghost-muted" size="micro" label={at().schedule ? "Move after turn" : "Move"} hint="Continue on another machine" onPress={() => { props.close(); askPlace(at().chat, at().schedule); }} />}
      </If>
      <If when={chat()}>
        {(at) => <Button variant="ghost-muted" size="micro" label={stopping() ? "Force stopping…" : "Force stop"} disabled={stopping()} onPress={() => void stop(at())} />}
      </If>
    </View>
  );
}

function Agents(props: { machine: Machine; close: () => void }) {
  // Shared workers and Windows system readings may have no per-chat attribution.
  const current = () => {
    const chat = chatInFront();
    if (!chat || chat.server !== props.machine.server || props.machine.agents.some((agent) => agent.thread === chat.thread)) return null;
    return moveFor(chat);
  };
  return (
    <>
      <If when={props.machine.agents.length > 0}>
        <View class="mt-1">
          <Each of={props.machine.agents} key={(agent, index) => agent.thread ?? index}>
            {(agent) => <AgentLine machine={props.machine} agent={agent()} close={props.close} />}
          </Each>
        </View>
      </If>
      <If when={current()}>
        {(at) => (
          <Button variant="ghost" size="compact" class="justify-start" icon="monitor-up"
            label={at().schedule ? "Move this chat after the turn…" : "Move this chat to another machine…"}
            onPress={() => { props.close(); askPlace(at().chat, at().schedule); }} />
        )}
      </If>
    </>
  );
}

function Notice(props: { warning: MachineWarning; close: () => void }) {
  const several = () => props.warning.machines.length > 1;
  const hide = (until?: number) => {
    props.close();
    machines().hide(until);
  };
  return (
    <View class="gap-3">
      <Each of={props.warning.problems} key={(problem) => problem.title}>
        {(problem) => (
          <View class="gap-1">
            <Text class="text-sm font-medium text-popover-foreground">{problem().title}</Text>
            <Text class="text-2xs text-muted-foreground">{problem().text}</Text>
          </View>
        )}
      </Each>
      <If when={several()} else={<Each of={props.warning.machines} key={(machine) => machine.server}>{(machine) => <Agents machine={machine()} close={props.close} />}</Each>}>
        <Each of={props.warning.machines} key={(machine) => machine.server}>
          {(machine) => (
            <View class="border-t border-border pt-2" role="group" accessibilityLabel={machine().label}>
              <Text class="truncate text-xs font-medium text-popover-foreground">{machine().label}</Text>
              <If when={props.warning.problems.length > 1}><Text class="text-2xs text-muted-foreground">{machine().problems}</Text></If>
              <Agents machine={machine()} close={props.close} />
            </View>
          )}
        </Each>
      </If>
      <View class="border-t border-border pt-2" role="group" accessibilityLabel="Dismiss notice">
        <Text class="pb-1 text-xs text-muted-foreground">Dismiss notice</Text>
        <If when={props.warning.ends}><Button variant="ghost" size="compact" class="justify-start" icon="circle-check" label="Until it clears" onPress={() => hide()} /></If>
        <Button variant="ghost" size="compact" class="justify-start" icon="clock" label="For 1 hour" onPress={() => hide(Date.now() + HOUR)} />
        <Button variant="ghost" size="compact" class="justify-start" icon="calendar" label="Until tomorrow" onPress={() => hide(tomorrow())} />
      </View>
    </View>
  );
}

export function MachineWarningButton() {
  const open = signal(false);
  return (
    <If when={machines().warning()}>
      {(warning) => (
        <Popover
          open={open()}
          onOpenChange={open.set}
          placement="top"
          align="end"
          width="md"
          padding="compact"
          trigger={<Button variant="ghost-warning" size="icon-sm" icon="triangle-alert" expanded={open()} accessibilityLabel={warning().title} hint={warning().title} />}
        >
          <Notice warning={warning()} close={() => open.set(false)} />
        </Popover>
      )}
    </If>
  );
}
