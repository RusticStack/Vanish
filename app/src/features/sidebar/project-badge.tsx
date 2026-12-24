// A project's mark beside its name: its icon, the picture it brings along, or its letters.
import { effect } from "nsh";
import { ProjectIcon } from "../../ui";
import { sidebarData, type ProjectEntry } from "./data";

/** The mark for a line of the command palette. */
export const markOf = (project: ProjectEntry) => () => <ProjectBadge project={project.key} title={project.title} />;

export function ProjectBadge(props: { project: string | null | undefined; title: string; class?: string }) {
  const entry = () => (props.project == null ? undefined : sidebarData().project(props.project));
  effect(() => {
    const project = entry();
    if (project?.pictureOpen && !project.icon) sidebarData().lookForPicture(project.key);
  });
  return (
    <ProjectIcon
      name={props.title}
      mark={entry()?.icon}
      src={entry()?.picture ?? undefined}
      size="xs"
      class={props.class}
      onFailed={() => entry() && sidebarData().pictureFailed(entry()!.key)}
    />
  );
}

/** The same mark for a project as a server knows it. */
export function ProjectMark(props: { server: string; project: string; title: string }) {
  const key = () => sidebarData().projects().find((entry) => entry.members.some((member) => member.server === props.server && member.id === props.project))?.key;
  return <ProjectBadge project={key()} title={props.title} />;
}
