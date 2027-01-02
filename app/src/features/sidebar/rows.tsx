// The lines between threads: drafts, projects and their workspaces, group headings, shelves, "show more".
import { computed, signal, Text, untracked, View, type JSX } from "nsh";
import { client, focusRegion, setting } from "../../shell/api";
import { Button, ContextMenu, cx, focusRing, Icon, markBackground, onPhone, phone, ProjectIcon, ProviderIcon } from "../../ui";
import { discardDraft, openDraft, openProject, openThread } from "./actions";
import { activityWords, HiddenActivity } from "./activity";
import { addProject } from "./add-project";
import { rowKey, sidebarData, type CardPart, type DraftRow, type FoldRow, type FolderRow, type GroupRow, type MoreRow, type Row, type ShelfRow, type WorkspaceRow } from "./data";
import { DropLine, folderDrag, rowDrag, takes, workspaceDrag } from "./drag";
import { filesOver, rowTakesFiles } from "./file-drop";
import { FoldProjects } from "./header";
import { findEntry, folderEntries, groupEntries, projectEntries, startInFolder, startInWorkspace, workspaceEntries } from "./menus";
import { placed, rowPressed } from "./places";
import { ProjectBadge } from "./project-badge";
import { compactList, selectionSize, showMoreSettled, toggleAllSelected, toggleGroup, toggleProjectFolder, toggleRest, toggleShelf, toggleWorkspace } from "./state";
import { StatusMark, StatusSlot, statusWords } from "./status";
import { PullRequests, stepIn, ThreadLine } from "./thread-row";

const press = "rounded-md hover:bg-sidebar-hover";
const tint = (icon: GroupRow["icon"]) => (setting("sidebarThreadGroupTint") ? markBackground(icon) : undefined);

function Group(props: { id: string; row: GroupRow; depth: number }) {
  return (
    <ContextMenu
      items={groupEntries(props.id, props.row)}
      trigger={
        <View
          class={cx("min-h-9 flex-row items-center gap-1.5 px-2.5", phone("min-h-12 px-4"), stepIn(props.depth), press, focusRing, tint(props.row.icon), props.row.collapsed && props.row.active && "bg-sidebar-active")}
          role="button"
          focusable
          accessible
          accessibilityLabel={props.row.name}
          accessibilityValue={{ text: [`${props.row.members.length} threads`, statusWords(props.row.status)].filter(Boolean).join(", ") }}
          accessibilityState={{ expanded: !props.row.collapsed }}
          onPress={() => toggleGroup(props.row.collapseKey)}
          {...rowDrag(() => props.id)}
          {...placed(() => props.id)}
        >
          <Icon name={props.row.collapsed ? "chevron-right" : "chevron-down"} size="xs" tone="sidebar-muted" />
          <If when={props.row.icon} else={<Icon name="folder" size="sm" tone="sidebar-muted" />}>
            {(mark) => <ProjectIcon name={props.row.name} mark={mark()} size="xs" />}
          </If>
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground">{props.row.name}</Text>
          <If when={props.row.wakesAt != null}><Icon name="alarm-clock" size="xs" tone="sidebar-muted" /></If>
          <If when={props.row.collapsed}><StatusMark status={props.row.status} iconOnly /></If>
          <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{`${props.row.members.length}${props.row.partial ? "+" : ""}`}</Text>
          <DropLine id={props.id} />
        </View>
      }
    />
  );
}

const threads = (count: number) => `${count} ${count === 1 ? "chat" : "chats"}`;

/** The heading above the projects. */
function Projects() {
  return (
    <View class="min-h-8 flex-row items-center gap-0.5 pl-2.5 pr-1.5">
      <Text role="header" class="min-w-0 flex-1 text-xs font-medium text-sidebar-muted-foreground">Projects</Text>
      <FoldProjects />
      <Button size="icon-micro" variant="ghost-muted" icon="plus" hint="Add project" onPress={() => addProject()} />
    </View>
  );
}

/** Starts a chat from a row's end. A phone has no pointer that could uncover it. */
function Start(props: { hint: string; onPress: () => void }) {
  return (
    <View class={cx("-my-1 -mr-1", !onPhone() && "hidden group-hover:flex group-focus-within:flex")}>
      <Button size={onPhone() ? "icon-xs" : "icon-micro"} variant="ghost-muted" icon="plus" hint={props.hint} onPress={props.onPress} />
    </View>
  );
}

function Arrow(props: { title: string; collapsed: boolean; toggle: () => void }) {
  return (
    <Button
      variant="ghost-muted" size={onPhone() ? "icon" : "icon-xs"}
      icon={props.collapsed ? "chevron-right" : "chevron-down"}
      expanded={!props.collapsed}
      accessibilityLabel={`${props.collapsed ? "Expand" : "Collapse"} ${props.title}`}
      onPress={props.toggle}
    />
  );
}

function Folder(props: { id: string; row: FolderRow }) {
  const starts = computed(() => startInFolder(props.row) !== null);
  const entry = () => findEntry(props.row.project);
  const open = () => {
    const project = untracked(entry);
    if (project && !props.row.scratch) openProject(project);
    else toggleProjectFolder(props.row.project);
  };
  return (
    <ContextMenu
      items={folderEntries(props.id, props.row)}
      trigger={
        <View
          class={cx("group mt-1 min-h-8 flex-row items-center gap-1.5 pr-2", phone("min-h-12 gap-1.5"), press, focusRing, takes(props.id) && "bg-sidebar-active")}
          role="button"
          focusable
          accessible
          accessibilityLabel={props.row.title}
          accessibilityValue={{ text: [entry()?.hint, threads(props.row.count), statusWords(props.row.status), props.row.pinned && "Pinned"].filter(Boolean).join(", ") }}
          accessibilityState={{ expanded: !props.row.collapsed }}
          onPress={open}
          {...folderDrag(() => props.id)}
          {...placed(() => props.id)}
        >
          <Arrow title={props.row.title} collapsed={props.row.collapsed} toggle={() => toggleProjectFolder(props.row.project)} />
          <If when={props.row.scratch} else={<ProjectBadge project={props.row.project} title={props.row.title} />}>
            <Icon name="message-square" size={onPhone() ? "sm" : "md"} tone="sidebar-muted" />
          </If>
          <View class="min-w-0 flex-1">
            <Text class={cx("truncate text-sm font-semibold text-sidebar-foreground", phone("text-base"))}>{props.row.title}</Text>
            <If when={entry()?.hint}>{(hint) => <Text class="truncate text-xs text-sidebar-muted-foreground">{hint()}</Text>}</If>
          </View>
          <If when={props.row.pinned}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
          <If when={props.row.collapsed}>
            <StatusMark status={props.row.status} iconOnly />
            <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{`${props.row.count}`}</Text>
          </If>
          <If when={starts()}>
            <Start hint={props.row.scratch ? "New thread without a project" : `New ${props.row.git ? "workspace" : "thread"} in ${props.row.title}`} onPress={() => startInFolder(untracked(() => props.row))?.()} />
          </If>
          <DropLine id={props.id} />
        </View>
      }
    />
  );
}

/** A project's folder or a worktree of it, with one state for all its threads. */
function Workspace(props: { id: string; row: WorkspaceRow; depth: number }) {
  const starts = computed(() => startInWorkspace(props.row) !== null);
  const start = () => untracked(() => startInWorkspace(props.row))?.();
  /** A computer is named only when the user could mean another one. */
  const computer = () => (props.row.thisMachine || (onPhone() && client().connections().length < 2) ? null : props.row.serverLabel);
  const name = () => props.row.primary ? props.row.branch || "Main folder" : props.row.name;
  const words = () => [statusWords(props.row.status), threads(props.row.threads.length), activityWords(props.row.activity), props.row.path, computer(), props.row.pinned ? "Pinned" : null].filter(Boolean).join(", ");
  const open = (modifiers: { control: boolean }) => {
    const { opens, threads: chats } = untracked(() => props.row);
    if (modifiers.control || (onPhone() && untracked(selectionSize) > 0)) {
      const listed = untracked(() => sidebarData().keys());
      return toggleAllSelected(chats.map(rowKey).filter((key) => listed.includes(key)));
    }
    if (!opens) return start();
    rowPressed(rowKey(opens));
    if (untracked(() => props.row.open)) focusRegion("composer");
    openThread(opens);
  };
  return (
    <ContextMenu
      items={workspaceEntries(props.id, props.row)}
      trigger={
        <View
          class={cx("group min-h-8 justify-center gap-0.5 rounded-md pr-2 hover:bg-sidebar-hover", phone("min-h-12"), props.depth === 2 ? "pl-4" : "pl-1", focusRing, takes(props.id) && "bg-sidebar-active")}
          role="button"
          focusable
          accessible
          accessibilityLabel={props.row.primary ? `${props.row.name}, primary` : props.row.name}
          accessibilityState={{ expanded: !props.row.collapsed }}
          accessibilityValue={{ text: words() }}
          onPress={(event) => open(event.modifiers)}
          {...workspaceDrag(() => props.id)}
          {...placed(() => props.id)}
        >
          <View class="min-h-5 flex-row items-center gap-1.5">
            <If when={props.row.threads.length > 0}>
              <Arrow title={`chats in ${name()}`} collapsed={props.row.collapsed} toggle={() => toggleWorkspace(props.row)} />
            </If>
            <Icon name={props.row.branch || !props.row.primary ? "git-branch" : "folder"} size="xs" tone="sidebar-muted" />
            <Text class="min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground">{name()}</Text>
            <If when={props.row.pinned && props.row.collapsed}><Icon name="pin" size="xs" tone="sidebar-muted" /></If>
            <View class={cx("shrink-0 flex-row items-center gap-1", !onPhone() && starts() && "group-hover:hidden group-focus-within:hidden")}>
              <If when={props.row.collapsed && props.row.status !== "none"} else={
                <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{compactList() ? props.row.threads.length : threads(props.row.threads.length)}</Text>
              }>
                <If when={!compactList() && props.row.activity.waiting + props.row.activity.running + props.row.activity.failed > 1} else={
                  <StatusMark status={props.row.status} iconOnly={compactList()} />
                }>
                  <HiddenActivity counts={props.row.activity} />
                </If>
              </If>
            </View>
            <If when={starts()}><Start hint={`New thread in ${name()}`} onPress={start} /></If>
          </View>
          <If when={computer() !== null || props.row.pullRequest != null}>
            <View class="min-h-4 flex-row items-center gap-2 pl-5">
              <If when={computer()}>
                {(name) => (
                  <View class="min-w-0 shrink flex-row items-center gap-1">
                    <Icon name="server" size="xs" tone="sidebar-muted" />
                    <Text class="min-w-0 shrink truncate text-xs text-sidebar-muted-foreground">{name()}</Text>
                  </View>
                )}
              </If>
              <PullRequests row={props.row} />
            </View>
          </If>
          <DropLine id={props.id} />
        </View>
      }
    />
  );
}

/** States and agents that a folded line shows; the count says the rest. */
const STATES = 3;

/** Folds the worktrees created by chats in this workspace. */
function Fold(props: { id: string; row: FoldRow; depth: number }) {
  const name = () => `${props.row.count} child ${props.row.count === 1 ? "worktree" : "worktrees"}`;
  const hidden = () => props.row.hidden.map((alike) => `${alike.count} ${statusWords(alike.status) || "at rest"}`).join(", ");
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-1.5 pr-2.5", phone("min-h-12 pr-4"), stepIn(props.depth), press, focusRing)}
      role="button"
      focusable
      accessible
      accessibilityLabel={name()}
      accessibilityValue={{ text: hidden() }}
      accessibilityState={{ expanded: !props.row.collapsed }}
      onPress={() => toggleGroup(props.row.collapseKey)}
      {...placed(() => props.id)}
    >
      <View class="w-3.5 shrink-0 items-center"><Icon name={props.row.collapsed ? "chevron-right" : "chevron-down"} size="xs" tone="sidebar-muted" /></View>
      <Text class="shrink-0 text-xs text-sidebar-muted-foreground">{name()}</Text>
      <View class="min-w-0 flex-1 flex-row items-center justify-end gap-2 overflow-hidden">
        <Each of={props.row.hidden.slice(0, STATES)} key={(alike) => alike.status}>
          {(alike) => (
            <View class="flex-row items-center gap-0.5">
              <StatusSlot status={alike().status} />
              <Each of={alike().providers} key={(provider, index) => `${index}-${provider}`}>
                {(provider) => <ProviderIcon provider={provider()} size="xs" />}
              </Each>
              <If when={alike().count > alike().providers.length}>
                <Text class="text-2xs tabular-nums text-sidebar-muted-foreground">{`+${alike().count - alike().providers.length}`}</Text>
              </If>
            </View>
          )}
        </Each>
      </View>
    </View>
  );
}

const shelfNames = { working: "Working", snoozed: "Snoozed", settled: "Settled" };

/** Free height of a short list: the first shelf takes it, so the shelves sit at the bottom. */
export const shelfPush = signal(0);

function Shelf(props: { id: string; row: ShelfRow }) {
  return (
    <View style={{ paddingTop: props.row.first ? shelfPush() : 0 }}>
      <View
        class={cx("min-h-8 flex-row items-center gap-2 px-2.5", phone("min-h-12 px-4"), press, focusRing)}
        role="button"
        focusable
        accessible
        accessibilityLabel={shelfNames[props.row.section]}
        accessibilityValue={{ text: `${props.row.count} threads` }}
        accessibilityState={{ expanded: props.row.open }}
        onPress={() => toggleShelf(props.row.section)}
        {...placed(() => props.id)}
      >
        <Text class="min-w-0 flex-1 truncate text-xs font-medium text-sidebar-muted-foreground">{shelfNames[props.row.section]}</Text>
        <Text class="text-xs tabular-nums text-sidebar-muted-foreground">{`${props.row.count}`}</Text>
        <Icon name={props.row.open ? "chevron-down" : "chevron-right"} size="xs" tone="sidebar-muted" />
      </View>
    </View>
  );
}

function More(props: { id: string; row: MoreRow; depth: number }) {
  const stacked = () => compactList() && (props.row.hidden.waiting + props.row.hidden.running + props.row.hidden.failed > 0);
  const label = () => {
    if (!props.row.place) return `Show ${props.row.count} more`;
    if (props.row.less) return props.row.worktrees ? "Fewer worktrees" : "Fewer chats";
    if (props.row.worktrees) return `${props.row.count} more ${props.row.count === 1 ? "worktree" : "worktrees"}`;
    return `All ${props.row.total} chats`;
  };
  return (
    <View
      role="button" accessible focusable accessibilityLabel={label()}
      accessibilityValue={{ text: activityWords(props.row.hidden) }}
      class={cx("min-h-8 rounded-md pr-2 hover:bg-sidebar-hover", stacked() ? "items-start gap-0.5 py-1" : "flex-row items-center gap-1", stepIn(props.depth), phone("min-h-12 active:bg-sidebar-active"), focusRing)}
      onPress={() => (props.row.place ? toggleRest(props.row.place) : showMoreSettled())}
      {...placed(() => props.id)}
    >
      <View class={cx("min-w-0 flex-row items-center gap-2", stacked() ? "w-full" : "flex-1")}>
        <Icon name={props.row.less ? "chevron-up" : props.row.worktrees ? "chevron-down" : "clock"} size="xs" tone="sidebar-muted" />
        <Text class="min-w-0 flex-1 truncate text-xs text-sidebar-muted-foreground">{label()}</Text>
      </View>
      <View class={stacked() ? "pl-5" : "shrink-0"}><HiddenActivity counts={props.row.hidden} /></View>
    </View>
  );
}

function Draft(props: { id: string; row: DraftRow; depth: number }) {
  const title = () => findEntry(props.row.project)?.title;
  const discard = () => void discardDraft(props.row.draft);
  const open = () => openDraft(props.row.draft);
  return (
    <ContextMenu
      items={[...projectEntries(props.row), { label: "Discard draft", icon: "trash-2", destructive: true, onSelect: discard }]}
      trigger={
        <View
          class={cx("group justify-center gap-0.5 rounded-md", props.depth > 0 ? cx("min-h-7 py-0.5 pr-2.5", phone("min-h-12 pr-4")) : cx("my-0.5 min-h-15 px-2.5 py-2", phone("px-4 py-2.5")), stepIn(props.depth), filesOver(props.id) ? "bg-sidebar-selected" : props.row.open ? "bg-sidebar-active" : "bg-warning/4 hover:bg-sidebar-hover", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Draft: ${props.row.preview}`}
          accessibilityState={{ current: props.row.open ? "page" : undefined }}
          onPress={open}
          {...rowTakesFiles(() => props.id, () => ({ draft: props.row.draft, open }))}
          {...placed(() => props.id)}
        >
          <View class="min-h-5 flex-row items-center gap-1.5">
            <View class={props.depth > 0 ? "w-3.5 shrink-0 items-center" : undefined}><Icon name="pencil" size="xs" tone="warning" /></View>
            <If when={props.depth === 0} else={<Text class={cx("min-w-0 flex-1 truncate text-sm font-medium text-sidebar-foreground", phone("text-base"))}>{props.row.preview}</Text>}>
              <If when={title()}>{(name) => <ProjectBadge project={props.row.project} title={name()} />}</If>
              <Text class="min-w-0 flex-1 truncate text-xs text-sidebar-muted-foreground">{title() ?? "No project"}</Text>
            </If>
            <View class="hidden group-hover:flex">
              <Button size="icon-micro" variant="ghost-muted" icon="x" hint="Discard draft" onPress={discard} />
            </View>
          </View>
          <If when={props.depth === 0}><Text class={cx("truncate text-sm font-medium text-sidebar-foreground", phone("text-base"))}>{props.row.preview}</Text></If>
        </View>
      }
    />
  );
}

function rowField<K extends Exclude<Row["kind"], "projects" | "divider">>(row: () => Row, key: K) {
  let last: NonNullable<Row[K]>;
  return computed(() => {
    const value = row()[key];
    if (value != null) last = value;
    return last;
  });
}

/** The open chat's workspace is one card, drawn by the rows that are in it. */
const cards: Record<CardPart, string> = {
  top: "mt-0.5 rounded-t-lg bg-sidebar-hover pt-0.5",
  middle: "bg-sidebar-hover",
  bottom: "mb-0.5 rounded-b-lg bg-sidebar-hover pb-0.5",
  whole: "my-0.5 rounded-lg bg-sidebar-hover py-0.5",
};

/** One line of the list, whatever it is. */
export function RowView(props: { id: string }) {
  const row = computed(() => sidebarData().row(props.id));
  const depth = () => row().depth;
  const shape = computed<Row["kind"] | null>(() => {
    const now = row();
    if (now.kind === "divider" || now.kind === "projects") return now.kind;
    return now[now.kind] != null ? now.kind : null;
  });
  const body = (): JSX.Element => {
    const kind = shape();
    switch (kind) {
      case "thread": {
        const thread = rowField(row, "thread");
        return <ThreadLine id={props.id} row={thread()} jump={row().jump ?? null} depth={depth()} />;
      }
      case "group": {
        const group = rowField(row, "group");
        return <Group id={props.id} row={group()} depth={depth()} />;
      }
      case "folder": {
        const folder = rowField(row, "folder");
        return <Folder id={props.id} row={folder()} />;
      }
      case "workspace": {
        const workspace = rowField(row, "workspace");
        return <Workspace id={props.id} row={workspace()} depth={depth()} />;
      }
      case "fold": {
        const fold = rowField(row, "fold");
        return <Fold id={props.id} row={fold()} depth={depth()} />;
      }
      case "projects":
        return <Projects />;
      case "shelf": {
        const shelf = rowField(row, "shelf");
        return <Shelf id={props.id} row={shelf()} />;
      }
      case "more": {
        const more = rowField(row, "more");
        return <More id={props.id} row={more()} depth={depth()} />;
      }
      case "draft": {
        const draft = rowField(row, "draft");
        return <Draft id={props.id} row={draft()} depth={depth()} />;
      }
      case "divider":
        return <View class={cx("mx-2.5 my-2 h-px bg-sidebar-border", phone("mx-4"))} />;
      default:
        return null;
    }
  };
  const part = () => row().card;
  return <View class={cx(depth() > 0 && "ml-2", part() && cards[part()!])}>{body()}</View>;
}
