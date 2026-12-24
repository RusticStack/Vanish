// Prompts that agents run on a schedule, or when another program calls an address.
import { cleanup, effect, signal, Text, untracked, View } from "nsh";
import type { TaskDraft, TaskRow, TaskRunState } from "vanish-native";
import { attempt, client, confirm, navigate } from "../../shell/api";
import { Badge, Button, Card, EmptyState, Icon, Menu, SettingsGroup, SettingsRow, Switch, type BadgeVariant, type IconName } from "../../ui";
import { useNow } from "./accounts/parts";
import { ago } from "./accounts/words";
import { PageColumn } from "./page";
import { ScopeBar } from "./ScopeBar";
import { scope, serverName } from "./scope";
import { Deliveries } from "./scheduled/deliveries";
import { TaskForm } from "./scheduled/form";
import { runSchedule, schedules, setSchedulePaused, wanted } from "./scheduled/open";
import { AwayRow, FailedRow, LoadingRows, serversInView } from "./servers";
import { settingsData } from "./source";

const states: Record<Exclude<TaskRunState, "never">, { label: string; variant: BadgeVariant }> = {
  queued: { label: "Queued", variant: "outline" },
  running: { label: "Running", variant: "info" },
  succeeded: { label: "Succeeded", variant: "success" },
  failed: { label: "Failed", variant: "error" },
};

/** "in 5m"; a time that has passed is "3m ago". */
export function untilText(time: number, now: number) {
  if (time <= now) return ago(time, now);
  const minutes = Math.ceil((time - now) / 60_000);
  if (minutes < 2) return "in under a minute";
  if (minutes < 60) return `in ${minutes}m`;
  const hours = Math.round(minutes / 60);
  return hours < 24 ? `in ${hours}h` : `in ${Math.round(hours / 24)}d`;
}

const templates: readonly { icon: IconName; badge: string; title: string; prompt: string; draft: Partial<TaskDraft> }[] = [
  {
    icon: "package",
    badge: "Daily at 02:00",
    title: "Nightly dependency check",
    prompt: "Update outdated dependencies and open a PR if tests pass.",
    draft: { kind: "time", time: "02:00", weekdays: [0, 1, 2, 3, 4, 5, 6] },
  },
  { icon: "inbox", badge: "Weekdays at 09:30", title: "Triage new issues", prompt: "Label and summarize issues opened since yesterday.", draft: { kind: "time", time: "09:30", weekdays: [1, 2, 3, 4, 5] } },
  { icon: "flask-conical", badge: "Every 6 hours", title: "Watch flaky tests", prompt: "Rerun the flaky suite and report tests that failed twice.", draft: { kind: "interval", minutes: "360" } },
];

const runs: readonly { icon: IconName; title: string; text: string }[] = [
  { icon: "alarm-clock", title: "On schedule", text: "The task starts at its time as long as the server is running." },
  { icon: "git-branch", title: "In its workspace", text: "The project's folder or a fresh worktree, with the model you chose." },
  { icon: "message-square", title: "As a thread", text: "It lands in the sidebar as a thread, like any other run." },
];

interface Editing {
  server: string;
  draft: TaskDraft;
}

function Task(props: { server: string; task: TaskRow; onEdit: () => void; onRequests: () => void }) {
  const now = useNow();
  const busy = signal(false);
  const act = async (work: Promise<unknown>) => {
    busy.set(true);
    await work;
    busy.set(false);
  };
  const remove = async () => {
    if (!(await confirm({ title: `Delete ${props.task.title}?`, description: "This cannot be undone. Threads it made stay.", confirmLabel: "Delete", destructive: true }))) return;
    void act(attempt("Could not delete the task", settingsData().Tasks.remove(props.server, props.task.id)));
  };
  const next = () =>
    !props.task.enabled ? "Paused" : props.task.webhook ? "Listening" : props.task.next ? `Next run ${untilText(props.task.next, now())}` : "Not scheduled";
  const state = () => (props.task.run === "never" ? null : states[props.task.run]);
  return (
    <SettingsRow
      title={props.task.title}
      note={
        <View class="gap-1 pt-0.5">
          <Text class="line-clamp-2 text-xs text-muted-foreground">{props.task.prompt}</Text>
          <View class="flex-row flex-wrap items-center gap-x-2 gap-y-1">
            <Text class="text-xs text-foreground">{`${props.task.schedule} · ${next()}`}</Text>
            <Text class="text-xs text-muted-foreground">{props.task.projectTitle}</Text>
            <If when={state()}><Badge class="self-center" variant={state()!.variant} label={state()!.label} /></If>
            <If when={props.task.chat}>
              <Button size="xs" variant="link" label={props.task.chat!.title} accessibilityLabel={`Open the thread ${props.task.chat!.title}`} onPress={() => navigate({ name: "chat", chat: { server: props.server, thread: props.task.chat!.thread } })} />
            </If>
            <If when={props.task.madeIn}>
              <Button size="xs" variant="link" label={`Scheduled by ${props.task.madeIn!.title}`} onPress={() => navigate({ name: "chat", chat: { server: props.server, thread: props.task.madeIn!.thread } })} />
            </If>
          </View>
          <If when={props.task.error}><Text class="text-xs text-destructive-foreground">{props.task.error}</Text></If>
        </View>
      }
    >
      <View class="flex-row items-center gap-1.5">
        <Switch checked={props.task.enabled} disabled={busy()} accessibilityLabel={`Run ${props.task.title}`} onChange={(enabled) => void act(setSchedulePaused(props.server, props.task.id, !enabled))} />
        <Menu
          align="end"
          trigger={<Button size="icon-sm" variant="ghost" icon="ellipsis" disabled={busy()} accessibilityLabel={`Actions for ${props.task.title}`} />}
          items={[
            { label: "Edit", icon: "pencil", onSelect: props.onEdit },
            props.task.webhook
              ? { label: "Requests", icon: "inbox", onSelect: props.onRequests }
              : { label: "Run now", icon: "play", onSelect: () => void act(runSchedule(props.server, props.task.id)) },
            "separator",
            { label: "Delete", icon: "trash-2", destructive: true, onSelect: () => void remove() },
          ]}
        />
      </View>
    </SettingsRow>
  );
}

function Tiles(props: { title: string; children: ReturnType<typeof View> }) {
  return (
    <View class="gap-3">
      <Text class="px-1 text-sm font-semibold text-foreground" role="header">{props.title}</Text>
      <View class="flex-row flex-wrap gap-3">{props.children}</View>
    </View>
  );
}

/** What a server without any task shows. */
function Start(props: { onUse: (draft: Partial<TaskDraft>) => void }) {
  return (
    <View class="gap-7">
      <SettingsGroup>
        <EmptyState
          class="py-10"
          icon="calendar-clock"
          title="No scheduled tasks yet"
          description="A task runs a prompt on a schedule, in a project's folder or a new worktree, and shows up in the sidebar as a thread when it runs."
        />
      </SettingsGroup>
      <Tiles title="Start from an example">
        {templates.map((template) => (
          <Card class="min-w-56 flex-1">
            <View class="flex-1 gap-2">
              <View class="flex-row items-center gap-2">
                <Icon name={template.icon} size="md" />
                <View class="flex-1" />
                <Badge class="self-center" variant="secondary" label={template.badge} />
              </View>
              <Text class="text-sm font-medium text-foreground">{template.title}</Text>
              <Text class="flex-1 text-xs text-muted-foreground">{template.prompt}</Text>
              <Button size="sm" variant="ghost" class="-ml-2 self-start" label="Use template" trailingIcon="arrow-right" accessibilityLabel={`Use the template ${template.title}`} onPress={() => props.onUse({ ...template.draft, title: template.title, prompt: template.prompt })} />
            </View>
          </Card>
        ))}
      </Tiles>
      <Tiles title="How a run works">
        {runs.map((step) => (
          <Card class="min-w-56 flex-1">
            <View class="gap-2">
              <Icon name={step.icon} size="md" />
              <Text class="text-sm font-medium text-foreground">{step.title}</Text>
              <Text class="text-xs text-muted-foreground">{step.text}</Text>
            </View>
          </Card>
        ))}
      </Tiles>
    </View>
  );
}

function ServerTasks(props: { server: string; onEdit: (id: string) => void; onRequests: (task: TaskRow) => void; onUse: (draft: Partial<TaskDraft>) => void }) {
  const list = schedules(() => props.server);
  effect(() => {
    const open = wanted();
    const tasks = list()?.tasks;
    if (open?.server !== props.server || !tasks) return;
    untracked(() => {
      wanted.set(null);
      if (tasks.some((task) => task.id === open.id)) props.onEdit(open.id);
    });
  });
  const shown = () => (list()?.tasks ?? []).filter((task) => !scope().project || task.project === scope().project);
  const several = () => client().connections().length > 1;
  // The examples stand below a list once, so only one empty server shows them.
  const lead = () => serversInView().filter((server) => server.connected).length === 1;
  return (
    <If when={list() !== null && list()!.error == null && list()!.tasks.length === 0 && lead()} else={
      <SettingsGroup title={several() ? serverName(props.server) : undefined}>
        <If when={list()} else={<LoadingRows rows={2} />}>
          {(state) =>
            <If when={!state().error} else={<FailedRow title="Could not load the scheduled tasks" error={state().error!} onRetry={() => settingsData().Tasks.now(props.server)} />}>
              <View>
                <If when={shown().length === 0}><SettingsRow title="No scheduled tasks" description={state().tasks.length === 0 ? "New task makes the first one." : "None belongs to this project."} /></If>
                <Each of={shown()} key={(task) => task.id}>
                  {(task) => <Task server={props.server} task={task()} onEdit={() => props.onEdit(task().id)} onRequests={() => props.onRequests(task())} />}
                </Each>
              </View>
            </If>
          }
        </If>
      </SettingsGroup>
    }>
      <Start onUse={props.onUse} />
    </If>
  );
}

export function ScheduledPage() {
  const editing = signal<Editing | null>(null);
  const requests = signal<{ server: string; task: TaskRow } | null>(null);
  cleanup(() => wanted.set(null));
  const connected = () => serversInView().filter((server) => server.connected).map((server) => server.server);
  const edit = (server: string, id: string | null, more: Partial<TaskDraft> = {}) => {
    const project = scope().project ?? client().projects().find((entry) => entry.server === server)?.id ?? null;
    const draft = settingsData().Tasks.draft(server, id, project);
    if (draft) editing.set({ server, draft: { ...draft, ...more } });
  };
  return (
    <PageColumn>
      <View class="flex-row flex-wrap items-center gap-3">
        <View class="min-w-0 flex-1">
          <ScopeBar />
        </View>
        <Button size="sm" variant="outline" icon="plus" label="New task" disabled={connected().length === 0} onPress={() => edit(connected()[0]!, null)} />
      </View>
      <Each of={serversInView()} key={(server) => server.server}>
        {(server) => (
          <If
            when={server().connected}
            else={
              <SettingsGroup title={server().label}>
                <AwayRow label={server().label} />
              </SettingsGroup>
            }
          >
            <ServerTasks server={server().server} onEdit={(id) => edit(server().server, id)} onRequests={(task) => requests.set({ server: server().server, task })} onUse={(draft) => edit(server().server, null, draft)} />
          </If>
        )}
      </Each>
      {/* Another server has other projects and models: the form starts over with what was typed. */}
      <Each of={editing() ? [editing()!] : []} key={(open) => open.server}>
        {(open) => (
          <TaskForm
            server={open().server}
            draft={open().draft}
            servers={connected()}
            onServer={(server) => edit(server, null, { title: open().draft.title, prompt: open().draft.prompt })}
            onClose={() => editing.set(null)}
          />
        )}
      </Each>
      <If when={requests()}>{(open) => <Deliveries server={open().server} task={open().task} onClose={() => requests.set(null)} />}</If>
    </PageColumn>
  );
}
