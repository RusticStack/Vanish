// Where a new chat works: the project's folder, a worktree another chat made, or a new one. It is
// fixed once the chat has begun.
import { signal, Text, untracked, View } from "nsh";
import { Workspace } from "vanish-native";
import { registerCommands, shortcutFor } from "../../shell/api";
import { Button, ContextMenu, Icon, Menu, PanelRow, PanelText, tooltip, type MenuEntry } from "../../ui";
import type { GitPickerProps } from "./branch-picker";
import { copy } from "./copy";
import { follow, placeFor } from "./data";
import { RepositoryChoice } from "./repositories";
import { provideDefaults, setWorkspaceChoice, workspaceChoice } from "./workspace";

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

export function WorkspacePicker(props: GitPickerProps) {
  const open = signal(false);
  const state = follow(() => placeFor(props), (at) => new Workspace(at));
  const choice = () => workspaceChoice(props.server, props.projectId);
  const set = (change: Parameters<typeof setWorkspaceChoice>[2]) => setWorkspaceChoice(props.server, props.projectId, change);
  const fresh = () => choice().mode === "worktree" && !choice().worktreePath;
  const shared = () => choice().worktreePath;
  const label = () => (fresh() ? "New worktree" : shared() ? "Current worktree" : "Current checkout");
  const icon = () => (fresh() || shared() ? "folder-git-2" : "folder");
  const panel = () => props.layout === "panel";

  provideDefaults(() => {
    const now = state();
    if (!now.ready || props.chat) return null;
    return {
      server: props.server,
      projectId: props.projectId,
      mode: now.worktreeByDefault ? "worktree" : "local",
      current: now.branch ?? null,
      startFromOrigin: now.fromOriginByDefault,
      base: now.base ?? null,
      repositories: now.repositories.map((repository) => repository.path),
    };
  });

  const previous = () => state().previous;
  const usePrevious = () => {
    const last = untracked(previous);
    if (last) set({ mode: "local", worktreePath: last.path, branch: last.branch ?? null });
  };
  if (untracked(() => props.layout) !== "panel") {
    registerCommands([
      { id: "composer.workspace", title: "Choose where the chat works", icon: "folder", enabled: () => state().offered, run: () => open.set(true) },
      { id: "composer.previousWorktree", title: "Work in the previous worktree", icon: "folder-git-2", enabled: () => state().offered && !!previous(), run: usePrevious },
    ]);
  }

  const items = (): MenuEntry[] => [
    { label: "Current checkout", icon: "folder", checked: !fresh() && !shared(), onSelect: () => set({ mode: "local", worktreePath: null, branch: null }) },
    shared() ? { label: "Current worktree", below: folderName(shared()!), icon: "folder-git-2", checked: true } : null,
    { label: "New worktree", icon: "folder-git-2", checked: fresh(), onSelect: () => set({ mode: "worktree", worktreePath: null, branch: null }) },
    previous() ? { label: "Previous worktree", below: previous()!.branch ?? folderName(previous()!.path), icon: "clock", onSelect: usePrevious } : null,
  ];

  return (
    <If
      when={!state().fixedName}
      else={
        <ContextMenu
          items={[{ label: "Copy full path", icon: "copy", onSelect: () => void copy(state().fixedPath ?? "", "path") }]}
          trigger={
            panel() ? (
              <PanelText icon={state().fixedName === "Local checkout" ? "folder" : "folder-git-2"} label={state().fixedName ?? ""} hint={state().fixedPath ?? undefined} />
            ) : (
              <View class="min-w-0 shrink flex-row items-center gap-1 px-1.5" tooltip={tooltip(state().fixedPath ?? "")}>
                <Icon name="folder" size="sm" />
                <Text class="min-w-0 truncate text-xs text-muted-foreground">{state().fixedName ?? ""}</Text>
              </View>
            )
          }
        />
      }
    >
      <If when={state().offered}>
        <Menu
          items={items()}
          placement={panel() ? "bottom" : "top"}
          open={open()}
          onOpenChange={(on) => {
            open.set(on);
            if (!on) props.onClose?.();
          }}
          trigger={
            panel() ? (
              <PanelRow icon={icon()} label={label()} accessibilityLabel={`Workspace: ${label()}`} expanded={open()} trailing={<Icon name="chevron-down" size="xs" />} testID="workspace-row" />
            ) : (
              <Button
                variant="ghost-muted"
                size="xs"
                class="min-w-0 shrink"
                icon={icon()}
                label={label()}
                accessibilityLabel={`Workspace: ${label()}`}
                expanded={open()}
                hint="Workspace"
                keys={shortcutFor("composer.workspace")}
                testID="workspace"
              />
            )
          }
        />
      </If>
      <If when={!panel() && fresh() && state().repositories.length > 0}>
        <RepositoryChoice server={props.server} projectId={props.projectId} state={state()} onClose={props.onClose} />
      </If>
    </If>
  );
}
