// Above the list: search, which projects and servers it shows, and a new thread.
import { computed, Scroll, signal, Text, untracked, View, type InputRef } from "nsh";
import { client, shiftHeld, shortcutFor } from "../../shell/api";
import { Button, cx, focusKeys, focusRing, Icon, Input, onPhone, phone, Popover, SearchInput } from "../../ui";
import { newThread, newThreadIn } from "./actions";
import { Choice } from "./choice";
import { sidebarData, type ProjectEntry } from "./data";
import { addProjectAfter } from "./add-project";
import { pinProject, projectSettings } from "./menus";
import { findProjects } from "./move-dialog";
import { ProjectBadge } from "./project-badge";
import { openPicked, pickBy, query, searchFocus, setQuery } from "./search";
import { scoped, scopeTo, toggleServer, viewed } from "./state";

function ProjectLine(props: { project: ProjectEntry; close: () => void }) {
  const shown = () => viewed("scope").includes(props.project.key);
  return (
    <View
      class={cx("group min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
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
      <ProjectBadge project={props.project.key} title={props.project.title} />
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{props.project.title}</Text>
      <View class={props.project.pinned || onPhone() ? "flex" : "hidden group-hover:flex"}>
        <Button
          size="icon-micro"
          variant="ghost-muted"
          icon={props.project.pinned ? "pin-off" : "pin"}
          hint={props.project.pinned ? "Unpin project" : "Pin project"}
          onPress={() => void pinProject(props.project.key, !props.project.pinned)}
        />
      </View>
      <View class={onPhone() ? "flex" : "hidden group-hover:flex"}>
        <Button size="icon-micro" variant="ghost-muted" icon="settings" hint="Project settings" onPress={() => { props.close(); projectSettings(props.project); }} />
      </View>
      <If when={shown()}><Icon name="check" size="sm" tone="foreground" /></If>
    </View>
  );
}

/** Which projects and servers the list shows. */
export function ScopeMenu() {
  const open = signal(false);
  const filter = signal("");
  const close = () => open.set(false);
  const adding = addProjectAfter();
  const found = computed(() => findProjects(filter()));
  const first = () => scoped()[0];
  const servers = () => client().connections();
  const filtered = () => viewed("hiddenServers").some((key) => servers().some((server) => server.server === key));
  return (
    <View>
    <Popover
      open={open()}
      onOpenChange={(next) => {
        filter.set("");
        open.set(next);
      }}
      padding="none"
      align="start"
      class="w-72 p-1"
      title="Which chats to show"
      onClosed={adding.onClosed}
      trigger={
          <Button
            size="icon-sm"
            variant="ghost"
            icon={scoped().length > 0 ? undefined : "list-filter"}
            selected={scoped().length > 0}
            expanded={open()}
            accessibilityLabel={scoped().length > 0 ? `Shown: ${scoped().map((project) => project.title).join(", ")}` : "Filter threads"}
            hint="Filter by project"
          >
            {first() ? <ProjectBadge project={first()!.key} title={first()!.title} /> : undefined}
          </Button>
      }
    >
      <Input bare size="sm" icon="search" autoFocus={!onPhone()} placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} />
      <View class="my-1 h-px bg-border" />
      <Choice icon="plus" label="Add project" onPress={() => { adding.ask(); close(); }} />
      <Choice icon="folder" label="All projects" chosen={scoped().length === 0} onPress={() => { close(); scopeTo(null); }} />
      <Scroll class="max-h-80">
        <Each of={found()} key={(project) => project.key}>
          {(project) => <ProjectLine project={project()} close={close} />}
        </Each>
      </Scroll>
      <If when={found().length === 0}><Text class="px-2 py-2 text-xs text-muted-foreground">No projects found</Text></If>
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
    </Popover>
    <If when={filtered()}><View class="pointer-events-none absolute right-0.5 top-0.5 size-1.5 rounded-full bg-warning" /></If>
    </View>
  );
}

let field: InputRef | null = null;
export const focusSearch = () => field?.focus();

export function Header() {
  const none = () => sidebarData().projects().length === 0;
  const searching = computed(() => query() !== "");
  const keys = focusKeys({ up: () => pickBy(-1), down: () => pickBy(1) }, { repeat: true });
  return (
    <View class="flex-row items-center gap-1 px-2 pb-2">
      <View class="min-w-0 flex-1" onFocusIn={() => { searchFocus.onFocusIn(); keys.onFocusIn(); }} onFocusOut={() => { searchFocus.onFocusOut(); keys.onFocusOut(); }}>
      <SearchInput
        bare
        class="hover:bg-sidebar-hover focus-within:border-ring/70 focus-within:bg-sidebar-hover"
        placeholder="Search"
        accessibilityLabel="Search threads"
        ref={(input) => (field = input)}
        value={query()}
        onChange={setQuery}
        onKeyDown={(key) => key === "Escape" && setQuery("")}
        onSubmit={openPicked}
        trailing={searching() ? <Button size="icon-micro" variant="ghost-muted" icon="x" accessibilityLabel="Clear thread search" onPress={() => setQuery("")} /> : undefined}
      />
      </View>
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
    </View>
  );
}
