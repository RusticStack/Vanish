import { EmptyState, type IconName } from "../ui";

/** Stands where a feature will be. */
export function Placeholder(props: { name: string; icon?: IconName }) {
  return <EmptyState icon={props.icon ?? "panels-top-left"} title={props.name} description="Not built yet." />;
}
