// Above the list: search, which projects and servers it shows, and a new thread.
import { computed, Scroll, signal, Text, View, type InputRef } from "nsh";
import { client, navigate, shortcutFor } from "../../shell/api";
import { Button, cx, focusRing, Icon, Input, Popover, ProjectIcon, SearchInput } from "../../ui";
import { newThread } from "./actions";
import { sidebarData, type ProjectEntry } from "./data";
import { addProject } from "./add-project";
import { pinProject } from "./menus";
import { query, recentSearches, setQuery } from "./search";
import { scoped, scopeTo, toggleServer, viewed } from "./state";

function ProjectLine(props: { project: ProjectEntry; close: () => void }) {
  const shown = () => viewed("scope").includes(props.project.key);
  return (
    <View
      class={cx("group min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", focusRing)}
      role="menuitem"
      focusable
      accessible
      accessibilityLabel={props.project.title}
      accessibilityState={{ checked: shown() }}
      onPress={(event) => {
        scopeTo(props.project.key, event.modifiers.shift);
        if (!event.modifiers.shift) props.close();
      }}
    >
      <ProjectIcon name={props.project.title} src={props.project.picture ?? undefined} size="xs" />
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{props.project.title}</Text>
      <View class={props.project.pinned ? "flex" : "hidden group-hover:flex"}>
        <Button
          size="icon-micro"
          variant="ghost-muted"
          icon={props.project.pinned ? "pin-off" : "pin"}
          hint={props.project.pinned ? "Unpin project" : "Pin project"}
          onPress={() => void pinProject(props.project.key, !props.project.pinned)}
        />
      </View>
      <View class="hidden group-hover:flex">
        <Button size="icon-micro" variant="ghost-muted" icon="settings" hint="Project settings" onPress={() => navigate({ name: "settings", page: "projects" })} />
      </View>
      {shown() ? <Icon name="check" size="sm" tone="foreground" /> : null}
    </View>
  );
}

function ScopeMenu() {
  const open = signal(false);
  const filter = signal("");
  const close = () => open.set(false);
  const found = computed(() => {
    const words = filter().trim().toLowerCase();
    return sidebarData().projects().filter((project) => project.title.toLowerCase().includes(words));
  });
  const servers = () => client().connections();
  const filtered = () => viewed("hiddenServers").some((key) => servers().some((server) => server.server === key));
  return (
    <Popover
      open={open()}
      onOpenChange={(next) => {
        filter.set("");
        open.set(next);
      }}
      padding="none"
      align="end"
      class="w-64 p-1"
      trigger={
        <View>
          <Button
            size="icon-sm"
            variant="ghost"
            icon={scoped().length > 0 ? undefined : "list-filter"}
            selected={scoped().length > 0}
            expanded={open()}
            accessibilityLabel={scoped().length > 0 ? `Shown: ${scoped().map((project) => project.title).join(", ")}` : "Filter threads"}
            hint="Filter by project"
          >
            {scoped()[0] ? <ProjectIcon name={scoped()[0]!.title} src={scoped()[0]!.picture ?? undefined} size="xs" /> : undefined}
          </Button>
          {filtered() ? <View class="absolute right-0.5 top-0.5 size-1.5 rounded-full bg-warning" /> : null}
        </View>
      }
    >
      <Input bare size="sm" icon="search" autoFocus placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} />
      <View class="my-1 h-px bg-border" />
      <Button variant="ghost" size="sm" class="justify-start" icon="plus" label="Add project" onPress={() => { close(); addProject(); }} />
      <Button variant="ghost" size="sm" class="justify-start" icon="folder" label="All projects" trailingIcon={scoped().length === 0 ? "check" : undefined} onPress={() => { close(); scopeTo(null); }} />
      <Scroll class="max-h-80">
        <Each of={found()} key={(project) => project.key}>
          {(project) => <ProjectLine project={project()} close={close} />}
        </Each>
      </Scroll>
      {found().length === 0 ? <Text class="px-2 py-2 text-xs text-muted-foreground">No projects found</Text> : null}
      {servers().length > 1 ? (
        <View>
          <View class="my-1 h-px bg-border" />
          <Text class="px-2 py-1 text-xs font-medium text-muted-foreground">Servers</Text>
          <Each of={servers()} key={(server) => server.server}>
            {(server) => (
              <Button
                variant="ghost"
                size="sm"
                class="justify-start"
                icon="server"
                label={server().label}
                trailingIcon={viewed("hiddenServers").includes(server().server) ? undefined : "check"}
                onPress={() => toggleServer(server().server)}
              />
            )}
          </Each>
        </View>
      ) : null}
    </Popover>
  );
}

let field: InputRef | null = null;
export const focusSearch = () => field?.focus();

export function Header() {
  const none = () => sidebarData().projects().length === 0;
  return (
    <View class="flex-row items-center gap-1 px-2 pb-2">
      <SearchInput
        size="sm"
        class="min-w-0 flex-1"
        placeholder="Search"
        accessibilityLabel="Search threads"
        ref={(input) => (field = input)}
        value={query()}
        onChange={setQuery}
        onKeyDown={(key) => key === "Escape" && setQuery("")}
        onSubmit={recentSearches.add}
        trailing={query() ? <Button size="icon-micro" variant="ghost-muted" icon="x" accessibilityLabel="Clear thread search" onPress={() => setQuery("")} /> : undefined}
      />
      <ScopeMenu />
      <Button
        size="icon-sm"
        variant="ghost"
        icon="square-pen"
        accessibilityLabel="New thread"
        hint="New thread"
        keys={shortcutFor("chat.new")}
        disabled={none()}
        onPress={newThread}
      />
    </View>
  );
}
