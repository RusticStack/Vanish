// The branch of a chat's folder, and the popup that checks out another. For a new worktree it
// names the branch the worktree starts from, and nothing is checked out.
import { batch, cleanup, computed, List, signal, Text, untracked, View, type InputRef, type ListRef } from "nsh";
import { Button as Press } from "nsh/base";
import { Branches, Checkout, Git, Workspace, type Branch, type GitPlace, type PickedBranch } from "vanish-native";
import { liveList, registerCommands, shortcutFor, type ChatProps } from "../../shell/api";
import { instanceState } from "../../shell/instance";
import { Button, ContextMenu, cx, focusKeys, focusRing, Icon, onPhone, PanelRow, phone, Popover, SearchInput, Spinner, Switch, toast, tooltip } from "../../ui";
import { copy } from "./copy";
import { errorText, follow, placeFor } from "./data";
import { setWorkspaceChoice, workspaceChoice } from "./workspace";

export interface GitPickerProps extends ChatProps {
  /** `composer`: a small button in the strip at the composer. `panel`: a full row of the thread panel's card. */
  layout?: "composer" | "panel";
  /** The picker closed: put the focus back into the composer. */
  onClose?: () => void;
}

const ROW = onPhone() ? 48 : 28;
const TALLEST = 224;
/** The last line, after the branches. No branch can have this name. */
const CREATE = "..create";

const badges = { current: "current", worktree: "worktree", remote: "remote", default: "default" };
const FROM_REMOTE =
  "Uses the latest commit of the base branch's tracked remote branch, even if its name differs. Otherwise uses the same-named branch on origin. Uses your local branch if that remote branch is missing.";

export interface BranchPopupProps {
  place: GitPlace;
  /** Choosing what a new worktree starts from. */
  base: boolean;
  /** The one chosen as such. */
  chosen: string | null;
  fromRemote?: boolean;
  class?: string;
  onFromRemote?: (on: boolean) => void;
  onPick: (branch: Branch) => void;
  onCreate: (name: string) => void;
}

/** Search, the branches and what can be made from the typed name. Lives as long as the popup is open. */
export function BranchPopup(props: BranchPopupProps) {
  const branches = new Branches(untracked(() => props.place), untracked(() => props.base));
  const { state, end } = instanceState({ onChange: (hear) => branches.onState(hear), dispose: () => branches.dispose() }, () => branches.now());
  cleanup(end);
  const rows = liveList<Branch>(branches);
  const query = signal("");
  const at = signal(0);
  let list: ListRef | undefined;
  let search: InputRef | undefined;

  const lines = computed(() => (state().create ? [...rows.keys(), CREATE] : rows.keys()));
  const move = (step: 1 | -1) => {
    const count = untracked(lines).length;
    if (count === 0) return;
    at.update((index) => Math.max(0, Math.min(count - 1, index + step)));
    list?.scrollToIndex({ index: untracked(at), animated: false, viewPosition: 0.5 });
  };
  const pick = (key: string | undefined) => {
    if (key === undefined) return;
    if (key === CREATE) return props.onCreate(untracked(state).create!);
    const branch = untracked(() => rows.find(key));
    if (branch && !branch.held) props.onPick(branch);
  };
  const keys = focusKeys({ up: () => move(-1), down: () => move(1) }, { repeat: true });
  const badge = (branch: Branch) => {
    if (props.base && branch.name === props.chosen) return null;
    return branch.badge ? badges[branch.badge] : null;
  };

  return (
    <View class={props.class} accessible={false} accessibilityLabel="Choose a branch" role="group" testID="branches">
      <View class="border-b border-border p-1.5" {...keys}>
        <SearchInput
          bare
          autoFocus
          size="sm"
          ref={(made) => (search = made)}
          accessibilityLabel="Search refs"
          placeholder="Search refs..."
          value={query()}
          trailing={
            <If when={state().loading}>
              <Spinner size="sm" />
            </If>
          }
          onChange={(value) =>
            batch(() => {
              query.set(value);
              at.set(0);
              branches.search(value);
            })
          }
          onSubmit={() => pick(untracked(lines)[untracked(at)])}
        />
      </View>
      <If when={lines().length > 0}>
        <List
          keyboardShouldPersistTaps="handled"
          ref={(made: ListRef) => (list = made)}
          each={lines()}
          keyExtractor={(key) => key}
          estimatedItemSize={ROW}
          style={{ height: Math.min(TALLEST, lines().length * ROW + 8) }}
          contentClass="p-1"
          accessibilityLabel="Branches"
          loadMoreThreshold={0.5}
          onLoadMore={() => branches.more()}
        >
          {(key, index) => {
            const branch = () => (key() === CREATE ? undefined : rows.row(key()));
            const label = () => branch()?.name ?? `Create new ref "${state().create ?? ""}"`;
            return (
              <ContextMenu
                disabled={!branch()}
                items={[{ label: "Copy branch name", icon: "copy", onSelect: () => void copy(label(), "branch name") }]}
                trigger={
                  <Press
                    class={cx("h-7 flex-row items-center gap-2 rounded-md px-2 disabled:opacity-64", phone("h-12"), index() === at() && "bg-accent", focusRing)}
                    focusable={false}
                    selected={props.base ? branch()?.name === props.chosen : branch()?.badge === "current"}
                    disabled={branch()?.held ?? false}
                    accessibilityLabel={[label(), branch() && badge(branch()!)].filter(Boolean).join(", ")}
                    onMouseMove={() => at.set(index())}
                    onPress={() => {
                      pick(key());
                      search?.focus();
                    }}
                  >
                    <If when={!branch()}>
                      <Icon name="plus" size="sm" />
                    </If>
                    <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{label()}</Text>
                    <If when={props.base && !!branch() && branch()!.name === props.chosen}>
                      <Icon name="check" size="sm" tone="foreground" />
                    </If>
                    <If when={branch() && badge(branch()!)}>{(text) => <Text class="shrink-0 text-3xs text-muted-foreground">{text()}</Text>}</If>
                  </Press>
                }
              />
            );
          }}
        </List>
      </If>
      <If when={state().error}>
        {(error) => (
          <View class="flex-row items-center gap-2 px-3 py-2">
            <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">{error()}</Text>
            <Button variant="outline" size="xs" label="Retry" onPress={() => branches.retry()} />
          </View>
        )}
      </If>
      <If when={!state().error && state().line}>{(line) => <Text class="px-3 py-1.5 text-xs text-muted-foreground" role="status">{line()}</Text>}</If>
      <If when={state().held}>
        <Text class="border-t border-border px-3 py-2 text-xs text-warning-foreground">Stop the current turn to switch worktrees.</Text>
      </If>
      <If when={props.base && !!props.onFromRemote}>
        <View class="flex-row items-center gap-2 border-t border-border px-3 py-2" tooltip={tooltip(FROM_REMOTE, undefined, "top")}>
          <Icon name="refresh-cw" size="sm" />
          <Text class="min-w-0 flex-1 text-xs text-popover-foreground">Start from remote</Text>
          <Switch accessibilityLabel="Start worktree from remote" checked={props.fromRemote ?? false} onChange={(on) => props.onFromRemote!(on)} />
        </View>
      </If>
    </View>
  );
}

/** The branch: of the chat's checkout, or the one a new chat starts from. */
export function BranchPicker(props: GitPickerProps) {
  const open = signal(false);
  const place = () => placeFor(props);
  const checkout = follow(place, (at) => new Checkout(at));
  const workspace = follow(place, (at) => new Workspace(at));
  const choice = () => workspaceChoice(props.server, props.projectId);
  const base = () => !props.chat && choice().mode === "worktree" && !choice().worktreePath;
  const panel = () => props.layout === "panel";

  const label = () => {
    if (!base()) return checkout().branch ?? "Select ref";
    const from = choice().branch;
    if (!from) return "Select ref";
    return choice().startFromOrigin && !choice().remoteBranch ? `From ${from} (remote)` : `From ${from}`;
  };
  const busy = () => checkout().switching || !checkout().ready;

  const close = () => {
    if (!untracked(open)) return;
    open.set(false);
    props.onClose?.();
  };
  // A checkout that ends after the user chose another place for the new chat changes nothing.
  const check = async (title: string, work: Promise<PickedBranch>) => {
    const { chat, server, projectId } = props;
    const before = untracked(choice);
    try {
      const picked = await work;
      const now = untracked(() => workspaceChoice(server, projectId));
      if (chat || now.mode !== before.mode || now.worktreePath !== before.worktreePath) return;
      setWorkspaceChoice(server, projectId, { branch: null, remoteBranch: false, worktreePath: picked.worktreePath ?? null });
    } catch (error) {
      toast({ type: "error", title, description: errorText(error) });
    }
  };
  const pick = (branch: Branch) => {
    const at = untracked(place);
    const forWorktree = untracked(base);
    close();
    if (forWorktree) setWorkspaceChoice(props.server, props.projectId, { branch: branch.name, remoteBranch: branch.remote });
    else void check("Failed to switch ref.", Git.pickBranch(at, branch.name));
  };
  const create = (name: string) => {
    const at = untracked(place);
    close();
    void check("Failed to create and switch ref.", Git.createBranch(at, name));
  };
  const show = () => {
    if (untracked(busy)) return;
    Git.refresh(untracked(place));
    open.set(true);
  };

  if (untracked(() => props.layout) !== "panel") {
    registerCommands([{ id: "composer.branch", title: "Choose the branch", icon: "git-branch", enabled: () => checkout().repository && !busy(), run: show }]);
  }

  return (
    <If
      when={checkout().repository}
      else={
        <If when={base() && workspace().repositories.length > 0}>
          <Text class="shrink truncate px-1.5 text-xs text-muted-foreground">
            {choice().repositoriesBranch ? `Repositories start from ${choice().repositoriesBranch} where they have it` : "Each repository starts from its own default branch"}
          </Text>
        </If>
      }
    >
      <ContextMenu
        disabled={!checkout().branch && !base()}
        items={[{ label: "Copy branch name", icon: "copy", onSelect: () => void copy((base() ? choice().branch : checkout().branch) ?? "", "branch name") }]}
        trigger={
          <View class={panel() ? undefined : "min-w-0 shrink"}>
            <Popover
              open={open()}
              onOpenChange={(on) => (on ? show() : close())}
              placement={panel() ? "bottom" : "top"}
              align={panel() ? "start" : "end"}
              padding="none"
              trigger={
                panel() ? (
                  <PanelRow
                    icon="git-branch"
                    label={label()}
                    accessibilityLabel={`Branch: ${label()}`}
                    disabled={busy()}
                    expanded={open()}
                    trailing={
                      <If when={checkout().switching} else={<Icon name="chevron-down" size="xs" />}>
                        <Spinner size="xs" />
                      </If>
                    }
                    testID="branch-row"
                  />
                ) : (
                  <Button
                    variant="ghost-muted"
                    size="xs"
                    class="min-w-0 max-w-64 shrink"
                    icon="git-branch"
                    label={label()}
                    accessibilityLabel={`Branch: ${label()}`}
                    loading={checkout().switching}
                    disabled={busy()}
                    expanded={open()}
                    hint="Branch"
                    keys={shortcutFor("composer.branch")}
                    testID="branch"
                  />
                )
              }
            >
              <BranchPopup
                class={onPhone() ? "w-full" : panel() ? "w-66" : "w-80"}
                place={place()}
                base={base()}
                chosen={base() ? choice().branch : null}
                fromRemote={choice().startFromOrigin}
                onFromRemote={(startFromOrigin) => setWorkspaceChoice(props.server, props.projectId, { startFromOrigin })}
                onPick={pick}
                onCreate={create}
              />
            </Popover>
          </View>
        }
      />
    </If>
  );
}

/** The branch new worktrees start from, for a form: the settings of scheduled tasks. */
export function BaseBranchPicker(props: { server: string; projectId: string; value: string | null; onChange: (branch: string) => void }) {
  const open = signal(false);
  const place = () => ({ server: props.server, project: props.projectId });
  const workspace = follow(place, (at) => new Workspace(at));
  const label = () => props.value ?? workspace().base ?? "Select ref";
  return (
    <Popover
      open={open()}
      onOpenChange={open.set}
      padding="none"
      trigger={<Button variant="outline" size="sm" class="min-w-0" icon="git-branch" trailingIcon="chevron-down" label={label()} accessibilityLabel={`Base branch: ${label()}`} disabled={!workspace().repository} expanded={open()} />}
    >
      <BranchPopup
        class={onPhone() ? "w-full" : "w-80"}
        place={place()}
        base
        chosen={props.value}
        onPick={(branch) => {
          open.set(false);
          props.onChange(branch.name);
        }}
        onCreate={() => {}}
      />
    </Popover>
  );
}
