// A project's mark beside its name: its icon, the picture it brings along, or its letters.
import { effect } from "nsh";
import { ProjectIcon } from "../../ui";
import { sidebarData } from "./data";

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
