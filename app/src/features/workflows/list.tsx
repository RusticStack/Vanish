// The runs, or the questions that wait: one line each, with the filter above and the counts below.
import { List, signal, Text, untracked, View, type InputRef, type ListRef } from "nsh";
import { Button as Press } from "nsh/base";
import { timeAgo } from "../../shell/api";
import { Button, cx, focusKeys, Icon, Kbd, onPhone, SearchInput, Select, Skeleton, Spinner } from "../../ui";
import type { RunList, WorkflowRow, WorkflowTone } from "./data";
import { refusals, scope, sending } from "./state";
import { clock, counted } from "./words";

// Past this long without a sign of life, a run that says it is working is worth a second look.
const QUIET_MS = 15 * 60_000;
const SLOTS = 8;
const EVERY = "";

const marks = { work: "workflow", issue: "circle-dot", pullRequest: "git-pull-request" } as const;
const phases: Record<WorkflowTone, string> = {
  input: "text-warning-foreground",
  failed: "text-destructive-foreground",
  working: "text-foreground",
  quiet: "text-muted-foreground",
  done: "text-muted-foreground",
};
const dots: Record<WorkflowTone, string> = {
  input: "border-warning bg-warning",
  failed: "border-destructive bg-destructive",
  working: "border-info bg-info",
  quiet: "border-muted-foreground bg-muted-foreground",
  done: "border-success bg-success",
};

/** What the list is narrowed to. */
export interface Narrowed {
  text: string;
  kind: string | null;
  newestFirst: boolean;
  workflow: string | null;
  skipped: boolean;
}
export const everything: Narrowed = { text: "", kind: null, newestFirst: false, workflow: null, skipped: false };

/** The steps of a run as a track of one length: those done are filled, the one it is at is ringed. */
function Track(props: { row: WorkflowRow }) {
  const filled = () => Math.min(props.row.done, props.row.ended ? SLOTS : SLOTS - 1);
  const dot = (at: number) => {
    if (!props.row.ended && at === filled()) return cx("size-2", dots[props.row.tone]);
    if (at < filled()) return cx("size-1.5", props.row.ended ? dots[props.row.tone] : "border-foreground/70 bg-foreground/70");
    return "size-1.5 border-border bg-background";
  };
  return (
    <View class="w-14 shrink-0 flex-row items-center justify-between" accessibilityElementsHidden>
      <View class="absolute inset-x-0.5 top-1/2 h-px bg-border" />
      {Array.from({ length: SLOTS }, (_, at) => (
        <View class={cx("rounded-full border", dot(at))} />
      ))}
    </View>
  );
}

function Row(props: { row: WorkflowRow; now: number; current: boolean; onPick: () => void }) {
  const asked = () => props.row.question ?? "";
  const pending = () => sending.of(asked());
  const refused = () => refusals.of(asked()) !== null;
  const stalled = () => props.row.tone === "working" && props.row.aliveAt != null && props.now - props.row.aliveAt > QUIET_MS;
  const phase = () => props.row.answered ?? pending() ?? (stalled() ? `${props.row.phase} · may be stalled` : props.row.phase);
  const tint = () => {
    if (refused()) return phases.failed;
    if (props.row.answered != null || pending() !== null) return phases.quiet;
    return phases[stalled() ? "input" : props.row.tone];
  };
  const title = () => (
    <Text class={cx("min-w-0 flex-1 truncate", onPhone() ? "text-base" : "text-sm", props.row.answered != null ? "text-muted-foreground line-through" : "text-foreground")}>{props.row.title}</Text>
  );
  const age = () => <Text class="shrink-0 text-xs tabular-nums text-muted-foreground">{timeAgo(props.row.since, props.now)}</Text>;
  return (
    <Press
      class={cx("w-full flex-row items-center border-l-2 outline-none", onPhone() ? "h-16 gap-3 pl-4.5 pr-5" : "h-8 gap-2 pl-2.5 pr-3", props.current && !onPhone() ? "border-primary bg-accent" : "border-transparent hover:bg-accent/50")}
      selected={props.current}
      accessibilityLabel={`${props.row.title}, ${phase()}, ${timeAgo(props.row.since, props.now)}`}
      onPress={props.onPick}
    >
      <If
        when={props.row.answered != null}
        else={
          <If when={pending() !== null} else={<Icon name={marks[props.row.item]} size={onPhone() ? "md" : "sm"} />}>
            <Spinner size="sm" />
          </If>
        }
      >
        <Icon name="check" size="sm" tone="success" />
      </If>
      {onPhone() ? (
        <View class="min-w-0 flex-1 gap-1">
          <View class="flex-row items-center gap-3">
            {title()}
            {age()}
          </View>
          <View class="flex-row items-center gap-2">
            <Text class={cx("min-w-0 flex-1 truncate text-sm", tint())}>{phase()}</Text>
            <Track row={props.row} />
          </View>
        </View>
      ) : (
        <>
          {title()}
          <Track row={props.row} />
          <Text class={cx("w-28 shrink-0 truncate text-xs", tint())}>{phase()}</Text>
          <View class="w-16 shrink-0 items-end">{age()}</View>
        </>
      )}
    </Press>
  );
}

export function ListPane(props: {
  list: RunList;
  narrowed: Narrowed;
  current: string | null;
  class?: string;
  listRef: (list: ListRef) => void;
  filterRef: (field: InputRef) => void;
  onNarrow: (change: Partial<Narrowed>) => void;
  onPick: (key: string) => void;
  /** Leaves the filter for the keys of the list. */
  onLeave: () => void;
}) {
  const now = clock(() => false);
  const facts = () => props.list.facts();
  const keys = () => props.list.rows.keys();
  const all = () => scope() === "all";
  const loading = () => facts().state === "loading";
  const typing = signal(false);
  const leave = focusKeys({ escape: props.onLeave, down: props.onLeave });
  const waits = () => `${facts().waiting} ${all() ? "waiting on you" : "waiting"}`;
  const nothing = () => {
    if (all()) return "No run matches the filter.";
    return facts().waiting === 0 ? "Nothing waits on you." : "No question matches the filter.";
  };
  return (
    <View class={cx("min-h-0 border-r border-border", props.class)} role="region" accessibilityLabel={all() ? "Workflow runs" : "Questions waiting on you"}>
      <View class="shrink-0 flex-row flex-wrap items-center gap-1.5 border-b border-border px-2 py-1.5">
        <View class="min-w-36 flex-1" onFocusIn={() => (typing.set(true), leave.onFocusIn())} onFocusOut={() => (typing.set(false), leave.onFocusOut())}>
          <SearchInput
            ref={props.filterRef}
            size="sm"
            value={props.narrowed.text}
            placeholder="Filter"
            accessibilityLabel={all() ? "Filter runs" : "Filter questions"}
            trailing={
              <If when={props.narrowed.text === "" && !typing()}>
                <Kbd label="/" />
              </If>
            }
            onChange={(text) => props.onNarrow({ text })}
            onSubmit={props.onLeave}
          />
        </View>
        <If
          when={all()}
          else={
            <>
              <Select
                size="compact"
                class="min-w-28"
                accessibilityLabel="Kind of question"
                options={[{ value: EVERY, label: "All kinds" }, ...facts().kinds.map((kind) => ({ value: kind.kind, label: `${kind.label} (${kind.count})` }))]}
                value={props.narrowed.kind ?? EVERY}
                onChange={(kind) => props.onNarrow({ kind: kind || null })}
              />
              <Select
                size="compact"
                class="min-w-28"
                accessibilityLabel="Order"
                options={[{ value: "oldest", label: "Oldest first" }, { value: "newest", label: "Newest first" }]}
                value={props.narrowed.newestFirst ? "newest" : "oldest"}
                onChange={(order) => props.onNarrow({ newestFirst: order === "newest" })}
              />
            </>
          }
        >
          <If when={facts().workflows.length > 1}>
            <Select
              size="compact"
              accessibilityLabel="Workflow"
              options={[{ value: EVERY, label: "All workflows" }, ...facts().workflows.map((name) => ({ value: name, label: name }))]}
              value={props.narrowed.workflow ?? EVERY}
              onChange={(workflow) => props.onNarrow({ workflow: workflow || null })}
            />
          </If>
        </If>
      </View>
      <If
        when={!loading()}
        else={
          <View class="flex-1 py-1" accessible role="progressbar" accessibilityLabel="Loading workflow runs">
            {Array.from({ length: 14 }, (_, at) => (
              <View class="h-8 flex-row items-center gap-2 px-3">
                <Skeleton shape="pill" class="size-3.5" />
                <View style={{ width: `${40 + ((at * 17) % 45)}%` }}>
                  <Skeleton class="h-2.5 w-full" />
                </View>
              </View>
            ))}
          </View>
        }
      >
        <List
          ref={props.listRef}
          each={keys()}
          class="min-h-0 flex-1"
          contentClass="py-1"
          estimatedItemSize={onPhone() ? 64 : 32}
          role="list"
          accessibilityLabel={all() ? "Runs" : "Questions"}
          testID="workflow-list"
          empty={<Text class="px-3 py-8 text-center text-xs text-muted-foreground">{nothing()}</Text>}
        >
          {(key) => <If when={props.list.rows.row(key())}>{(row) => <Row row={row()} now={now()} current={props.current === key()} onPick={() => props.onPick(untracked(key))} />}</If>}
        </List>
      </If>
      <View class="shrink-0 flex-row items-center gap-3 border-t border-border px-3 py-1.5">
        <Text class="min-w-0 flex-1 truncate text-xs tabular-nums text-muted-foreground">
          {[all() ? counted(keys().length, "run") : null, waits(), facts().answered > 0 ? `${facts().answered} answered` : null].filter(Boolean).join(" · ")}
        </Text>
        <If when={all() && facts().skipped > 0}>
          <Button size="xs" variant="ghost" label={props.narrowed.skipped ? "Hide skipped" : `Show ${facts().skipped} skipped`} onPress={() => props.onNarrow({ skipped: !props.narrowed.skipped })} />
        </If>
      </View>
    </View>
  );
}
