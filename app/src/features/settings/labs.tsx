// What is still being tried out, each behind its own switch.
import { setting } from "../../shell/api";
import { serverBound } from "./bound";
import { CataloguePage } from "./page";

export function LabsPage() {
  const groups = serverBound("threadGroupsEnabled");
  const workflows = serverBound("workflowsEnabled");
  // A row that only refines another one shows with it.
  const needs: Record<string, () => boolean> = {
    "boring-sidebar-multiline": () => setting("boringSidebarEnabled"),
    "thread-group-tint": () => groups.value() === true,
    "workflow-skipped-runs": () => workflows.value() === true,
  };
  return <CataloguePage page="labs" scoped="servers" hidden={(entry) => needs[entry.id]?.() === false} />;
}
