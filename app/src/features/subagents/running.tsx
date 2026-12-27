// Who works for a chat right now, directly above its message field: what each agent does, for how
// long and with how much, and the threads the chat started. While nobody works nothing stands there
// and no clock runs.
import { computed, effect, signal, Text, untracked, View, windowSize, type ViewRef } from "nsh";
import { chatKey, chatWidths, findThread, focusRegion, onPanelsOf, openSurface, registerCommands, runCommand, setting, shortcutFor, type ChatRef } from "../../shell/api";
import { panelNow } from "../../shell/panels";
import { sideThreadPlace } from "../../shell/side-threads";
import { Button, cx, focusKeys, focusRing, Icon, Kbd, onPhone, phone, ScrollArea } from "../../ui";
import { openAtWork, type AgentsAtWork as Working, type FamilyRow } from "./data";
import { Computer, Elapsed, Mark, openRow, RowExtras, stopLabel, stopRow } from "./parts";

/** On a phone one line stands for all of them until it is pressed. */
const folded = signal(onPhone());

// A row in one line needs this much; below it the row has two.
const ONE_LINE = 560;
// Five rows and half of the next, which says that they scroll.
const MOST = 176;
/** In a low window they leave most of it to the chat. */
const most = () => Math.min(onPhone() ? MOST * 1.5 : MOST, windowSize().height / (onPhone() ? 4 : 5));

export function AgentsAtWork(props: { chat: ChatRef | null; embedded?: boolean; panelFits?: () => boolean }) {
  return (
    <Each of={props.chat ? [props.chat] : []} key={chatKey}>
      {(chat) => <Strip chat={untracked(chat)} embedded={props.embedded ?? false} panelFits={props.panelFits} />}
    </Each>
  );
}

/**
 * Opens the tab Subagents when an agent starts: once for a turn, never over what the user has open,
 * and not again in a chat in which the user closed it.
 */
export function openByThemselves(chat: ChatRef, state: () => Working, fits: () => boolean) {
  const running = computed(() => findThread(chat)?.status === "running");
  let opened = false;
  effect(() => {
    if (running()) opened = false;
  });
  // Null until the chat is read: who works then began before the user looked.
  let seen: Set<string> | null = null;
  effect(() => {
    const { known, rows } = state();
    if (!known) return;
    const agents = rows.filter((row) => row.kind !== "member" && row.kind !== "started").map((row) => row.key);
    const started = seen !== null && agents.some((key) => !seen!.has(key));
    seen = new Set([...(seen ?? []), ...agents]);
    if (!started || opened) return;
    untracked(() =>
      onPanelsOf(chatKey(chat), () => {
        const panel = panelNow();
        if (!setting("proactiveSubagentsEnabled") || panel.open || panel.agentsClosed || !fits()) return;
        opened = true;
        openSurface("subagents", { byItself: true });
      }),
    );
  });
}

const openable = (row: FamilyRow) => row.thread != null;
const doing = (row: FamilyRow) => row.attention ?? row.detail ?? row.status;
const doingInk = (row: FamilyRow) => (row.attention != null ? "text-info-foreground" : "text-muted-foreground");
const small = "text-2xs text-muted-foreground";

/** "2 subagents and 1 thread working" */
function counted(rows: readonly FamilyRow[]) {
  const threads = rows.filter((row) => row.kind === "started").length;
  // A workflow is no agent of its own while its members are in the list.
  const agents = rows.filter((row) => row.kind !== "started" && row.kind !== "workflow").length || (rows.length > threads ? 1 : 0);
  const some = (count: number, what: string) => count > 0 && `${count} ${what}${count === 1 ? "" : "s"}`;
  return `${[some(agents, "subagent"), some(threads, "thread")].filter(Boolean).join(" and ")} working`;
}

function Strip(props: { chat: ChatRef; embedded: boolean; panelFits?: () => boolean }) {
  const { chat, embedded, panelFits } = untracked(() => ({ ...props }));
  const work = openAtWork(chat);
  if (panelFits) openByThemselves(chat, work.state, panelFits);
  const rows = () => work.state().rows;
  const width = signal(Infinity);
  const first = () => rows().find((row) => row.attention != null) ?? rows()[0]!;
  const title = () => (folded() && rows().length === 1 ? first().title : counted(rows()));
  const brief = () => (rows().length === 1 ? doing(first()) : `${first().title}: ${doing(first())}`);

  // The row that has the keyboard. When its agent is done, the next one gets it, and after the last the text does.
  const views = new Map<string, ViewRef>();
  let held: string | null = null;
  let order: string[] = [];
  const toText = () => void (runCommand("composer.focus") || focusRegion("chat"));
  const focus = (key: string | undefined) => {
    if (key === undefined) return toText();
    views.get(key)?.focus();
    views.get(key)?.reveal({ vertical: "nearest", animated: false });
  };
  effect(() => {
    const now = rows().filter(openable).map((row) => row.key);
    const before = order;
    order = now;
    if (held === null || now.includes(held)) return;
    const next = now[Math.min(before.indexOf(held), now.length - 1)];
    held = null;
    queueMicrotask(() => focus(next));
  });
  const move = (step: 1 | -1) => {
    const at = held === null ? (step === 1 ? -1 : order.length) : order.indexOf(held);
    const next = order[at + step];
    if (next !== undefined) focus(next);
  };
  const stopHeld = () => {
    const row = untracked(rows).find((row) => row.key === held);
    if (row?.stops != null) void stopRow(row, work.stop);
  };
  const steps = focusKeys({ up: () => move(-1), down: () => move(1) }, { repeat: true });
  // As in Claude Code's own list. Held down they do nothing more: the next row has the keyboard by then.
  const acts = focusKeys({ escape: toText, x: stopHeld, delete: stopHeld });

  if (!embedded && !onPhone())
    registerCommands([
      {
        id: "thread.goToAgents",
        title: "Go to running subagents",
        icon: "bot",
        keywords: ["agents", "watch", "background", "tasks", "stop", "started threads"],
        enabled: () => rows().some(openable),
        run: () => {
          if (!untracked(folded)) return focus(order[0]);
          folded.set(false);
          // The rows are only just being made.
          requestAnimationFrame(() => focus(order[0]));
        },
      },
    ]);

  return (
    <If when={rows().length > 0}>
      <View class={cx("items-center px-3 pb-2", !embedded && "sm:px-12")}>
        <View
          class={cx("w-full rounded-2xl border border-border bg-card p-1", chatWidths[setting("chatWidth")])}
          role="group"
          accessible={false}
          accessibilityLabel="At work for this thread"
          testID="agents-at-work"
          onLayout={(event) => width.set(event.bounds.size.width)}
          onFocusIn={() => (steps.onFocusIn(), acts.onFocusIn())}
          onFocusOut={() => (steps.onFocusOut(), acts.onFocusOut())}
        >
          <View
            class={cx("min-h-7 select-none flex-row items-center gap-2 rounded-xl px-2 hover:bg-accent/60", phone("min-h-11"), focusRing)}
            role="button"
            focusable
            accessible
            accessibilityLabel={title()}
            accessibilityState={{ expanded: !folded() }}
            onPress={() => folded.update((on) => !on)}
          >
            <Icon name="bot" size="sm" class="tint-info-foreground" />
            <Text class={cx("text-xs font-medium text-foreground", folded() ? "max-w-[60%] shrink-0 truncate" : "min-w-0 flex-1 truncate")}>{title()}</Text>
            <If when={folded()} else={<If when={!embedded && width() >= ONE_LINE}><Kbd keys={shortcutFor("thread.goToAgents")} /></If>}>
              <Text class={cx("min-w-0 flex-1 truncate text-xs", doingInk(first()))}>{brief()}</Text>
              <Elapsed row={first()} />
            </If>
            <Icon name={folded() ? "chevron-up" : "chevron-down"} size="xs" />
          </View>
          <If when={!folded()}>
            <View style={{ maxHeight: most() }}>
              <ScrollArea class="shrink">
                <Each of={rows()} key={(row) => row.key}>
                  {(row) => (
                    <Agent
                      server={chat.server}
                      row={row()}
                      wide={width() >= ONE_LINE}
                      stop={work.stop}
                      onView={(key, view) => (view ? views.set(key, view) : views.delete(key))}
                      onHold={(key, on) => {
                        if (on) held = key;
                        // A row that leaves loses the keyboard too, and that one is still to be passed on.
                        else if (held === key && untracked(rows).some((row) => row.key === key)) held = null;
                      }}
                    />
                  )}
                </Each>
              </ScrollArea>
            </View>
          </If>
        </View>
      </View>
    </If>
  );
}

function Agent(props: {
  server: string;
  row: FamilyRow;
  /** All of it fits into one line. */
  wide: boolean;
  stop: (key: string) => Promise<void>;
  onView: (key: string, view: ViewRef | null) => void;
  onHold: (key: string, on: boolean) => void;
}) {
  const key = untracked(() => props.row.key);
  const stopping = signal(false);
  const stop = async () => {
    stopping.set(true);
    await stopRow(props.row, props.stop);
    stopping.set(false);
  };
  const opens = () => openable(props.row);
  const about = () => [props.row.role, props.row.model].filter(Boolean).join(" · ");
  return (
    <View class="flex-row items-center">
      <RowExtras
        server={props.server}
        row={props.row}
        stop={props.stop}
        card="top"
        trigger={
          <View
            ref={(view: ViewRef | null) => props.onView(key, view)}
            class={cx("min-h-8 min-w-0 flex-1 select-none flex-row items-center gap-2 rounded-lg py-0.5 pr-1", phone("min-h-12"), opens() && cx("hover:bg-accent", focusRing))}
            style={{ paddingLeft: 8 + Math.min(props.row.depth, 3) * 16 }}
            role={opens() ? "button" : undefined}
            focusable={opens()}
            accessible
            accessibilityLabel={opens() ? `${props.row.kind === "started" ? "Watch thread" : "Watch subagent"}: ${props.row.title}` : props.row.title}
            accessibilityValue={{ text: doing(props.row) }}
            onFocus={() => props.onHold(key, true)}
            onBlur={() => props.onHold(key, false)}
            onPress={(event) => openRow(props.server, props.row, sideThreadPlace(event.modifiers.control))}
          >
            <Mark row={props.row} class="border-card" />
            <If
              when={props.wide}
              else={
                <View class="min-w-0 flex-1">
                  <View class="flex-row items-center gap-1.5">
                    <Text class="min-w-0 shrink truncate text-sm text-foreground">{props.row.title}</Text>
                    <If when={about()}><Text class={cx("max-w-[40%] shrink-0 truncate", small)}>{about()}</Text></If>
                    <View class="flex-1" />
                    <Elapsed row={props.row} />
                  </View>
                  <View class="flex-row items-center gap-1.5">
                    <Text class={cx("min-w-0 flex-1 truncate text-xs", doingInk(props.row))}>{doing(props.row)}</Text>
                    <If when={props.row.usage}>{(usage) => <Text class={cx("shrink-0", small)}>{usage()}</Text>}</If>
                  </View>
                </View>
              }
            >
              <Text class="max-w-[40%] shrink-0 truncate text-sm text-foreground">{props.row.title}</Text>
              <If when={about()}><Text class={cx("max-w-[30%] shrink-0 truncate", small)}>{about()}</Text></If>
              <Computer row={props.row} />
              <Text class={cx("min-w-0 flex-1 truncate text-xs", doingInk(props.row))}>{doing(props.row)}</Text>
              <If when={props.row.usage}>{(usage) => <Text class={cx("shrink-0 tabular-nums", small)}>{usage()}</Text>}</If>
              <Elapsed row={props.row} class="min-w-8 text-right" />
            </If>
            <If when={props.row.stops != null} else={<View class={cx("w-6", phone("w-10"))} />}>
              <Button size="icon-xs" variant="ghost-muted" icon="circle-stop" loading={stopping()} hint={stopLabel(props.row)} accessibilityLabel={`${stopLabel(props.row)}: ${props.row.title}`} onPress={() => void stop()} />
            </If>
          </View>
        }
      />
    </View>
  );
}
