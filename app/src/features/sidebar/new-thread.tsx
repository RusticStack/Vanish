// A chat not yet started: the question over the composer with the project it goes to, and
// the screen before there is any project. The server is chosen in the composer.
import { computed, Scroll, signal, Text, untracked, View } from "nsh";
import { draftKey, findProject, moveContexts, moveDraft, replace, runCommand, shortcutFor } from "../../shell/api";
import { draftGroup, setDraftGroup } from "../../shell/draft-group";
import { Button, cx, EmptyState, focusRing, Icon, Input, Popover, ProjectIcon } from "../../ui";
import { addProject, addProjectAfter } from "./add-project";
import { Choice } from "./choice";
import { entryOf, sidebarData, type ProjectEntry } from "./data";
import { findProjects } from "./move-dialog";
import { ProjectBadge } from "./project-badge";

interface Target {
  server: string;
  projectId: string | null;
}

const keyOf = (to: Target) => draftKey({ chat: null, ...to });
/** The name in the list, else the server's: the list may still be on its way. */
const titleOf = (at: Target) => entryOf(at.server, at.projectId)?.title ?? findProject(at.server, at.projectId)?.title ?? "Choose a project";

/** Moves what is being written to another project; its text goes along. */
function moveTo(from: Target, to: Target) {
  moveContexts(keyOf(from), keyOf(to));
  moveDraft(keyOf(from), keyOf(to));
  setDraftGroup(keyOf(to), untracked(() => draftGroup(keyOf(from))));
  setDraftGroup(keyOf(from), null);
  replace({ name: "draft", server: to.server, projectId: to.projectId });
}

function Line(props: { project: ProjectEntry; chosen: boolean; onPress: () => void }) {
  return (
    <View
      class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", focusRing)}
      role="menuitem"
      focusable
      accessible
      accessibilityLabel={props.project.title}
      accessibilityState={{ checked: props.chosen }}
      onPress={() => props.onPress()}
    >
      <ProjectBadge project={props.project.key} title={props.project.title} />
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{props.project.title}</Text>
      <If when={props.project.pinned}><Icon name="pin" size="xs" /></If>
      <If when={props.chosen}><Icon name="check" size="sm" tone="foreground" /></If>
    </View>
  );
}

function ProjectPicker(props: Target & { small?: boolean }) {
  const open = signal(false);
  const filter = signal("");
  const found = computed(() => findProjects(filter()));
  const title = () => (props.projectId === null ? "No project" : titleOf(props));
  const current = () => entryOf(props.server, props.projectId)?.key;
  const adding = addProjectAfter();
  const pick = (project: ProjectEntry) => {
    const member = project.members.find((item) => item.server === props.server) ?? project.members[0];
    open.set(false);
    // The folder's own project stays when an older one of it is chosen again.
    if (member && project.key !== current()) moveTo({ server: props.server, projectId: props.projectId }, { server: member.server, projectId: member.id });
  };
  return (
    <Popover
      open={open()}
      onOpenChange={(next) => {
        filter.set("");
        open.set(next);
      }}
      padding="none"
      align="center"
      class="w-72 p-1"
      onClosed={adding.onClosed}
      trigger={
        <View
          class={cx("min-w-0 shrink flex-row items-center rounded-lg hover:bg-accent", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Project: ${title()}`}
          accessibilityState={{ hasPopup: true, expanded: open() }}
        >
          <Text class={cx("max-w-96 truncate", props.small ? "px-1.5 text-sm text-muted-foreground" : "text-3xl font-medium tracking-tight text-foreground")}>{title()}</Text>
        </View>
      }
    >
      <Input bare size="sm" icon="search" autoFocus placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} onSubmit={() => found()[0] && pick(found()[0]!)} />
      <View class="my-1 h-px bg-border" />
      <Scroll class="max-h-72">
        <Each of={found()} key={(project) => project.key}>
          {(project) => <Line project={project()} chosen={project().key === current()} onPress={() => pick(project())} />}
        </Each>
      </Scroll>
      <If when={found().length === 0}><Text class="px-2 py-2 text-xs text-muted-foreground">No projects found</Text></If>
      <View class="my-1 h-px bg-border" />
      <Choice icon="plus" label="Add project" onPress={() => { adding.ask(); open.set(false); }} />
    </Popover>
  );
}

/** "What should we build in …?" over the composer of a new chat. */
export function NewThreadHero(props: Target) {
  return (
    <View class="items-center px-6 pb-6">
      <If
        when={props.projectId !== null}
        else={
          <View class="items-center gap-2">
            <Text class="text-3xl tracking-tight text-foreground" role="header">What should we work on?</Text>
            <ProjectPicker small server={props.server} projectId={null} />
          </View>
        }
      >
        <>
          <View class="flex-row flex-wrap items-center justify-center" accessibilityLabel={`What should we build in ${titleOf(props)}?`} role="header">
            <Text class="mr-2 text-3xl tracking-tight text-foreground">What should we build in</Text>
            <ProjectPicker server={props.server} projectId={props.projectId} />
            <Text class="text-3xl tracking-tight text-foreground">?</Text>
          </View>
          <View class="mt-2 items-center">
            <Button
              size="sm"
              variant="ghost-muted"
              label="or start without a project"
              hint="New thread without a project"
              keys={shortcutFor("chat.newWithoutProject")}
              onPress={() => moveTo({ server: props.server, projectId: props.projectId }, { server: props.server, projectId: null })}
            />
          </View>
        </>
      </If>
      <If when={draftGroup(keyOf(props))}>
        {(group) => (
          <View class="mt-3 flex-row items-center gap-1.5 rounded-full border border-border py-0.5 pl-2.5 pr-1">
            <If when={group().icon} else={<Icon name="folder" size="sm" />}>
              {(mark) => <ProjectIcon name={group().name} mark={mark()} size="xs" />}
            </If>
            <Text class="max-w-64 truncate text-xs text-muted-foreground">{`In group ${group().name}`}</Text>
            <Button size="icon-micro" variant="ghost-muted" icon="x" hint="Start it on its own" onPress={() => setDraftGroup(keyOf(props), null)} />
          </View>
        )}
      </If>
    </View>
  );
}

/** True once a server said so, not while its list is still to come. */
export const hasNoProjects = () => sidebarData().summary().empty === "noProjects";

/** Before there is any project: the two ways to begin. */
export function NoProjects() {
  return (
    <EmptyState
      title="What should we work on?"
      description="Add a project, or start without one."
      actions={
        <>
          <Button size="sm" icon="plus" label="Add project" onPress={() => addProject()} />
          <Button size="sm" variant="outline" icon="message-square" label="Start without a project" onPress={() => runCommand("chat.newWithoutProject")} />
        </>
      }
    />
  );
}
