// Making a scheduled task, or changing one.
import { computed, signal, Text, untracked, View } from "nsh";
import type { ScheduleKind, TaskDraft, TaskField, TaskPlace, TaskThread, WebhookFilter } from "vanish-native";
import { attempt, client, confirm } from "../../../shell/api";
import { BaseBranchPicker } from "../../../shell/git";
import { Button, Calendar, Checkbox, Combobox, Dialog, Field, Input, Popover, ScrollArea, Select, Switch, Tabs } from "../../../ui";
import { useCopy } from "../accounts/parts";
import { errorText } from "../asked";
import { NumberControl, TimeInput } from "../control";
import { ModelPicker } from "../models";
import { serverName } from "../scope";
import { serverValue } from "../servers";
import { settingsData } from "../source";

const kinds: readonly { value: ScheduleKind; label: string }[] = [
  { value: "time", label: "At a time" },
  { value: "once", label: "Once" },
  { value: "interval", label: "Every interval" },
  { value: "webhook", label: "On webhook" },
];

const threads: readonly { value: TaskThread; label: string }[] = [
  { value: "new", label: "New thread each run" },
  { value: "continue", label: "One thread, continuing the conversation" },
  { value: "fresh", label: "One thread, fresh session each run" },
];

const places: readonly { value: TaskPlace; label: string }[] = [
  { value: "worktree", label: "Create a new worktree" },
  { value: "root", label: "Use the project's own folder" },
  { value: "checkout", label: "Use a specific checkout" },
];

const rules: readonly { value: WebhookFilter["rule"]; label: string }[] = [
  { value: "equals", label: "equals" },
  { value: "notEquals", label: "does not equal" },
  { value: "in", label: "is one of" },
  { value: "startsWith", label: "starts with" },
  { value: "exists", label: "exists" },
];

// Monday first; 0 is Sunday, as the server counts.
const weekdays = [
  { day: 1, short: "Mo", name: "Monday" },
  { day: 2, short: "Tu", name: "Tuesday" },
  { day: 3, short: "We", name: "Wednesday" },
  { day: 4, short: "Th", name: "Thursday" },
  { day: 5, short: "Fr", name: "Friday" },
  { day: 6, short: "Sa", name: "Saturday" },
  { day: 0, short: "Su", name: "Sunday" },
] as const;

const WEBHOOK_PROMPT = "Handle this webhook:\n{{body}}";
const MOST_FILTERS = 16;
const soon = () => {
  const next = new Date(Date.now() + 60 * 60_000);
  const two = (value: number) => String(value).padStart(2, "0");
  return { date: `${next.getFullYear()}-${two(next.getMonth() + 1)}-${two(next.getDate())}`, time: `${two(next.getHours())}:00` };
};

interface Part {
  draft: TaskDraft;
  /** The text for a field that keeps the task from being saved. */
  at: (field: TaskField, index?: number) => string | undefined;
  change: (next: Partial<TaskDraft>) => void;
}

function Filters(props: Part) {
  const filters = () => props.draft.filters;
  const change = (index: number, next: Partial<WebhookFilter>) => props.change({ filters: filters().map((filter, place) => (place === index ? { ...filter, ...next } : filter)) });
  return (
    <View class="gap-2">
      <View class="flex-row items-center gap-3">
        <View class="min-w-0 flex-1 gap-0.5">
          <Text class="text-sm font-medium text-foreground">Filters</Text>
          <Text class="text-xs text-muted-foreground">The task runs only when every filter matches. Separate the values of “is one of” with commas.</Text>
        </View>
        <Button size="sm" variant="outline" icon="plus" label="Add filter" disabled={filters().length >= MOST_FILTERS} onPress={() => props.change({ filters: [...filters(), { path: "", rule: "equals", value: "" }] })} />
      </View>
      <Each of={filters()} key="index">
        {(filter, index) => (
          <View class="gap-1">
            <View class="flex-row flex-wrap items-center gap-2">
              <Input class="min-w-36 flex-1" accessibilityLabel={`Filter ${index() + 1}: path`} placeholder="body.action" value={filter().path} onChange={(path) => change(index(), { path })} />
              <Select class="w-36 min-w-36" accessibilityLabel={`Filter ${index() + 1}: rule`} options={rules} value={filter().rule} onChange={(rule) => change(index(), { rule: rule as WebhookFilter["rule"] })} />
              <If when={filter().rule !== "exists"}>
                <Input class="min-w-36 flex-1" accessibilityLabel={`Filter ${index() + 1}: value`} placeholder={filter().rule === "in" ? "opened, reopened" : "opened"} value={filter().value} onChange={(value) => change(index(), { value })} />
              </If>
              <Button size="icon-sm" variant="ghost-destructive" icon="x" accessibilityLabel={`Remove filter ${index() + 1}`} hint="Remove" onPress={() => props.change({ filters: filters().filter((_, place) => place !== index()) })} />
            </View>
            <If when={props.at("filter", index())}><Text class="text-xs text-destructive-foreground">{props.at("filter", index())}</Text></If>
          </View>
        )}
      </Each>
    </View>
  );
}

/** The address other programs call. It exists once the task is saved. */
function Address(props: { server: string; id: string | null }) {
  const list = serverValue(settingsData().Tasks, () => props.server);
  const task = () => list()?.tasks.find((entry) => entry.id === props.id);
  const { copied, copy } = useCopy();
  const change = async () => {
    if (!(await confirm({ title: "Make a new address?", description: "The current address stops working at once.", confirmLabel: "Make a new one", destructive: true }))) return;
    void attempt("Could not make a new address", settingsData().Tasks.newAddress(props.server, props.id!));
  };
  return (
    <If when={task()?.address} else={<Text class="text-sm text-muted-foreground">The address appears after you save.</Text>}>
      {(address) => (
        <View class="gap-1">
          <View class="flex-row items-center gap-2">
            <Input class="min-w-0 flex-1" accessibilityLabel="Webhook address" value={address()} disabled />
            <Button size="sm" variant="outline" icon={copied() ? "check" : "copy"} label={copied() ? "Copied" : "Copy"} onPress={() => copy(address())} />
            <Button size="sm" variant="outline" icon="refresh-cw" label="New address" onPress={() => void change()} />
          </View>
          <If when={task()?.addressNote}><Text class="text-xs text-muted-foreground">{task()!.addressNote}</Text></If>
        </View>
      )}
    </If>
  );
}

function Webhook(props: Part & { server: string }) {
  return (
    <View class="gap-4">
      <Address server={props.server} id={props.draft.id ?? null} />
      <Text class="text-xs text-muted-foreground">
        {"Each request runs the prompt. Use {{body.path}}, {{headers.name}}, {{query.name}}, {{body}} or {{request}} in the prompt; only what it names reaches the agent."}
      </Text>
      <Filters {...props} />
      <Field label="Key of a repeated request" help="Requests with the same key run only once within 7 days." error={props.at("repeatKey")}>
        <Input accessibilityLabel="Key of a repeated request" placeholder="{{headers.delivery-id}}" value={props.draft.repeatKey} invalid={props.at("repeatKey") !== undefined} onChange={(repeatKey) => props.change({ repeatKey })} />
      </Field>
      <View class="flex-row flex-wrap gap-4">
        <Field class="min-w-56 flex-1" label="Key to join requests by" help="Requests with the same key run once, with the newest one, when the time after the first is over." error={props.at("joinKey")}>
          <Input accessibilityLabel="Key to join requests by" placeholder="{{body.id}}" value={props.draft.joinKey} invalid={props.at("joinKey") !== undefined} onChange={(joinKey) => props.change({ joinKey })} />
        </Field>
        <Field class="w-40" label="Join for, in seconds" help="10 to 3600." error={props.at("joinSeconds")}>
          <Input accessibilityLabel="Join for, in seconds" placeholder="120" value={props.draft.joinSeconds} invalid={props.at("joinSeconds") !== undefined} onChange={(joinSeconds) => props.change({ joinSeconds })} />
        </Field>
      </View>
      <View class="flex-row items-center gap-3">
        <View class="min-w-0 flex-1 gap-0.5">
          <Text class="text-sm font-medium text-foreground">Require a signature</Text>
          <Text class="text-xs text-muted-foreground">Turn requests away that carry no valid HMAC-SHA256 signature of their body.</Text>
        </View>
        <Switch checked={props.draft.signed} accessibilityLabel="Require a signature" onChange={(signed) => props.change({ signed })} />
      </View>
      <If when={props.draft.signed}>
        <View class="flex-row flex-wrap gap-3">
          <Field class="min-w-44 flex-1" label="Header" error={props.at("signature")}>
            <Input accessibilityLabel="Signature header" value={props.draft.signatureHeader} onChange={(signatureHeader) => props.change({ signatureHeader })} />
          </Field>
          <Field class="w-28" label="Prefix">
            <Input accessibilityLabel="Signature prefix" placeholder="None" value={props.draft.signaturePrefix} onChange={(signaturePrefix) => props.change({ signaturePrefix })} />
          </Field>
          <Field class="w-28" label="Encoding">
            <Select class="w-28 min-w-28" accessibilityLabel="Signature encoding" options={[{ value: "hex", label: "hex" }, { value: "base64", label: "base64" }]} value={props.draft.signatureEncoding} onChange={(signatureEncoding) => props.change({ signatureEncoding })} />
          </Field>
          <Field class="min-w-44 flex-1" label="Secret">
            <Input masked accessibilityLabel="Signature secret" placeholder={props.draft.secretSaved ? "Saved. Type to replace it." : "Shared secret"} value={props.draft.secret} onChange={(secret) => props.change({ secret })} />
          </Field>
        </View>
      </If>
    </View>
  );
}

function When(props: Part & { zone: string | null }) {
  const toggle = (day: number) => {
    const days = props.draft.weekdays.includes(day) ? props.draft.weekdays.filter((entry) => entry !== day) : [...props.draft.weekdays, day];
    if (days.length > 0) props.change({ weekdays: days });
  };
  return (
    <View class="gap-1">
      <If
        when={props.draft.kind === "interval"}
        else={
          <View class="flex-row flex-wrap items-center gap-2">
            <Text class="text-sm text-foreground">{props.draft.kind === "once" ? "Run on" : "Run at"}</Text>
            <If when={props.draft.kind === "once"}>
              <Popover padding="compact" trigger={<Button size="sm" variant="outline" icon="calendar" label={props.draft.date || "Choose a day"} accessibilityLabel={`Day: ${props.draft.date}. Change it`} />}>
                <Calendar value={props.draft.date} firstDayOfWeek={1} onChange={(date) => typeof date === "string" && props.change({ date })} />
              </Popover>
            </If>
            <If when={props.draft.kind === "once"}><Text class="text-sm text-foreground">at</Text></If>
            <TimeInput label="Time" value={props.draft.time} onChange={(time) => props.change({ time })} />
            <If when={props.draft.kind === "time" && props.zone}><Text class="text-xs text-muted-foreground">{props.zone}</Text></If>
            <If when={props.draft.kind === "time"}>
              <View class="flex-row items-center gap-1" role="group" accessibilityLabel="Days to run">
                <Text class="pr-1 text-sm text-foreground">on</Text>
                {weekdays.map(({ day, short, name }) => (
                  <Button size="sm" variant={props.draft.weekdays.includes(day) ? "secondary" : "ghost-muted"} selected={props.draft.weekdays.includes(day)} label={short} accessibilityLabel={name} onPress={() => toggle(day)} />
                ))}
              </View>
            </If>
          </View>
        }
      >
        <View class="flex-row items-center gap-2">
          <Text class="text-sm text-foreground">Run every</Text>
          <NumberControl label="Interval" unit={props.draft.minutes === "1" ? "minute" : "minutes"} min={1} max={525_600} value={Number(props.draft.minutes)} onChange={(minutes) => props.change({ minutes: String(minutes) })} />
        </View>
      </If>
      <If when={props.at("time") || props.at("minutes")}><Text class="text-xs text-destructive-foreground">{props.at("time") ?? props.at("minutes")}</Text></If>
    </View>
  );
}

export function TaskForm(props: { server: string; draft: TaskDraft; servers: readonly string[]; onServer: (server: string) => void; onClose: () => void }) {
  const tasks = settingsData().Tasks;
  const draft = signal(props.draft);
  const tried = signal(false);
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const change = (next: Partial<TaskDraft>) => draft.update((now) => ({ ...now, ...next }));
  const problem = () => (tried() ? tasks.problem(props.server, draft()) : null);
  const at = (field: TaskField, index = 0) => (problem()?.field === field && problem()!.index === index ? problem()!.text : undefined);
  // The draft is a new object with every key typed; what stands there depends only on these.
  const place = computed(() => draft().place);
  const list = serverValue(tasks, () => props.server);
  const saved = props.draft.id != null;
  const gone = () => saved && list() !== null && !list()!.tasks.some((task) => task.id === props.draft.id);
  const projects = () => client().projects().filter((project) => project.server === props.server);
  const chats = () =>
    client().threads.keys().flatMap((key) => {
      const chat = client().threads.find(key);
      return chat && chat.server === props.server && chat.projectId === draft().project ? [{ value: chat.id, label: chat.title || "Untitled thread" }] : [];
    });
  const choices = () => {
    const found = chats();
    const own = untracked(list)?.tasks.find((task) => task.id === props.draft.id)?.chat;
    // Older settled threads are not among the ones the app holds; the saved one still has its name.
    if (draft().chat && !found.some((chat) => chat.value === draft().chat)) found.unshift({ value: draft().chat, label: own?.thread === draft().chat ? own.title : "The chosen thread" });
    return [{ value: "", label: "Started by the first run" }, ...found];
  };
  const submit = async () => {
    tried.set(true);
    if (saving() || gone() || tasks.problem(props.server, draft())) return;
    saving.set(true);
    failure.set(null);
    try {
      await tasks.save(props.server, draft());
      props.onClose();
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  return (
    <Dialog
      open
      size="xl"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={saved ? "Edit scheduled task" : "New scheduled task"}
      footer={
        <View class="flex-1 flex-row items-center gap-3">
          <View class="min-w-0 flex-1 flex-row items-center gap-2">
            <Switch checked={draft().enabled} accessibilityLabel="Enabled" onChange={(enabled) => change({ enabled })} />
            <Text class="min-w-0 shrink text-xs text-muted-foreground">{draft().enabled ? "Enabled" : "Off: it stays saved and does not run"}</Text>
          </View>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label={saved ? "Save task" : "Create task"} loading={saving()} disabled={gone()} onPress={() => void submit()} />
        </View>
      }
    >
      <ScrollArea class="max-h-128 min-h-0 shrink" contentClass="gap-4 px-1 pb-1">
        <If when={failure() || gone()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{gone() ? "This task was deleted. Copy what you need before you close this." : failure()}</Text></If>
        <Field label="Title" error={at("title")}>
          <Input accessibilityLabel="Title" placeholder="Nightly dependency check" value={draft().title} autoFocus={!saved} invalid={at("title") !== undefined} onChange={(title) => change({ title })} />
        </Field>
        {!saved && props.servers.length > 1 ? (
          <Field label="Server">
            <Select class="w-full" accessibilityLabel="Server of the task" options={props.servers.map((server) => ({ value: server, label: serverName(server) }))} value={props.server} onChange={props.onServer} />
          </Field>
        ) : null}
        <View class="flex-row flex-wrap gap-4">
          <Field class="min-w-56 flex-1" label="Project" error={at("project")}>
            <Select
              class="w-full"
              accessibilityLabel="Project of the task"
              placeholder="Choose a project"
              options={projects().map((project) => ({ value: project.id, label: project.title }))}
              value={draft().project || null}
              onChange={(project) => change({ project, chat: project === props.draft.project ? props.draft.chat : "", branch: project === props.draft.project ? props.draft.branch : "", checkout: "" })}
            />
          </Field>
          <Field class="min-w-56 flex-1" label="Workspace">
            <Select class="w-full" accessibilityLabel="Workspace" options={places} value={draft().place} onChange={(place) => change({ place: place as TaskPlace })} />
          </Field>
        </View>
        {place() === "worktree" ? (
          <Field label="Base branch">
            <View class="flex-row flex-wrap items-center gap-3">
              <Each of={draft().project ? [draft().project] : []} key={(project) => project}>
                {(project) => <BaseBranchPicker server={props.server} projectId={project()} value={draft().branch || null} onChange={(branch) => change({ branch })} />}
              </Each>
              <If when={draft().branch}>
                <Button size="sm" variant="ghost-muted" label="Use the default" hint="Start from the project's default branch" onPress={() => change({ branch: "" })} />
              </If>
              <Checkbox label="Start from the newest on origin" checked={draft().fromOrigin} onChange={(fromOrigin) => change({ fromOrigin })} />
            </View>
          </Field>
        ) : place() === "checkout" ? (
          <Field label="Path of the checkout" error={at("checkout")}>
            <Input accessibilityLabel="Path of the checkout" value={draft().checkout} invalid={at("checkout") !== undefined} onChange={(checkout) => change({ checkout })} />
          </Field>
        ) : null}
        <View class="flex-row flex-wrap gap-4">
          <Field class="min-w-56 flex-1" label="Thread">
            <Select class="w-full" accessibilityLabel="Thread" options={threads} value={draft().thread} onChange={(thread) => change({ thread: thread as TaskThread, ...(thread === "new" ? { chat: "" } : {}) })} />
          </Field>
          <If when={draft().thread !== "new"}>
            <Field class="min-w-56 flex-1" label="Which thread">
              <Combobox class="w-full" accessibilityLabel="Which thread" empty="No thread of the project has this name" options={choices()} value={draft().chat} onChange={(chat) => change({ chat: chat ?? "" })} />
            </Field>
          </If>
        </View>
        <If when={draft().thread === "continue"}>
          <Field label="While the thread works" help={draft().steer ? "The prompt goes into the turn that runs, when it can take it. Otherwise it waits for its turn." : "The prompt waits for the turn that runs to end, then starts a new one."}>
            <Tabs variant="segmented" accessibilityLabel="While the thread works" tabs={[{ value: "queue", label: "Queue" }, { value: "auto", label: "Steer or start" }]} value={draft().steer ? "auto" : "queue"} onChange={(value) => change({ steer: value === "auto" })} />
          </Field>
        </If>
        <Field label="Prompt" error={at("prompt")}>
          <Input multiline accessibilityLabel="Prompt" placeholder="What should the agent do each time this runs?" value={draft().prompt} invalid={at("prompt") !== undefined} onChange={(prompt) => change({ prompt })} />
        </Field>
        <Field label="Model" error={at("model")} help={draft().chat ? "The thread keeps the model it has." : undefined}>
          <ModelPicker server={props.server} label="Model of the task" class="w-72" placeholder="The project's default model" selection={(draft().model as never) ?? null} disabled={draft().chat !== ""} onChange={(model) => change({ model: model as never })} />
        </Field>
        <View class="gap-3 rounded-xl border border-border p-4">
          <View class="flex-row flex-wrap items-center gap-3">
            <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">Schedule</Text>
            <Tabs
              variant="segmented"
              accessibilityLabel="Kind of schedule"
              tabs={kinds}
              value={draft().kind}
              onChange={(kind) => change({ kind: kind as ScheduleKind, ...(kind === "once" && !draft().date ? soon() : {}), ...(kind === "webhook" && !draft().prompt.trim() ? { prompt: WEBHOOK_PROMPT } : {}) })}
            />
          </View>
          <If when={draft().kind === "webhook"} else={<When zone={list()?.zone ?? null} draft={draft()} at={at} change={change} />}>
            <Webhook server={props.server} draft={draft()} at={at} change={change} />
          </If>
        </View>
        <If when={draft().kind !== "webhook"}>
          <Field label="Check before a run" help="A shell command that runs first. The agent starts only when it ends with 0. Leave it empty to run always.">
            <Input accessibilityLabel="Check before a run" placeholder={'test -n "$(git status --porcelain)"'} value={draft().gate} onChange={(gate) => change({ gate })} />
          </Field>
        </If>
      </ScrollArea>
    </Dialog>
  );
}
