// Projects with several repositories: which of them a new worktree gets, and the ones a chat
// changed, each with its own Git actions.
import { signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Checkout, ChatRepositories, type ChatRepository, type GitPlace, type WorkspaceState } from "vanish-native";
import { DiffStat } from "../../shell/api";
import { Button, Checkbox, cx, focusRing, Icon, Input, Menu, type MenuEntry, onPhone, PanelRow, phone, Popover, ScrollArea, SearchInput, Spinner, toast } from "../../ui";
import { errorText, follow } from "./data";
import { GitActions } from "./section";
import { chosenRepositories, chooseRepositories, repositoriesBranch, setRepositoriesBranch } from "./workspace";

/** More than this many get a filter above them. */
const FILTERED = 8;
const FIRST = 4;

export function RepositoryChoice(props: { server: string; projectId: string | null; state: WorkspaceState; onClose?: () => void }) {
  const open = signal(false);
  const query = signal("");
  const all = () => props.state.repositories;
  const chosen = () => chosenRepositories(props.server, props.projectId);
  const label = () => {
    if (props.state.reading) return "Repositories";
    const some = chosen();
    if (some === null) return "Choose repositories";
    if (some.length === 0) return "No repositories";
    if (some.length === 1) return "1 repository";
    return some.length === all().length ? "All repositories" : `${some.length} repositories`;
  };
  const found = () => all().filter((item) => `${item.name} ${item.place ?? ""}`.toLowerCase().includes(query().trim().toLowerCase()));
  const choose = (paths: readonly string[]) => chooseRepositories(props.server, props.projectId, paths);
  const toggle = (path: string, on: boolean) => {
    const now = untracked(chosen) ?? [];
    choose(on ? untracked(all).map((item) => item.path).filter((item) => item === path || now.includes(item)) : now.filter((item) => item !== path));
  };
  return (
    <Popover
      open={open()}
      onOpenChange={(on) => {
        open.set(on);
        query.set("");
        if (!on) props.onClose?.();
      }}
      placement="top"
      padding="none"
      trigger={
        <Button
          variant={chosen() === null ? "ghost-warning" : "ghost-muted"}
          size="xs"
          icon="folder-git-2"
          label={label()}
          accessibilityLabel={`Repositories in the new worktree: ${label()}`}
          expanded={open()}
          testID="repositories"
        />
      }
    >
      <View class={onPhone() ? "w-full" : "w-80"}>
        <If when={all().length > FILTERED}>
          <View class="border-b border-border p-1.5">
            <SearchInput bare autoFocus size="sm" accessibilityLabel="Filter repositories" placeholder="Filter repositories" value={query()} onChange={query.set} />
          </View>
        </If>
        <Text class="px-3 pb-1 pt-2 text-xs text-muted-foreground">
          {chosen() === null ? "Choose the repositories this thread works on" : "Each gets its own worktree on the thread's branch"}
        </Text>
        <ScrollArea class="max-h-64" contentClass="gap-0.5 p-1">
          <Each of={found()} key={(item) => item.path}>
            {(item) => (
              <View class="min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent">
                <Checkbox class="min-w-0 shrink-0" accessibilityLabel={item().name} label={item().name} checked={chosen()?.includes(item().path) ?? false} onChange={(on) => toggle(item().path, on)} />
                <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{item().place ?? ""}</Text>
              </View>
            )}
          </Each>
          <If when={found().length === 0}>
            <Text class="px-2 py-1.5 text-xs text-muted-foreground">No repositories match</Text>
          </If>
        </ScrollArea>
        <If when={!props.state.repository}>
          <View class="gap-1.5 border-t border-border px-3 py-2">
            <Text class="text-xs text-muted-foreground">Start from this branch where a repository has it</Text>
            <Input
              size="sm"
              accessibilityLabel="Base branch"
              placeholder="Each repository's default branch"
              value={repositoriesBranch(props.server, props.projectId)}
              onChange={(text) => setRepositoriesBranch(props.server, props.projectId, text)}
            />
          </View>
        </If>
        <View class="flex-row gap-1 border-t border-border p-1.5">
          <Button variant="ghost" size="xs" label="Select all" disabled={chosen()?.length === all().length} onPress={() => choose(untracked(all).map((item) => item.path))} />
          <Button variant="ghost" size="xs" label="Select none" disabled={chosen()?.length === 0} onPress={() => choose([])} />
        </View>
      </View>
    </Popover>
  );
}

function RepositoryRow(props: { place: GitPlace; repository: ChatRepository; open: boolean; onToggle: () => void; onRemove: () => void }) {
  return (
    <View>
      <Press
        class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
        expanded={props.open}
        accessibilityLabel={`${props.repository.name}, ${props.repository.detail}`}
        onPress={() => props.onToggle()}
      >
        <Icon name={props.open ? "chevron-down" : "chevron-right"} size="xs" />
        <Text class="max-w-[66%] shrink-0 truncate text-sm font-medium text-foreground">{props.repository.name}</Text>
        <Text class={cx("min-w-0 flex-1 truncate text-xs", props.repository.failed ? "text-destructive-foreground" : "text-muted-foreground")}>{props.repository.detail}</Text>
        <If when={props.repository.insertions + props.repository.deletions > 0}>
          <DiffStat size="xs" added={props.repository.insertions} deleted={props.repository.deletions} />
        </If>
      </Press>
      <If when={props.open}>
        <OpenRepository place={props.place} repository={props.repository} onRemove={props.onRemove} />
      </If>
    </View>
  );
}

function OpenRepository(props: { place: GitPlace; repository: ChatRepository; onRemove: () => void }) {
  const place = () => ({ ...props.place, folder: props.repository.path });
  const state = follow(place, (at) => new Checkout(at));
  return (
    <View class="gap-0.5 pl-4">
      <If when={state().repository}>
        <GitActions place={place()} state={state()} />
      </If>
      <If when={props.repository.pinned}>
        <PanelRow muted icon="pin-off" label="Remove from this thread" onPress={() => props.onRemove()} />
      </If>
    </View>
  );
}

/** The project's other repositories, as far as the chat has to do with them. */
export function Repositories(props: { place: GitPlace }) {
  let source: ChatRepositories;
  const state = follow(
    () => props.place,
    (at) => (source = new ChatRepositories(at)),
  );
  const open = signal<string | null>(null);
  const every = signal(false);
  const shown = () => (every() ? state().shown : state().shown.slice(0, FIRST));
  const add = async (path: string, name: string) => {
    try {
      await source.add(path);
      open.set(path);
    } catch (error) {
      toast({ type: "error", title: `Could not add ${name}`, description: errorText(error) });
    }
  };
  const others = (): MenuEntry[] =>
    state().others.length > 0
      ? state().others.map((item) => ({ label: item.name, icon: "folder-git-2", onSelect: () => void add(item.path, item.name) }))
      : [{ label: state().reading ? "Loading repositories..." : "No other repositories", disabled: true }];
  return (
    <If when={state().offered}>
      <View class="gap-0.5" role="group" accessible={false} accessibilityLabel="Repositories" testID="chat-repositories">
        <View class="-mx-2 my-1 h-px bg-border" />
        <If when={state().explains}>
          <Text class="px-2 py-1.5 text-xs text-muted-foreground">
            {state().ownFolder ? "This thread has no repository worktrees yet." : "Repositories appear here once this thread changes them."}
          </Text>
        </If>
        <Each of={shown()} key={(item) => item.path}>
          {(item) => (
            <RepositoryRow
              place={props.place}
              repository={item()}
              open={open() === item().path}
              onToggle={() => open.update((now) => (now === item().path ? null : item().path))}
              onRemove={() => source.remove(item().path)}
            />
          )}
        </Each>
        <If when={state().shown.length > FIRST}>
          <PanelRow muted label={every() ? "Show fewer" : `Show ${state().shown.length - FIRST} more`} onPress={() => every.update((on) => !on)} />
        </If>
        <If
          when={state().adding}
          else={
            <If when={state().open}>
              <Menu align="start" class="w-66" items={others()} trigger={<PanelRow muted icon="plus" label="Other repositories..." />} />
            </If>
          }
        >
          <View class="min-h-8 flex-row items-center gap-2 px-2" role="status" accessible accessibilityLabel={`Adding a worktree of ${state().adding}`}>
            <Spinner size="sm" />
            <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground">{`Adding a worktree of ${state().adding}...`}</Text>
          </View>
        </If>
      </View>
    </If>
  );
}
