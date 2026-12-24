// The tree of the chat's folder, with a search over the whole project.
import { computed, effect, signal, Text, untracked, View, type InputRef } from "nsh";
import { Tree, type TreeRef } from "nsh/base";
import { Button, ContextMenu, cx, fileIcon, focusKeys, Icon, Input, type MenuEntry, onPhone, Skeleton, Spinner } from "../../ui";
import { attempt, putContext, contextId, draftKey, focusRegion, type ChatFolderState } from "../../shell/api";
import type { Folder } from "./documents";
import { copyEntries, copyText, editorEntries, reveal, revealLabel, wantedFolder, type Workspace } from "./open";
import { fileName, wholePath } from "./paths";
import { setRendered } from "./state";

const isMarkdown = (path: string) => /\.(md|mdx|markdown|mdown|mkd)$/i.test(path);

export interface ExplorerControl {
  search: () => void;
}

export function FileExplorer(props: {
  folder: Folder;
  at: Workspace;
  place: ChatFolderState;
  name: string;
  /** The file on screen, which the tree follows. */
  current: string | null;
  /** `focus` moves the keyboard into the file. */
  onOpen: (path: string, how: { preview: boolean; focus: boolean }) => void;
  onRefresh: () => void;
  control?: (control: ExplorerControl) => void;
}) {
  const { rust, state, query, selected } = props.folder;
  const listing = computed(() => state().listing);
  const items = computed(() => (listing(), rust.items()));
  const expanded = computed(() => (listing(), rust.openRows()));
  let field: InputRef | undefined;
  let tree: TreeRef | undefined;

  let typed: number | null = null;
  const search = (text: string) => {
    query.set(text);
    if (typed !== null) clearTimeout(typed);
    typed = setTimeout(() => rust.find(text), text.trim() ? 120 : 0);
  };
  props.control?.({
    search: () => {
      field?.focus();
      field?.setSelection(0, untracked(query).length);
    },
  });

  // The tree follows the file on screen until the user looks around in it.
  let follows = true;
  effect(() => {
    const path = props.current;
    if (!path) return;
    follows = true;
    untracked(() => {
      rust.reveal(path);
      selected.set(path);
    });
  });
  effect(() => {
    listing();
    const path = untracked(() => props.current);
    if (follows && path && !untracked(() => state().searching)) requestAnimationFrame(() => tree?.revealItem(path));
  });
  effect(() => {
    const folder = wantedFolder();
    if (folder === null || state().loading) return;
    untracked(() => {
      wantedFolder.set(null);
      if (folder === "") return;
      rust.reveal(`${folder}/`);
      rust.setOpen(folder, true);
      const row = rust.rowOf(folder);
      selected.set(row);
      requestAnimationFrame(() => tree?.revealItem(row));
    });
  });

  // The row under the pointer, or the one the keys moved to: what the menu is about.
  const target = signal<string | null>(null);
  const menu = (): MenuEntry[] => {
    listing();
    const path = target();
    if (path === null) return [];
    const folder = rust.row(path).folder;
    const whole = wholePath(props.place.path ?? "", path);
    const local = props.place.local;
    const editors = editorEntries(props.at.server, whole, folder ? undefined : {});
    const mention = `@${folder ? `${path}/` : path}`;
    const key = draftKey({ chat: props.at.chat, server: props.at.server, projectId: props.at.projectId });
    return [
      !folder && { label: "Open in new tab", icon: "file-text", onSelect: () => props.onOpen(path, { preview: false, focus: true }) },
      !folder &&
        isMarkdown(path) && {
          label: "Open preview",
          icon: "eye",
          onSelect: () => {
            setRendered("markdown", false, true);
            props.onOpen(path, { preview: false, focus: false });
          },
        },
      local && { label: revealLabel(props.place.windows), icon: "folder-open", onSelect: () => void reveal(props.at.server, whole) },
      editors.length > 0 && { label: "Open with", icon: "square-arrow-out-up-right", items: editors },
      ...(folder ? [] : copyEntries(props.at.server, props.place.path ?? "", path)),
      { label: "Copy path", icon: "copy", onSelect: () => void copyText(whole, "path") },
      { label: "Copy mention", icon: "copy", onSelect: () => void copyText(mention, "mention") },
      {
        label: "Add to chat",
        icon: "message-square-plus",
        onSelect: () => {
          putContext(key, { id: contextId(), kind: "mention", label: fileName(path), path });
          focusRegion("composer");
        },
      },
    ];
  };

  const keys = focusKeys({
    escape: () => (untracked(query) ? search("") : tree?.focus()),
    down: () => tree?.focus(),
  });
  const listed = () => !state().loading && !state().problem;
  return (
    <View class="min-h-0 flex-1" role="region" accessibilityLabel="File explorer">
      <View class={cx("flex-row items-center gap-1 border-b border-border/60 px-2", onPhone() ? "h-14" : "h-9")}>
        <Button
          variant="ghost-muted"
          size="icon-xs"
          icon="refresh-cw"
          loading={state().busy}
          accessibilityLabel="Refresh workspace files"
          hint={state().busy ? "Refreshing…" : "Refresh files"}
          onPress={() => {
            rust.refresh();
            props.onRefresh();
          }}
        />
        <View class="min-w-0 flex-1" {...keys}>
          <Input
            ref={(input) => (field = input)}
            size="compact"
            bare
            accessibilityLabel={`Search ${props.name} files`}
            placeholder="Search files"
            value={query()}
            onChange={search}
          />
        </View>
        <If when={state().searching}>
          <Spinner size="xs" tone="muted" label="Searching" />
        </If>
        <If when={state().folders}>
          <Button
            variant="ghost-muted"
            size="icon-xs"
            icon={state().someClosed ? "chevrons-up-down" : "chevrons-down-up"}
            accessibilityLabel={state().someClosed ? "Expand all folders" : "Collapse all folders"}
            hint={state().someClosed ? "Expand all folders" : "Collapse all folders"}
            onPress={() => (untracked(state).someClosed ? rust.openAll() : rust.closeAll())}
          />
        </If>
      </View>
      <If when={state().problem}>
        {(problem) => (
          <View class="items-start gap-2 p-3">
            <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">
              {problem()}
            </Text>
            <Button variant="outline" size="xs" label="Try again" onPress={() => rust.refresh()} />
          </View>
        )}
      </If>
      <If when={state().truncated}>
        <Text class="px-3 py-1.5 text-xs text-muted-foreground">{query() ? "More matches available. Refine your search." : "Some workspace entries are not shown."}</Text>
      </If>
      <If when={state().loading}>
        <Loading />
      </If>
      <If when={listed() && state().empty && !state().searching}>
        <Text class="px-3 py-2 text-xs text-muted-foreground">{query() ? "No matching files." : "This folder is empty."}</Text>
      </If>
      <ContextMenu
        class={cx("min-h-0 flex-1", !listed() && "hidden")}
        items={menu()}
        trigger={
      <Tree
        ref={(ref: TreeRef) => (tree = ref)}
        class="min-h-0 flex-1"
        listClass="px-1 py-1"
        accessibilityLabel={`${props.name} files`}
        items={items() as never}
        expanded={expanded()}
        selected={selected()}
        itemClass={cx("group w-full flex-row items-center rounded-md px-1.5 hover:bg-accent selected:bg-accent focus-visible:ring-2 focus-visible:ring-ring", onPhone() ? "min-h-12" : "min-h-6")}
        renderItem={(entry) => {
          const row = computed(() => (listing(), rust.row(entry.id)));
          return (
           <View
             class={cx("min-w-0 flex-1 flex-row items-center", onPhone() ? "gap-3" : "gap-1.5")}
             style={{ paddingLeft: entry.depth * (onPhone() ? 20 : 12) }}
             dragValue={{ mention: entry.id }}
             onMouseEnter={() => target.set(entry.id)}
             onTouchStart={() => target.set(entry.id)}
           >
             <If when={row().folder} else={<View class="size-3" />}>
               <If when={row().loading} else={<Icon name="chevron-right" size="xs" class="group-aria-expanded:rotate-90" />}>
                 <Spinner size="xs" tone="muted" />
               </If>
             </If>
             <Icon name={row().folder ? "folder" : fileIcon(entry.id)} size={onPhone() ? "md" : "sm"} class={cx(row().ignored && "opacity-64")} />
             <Text class={cx("min-w-0 flex-1 truncate", onPhone() ? "text-base" : "text-xs", row().ignored ? "text-muted-foreground" : row().changed ? "text-warning-foreground" : "text-foreground")}>{entry.label}</Text>
             <If when={row().failure}>
               <Icon name="triangle-alert" size="xs" tone="destructive" />
             </If>
             <If when={row().changed}>
               <View class="size-1.5 rounded-full bg-warning/70" accessible accessibilityLabel={row().folder ? "Contains changes" : "Changed since the last commit"} />
             </If>
           </View>
          );
        }}
        onExpandedChange={() => {}}
        onExpand={(event) => rust.setOpen(event.id, true)}
        onCollapse={(event) => rust.setOpen(event.id, false)}
        onSelectedChange={(event) => {
          follows = false;
          target.set(event.selected);
          selected.set(event.selected);
        }}
        onItemPress={(event) => {
          if (!rust.row(event.id).folder) props.onOpen(event.id, { preview: event.clicks < 2, focus: true });
        }}
        onAction={(event) => {
          if (!rust.row(event.id).folder) props.onOpen(event.id, { preview: false, focus: true });
        }}
      />
        }
      />
    </View>
  );
}

function Loading() {
  const Row = (row: { indent: number; width: string }) => (
    <View class="h-6 flex-row items-center gap-2" style={{ paddingLeft: 8 + row.indent * 12 }}>
      <Skeleton class="size-3.5" />
      <Skeleton class={`h-3 ${row.width}`} />
    </View>
  );
  return (
    <View class="py-1" accessible role="progressbar" accessibilityLabel="Loading files…">
      <Row indent={0} width="w-20" />
      <Row indent={1} width="w-28" />
      <Row indent={1} width="w-24" />
      <Row indent={0} width="w-16" />
      <Row indent={0} width="w-24" />
    </View>
  );
}
