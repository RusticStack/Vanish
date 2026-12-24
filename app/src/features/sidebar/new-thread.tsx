// A chat not yet started: the question over the composer with the project it goes to, and
// the screen before there is any project. The server is chosen in the composer.
import { computed, Scroll, signal, Text, untracked, View } from "nsh";
import { draftKey, moveContexts, moveDraft, replace, runCommand } from "../../shell/api";
import { draftGroup, setDraftGroup } from "../../shell/draft-group";
import { Button, cx, EmptyState, focusRing, Icon, Input, phone, Popover, ProjectIcon } from "../../ui";
import { addProject, addProjectAfter } from "./add-project";
import { Choice } from "./choice";
import { sidebarData, type ProjectEntry } from "./data";
import { findProjects } from "./move-dialog";
import { ProjectBadge } from "./project-badge";

interface Target {
  server: string;
  projectId: string | null;
}

const keyOf = (to: Target) => draftKey({ chat: null, ...to });
const holds = (project: ProjectEntry, at: Target) => project.members.some((member) => member.server === at.server && member.id === at.projectId);
const entryOf = (at: Target) => sidebarData().projects().find((project) => holds(project, at));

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
      class={cx("min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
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

function ProjectPicker(props: Target) {
  const open = signal(false);
  const filter = signal("");
  const found = computed(() => findProjects(filter()));
  const title = () => entryOf(props)?.title ?? "no project";
  const adding = addProjectAfter();
  const choose = (projectId: string | null, server = props.server) => {
    open.set(false);
    moveTo({ server: props.server, projectId: props.projectId }, { server, projectId });
  };
  const pick = (project: ProjectEntry) => {
    const member = project.members.find((item) => item.server === props.server) ?? project.members[0];
    if (member) choose(member.id, member.server);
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
          <Text class="max-w-96 truncate text-3xl font-medium tracking-tight text-foreground">{title()}</Text>
        </View>
      }
    >
      <Input bare size="sm" icon="search" autoFocus placeholder="Search projects…" accessibilityLabel="Search projects" value={filter()} onChange={filter.set} onSubmit={() => found()[0] && pick(found()[0]!)} />
      <View class="my-1 h-px bg-border" />
      <Scroll class="max-h-72">
        <Each of={found()} key={(project) => project.key}>
          {(project) => <Line project={project()} chosen={holds(project(), props)} onPress={() => pick(project())} />}
        </Each>
      </Scroll>
      <If when={found().length === 0}><Text class="px-2 py-2 text-xs text-muted-foreground">No projects found</Text></If>
      <View class="my-1 h-px bg-border" />
      <Choice icon="plus" label="Add project" onPress={() => { adding.ask(); open.set(false); }} />
      <Choice icon="message-square" label="No project" chosen={props.projectId === null} onPress={() => choose(null)} />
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
          <View class="flex-row flex-wrap items-center justify-center">
            <Text class="text-3xl tracking-tight text-foreground" role="header">What should we build?</Text>
          </View>
        }
      >
        <View class="flex-row flex-wrap items-center justify-center" accessibilityLabel={`What should we build in ${entryOf(props)?.title ?? "it"}?`} role="header">
          <Text class="mr-2 text-3xl tracking-tight text-foreground">What should we build in</Text>
          <ProjectPicker server={props.server} projectId={props.projectId} />
          <Text class="text-3xl tracking-tight text-foreground">?</Text>
        </View>
      </If>
      <If when={draftGroup(keyOf(props))}>
        {(group) => (
          <View class="mt-3 flex-row items-center gap-1.5 rounded-full border border-border py-0.5 pl-2.5 pr-1">
            <If when={group().icon} else={<Icon name="folder" size="sm" />}>
              {(mark) => <ProjectIcon name={group().name} mark={mark()} size="xs" />}
            </If>
            <Text class="max-w-64 truncate text-xs text-muted-foreground">{`In the group ${group().name}`}</Text>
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
