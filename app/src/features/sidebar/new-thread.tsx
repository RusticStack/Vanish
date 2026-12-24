// A chat not yet started: the question over the composer with the project it goes to, and
// the screen before there is any project. The server is chosen in the composer.
import { computed, Scroll, signal, Text, View } from "nsh";
import { draftKey, moveContexts, moveDraft, replace, runCommand } from "../../shell/api";
import { Button, cx, EmptyState, focusRing, Icon, Input, Popover, ProjectIcon } from "../../ui";
import { addProject } from "./add-project";
import { sidebarData, type ProjectEntry } from "./data";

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
      <ProjectIcon name={props.project.title} src={props.project.picture ?? undefined} size="xs" />
      <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{props.project.title}</Text>
      {props.project.pinned ? <Icon name="pin" size="xs" /> : null}
      {props.chosen ? <Icon name="check" size="sm" tone="foreground" /> : null}
    </View>
  );
}

function ProjectPicker(props: Target) {
  const open = signal(false);
  const filter = signal("");
  const found = computed(() => {
    const words = filter().trim().toLowerCase();
    return sidebarData().projects().filter((project) => project.title.toLowerCase().includes(words));
  });
  const title = () => entryOf(props)?.title ?? "no project";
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
      trigger={
        <View
          class={cx("flex-row items-center gap-1.5 rounded-lg px-1.5 hover:bg-accent", focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Project: ${title()}`}
          accessibilityState={{ hasPopup: true, expanded: open() }}
        >
          <Text class="max-w-80 truncate text-2xl font-semibold text-foreground">{title()}</Text>
          <Icon name="chevron-down" size="md" />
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
      {found().length === 0 ? <Text class="px-2 py-2 text-xs text-muted-foreground">No projects found</Text> : null}
      <View class="my-1 h-px bg-border" />
      <Button variant="ghost" size="sm" class="justify-start" icon="plus" label="Add project" onPress={() => { open.set(false); addProject(); }} />
      <Button variant="ghost" size="sm" class="justify-start" icon="message-square" label="No project" trailingIcon={props.projectId === null ? "check" : undefined} onPress={() => choose(null)} />
    </Popover>
  );
}

/** "What should we build in …?" over the composer of a new chat. */
export function NewThreadHero(props: Target) {
  return (
    <View class="items-center px-6 pb-6">
      {props.projectId === null ? (
        <View class="flex-row flex-wrap items-center justify-center">
          <Text class="text-2xl font-semibold text-foreground" role="header">What should we build?</Text>
        </View>
      ) : (
        <View class="flex-row flex-wrap items-center justify-center" accessibilityLabel={`What should we build in ${entryOf(props)?.title ?? "it"}?`} role="header">
          <Text class="text-2xl font-semibold text-muted-foreground">What should we build in </Text>
          <ProjectPicker server={props.server} projectId={props.projectId} />
          <Text class="text-2xl font-semibold text-muted-foreground">?</Text>
        </View>
      )}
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
