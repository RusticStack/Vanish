// What is still being tried out, each behind its own switch.
import { serverBound } from "./bound";
import { CataloguePage } from "./page";

export function LabsPage() {
  const workflows = serverBound("workflowsEnabled");
  // A row that only refines another one shows with it.
  return <CataloguePage page="labs" scoped="servers" hidden={(entry) => entry.id === "workflow-skipped-runs" && workflows.value() !== true} />;
}
