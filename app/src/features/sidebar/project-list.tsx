// Projects found by typing. The arrows or the pointer mark a line, Enter takes it, and the
// shortcut that pins a thread pins the marked project instead.
import { computed, linkedSignal, List, signal, Text, untracked, View, type ListRef } from "nsh";
import { registerCommands, shortcutFor } from "../../shell/api";
import { Button, cx, focusKeys, Icon, Input, onPhone, type IconName } from "../../ui";
import { serversOf, sidebarData, type ProjectEntry } from "./data";
import { pinProject } from "./menus";
import { findProjects } from "./move-dialog";
import { ProjectBadge } from "./project-badge";

export interface ProjectChoice {
  key: string;
  label: string;
  /** For a line that is not a project. */
  icon?: IconName;
  project?: ProjectEntry;
  chosen?: boolean;
  /** `add`: Shift was held. */
  pick: (add: boolean) => void;
}

const LINE = onPhone() ? 48 : 32;
const TALLEST = (onPhone() ? 7 : 10) * LINE;

function PinButton(props: { project: ProjectEntry }) {
  const over = signal(false);
  return (
    <View onMouseEnter={() => over.set(true)} onMouseLeave={() => over.set(false)}>
      <Button
        size="icon-xs"
        variant="ghost-muted"
        icon={props.project.pinned && over() ? "pin-off" : "pin"}
        hint={`${props.project.pinned ? "Unpin" : "Pin"} ${props.project.title}`}
        keys={shortcutFor("thread.pin")}
        onPress={() => void pinProject(props.project.key, !props.project.pinned)}
      />
    </View>
  );
}

function Line(props: { choice: ProjectChoice; marked: boolean; onMark: () => void; onSettings?: (project: ProjectEntry) => void }) {
  return (
    <View
      class={cx("flex-row items-center gap-2 rounded-md pl-2 pr-1", onPhone() ? "h-12 active:bg-accent" : "h-8", props.marked && !onPhone() && "bg-accent")}
      role="menuitem"
      accessible
      accessibilityLabel={props.choice.label}
      accessibilityValue={{ text: props.choice.project?.hint ?? "" }}
      accessibilityState={{ checked: props.choice.chosen, selected: props.marked }}
      onMouseMove={() => props.marked || props.onMark()}
      onContextMenu={() => props.choice.project && props.onSettings?.(props.choice.project)}
      onPress={(event) => props.choice.pick(event.modifiers.shift)}
    >
      <If when={props.choice.icon} else={<ProjectBadge project={props.choice.key} title={props.choice.label} />}>
        {(icon) => <Icon name={icon()} size="md" />}
      </If>
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{[props.choice.label, props.choice.project?.hint].filter(Boolean).join(" · ")}</Text>
      <If when={props.choice.project && serversOf(props.choice.project).join(", ")}>
        {(servers) => <Text class="max-w-28 shrink-0 truncate text-xs text-muted-foreground">{servers()}</Text>}
      </If>
      <If when={props.choice.chosen}><Icon name="check" size="sm" tone="foreground" /></If>
      <If when={props.choice.project && (onPhone() || props.marked || props.choice.project.pinned) ? props.choice.project : null}>
        {(project) => <PinButton project={project()} />}
      </If>
      <If when={(onPhone() || props.marked) && props.onSettings ? props.choice.project : null}>
        {(project) => <Button size="icon-xs" variant="ghost-muted" icon="settings" hint={`Project settings for ${project().title}`} onPress={() => props.onSettings!(project())} />}
      </If>
    </View>
  );
}

export function ProjectList(props: {
  /** The lines for the projects found; `searching` leaves only projects. */
  choices: (found: ProjectEntry[], searching: boolean) => ProjectChoice[];
  onSettings?: (project: ProjectEntry) => void;
}) {
  const filter = signal("");
  let list: ListRef | null = null;
  // A project that is pinned here stays where it is until the list opens again.
  const order = new Map(untracked(() => findProjects("")).map((project, index) => [project.key, index]));
  const place = (project: ProjectEntry) => order.get(project.key) ?? order.size;
  const choices = computed(() => {
    const searching = filter().trim() !== "";
    const found = findProjects(filter());
    return props.choices(searching ? found : found.sort((a, b) => place(a) - place(b)), searching);
  });
  const chosen = () => Math.max(0, choices().findIndex((choice) => choice.chosen));
  const at = linkedSignal(() => (filter().trim() ? 0 : untracked(chosen)));
  const marked = () => choices()[at()];
  const move = (by: 1 | -1) => {
    const count = untracked(choices).length;
    if (count === 0) return;
    const index = (untracked(at) + by + count) % count;
    at.set(index);
    list?.scrollToIndex({ index, animated: false });
  };
  const take = (add: boolean) => untracked(marked)?.pick(add);
  const settings = () => {
    const project = untracked(marked)?.project;
    if (project) props.onSettings?.(project);
  };
  registerCommands([
    {
      id: "thread.pin",
      enabled: () => marked()?.project !== undefined,
      run: () => {
        const key = untracked(marked)!.key;
        void pinProject(key, !untracked(() => sidebarData().project(key))?.pinned);
      },
    },
  ]);
  const keys = focusKeys({ down: () => move(1), up: () => move(-1), enter: () => take(false), "shift+enter": () => take(true), "shift+f10": settings }, { repeat: true });
  return (
    <View {...keys}>
      <Input bare size="sm" icon="search" autoFocus={!onPhone()} placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} />
      <View class="my-1 h-px bg-border" />
      <If when={choices().length > 0} else={<Text class="px-2 py-2 text-xs text-muted-foreground">No matching projects.</Text>}>
        <List
          keyboardShouldPersistTaps="handled"
          ref={(ref) => (list = ref)}
          each={choices()}
          keyExtractor={(choice) => choice.key}
          estimatedItemSize={LINE}
          initialScrollIndex={untracked(at)}
          style={{ height: Math.min(TALLEST, choices().length * LINE) }}
          accessibilityLabel="Projects"
        >
          {(choice, index) => <Line choice={choice()} marked={index() === at()} onMark={() => at.set(index())} onSettings={props.onSettings} />}
        </List>
      </If>
    </View>
  );
}
