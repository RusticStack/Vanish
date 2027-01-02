// One thread in the list, as a card of three lines or as a single line. Rows are reused for
// other threads while scrolling, so nothing of a thread is remembered here: it is read from the row.
import { signal, Text, untracked, View, type JSX } from "nsh";
import { chatKey, client, focusRegion, hasUnsent, PullRequestBadge, setting, type ChatRef } from "../../shell/api";
import { showTerminal } from "../../shell/terminals";
import { Button, ContextMenu, cx, focusRing, HoverCard, Icon, Kbd, markBackground, Menu, onPhone, phone, ProviderIcon, providerLabels, Spinner } from "../../ui";
import { act, discardDraft, openThread } from "./actions";
import { ago, MINUTE, until, useClock } from "./clock";
import { sidebarData, type ThreadRow } from "./data";
import { ThreadDetails } from "./details";
import { DropLine, dragging, rowDrag, sweepDrag, sweptBy } from "./drag";
import { filesOver, rowTakesFiles } from "./file-drop";
import { jumpHints } from "./keys";
import { machines } from "./machines";
import { snoozeEntries, threadEntries } from "./menus";
import { placed, rowPressed } from "./places";
import { ProjectBadge } from "./project-badge";
import { RenameField } from "./rename-field";
import { clearSelection, compactList, isSelected, renaming, selectionSize, selectTo, toggleSelected } from "./state";
import { StatusMark, statusWords } from "./status";
import { Swipe } from "./swipe";
import { runningTerminals, terminalWords } from "./terminals";

const chatOf = (row: ThreadRow): ChatRef => ({ server: row.server, thread: row.thread });

/** The row whose snooze menu is open. Its actions stay while the pointer is in the menu. */
const snoozing = signal<string | null>(null);

/** The row that was pressed. Its details stay away until the pointer leaves it, also when it moves in the list meanwhile. */
const quiet = signal<string | null>(null);

/** Something unsent stands in its message field. The open chat shows that itself. */
const isUnsent = (row: ThreadRow) => !row.open && hasUnsent(chatKey(chatOf(row)));

/** Its row is a line in a project: the state stands first there. */
const inFolder = (row: ThreadRow) => row.look === "folder";

/** What a row is called after its title: its state and project. */
function words(row: ThreadRow) {
  const terminals = runningTerminals(chatOf(row));
  return [row.finished ? "Finished" : statusWords(row.status), row.note, row.waitsForPullRequest ? "Snoozed until the PR changes" : null, row.started ? "Started by a thread above" : null, row.providers[0] ? providerLabels[row.providers[0]] : null, row.projectTitle, row.branch, row.serverLabel, row.pinned ? "Pinned" : null, isUnsent(row) ? "Unsent text" : null, terminals ? terminalWords(terminals.length) : null].filter(Boolean).join(", ");
}

const isBusy = (row: ThreadRow) => row.status === "preparing" || row.status === "working" || row.status === "goal";

/** Titles that need no look stand back until the pointer or the keyboard is on their row. */
function titleInk(row: ThreadRow) {
  if (row.section === "settled" || row.section === "snoozed")
    return cx("group-hover:text-sidebar-foreground group-focus-visible:text-sidebar-foreground", row.recedes ? "text-sidebar-label" : "text-sidebar-muted-foreground");
  if (row.recedes && !isBusy(row)) return "text-sidebar-foreground/85 group-hover:text-sidebar-foreground group-focus-visible:text-sidebar-foreground";
  return "font-medium text-sidebar-foreground";
}

function Title(props: { id: string; row: ThreadRow }) {
  return (
    <If
      when={renaming() === props.id}
      else={
        <Text class={cx("min-w-0 flex-1 truncate", onPhone() ? "text-base" : "text-sm", titleInk(props.row))}>
          {props.row.title}
        </Text>
      }
    >
      <RenameField chat={chatOf(props.row)} title={props.row.title} onDone={() => untracked(renaming) === props.id && renaming.set(null)} />
    </If>
  );
}

function Time(props: { row: ThreadRow }) {
  const now = useClock(MINUTE);
  const text = () => {
    if (props.row.waitsForPullRequest) return "PR";
    if (props.row.wakesAt != null && props.row.section === "snoozed") return until(props.row.wakesAt, now());
    return props.row.time == null ? "" : ago(props.row.time, now());
  };
  return (
    <View class="shrink-0 flex-row items-center gap-1">
      <If when={props.row.section === "snoozed"}><Icon name="alarm-clock" size="xs" tone="sidebar-muted" /></If>
      <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{text()}</Text>
    </View>
  );
}

/** Settle, snooze and wake, in the place of the time while the pointer is on the row. */
function Actions(props: { id: string; row: ThreadRow }) {
  const run = (verb: "settle" | "unsettle" | "wake") => void act([chatOf(props.row)], { verb });
  return (
    <View class="shrink-0 flex-row items-center gap-0.5">
      <If when={isUnsent(props.row)}><Button size="icon-micro" variant="ghost-muted" icon="x" hint="Discard draft" onPress={() => void discardDraft(chatKey(chatOf(props.row)))} /></If>
      <If when={props.row.section === "snoozed"}>
        <View {...sweepDrag(() => props.id, "wake")}><Button size="icon-micro" variant="ghost-muted" icon="alarm-clock-off" hint="Wake" onPress={() => run("wake")} /></View>
      </If>
      <If when={props.row.section === "settled"}>
        <View {...sweepDrag(() => props.id, "unsettle")}><Button size="icon-micro" variant="ghost-muted" icon="undo-2" hint="Un-settle" onPress={() => run("unsettle")} /></View>
      </If>
      <If when={props.row.section !== "snoozed" && props.row.section !== "settled"}>
        <If when={props.row.canSnooze}>
          <Menu
            align="end"
            open={snoozing() === props.id}
            onOpenChange={(open) => snoozing.set(open ? props.id : null)}
            trigger={<Button size="icon-micro" variant="ghost-muted" icon="clock" hint="Snooze" />}
            items={snoozeEntries([chatOf(props.row)], props.row.status === "woke")}
          />
        </If>
        <View {...sweepDrag(() => props.id, "settle")}><Button size="icon-micro" variant="ghost-muted" icon="circle-check" hint="Settle" onPress={() => run("settle")} /></View>
      </If>
    </View>
  );
}

const sweepIcons = { settle: "circle-check", unsettle: "undo-2", wake: "alarm-clock-off" } as const;

/** The computer runs short and this thread's agent is among the largest there. */
function Heavy(props: { row: ThreadRow }) {
  return (
    <If when={machines().note(chatOf(props.row))}>
      {(note) => <View accessible accessibilityLabel={note()}><Icon name="triangle-alert" size="xs" tone="warning" /></View>}
    </If>
  );
}

/** What goes on in it besides the agent: a program in a terminal, a message that is not sent. */
function Marks(props: { row: ThreadRow }) {
  const chat = () => chatOf(props.row);
  return (
    <>
      <If when={runningTerminals(chat())}>
        {(terminals) => (
          <Button size="icon-micro" variant="ghost-muted" icon="square-terminal" hint="Terminal process running" onPress={() => {
            openThread(chat());
            showTerminal(chat(), terminals()[0]!);
          }} />
        )}
      </If>
      <If when={isUnsent(props.row)}>
        <View accessible accessibilityLabel="Unsent text"><Icon name="square-pen" size="xs" tone="warning" /></View>
      </If>
      <Heavy row={props.row} />
    </>
  );
}

interface LineProps {
  id: string;
  row: ThreadRow;
  jump: number | null;
  /** The pointer is on the row. */
  pointed: boolean;
}

/** The end of a row's first line: the shortcut while its key is held, the actions under the pointer, else state or time. */
function End(props: LineProps) {
  return (
    <If when={jumpHints() && props.jump !== null} else={
      <If when={props.pointed || snoozing() === props.id} else={
        <View class="shrink-0 flex-row items-center">
          <If when={sweptBy(props.id)} else={
            <If when={props.row.status === "none"} else={<StatusMark status={props.row.status} iconOnly={compactList() && (inFolder(props.row) || props.row.look === "card")} since={inFolder(props.row) ? null : props.row.statusSince} />}>
              <If when={props.row.finished && props.row.section !== "snoozed" && (inFolder(props.row) || props.row.open)} else={<Time row={props.row} />}>
                <View class="shrink-0 flex-row items-center gap-1" accessible accessibilityLabel="Finished">
                  <Icon name="check" size="xs" tone="sidebar-muted" />
                  <If when={!compactList() && (!onPhone() || props.row.open)}><Text class="text-xs text-sidebar-muted-foreground">Finished</Text></If>
                </View>
              </If>
            </If>
          }>
            {(verb) => <Icon name={sweepIcons[verb()]} size="sm" tone="foreground" />}
          </If>
        </View>
      }>
        <If when={inFolder(props.row) || props.row.look === "card"}><StatusMark status={props.row.status} iconOnly /></If>
        <If when={compactList() && (inFolder(props.row) || props.row.look === "card")} else={<Actions id={props.id} row={props.row} />}>
          <Menu
            align="end"
            open={snoozing() === props.id}
            onOpenChange={(open) => snoozing.set(open ? props.id : null)}
            trigger={<Button size="icon-xs" variant="ghost-muted" icon="ellipsis" hint="Chat actions" />}
            items={threadEntries(props.row)}
          />
        </If>
      </If>
    }>
      <Kbd keys={`mod+${props.jump}`} />
    </If>
  );
}

function Mark(props: { row: ThreadRow; class?: string }) {
  return (
    <If when={props.row.projectTitle} else={<Icon name="message-square" size="sm" tone="sidebar-muted" class={props.class} />}>
      {(title) => <ProjectBadge project={props.row.project} title={title()} class={props.class} />}
    </If>
  );
}

function Providers(props: { row: ThreadRow }) {
  return (
    <View class="shrink-0 flex-row items-center gap-1">
      <Each of={props.row.providers.slice(1, 3)} key={(provider, index) => `${index}-${provider}`}>
        {(provider) => <ProviderIcon provider={provider()} size="xs" class="opacity-50" />}
      </Each>
      <If when={props.row.providers[0]}><ProviderIcon provider={props.row.providers[0]} size="sm" /></If>
    </View>
  );
}

/** The branch and host stay visible even when the worktree heading isn't around. */
function Place(props: { row: ThreadRow }) {
  return (
    <View class="min-w-0 flex-1 flex-row items-center gap-1.5">
      <If when={props.row.note} else={
        <>
        <If when={props.row.branch}><Icon name="git-branch" size="xs" tone="sidebar-muted" /></If>
        <If when={!props.row.branch && (!onPhone() || client().connections().length > 1)}>
          <Icon name={props.row.thisMachine ? "laptop" : "server"} size="xs" tone="sidebar-muted" />
        </If>
        <Text class="min-w-0 shrink truncate text-xs text-sidebar-muted-foreground">{[props.row.branch, (!onPhone() || client().connections().length > 1) && props.row.serverLabel].filter(Boolean).join(" · ")}</Text>
        </>
      }>
        {(note) => <Text class="min-w-0 shrink truncate text-xs text-sidebar-foreground">{note()}</Text>}
      </If>
      <If when={props.row.inWorktree}>
        <View accessible accessibilityLabel="In its own worktree">
          <Icon name="folder-git-2" size="xs" tone="sidebar-muted" />
        </View>
      </If>
    </View>
  );
}

function Card(props: LineProps) {
  const context = () => {
    const hint = props.row.project && sidebarData().project(props.row.project)?.hint;
    return [hint || props.row.projectTitle || "No project", props.row.note && props.row.branch].filter(Boolean).join(" · ");
  };
  return (
    <View class="w-full gap-0.5">
      <View class="min-h-5 flex-row items-center gap-1.5">
        <Mark row={props.row} />
        <Text class="min-w-0 shrink truncate text-xs text-sidebar-muted-foreground">{context()}</Text>
        <If when={props.row.pinned}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
        <View class="flex-1" />
        <Marks row={props.row} />
        <End id={props.id} row={props.row} jump={props.jump} pointed={props.pointed} />
      </View>
      <View class="min-h-5 flex-row items-center gap-1.5">
        <Title id={props.id} row={props.row} />
        <If when={props.row.retitling}><Spinner size="xs" tone="sidebar-muted" label="Writing a title" /></If>
      </View>
      <View class="min-h-4.5 flex-row items-center gap-1.5">
        <Place row={props.row} />
        <If when={props.row.subagents > 0}>
          <View class="shrink-0 flex-row items-center gap-0.5" accessible accessibilityLabel={`${props.row.subagents} subagents running`}>
            <Icon name="bot" size="xs" tone="sidebar-muted" />
            <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{props.row.subagents}</Text>
          </View>
        </If>
        <PullRequests row={props.row} />
        <Providers row={props.row} />
      </View>
    </View>
  );
}

export function PullRequests(props: { row: Pick<ThreadRow, "pullRequest" | "pullRequests"> }) {
  return (
    <If when={props.row.pullRequest}>
      {(pull) => (
        <View class="shrink-0 flex-row items-center gap-1">
          <PullRequestBadge pullRequest={{ number: pull().number, url: pull().url, state: pull().state ?? "open", checks: pull().checks }} />
          <If when={props.row.pullRequests > 1}><Text class="text-2xs text-sidebar-muted-foreground">{`+${props.row.pullRequests - 1}`}</Text></If>
        </View>
      )}
    </If>
  );
}

function Line(props: LineProps) {
  const alone = () => props.row.look === "slim";
  const live = () => !["none", "done", "woke"].includes(props.row.status);
  return (
    <View class="w-full gap-0.5">
      <View class="min-h-5 flex-row items-center gap-1.5">
        <If when={alone()}><Mark row={props.row} class="opacity-60" /></If>
        <If when={inFolder(props.row) && (!live() || !props.row.providers.length)}><Icon name={props.row.pinned ? "pin" : "message-square"} size="sm" tone="sidebar-muted" /></If>
        <If when={props.row.started}><Icon name="corner-down-right" size="xs" tone="sidebar-muted" class="-mr-0.5" /></If>
        <If when={props.row.look !== "member" && live() && setting("sidebarProjectFolders") ? props.row.providers[0] : null}>
          {(provider) => <ProviderIcon provider={provider()} size="sm" class={alone() ? "opacity-60" : undefined} />}
        </If>
        <Title id={props.id} row={props.row} />
        <If when={renaming() !== props.id}>
          <If when={!props.pointed || !compactList()}>
            <If when={props.row.pinned && (!inFolder(props.row) || (live() && props.row.providers.length > 0))}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
            <Marks row={props.row} />
          </If>
          <End id={props.id} row={props.row} jump={props.jump} pointed={props.pointed} />
        </If>
      </View>
      <If when={props.row.look === "member"}>
        <View class="min-h-4 flex-row items-center gap-1.5">
          <Place row={props.row} />
          <PullRequests row={props.row} />
          <Providers row={props.row} />
        </View>
      </If>
    </View>
  );
}

/** The color of the group it is listed under, if the setting asks for it. */
function groupTint(row: ThreadRow) {
  if (row.look !== "member" || !row.group || !setting("sidebarThreadGroupTint")) return undefined;
  return markBackground(sidebarData().row(`group:${row.section}:${row.group}`)?.group?.icon);
}

const insets = onPhone()
  ? { card: "px-4 py-2.5", slim: "min-h-12 px-4 py-1", folder: "min-h-12 py-1 pr-4", member: "py-2 pl-8 pr-4" }
  : { card: "px-2.5 py-2", slim: "min-h-9 px-2.5 py-1", folder: "min-h-8 py-0.5 pr-2", member: "py-1.5 pl-6 pr-2.5" };

/** Where a row of a project begins: its workspaces below the project's name, their lines a step further. */
export const stepIn = (depth: number) => (depth === 0 ? undefined : depth === 1 ? (onPhone() ? "pl-3" : "pl-2") : onPhone() ? "pl-6" : "pl-5");

export function ThreadLine(props: { id: string; row: ThreadRow; jump: number | null; depth: number }): JSX.Element {
  const chat = () => chatOf(props.row);
  // Actions are made for the row under the pointer only, which leaves less to build for each row while scrolling.
  const pointed = signal(false);
  const press = (modifiers: { control: boolean; shift: boolean }, clicks: number) => {
    if (untracked(renaming) === props.id) return;
    if (modifiers.control || (onPhone() && untracked(selectionSize) > 0)) return toggleSelected(props.id);
    if (modifiers.shift) return selectTo(props.id);
    if (clicks === 2) return void renaming.set(props.id);
    rowPressed(props.id);
    // Whoever presses the open one wants to write to it.
    if (untracked(() => props.row.open)) focusRegion("composer");
    openThread(chat());
  };
  const line = (
    <ContextMenu
      items={threadEntries(props.row)}
      trigger={
        <HoverCard
          disabled={quiet() === props.id || renaming() !== null || snoozing() !== null || dragging() || selectionSize() > 0}
          trigger={
            <View
              class={cx(
                "group justify-center rounded-md data-dragging:opacity-50",
                !inFolder(props.row) && "my-0.5",
                phone("active:bg-sidebar-active"),
                insets[props.row.look],
                stepIn(props.depth),
                filesOver(props.id) ? "bg-sidebar-selected" : props.row.open ? "bg-sidebar-active" : isSelected(props.id) || sweptBy(props.id) ? "bg-sidebar-selected" : cx(groupTint(props.row), "hover:bg-sidebar-hover"),
                focusRing,
              )}
              role="button"
              focusable
              accessible
              accessibilityLabel={props.row.title}
              accessibilityValue={{ text: words(props.row) }}
              accessibilityState={{ selected: isSelected(props.id), current: props.row.open ? "page" : undefined }}
              onPressDown={() => quiet.set(props.id)}
              onMouseEnter={() => pointed.set(true)}
              onMouseLeave={() => {
                pointed.set(false);
                quiet.set(null);
              }}
              onPress={(event) => press(event.modifiers, event.clickCount)}
              onKeyDown={(event) => {
                if (event.key === "F2") renaming.set(props.id);
                else if (event.key === "Escape") clearSelection();
              }}
              {...(onPhone() ? {} : rowDrag(() => props.id))}
              {...rowTakesFiles(() => props.id, () => ({ draft: chatKey(chat()), open: () => openThread(chat()) }))}
              {...placed(() => props.id)}
            >
              <If when={props.row.open}>
                <View class="pointer-events-none absolute bottom-1 left-0.5 top-1 w-1 rounded-full bg-primary" />
              </If>
              <If when={props.row.look === "member"}>
                <View class={cx("absolute left-3 top-0 w-px bg-sidebar-border", props.row.lastInGroup ? "h-1/2" : "h-full")} />
              </If>
              {/* Not `? :`, which would make the row anew, with an open menu or a title being typed. */}
              <If when={props.row.look === "card"} else={<Line id={props.id} row={props.row} jump={props.jump} pointed={pointed()} />}>
                <Card id={props.id} row={props.row} jump={props.jump} pointed={pointed()} />
              </If>
              <DropLine id={props.id} />
            </View>
          }
        >
          <ThreadDetails chat={chat()} />
        </HoverCard>
      }
    />
  );
  return onPhone() ? <Swipe id={props.id} row={props.row}>{line}</Swipe> : line;
}

