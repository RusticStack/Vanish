// The Git part of the card over a chat: its branch, what can be done, its changes, and the
// project's other repositories.
import { computed, Text, untracked, View, type JSX } from "nsh";
import { Checkout, Git, type CheckoutState, type GitActionKind, type GitChanges, type GitLines, type GitPlace } from "vanish-native";
import { DiffStat, findThread, registerCommands, type ChatRef } from "../../shell/api";
import { openNewDiff } from "../../shell/files";
import { useClock } from "../../shell/time";
import { Button, cx, HoverCard, Icon, Menu, PanelChevron, PanelRow, Skeleton, Spinner, tooltip, type IconName, type MenuEntry } from "../../ui";
import { gitDialog, initialize, run } from "./actions";
import { BranchPicker } from "./branch-picker";
import { follow, placeFor } from "./data";
import { openRemotes, RemoteSummary, remotesTitle } from "./homes";
import { Repositories } from "./repositories";

const icons: Record<GitActionKind, IconName> = { commit: "git-commit-horizontal", commitPush: "cloud-upload", push: "cloud-upload", pull: "cloud-download", sync: "info" };

/** "8s", "1m 5s". */
const lasting = (from: number, to: number) => {
  const seconds = Math.max(0, Math.floor((to - from) / 1000));
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
};

function Elapsed(props: { since: number }) {
  const now = useClock(1000);
  return <Text class="shrink-0 text-2xs tabular-nums text-muted-foreground">{lasting(props.since, now())}</Text>;
}

/** Two lines in the place of the button: what runs, or what was done. */
function Report(props: { leading: "running" | "done"; title: string; below?: string | null; since?: number | null; onCancel?: () => void }) {
  return (
    <View class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2", props.leading === "running" && "bg-muted")} accessible role="status" accessibilityLabel={[props.title, props.below].filter(Boolean).join(". ")}>
      <If when={props.leading === "running"} else={<Icon name="check" size="sm" tone="success" />}>
        <Spinner size="sm" />
      </If>
      <View class="min-w-0 flex-1 py-1">
        <Text class="truncate text-sm font-medium text-foreground">{props.title}</Text>
        <If when={props.below}>
          {(below) => (
            <View tooltip={tooltip(below())}>
              <Text class="truncate text-2xs text-muted-foreground">{below()}</Text>
            </View>
          )}
        </If>
      </View>
      <If
        when={!!props.onCancel}
        else={
          <If when={props.since}>{(since) => <Elapsed since={since()} />}</If>
        }
      >
        <Button variant="ghost-destructive" size="xs" label="Cancel" onPress={() => props.onCancel?.()} />
      </If>
    </View>
  );
}

/** What can be done with a folder: the usual thing, and a menu with the others. */
export function GitActions(props: { place: GitPlace; state: CheckoutState; quiet?: boolean }) {
  return (
    <>
      <If when={!props.quiet}>
        <Actions place={props.place} state={props.state} />
      </If>
      <If when={props.state.gitHomes && (props.state.ready || props.state.error) ? props.state.folder : null}>
        {(folder) => <RemoteSummary place={{ server: props.place.server, folder: folder() }} />}
      </If>
    </>
  );
}

function Actions(props: { place: GitPlace; state: CheckoutState }) {
  const state = () => props.state;
  const empty = () => !state().gitHomes && state().menu.every((line) => line.reason) && state().notices.length === 0;
  // An open menu is built anew only when its own lines change.
  const lines = computed(() => JSON.stringify([state().menu, state().notices, state().gitHomes]));
  const items = (): MenuEntry[] => {
    lines();
    return untracked(entries);
  };
  const entries = (): MenuEntry[] => [
    ...state().menu.map((line) => ({
      label: line.label,
      icon: icons[line.kind],
      disabled: !!line.reason,
      reason: line.reason ?? undefined,
      onSelect: () => (line.kind === "commit" ? gitDialog.set({ kind: "commit", place: props.place }) : run(props.place, line.kind)),
    })),
    ...(state().gitHomes ? [{ label: remotesTitle, icon: "cloud-cog" as const, onSelect: () => openRemotes(props.place) }] : []),
    ...state().notices.map((notice) => ({ note: notice.text, tone: notice.error ? ("destructive" as const) : ("warning" as const) })),
  ];
  return (
    <View role="group" accessible={false} accessibilityLabel={state().name ? `Git actions for ${state().name}` : "Git actions"} testID="git-actions">
      <If when={state().running}>
        {(running) => (
          <Report leading="running" title={running().text} below={running().output} since={running().startedAt} onCancel={running().cancellable ? () => Git.cancel(props.place) : undefined} />
        )}
      </If>
      <If when={state().running ? null : state().done}>{(done) => <Report leading="done" title={done().title} below={done().description} />}</If>
      <If when={!state().running && !state().done}>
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
      </If>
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

/** Its files are read when it opens: the card itself needs only the totals. */
function Breakdown(props: { place: GitPlace; changes: GitChanges }) {
  void Git.readFiles(untracked(() => props.place));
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
function ChangesRow(props: { chat: ChatRef | null; place: GitPlace; state: CheckoutState }) {
  const changes = () => props.state.changes;
  return (
    <HoverCard
      placement="bottom"
      align="end"
      disabled={!changes()?.byKind}
      trigger={
        <PanelRow
          icon="file-diff"
          label="Changes"
          detail={changes()?.label ?? " "}
          accessibilityLabel={changes() ? `Changes, ${changes()!.label}, ${changes()!.insertions} additions, ${changes()!.deletions} deletions` : "Changes"}
          testID="changes"
          trailing={
            <If
              when={changes()}
              else={
                <If when={!props.state.error}>
                  <View class="flex-row gap-1.5" accessible accessibilityLabel="Loading totals">
                    <Skeleton class="h-3 w-5 rounded-full" />
                    <Skeleton class="h-3 w-5 rounded-full" />
                  </View>
                </If>
              }
            >
              {(sum) => <DiffStat size="xs" added={sum().insertions} deleted={sum().deletions} />}
            </If>
          }
          onPress={() => openNewDiff(props.chat)}
        />
      }
    >
      <If when={changes()}>{(sum) => <Breakdown place={props.place} changes={sum()} />}</If>
    </HoverCard>
  );
}

interface GitSectionProps {
  /** Null: the chat is new, and its folder is the one chosen for it. */
  chat: ChatRef | null;
  /** Needed for a new chat. */
  server: string;
  projectId: string | null;
  /** Rows under the branch, also in a folder without Git. */
  underBranch?: JSX.Element;
}

export function GitSection(props: GitSectionProps) {
  const server = () => props.chat?.server ?? props.server;
  const project = () => (props.chat ? findThread(props.chat)?.projectId : props.projectId) ?? null;
  const place = () => placeFor({ chat: props.chat, server: server(), projectId: project() });
  const state = follow(place, (at) => new Checkout(at));
  // Target the thread's checkout, never one of the nested repositories.
  registerCommands((["push", "commitPush"] as const).map((kind) => ({
    id: `git.${kind}`,
    title: kind === "push" ? "Git push" : "Git commit & push",
    icon: icons[kind],
    enabled: () => {
      const current = state();
      const offered = current.action.kind === kind ? current.action : current.menu.find((line) => line.kind === kind);
      return !!offered && !offered.reason && !current.running && !gitDialog();
    },
    run: () => run(place(), kind),
  })));
  return (
    <If when={state().folder}>
      <View class="gap-0.5" role="group" accessible={false} accessibilityLabel="Version Control" testID="git">
        <If when={state().repository}>
          <BranchPicker chat={props.chat} server={server()} projectId={project()} layout="panel" />
        </If>
        {props.underBranch}
        <If when={!state().repository && !state().holdsRepositories}>
          <InitRow place={place()} state={state()} />
        </If>
        <If when={state().repository}>
          <GitActions place={place()} state={state()} quiet={state().quiet} />
        </If>
        <If when={state().repository && state().counts}>
          <ChangesRow chat={props.chat} place={place()} state={state()} />
        </If>
        <Repositories place={place()} />
      </View>
    </If>
  );
}
