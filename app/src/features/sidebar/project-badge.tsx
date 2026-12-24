// A project's mark beside its name, everywhere in the list and its menus.
import { ProjectIcon } from "../../ui";
import { findEntry } from "./menus";

export function ProjectBadge(props: { project: string | null | undefined; title: string; class?: string }) {
  return <ProjectIcon name={props.title} mark={findEntry(props.project)?.icon} size="xs" class={props.class} />;
}
