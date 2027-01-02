// Above the list: search, which projects and servers it shows, and a new thread.
import { cleanup, computed, effect, signal, Text, untracked, View, type InputRef } from "nsh";
import { client, setSetting, setting, shiftHeld, shortcutFor } from "../../shell/api";
import { Button, cx, focusKeys, onPhone, phone, Popover, SearchInput } from "../../ui";
import { newThread, newThreadIn } from "./actions";
import { Choice } from "./choice";
import { sidebarData, type ProjectEntry } from "./data";
import { addProjectAfter } from "./add-project";
import { projectSettings } from "./menus";
import { ProjectBadge } from "./project-badge";
import { ProjectList, type ProjectChoice } from "./project-list";
import { openPicked, pickBy, query, searchFocus, setQuery } from "./search";
import { browse, compactList, foldAll, foldsAll, scoped, scopeTo, searchRequested, toggleServer, viewed } from "./state";

/** Two of the projects shown, the second laid over the first. */
function ScopeMarks() {
  return (
    <View class="flex-row items-center">
      <Each of={scoped().slice(0, 2)} key={(project) => project.key}>
        {(project, index) => (
          <View class={index() > 0 ? "-ml-1 rounded bg-sidebar p-px" : ""}>
            <ProjectBadge project={project().key} title={project().title} />
          </View>
        )}
      </Each>
    </View>
  );
}

/** Which projects and servers the list shows, and how. */
export function ScopeMenu() {
  const open = signal(false);
  const close = () => open.set(false);
  const adding = addProjectAfter();
  const choices = (found: ProjectEntry[], searching: boolean): ProjectChoice[] => [
    ...(searching
      ? []
      : [
          { key: "add", icon: "folder-plus" as const, label: "Add project", pick: () => { adding.ask(); close(); } },
          { key: "all", icon: "folder" as const, label: "All projects", chosen: scoped().length === 0, pick: () => { close(); scopeTo(null); } },
        ]),
    ...found.map((project) => ({
      key: project.key,
      label: project.title,
      project,
      chosen: viewed("scope").includes(project.key),
      pick: (add: boolean) => {
        scopeTo(project.key, add);
        if (!add) close();
      },
    })),
  ];
  const servers = () => client().connections();
  const filtered = () => viewed("hiddenServers").some((key) => servers().some((server) => server.server === key));
  return (
    <View>
    <Popover
      open={open()}
      onOpenChange={open.set}
      padding="none"
      align="start"
      class="w-72 p-1"
      title="What the list shows"
      onClosed={adding.onClosed}
      trigger={
          <Button
            size="icon-sm"
            variant="ghost"
            icon={scoped().length > 0 ? undefined : "list-filter"}
            selected={scoped().length > 0}
            expanded={open()}
            accessibilityLabel={scoped().length > 0 ? `Shown: ${scoped().map((project) => project.title).join(", ")}` : "Filter threads"}
            hint="Filter and layout"
          >
            {scoped().length > 0 ? <ScopeMarks /> : undefined}
          </Button>
      }
    >
      <ProjectList choices={choices} onSettings={(project) => { close(); projectSettings(project); }} />
      <If when={servers().length > 1}>
        <View>
          <View class="my-1 h-px bg-border" />
          <Text class="px-2 py-1 text-xs font-medium text-muted-foreground">Servers</Text>
          <Each of={servers()} key={(server) => server.server}>
            {(server) => (
              <Choice icon="server" label={server().label} chosen={!viewed("hiddenServers").includes(server().server)} onPress={() => toggleServer(server().server)} />
            )}
          </Each>
        </View>
      </If>
      <View class="my-1 h-px bg-border" />
      <Choice icon="folder-tree" label="Projects as folders" chosen={setting("sidebarProjectFolders")} onPress={() => { close(); setSetting("sidebarProjectFolders", !untracked(() => setting("sidebarProjectFolders"))); }} />
      <If when={foldsAll()}>
        {(does) => <Choice icon={does() === "fold" ? "chevrons-down-up" : "chevrons-up-down"} label={does() === "fold" ? "Fold all projects" : "Unfold all projects"} onPress={() => { close(); foldAll(); }} />}
      </If>
    </Popover>
    <If when={filtered()}><View class="pointer-events-none absolute right-0.5 top-0.5 size-1.5 rounded-full bg-warning" /></If>
    </View>
  );
}

let field: InputRef | null = null;
export const focusSearch = () => field?.focus();

export function FoldProjects() {
  return (
    <If when={foldsAll()}>
      {(does) => (
        <Button
          size={onPhone() ? "icon" : "icon-micro"}
          variant="ghost-muted"
          icon={does() === "fold" ? "chevrons-down-up" : "chevrons-up-down"}
          hint={does() === "fold" ? "Fold all projects" : "Unfold all projects"}
          onPress={foldAll}
        />
      )}
    </If>
  );
}

export function Header() {
  effect(() => {
    if (!searchRequested()) return;
    const handle = requestAnimationFrame(() => {
      focusSearch();
      searchRequested.set(false);
    });
    cleanup(() => cancelAnimationFrame(handle));
  });
  cleanup(() => { field = null; });
  const none = () => sidebarData().projects().length === 0;
  const searching = computed(() => query() !== "");
  const keys = focusKeys({ up: () => pickBy(-1), down: () => pickBy(1) }, { repeat: true });
  return (
    <View class={cx("flex-row items-center gap-1 px-2 pb-1", phone("px-3 pb-0"))}>
      <View class="min-w-0 flex-1" onFocusIn={() => { searchFocus.onFocusIn(); keys.onFocusIn(); }} onFocusOut={() => { searchFocus.onFocusOut(); keys.onFocusOut(); }}>
      <SearchInput
        class="bg-sidebar-hover focus-within:border-ring/70"
        placeholder={compactList() ? "Find…" : browse() === "projects" ? "Find a project" : "Find projects and chats"}
        accessibilityLabel={onPhone() ? "Search chats" : "Search threads"}
        ref={(input) => (field = input)}
        value={query()}
        onChange={setQuery}
        onSubmit={openPicked}
        trailing={searching() ? <Button size="icon-micro" variant="ghost-muted" icon="x" accessibilityLabel="Clear thread search" onPress={() => setQuery("")} /> : undefined}
      />
      </View>
      <If when={!onPhone() && !(compactList() && searching())}>
      <ScopeMenu />
      <Button
        size="icon-sm"
        variant="ghost"
        icon="square-pen"
        accessibilityLabel="New thread"
        hint="New thread, with Shift in this project"
        keys={shortcutFor("chat.new")}
        disabled={none()}
        onPress={() => (untracked(shiftHeld) ? newThread() : newThreadIn())}
      />
      </If>
    </View>
  );
}
