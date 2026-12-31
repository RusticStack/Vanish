// The messages that wait for the turn to end, and the goal the agent works toward.
import { signal, Text, View } from "nsh";
import { Button, cx, Icon, Menu, onPhone, ScrollArea, tooltip } from "../../ui";
import { attempt, shortcutFor } from "../../shell/api";
import { editSchedule } from "../../shell/schedules";
import type { Composing, Goal, Notice, QueuedMessage } from "./data";
import { interactionModes, runtimeModes } from "./modes";

const FOLDED = 2;

/** Who wrote it, and what it runs with where that is not what the chat shows. */
const aboutOf = ({ from, interactionMode, runtimeMode }: QueuedMessage) =>
  [from, interactionMode && interactionModes[interactionMode], runtimeMode && runtimeModes[runtimeMode].label].filter(Boolean).join(" · ");

function QueueRow(props: { message: QueuedMessage; server: string; first: boolean; last: boolean; editing: boolean; editable: boolean; brief: boolean; disabled: boolean; onMove: (step: 1 | -1) => void; onSend: () => void; onEdit: () => void; onRemove: () => void }) {
  const over = signal(false);
  const actions = () => over() || props.editing || props.first;
  return (
    <View
      class={cx("min-h-9 flex-row items-center gap-1 rounded-lg px-2 hover:bg-accent focus-within:bg-accent", props.editing && "bg-accent")}
      onMouseEnter={() => over.set(true)}
      onMouseLeave={() => over.set(false)}
      onFocusIn={() => over.set(true)}
      onFocusOut={() => over.set(false)}
      role="group"
      accessible={false}
      accessibilityLabel={props.message.text}
    >
      <Icon name={props.message.saving ? "clock" : "corner-up-right"} size="sm" class="mr-1" />
      <View class="min-w-0 flex-1">
        <If when={aboutOf(props.message)}>{(about) => <Text class="truncate text-xs text-muted-foreground">{about()}</Text>}</If>
        <Text class="truncate text-sm text-foreground">{props.message.text}</Text>
      </View>
      <If when={props.message.attachments.length > 0}>
        <Text class="shrink-0 text-xs text-muted-foreground">{`${props.message.attachments.length} ${props.message.attachments.length === 1 ? "file" : "files"}`}</Text>
      </If>
      <If when={props.editing && !props.brief}><Text class="shrink-0 text-xs text-muted-foreground">Editing below</Text></If>
      <If
        when={props.brief}
        else={
          // Kept in place, so that a row does not jump under the pointer.
          <View class={cx("shrink-0 flex-row items-center", !actions() && "opacity-0")}>
            <If when={props.message.automation}>
              {(task) => <Button variant="ghost-muted" size="icon-xs" icon="calendar-clock" accessibilityLabel="Open the scheduled task" hint="Open the scheduled task" onPress={() => editSchedule(props.server, task())} />}
            </If>
            {props.first && props.last ? null : (
              <>
                <Button variant="ghost-muted" size="icon-xs" icon="chevron-up" accessibilityLabel="Move up" hint="Move up" disabled={props.disabled || props.first} onPress={() => props.onMove(-1)} />
                <Button variant="ghost-muted" size="icon-xs" icon="chevron-down" accessibilityLabel="Move down" hint="Move down" disabled={props.disabled || props.last} onPress={() => props.onMove(1)} />
              </>
            )}
            <Button
              variant="ghost-muted"
              size="icon-xs"
              icon="arrow-up"
              accessibilityLabel="Send now"
              hint={props.message.held ?? "Send into the running turn"}
              keys={props.first && !props.message.held ? shortcutFor("thread.steerQueuedMessage") : undefined}
              disabled={props.disabled || props.message.held !== null}
              onPress={props.onSend}
            />
            <Button variant="ghost-muted" size="icon-xs" icon="pencil" accessibilityLabel="Edit" hint={props.editable || props.editing ? "Edit in the message field" : "Save or cancel the message you are editing first"} keys={props.last ? shortcutFor("thread.editQueuedMessage") : undefined} disabled={props.disabled || !props.editable} onPress={props.onEdit} />
            <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Remove from queue" hint="Remove from queue" disabled={props.disabled} onPress={props.onRemove} />
          </View>
        }
      >
        <Menu
          align="end"
          items={[
            ...(props.first && props.last ? [] : [
              { label: "Move up", icon: "chevron-up", disabled: props.disabled || props.first, onSelect: () => props.onMove(-1) },
              { label: "Move down", icon: "chevron-down", disabled: props.disabled || props.last, onSelect: () => props.onMove(1) },
            ] as const),
            { label: "Send now", icon: "arrow-up", disabled: props.disabled || props.message.held !== null, onSelect: props.onSend },
            { label: "Edit", icon: "pencil", disabled: props.disabled || !props.editable, onSelect: props.onEdit },
            !!props.message.automation && { label: "Open the scheduled task", icon: "calendar-clock", onSelect: () => editSchedule(props.server, props.message.automation!) },
            { label: "Remove from queue", icon: "x", disabled: props.disabled, onSelect: props.onRemove },
          ]}
          trigger={<Button variant="ghost-muted" size="icon-xs" icon="ellipsis" accessibilityLabel="Actions" />}
        />
      </If>
    </View>
  );
}

/** `brief`: a row has one menu instead of its buttons. */
export function Queue(props: { data: Composing; server: string; editing: string | null; brief: boolean; onEdit: (message: QueuedMessage) => void }) {
  const all = signal(false);
  const busy = signal(false);
  const messages = () => props.data.queue();
  const shown = () => (all() || messages().length <= FOLDED + 1 ? messages() : messages().slice(0, FOLDED));
  const run = async (failure: string, command: () => Promise<void>) => {
    if (busy()) return;
    busy.set(true);
    await attempt(failure, command());
    busy.set(false);
  };
  const move = (index: number, step: 1 | -1) => {
    const list = messages();
    // Down: behind the next one, which is before the one after it.
    const before = list[step === -1 ? index - 1 : index + 2]?.runId ?? null;
    void run("Could not move the message", () => props.data.moveQueued(list[index]!.runId, before));
  };
  return (
    <If when={messages().length > 0}>
      <View class="mx-5.5 rounded-t-2xl border border-b-0 border-border bg-card p-1" role="list" accessibilityLabel={`${messages().length} waiting messages`} testID="queue">
        <View style={{ maxHeight: 224 }}>
          <ScrollArea class="shrink">
            <Each of={shown()} key={(message) => message.runId}>
              {(message, index) => (
                <QueueRow
                  message={message()}
                  server={props.server}
                  first={index() === 0}
                  last={index() === messages().length - 1}
                  editing={props.editing === message().runId}
                  editable={props.editing === null}
                  brief={props.brief}
                  disabled={busy() || message().saving || !props.data.connected()}
                  onMove={(step) => move(index(), step)}
                  onSend={() => void run("Could not send the message", () => props.data.sendQueued(message().runId))}
                  onEdit={() => props.onEdit(message())}
                  onRemove={() => void run("Could not remove the message", () => props.data.removeQueued(message().runId))}
                />
              )}
            </Each>
          </ScrollArea>
        </View>
        <If when={messages().length > FOLDED + 1}>
          <Button variant="ghost-muted" size="xs" label={all() ? "Show fewer" : `Show all ${messages().length} waiting messages`} onPress={() => all.update((on) => !on)} />
        </If>
      </View>
    </If>
  );
}

/** `brief`: without how far it is, which its description tells too. */
export function GoalLine(props: { data: Composing; brief: boolean }) {
  const goal = (): Goal | null => props.data.goal();
  return (
    <If when={goal()}>
      {(shown) => (
        <View class="mx-5.5 min-h-9 flex-row items-center gap-2 rounded-t-2xl border border-b-0 border-border bg-card px-3" role="group" accessible={false} accessibilityLabel={`${shown().title}: ${shown().objective}`}>
          <Icon name="target" size="sm" tone={shown().active ? "primary" : "muted"} />
          <Text class="shrink-0 text-sm font-medium text-foreground">{shown().title}</Text>
          <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground" tooltip={tooltip([shown().objective, props.brief && shown().progress].filter(Boolean).join("\n"), undefined, "top")}>
            {shown().objective}
          </Text>
          <If when={!props.brief && shown().progress}><Text class="shrink-0 text-xs text-muted-foreground">{shown().progress}</Text></If>
          <If when={shown().canResume}>
            <Button variant="ghost-muted" size="xs" label="Resume" onPress={() => void attempt("Could not resume the goal", props.data.setGoal("resume"))} />
          </If>
          <If when={shown().canClear}>
            <Button variant="ghost-muted" size="xs" label="Clear" accessibilityLabel="Clear the goal" onPress={() => void attempt("Could not clear the goal", props.data.setGoal("clear"))} />
          </If>
        </View>
      )}
    </If>
  );
}

const noticeIcons = { info: "info", warning: "triangle-alert", error: "circle-alert" } as const;
const noticeTones = { info: "muted", warning: "warning", error: "destructive" } as const;

export function Notices(props: { notices: readonly Notice[]; onAct: (notice: Notice, action: string | null) => void }) {
  // A refused move can include the whole instruction. Leave room for the editor.
  const detail = (notice: () => Notice) => (
    <If
      when={notice().detail?.includes("\n")}
      else={<Text class={cx("text-sm text-muted-foreground", !onPhone() && "min-w-0 flex-1")}>{notice().detail ?? ""}</Text>}
    >
      <ScrollArea class={cx("max-h-24", !onPhone() && "min-w-0 flex-1")}>
        <Text class="text-sm text-muted-foreground">{notice().detail ?? ""}</Text>
      </ScrollArea>
    </If>
  );
  const buttons = (notice: () => Notice) => (
    <Each of={notice().actions} key={(action) => action.id}>
      {(action) => <Button variant="ghost" size={onPhone() ? "sm" : "xs"} label={action().label} onPress={() => props.onAct(notice(), action().id)} />}
    </Each>
  );
  // Two of them leave a phone no room for the text beside them.
  const under = (notice: Notice) => onPhone() && notice.actions.length > 1;
  return (
    <Each of={props.notices} key={(notice) => notice.id}>
      {(notice) => (
        <View
          class={cx("mx-5.5 min-h-9 flex-row content-center items-center gap-x-2 rounded-t-2xl border border-b-0 border-border bg-card px-3 py-1", !onPhone() && "flex-wrap")}
          role={notice().tone === "info" ? "status" : "alert"}
        >
          <Icon name={noticeIcons[notice().tone]} size="sm" tone={noticeTones[notice().tone]} />
          {onPhone() ? (
            <View class="min-w-0 flex-1 py-1">
              <Text class="text-sm font-medium text-foreground">{notice().title}</Text>
              <If when={notice().detail}>{detail(notice)}</If>
              <If when={under(notice())}><View class="-ml-3 flex-row">{buttons(notice)}</View></If>
            </View>
          ) : (
            <>
              <Text class="shrink-0 text-sm font-medium text-foreground">{notice().title}</Text>
              {detail(notice)}
            </>
          )}
          <If when={!under(notice())}>{buttons(notice)}</If>
          <If when={notice().dismissible}><Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Dismiss" hint="Dismiss" onPress={() => props.onAct(notice(), null)} /></If>
        </View>
      )}
    </Each>
  );
}
