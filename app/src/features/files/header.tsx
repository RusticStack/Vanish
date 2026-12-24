// The row above a file: where it is, and what can be done with it.
import { computed, effect, Scroll, signal, Text, untracked, View, type ViewRef } from "nsh";
import { Command, type CommandRef } from "nsh/base";
import { Files, type FolderEntry } from "vanish-native";
import { Button, cx, fileIcon, focusKeys, Icon, Menu, onPhone, Popover, Spinner, type MenuEntry } from "../../ui";
import { shortcutFor, type ChatFolderState } from "../../shell/api";
import type { FileLook } from "./content";
import type { Document } from "./documents";
import { copyEntries, copyText, editorsOf, openFileIn, preferredEditor, saveCopy, type Workspace } from "./open";
import { errorText, fileName, isAbsolute, parentOf, wholePath } from "./paths";
import { chooseEditor } from "./state";

const views = {
  markdown: { on: "Show markdown source", off: "Show rendered markdown", icon: "eye" },
  table: { on: "Show source", off: "Show table", icon: "table-2" },
  notebook: { on: "Show source", off: "Show notebook", icon: "eye" },
  diagram: { on: "Show Mermaid source", off: "Show rendered diagram", icon: "eye" },
} as const;

export function FileHeader(props: {
  at: Workspace;
  place: ChatFolderState;
  project: string;
  path: string;
  document: Document | null;
  look: FileLook;
  /** Left out: there is no tree to show beside it. */
  explorer?: boolean;
  onExplorer: (on: boolean) => void;
  onOpen: (path: string) => void;
  onFolder: (path: string) => void;
}) {
  const state = () => props.document?.state() ?? null;
  const whole = () => wholePath(props.place.path ?? "", props.path);
  return (
    <View class="min-h-10 flex-row items-center gap-2 border-b border-border/60 px-3">
      <Breadcrumbs {...props} />
      <View class="shrink-0 flex-row items-center gap-0.5" role="toolbar" accessibilityLabel="File">
        <If when={state()?.phase !== "failed" && (props.place.local || editorsOf(props.at.server).length > 0)}>
          <OpenIn at={props.at} path={whole()} line={() => props.document?.selections?.at(-1)?.head.line ?? null} />
        </If>
        <FileActions document={props.document} look={props.look} />
        <If when={props.explorer !== undefined}>
          <Button
            variant="ghost"
            size="icon-sm"
            icon="folder-tree"
            selected={props.explorer}
            accessibilityLabel={props.explorer ? "Hide file explorer" : "Show file explorer"}
            hint={props.explorer ? "Hide file explorer" : "Show file explorer"}
            onPress={() => props.onExplorer(!props.explorer)}
          />
        </If>
      </View>
    </View>
  );
}

/** What can be done with a file wherever it comes from. */
export function FileActions(props: { document: Document | null; look: FileLook }) {
  const { drawn, rendered, setRendered, view, wrap, setWrap } = untracked(() => props.look);
  const state = () => props.document?.state() ?? null;
  const ready = computed(() => state()?.phase === "text");
  const copied = signal(false);
  const copy = async () => {
    await copyText(props.document!.rust.text(), "file");
    copied.set(true);
    setTimeout(() => copied.set(false), 1200);
  };
  const save = () => {
    const { server, folder, path } = props.document!;
    void saveCopy(server, folder, path);
  };
  return (
    <View class="flex-row items-center gap-0.5">
      <If when={view() === "text"}>
        <Button
          variant="ghost"
          size="icon-sm"
          icon="text-wrap"
          selected={wrap()}
          accessibilityLabel={wrap() ? "Disable word wrap" : "Enable word wrap"}
          hint={wrap() ? "Disable word wrap" : "Enable word wrap"}
          onPress={() => setWrap(!wrap())}
        />
      </If>
      <If when={ready() ? drawn() : null}>
        {(kind) => (
          <Button
            variant="ghost"
            size="icon-sm"
            icon={rendered() ? "code-2" : views[kind()].icon}
            selected={rendered()}
            accessibilityLabel={rendered() ? views[kind()].on : views[kind()].off}
            hint={rendered() ? views[kind()].on : views[kind()].off}
            onPress={() => setRendered(!rendered())}
          />
        )}
      </If>
      <If when={ready() && !state()?.partial && (state()?.bytes ?? 0) > 0}>
        <Button
          variant="ghost"
          size="icon-sm"
          icon={copied() ? "check" : "copy"}
          accessibilityLabel={copied() ? "Copied" : "Copy contents"}
          hint={copied() ? "Copied" : "Copy contents"}
          onPress={() => void copy()}
        />
      </If>
      <If when={state() !== null && state()!.phase !== "failed" && state()!.phase !== "loading"}>
        {onPhone() ? (
          <Menu
            align="end"
            items={props.document ? copyEntries(props.document.server, props.document.folder, props.document.path) : []}
            trigger={<Button variant="ghost" size="icon-sm" icon="share-2" accessibilityLabel="Save or share" />}
          />
        ) : (
          <Button variant="ghost" size="icon-sm" icon="download" accessibilityLabel="Save file" hint="Save a copy" onPress={save} />
        )}
      </If>
    </View>
  );
}

function OpenIn(props: { at: Workspace; path: string; line: () => number | null }) {
  const editor = () => preferredEditor(props.at.server);
  const open = () => {
    const now = untracked(editor);
    const line = props.line();
    if (now) void openFileIn(props.at.server, props.path, now, line === null ? {} : { line: line + 1 });
  };
  const items = (): MenuEntry[] => {
    const all = editorsOf(props.at.server);
    if (all.length === 0) return [{ label: "No installed editors found", disabled: true }];
    return all.map((one) => ({ label: one.name, checked: one.id === editor()?.id, onSelect: () => chooseEditor(one.id) }));
  };
  return (
    <View class="flex-row items-center" role="group" accessibilityLabel="Open in editor">
      <Button
        variant="outline"
        size="xs"
        icon="square-arrow-out-up-right"
        class="rounded-r-none"
        label={editor()?.name ?? "Editor"}
        disabled={editor() === null}
        accessibilityLabel="Open file in preferred editor"
        hint={editor() ? `Open in ${editor()!.name}` : "No editor found"}
        keys={shortcutFor("editor.openFavorite")}
        onPress={open}
      />
      <Menu align="end" items={items()} trigger={<Button variant="outline" size="icon-xs" icon="chevron-down" class="rounded-l-none border-l-0" accessibilityLabel="Choose editor" />} />
    </View>
  );
}

interface Crumb {
  name: string;
  path: string;
  /** Its folder is listed by the arrow before it. */
  parent: string;
  last: boolean;
}

/** The project, the folders and the file, each a way there. */
function Breadcrumbs(props: { at: Workspace; place: ChatFolderState; project: string; path: string; onOpen: (path: string) => void; onFolder: (path: string) => void }) {
  const outside = computed(() => isAbsolute(props.path));
  const crumbs = computed<Crumb[]>(() => {
    const parts = props.path.split(/[\\/]/).filter(Boolean);
    return parts.map((name, index) => ({ name, path: parts.slice(0, index + 1).join("/"), parent: parts.slice(0, index).join("/"), last: index === parts.length - 1 }));
  });
  const Part = (part: { name: string; hint: string; current?: boolean; onPress?: () => void }) => (
    <Button variant={part.current ? "ghost" : "ghost-muted"} size="micro" class="max-w-40 shrink-0 px-0.5" label={part.name} hint={part.hint} disabled={!part.onPress} onPress={() => part.onPress?.()} />
  );
  return (
    <Scroll horizontal scrollbar={false} class="min-w-0 flex-1" contentClass="flex-row items-center">
      <View class="flex-row items-center" role="navigation" accessibilityLabel="File path">
        <If when={!outside()}>
          <Part name={props.project} hint={props.project} onPress={() => props.onFolder("")} />
        </If>
        <Each of={crumbs()} key={(crumb) => crumb.path}>
          {(crumb, index) => {
            const last = computed(() => crumb().last);
            let view: ViewRef | undefined;
            // The end of the path is what matters when it does not fit.
            effect(() => {
              if (last()) requestAnimationFrame(() => view?.reveal({ horizontal: "nearest", animated: false }));
            });
            return (
              <View ref={(ref: ViewRef) => (view = ref)} class="flex-row items-center">
                <If when={!outside()} else={<If when={index() > 0}><Icon name="chevron-right" size="xs" /></If>}>
                  <FolderMenu at={props.at} folder={props.place.path ?? ""} path={crumb().parent} name={crumb().parent ? fileName(crumb().parent) : props.project} current={props.path} onOpen={props.onOpen} />
                </If>
                <If when={last()} else={<Part name={crumb().name} hint={crumb().path} onPress={outside() ? undefined : () => props.onFolder(crumb().path)} />}>
                  <Text class="px-0.5 text-2xs font-medium text-foreground">
                    {crumb().name}
                  </Text>
                </If>
              </View>
            );
          }}
        </Each>
      </View>
    </Scroll>
  );
}

const BACK = "\0back";

/** What is in a folder of the path. A folder in it is entered without closing. */
function FolderMenu(props: { at: Workspace; folder: string; path: string; name: string; current: string; onOpen: (path: string) => void }) {
  const open = signal(false);
  return (
    <Popover
      padding="none"
      width="sm"
      open={open()}
      onOpenChange={open.set}
      trigger={<Button variant="ghost-muted" size="icon-micro" icon="chevron-right" class="w-4" accessibilityLabel={`Browse ${props.name}`} expanded={open()} />}
    >
      <If when={open()}>
        <FolderList
          server={props.at.server}
          folder={props.folder}
          start={props.path}
          name={props.name}
          current={props.current}
          onOpen={(path) => {
            open.set(false);
            props.onOpen(path);
          }}
        />
      </If>
    </Popover>
  );
}

function FolderList(props: { server: string; folder: string; start: string; name: string; current: string; onOpen: (path: string) => void }) {
  const at = signal(untracked(() => props.start));
  const found = signal<{ entries: readonly FolderEntry[]; more: boolean } | null>(null);
  const failure = signal<string | null>(null);
  let list: CommandRef | undefined;
  const read = async () => {
    const path = untracked(at);
    found.set(null);
    failure.set(null);
    try {
      const now = await Files.list(props.server, props.folder, path);
      if (path === untracked(at)) found.set(now);
    } catch (error) {
      if (path === untracked(at)) failure.set(errorText(error));
    }
    requestAnimationFrame(() => list?.focus());
  };
  const enter = (path: string) => {
    at.set(path);
    void read();
  };
  void read();
  const deeper = computed(() => at() !== untracked(() => props.start));
  const byPath = computed(() => new Map(found()?.entries.map((entry) => [entry.path, entry])));
  const items = computed(() => [
    ...(deeper() ? [{ id: BACK, label: `Back to ${parentOf(at()) ? fileName(parentOf(at())) : "the project"}` }] : []),
    ...(found()?.entries.map((entry) => ({ id: entry.path, label: entry.name, checked: entry.path === props.current })) ?? []),
  ]);
  const back = () => untracked(deeper) && enter(parentOf(untracked(at)));
  const keys = focusKeys({ left: back });
  return (
    <View class="p-1" {...keys}>
      <Command
        ref={(ref: CommandRef) => (list = ref)}
        searchable={false}
        separator={false}
        items={items()}
        loading={found() === null && failure() === null}
        accessibilityLabel={`Files in ${at() || props.name}`}
        listClass="max-h-80"
        itemClass="group min-h-7 flex-row items-center rounded-sm px-2 focus:bg-accent"
        renderItem={(item) => {
          const entry = untracked(byPath).get(item.id);
          return (
            <View class="min-w-0 flex-1 flex-row items-center gap-2">
              <Icon name={item.id === BACK ? "arrow-left" : entry?.folder ? "folder" : fileIcon(item.id)} size="sm" />
              <Text class={cx("min-w-0 flex-1 truncate text-xs", entry?.ignored ? "text-muted-foreground" : "text-popover-foreground", item.checked && "font-medium")}>{item.label}</Text>
              <If when={entry?.folder}>
                <Icon name="chevron-right" size="xs" />
              </If>
            </View>
          );
        }}
        onSelect={(event) => {
          if (event.id === BACK) return back();
          if (untracked(byPath).get(event.id)?.folder) return enter(event.id);
          props.onOpen(event.id);
        }}
      />
      <If when={found() === null && failure() === null}>
        <View class="min-h-7 flex-row items-center gap-2 px-2">
          <Spinner size="xs" tone="muted" />
          <Text class="text-xs text-muted-foreground">Loading folder…</Text>
        </View>
      </If>
      <If when={failure()}>
        {(message) => (
          <View class="gap-1 px-2 py-1.5">
            <Text class="text-xs text-destructive-foreground">{message()}</Text>
            <Button variant="outline" size="xs" class="self-start" label="Try again" onPress={() => void read()} />
          </View>
        )}
      </If>
      <If when={found()?.entries.length === 0}>
        <Text class="px-2 py-1.5 text-xs text-muted-foreground">This folder is empty.</Text>
      </If>
      <If when={found()?.more}>
        <Text class="px-2 py-1.5 text-xs text-muted-foreground">Some workspace entries are not shown.</Text>
      </If>
    </View>
  );
}
