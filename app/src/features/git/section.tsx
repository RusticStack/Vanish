// The Git part of the card over a chat: its branch, what can be done, its changes, and the
// project's other repositories.
import { cleanup, effect, signal, Text, View } from "nsh";
import { Checkout, Git, type CheckoutState, type GitActionKind, type GitChanges, type GitLines, type GitPlace } from "vanish-native";
import { DiffStat, findThread, type ChatRef } from "../../shell/api";
import { openDiff } from "../../shell/files";
import { Button, cx, HoverCard, Icon, Menu, PanelChevron, PanelRow, Skeleton, Spinner, tooltip, type IconName, type MenuEntry } from "../../ui";
import { gitDialog, initialize, run } from "./actions";
import { BranchPicker } from "./branch-picker";
import { follow, placeOf } from "./data";
import { Repositories } from "./repositories";

const icons: Record<GitActionKind, IconName> = { commit: "git-commit-horizontal", commitPush: "cloud-upload", push: "cloud-upload", pull: "cloud-download", sync: "info" };

/** "8s", "1m 5s". */
export const lasting = (from: number, to: number) => {
  const seconds = Math.max(0, Math.floor((to - from) / 1000));
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
};

function Elapsed(props: { since: number }) {
  const now = signal(Date.now());
  effect(() => {
    const timer = setInterval(() => now.set(Date.now()), 1000);
    cleanup(() => clearInterval(timer));
  });
  return <Text class="shrink-0 text-2xs tabular-nums text-muted-foreground">{lasting(props.since, now())}</Text>;
}

/** Two lines in the place of the button: what runs, or what was done. */
function Report(props: { leading: "running" | "done"; title: string; below?: string | null; since?: number | null; onCancel?: () => void }) {
  return (
    <View class={cx("min-h-7 flex-row items-center gap-2 rounded-md px-2", props.leading === "running" && "bg-muted")} accessible role="status" accessibilityLabel={[props.title, props.below].filter(Boolean).join(". ")}>
      {props.leading === "running" ? <Spinner size="sm" /> : <Icon name="check" size="sm" tone="success" />}
      <View class="min-w-0 flex-1 py-1">
        <Text class="truncate text-sm text-foreground">{props.title}</Text>
        {props.below ? (
          <View tooltip={tooltip(props.below)}>
            <Text class="truncate text-2xs text-muted-foreground">{props.below}</Text>
          </View>
        ) : null}
      </View>
      {props.onCancel ? <Button variant="ghost-destructive" size="xs" label="Cancel" onPress={() => props.onCancel!()} /> : props.since ? <Elapsed since={props.since} /> : null}
    </View>
  );
}

/** What can be done with a folder: the usual thing, and a menu with the others. */
export function GitActions(props: { place: GitPlace; state: CheckoutState }) {
  const state = () => props.state;
  const empty = () => state().menu.every((line) => line.reason) && state().notices.length === 0;
  const items = (): MenuEntry[] => [
    ...state().menu.map((line) => ({
      label: line.label,
      icon: icons[line.kind],
      disabled: !!line.reason,
      reason: line.reason ?? undefined,
      onSelect: () => (line.kind === "commit" ? gitDialog.set({ kind: "commit", place: props.place }) : run(props.place, line.kind)),
    })),
    ...state().notices.map((notice) => ({ note: notice.text, tone: notice.error ? ("destructive" as const) : ("warning" as const) })),
  ];
  return (
    <View role="group" accessible={false} accessibilityLabel={state().name ? `Git actions for ${state().name}` : "Git actions"} testID="git-actions">
      {state().running ? (
        <Report
          leading="running"
          title={state().running!.text}
          below={state().running!.output}
          since={state().running!.startedAt}
          onCancel={state().running!.cancellable ? () => Git.cancel(props.place) : undefined}
        />
      ) : state().done ? (
        <Report leading="done" title={state().done!.title} below={state().done!.description} />
      ) : (
        <View class="flex-row items-center gap-0.5">
          <PanelRow
            icon={icons[state().action.kind]}
            label={state().action.label}
            class="flex-1"
            disabled={!!state().action.reason}
            reason={state().action.reason}
            testID="git-action"
            onPress={() => run(props.place, state().action.kind)}
          />
          <Menu
            align="end"
            class="w-66"
            items={items()}
            onOpenChange={(open) => open && Git.refresh(props.place)}
            trigger={<PanelChevron label="Git action options" disabled={empty()} testID="git-menu" />}
          />
        </View>
      )}
    </View>
  );
}

function InitRow(props: { place: GitPlace; state: CheckoutState }) {
  return (
    <PanelRow
      icon="git-branch-plus"
      label={props.state.initializing ? "Initializing..." : "Initialize Git"}
      disabled={props.state.initializing || props.state.action.reason === "Not connected."}
      reason={props.state.initializing ? null : "Not connected."}
      onPress={() => initialize(props.place)}
    />
  );
}

function Breakdown(props: { changes: GitChanges }) {
  const line = (item: GitLines) => (
    <View class="flex-row items-center gap-4">
      <Text class="flex-1 font-mono text-xs text-muted-foreground">{item.label}</Text>
      <DiffStat size="xs" added={item.insertions} deleted={item.deletions} />
    </View>
  );
  return (
    <View class="min-w-44 gap-1">
      <Each of={props.changes.breakdown} key={(item) => item.label}>
        {(item) => line(item())}
      </Each>
      <View class="my-0.5 h-px bg-border" />
      {line({ label: "Total", insertions: props.changes.insertions, deletions: props.changes.deletions })}
    </View>
  );
}

/** How much changed; it opens the diff. */
export function ChangesRow(props: { chat: ChatRef; state: CheckoutState }) {
  const changes = () => props.state.changes;
  const some = () => !!changes() && changes()!.insertions + changes()!.deletions > 0;
  return (
    <HoverCard
      placement="bottom"
      align="end"
      disabled={!some() || changes()!.breakdown.length === 0}
      trigger={
        <PanelRow
          icon="file-diff"
          label="Changes"
          detail={changes()?.label ?? " "}
          accessibilityLabel={changes() ? `Changes, ${changes()!.label}, ${changes()!.insertions} additions, ${changes()!.deletions} deletions` : "Changes"}
          testID="changes"
          trailing={
            changes() ? (
              <DiffStat size="xs" added={changes()!.insertions} deleted={changes()!.deletions} />
            ) : props.state.error ? null : (
              <View class="flex-row gap-1.5" accessible accessibilityLabel="Loading totals">
                <Skeleton class="h-3 w-5 rounded-full" />
                <Skeleton class="h-3 w-5 rounded-full" />
              </View>
            )
          }
          onPress={() => openDiff(props.chat, { scope: { kind: "changes" } })}
        />
      }
    >
      {changes() ? <Breakdown changes={changes()!} /> : <View />}
    </HoverCard>
  );
}

export function GitSection(props: { chat: ChatRef }) {
  const place = () => placeOf(props.chat);
  const state = follow(place, (at) => new Checkout(at));
  const shown = () => state().repository && !state().quiet;
  return (
    <If when={state().folder}>
      <View class="gap-0.5" role="group" accessible={false} accessibilityLabel="Version Control" testID="git">
        <View class="mx-2 my-1 h-px bg-border" />
        {state().repository ? <BranchPicker chat={props.chat} server={props.chat.server} projectId={findThread(props.chat)?.projectId ?? null} layout="panel" /> : null}
        {!state().repository && !state().holdsRepositories ? <InitRow place={place()} state={state()} /> : null}
        {shown() ? <GitActions place={place()} state={state()} /> : null}
        {shown() ? <ChangesRow chat={props.chat} state={state()} /> : null}
        <Repositories chat={props.chat} />
      </View>
    </If>
  );
}
